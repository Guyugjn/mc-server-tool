//! 自定义背景图。
//!
//! 用户选一张图，程序把它**复制一份到数据目录**，配置里存副本路径。
//! 这样用户之后移动或删掉原图，背景照样能用；也不会因为原图被别的
//! 程序占用而读不出来。
//!
//! 三条必须守住的线：
//!
//! 1. **不覆盖用户文件。** 副本按内容哈希命名，同名即同图，天然幂等。
//! 2. **不信任扩展名。** 只认扩展名等于「相信用户没改过后缀」，
//!    所以额外读文件头确认是真的图片。
//! 3. **有大小上限。** 有人会拖动几百 MB 的壁纸进来，
//!    复制一份既慢又占地方，超过上限直接说清楚。
//!
//! ⚠ **图片字节不走 IPC。**
//!
//! 第一版是 `read_background` 命令把整张图 base64 编码后当返回值交给前端。
//! 小图没问题，7 MB 的壁纸就必然失效——base64 后接近 10 MB 的字符串被塞进
//! `eval_script` 注入 WebView，超出单条脚本的承载上限后**被静默丢弃**：
//! 前端 `await` 永不 resolve 或直接抛错，`refreshBackground` 的 catch 又把它
//! 当成「没有背景」吞掉。表现是「选了图、配置也对、界面就是不显示」，
//! 而小图一切正常——所以很容易被误判成「图片格式不支持」。
//!
//! 现在改为注册一个只读的 `bg` 自定义协议：WebView 用普通的 `<img>` / CSS
//! `url()` 去取，走的是 HTTP 响应而不是 IPC 字符串，多大都能传，
//! 也不会在主线程上做一次十几 MB 的编码。
//!
//! 协议处理器只认**背景目录下、且扩展名在白名单里**的文件，
//! 路径由配置里的副本名反查，不接受任意路径——否则就是一个任意文件读取口子。

use std::path::{Path, PathBuf};

use crate::AppState;
use crate::palette::CacheKey;

/// 单个背景图文件的上限。
///
/// 32 MB 足够放一张 8K 壁纸或未压缩的高质量 PNG。
/// 这个上限的作用是挡住「误拖一个几百 MB 的原始图/视频」，
/// 而不是省空间——背景图只读一次、走协议直传，不再有编码开销。
const MAX_BYTES: u64 = crate::image_decode::MAX_ENCODED_BYTES;

/// 背景图自定义协议的名字。前端用它拼 `bg://localhost/<文件名>`。
pub const PROTOCOL: &str = "bg";

/// 允许的图片扩展名与对应的文件头特征。
///
/// 只做「是不是 JPEG/PNG/WebP/GIF/BMP」这一级判断，不做完整解码：
/// 目的是挡住明显不是图片的文件，不是防恶意构造。
const SIGNATURES: &[(&str, &[u8])] = &[
    ("jpg", &[0xFF, 0xD8, 0xFF]),
    ("jpeg", &[0xFF, 0xD8, 0xFF]),
    ("png", &[0x89, b'P', b'N', b'G']),
    ("gif", b"GIF8"),
    ("bmp", b"BM"),
];

/// 背景图副本目录。
fn background_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("background")
}

/// 复制用户选的图片到数据目录，返回副本的绝对路径。
///
/// 同名哈希命中时直接返回已有副本，不重复复制。
pub fn install(source: &Path, data_dir: &Path) -> Result<String, String> {
    if !source.is_file() {
        return Err(format!(
            "无法找到该文件：{}。下一步：请重新选择图片。",
            source.display()
        ));
    }

    let meta = std::fs::metadata(source)
        .map_err(|e| format!("无法读取文件信息：{e}。下一步：确认文件未被其他程序占用。"))?;

    if meta.len() > MAX_BYTES {
        return Err(format!(
            "这张图有 {:.1} MB，超过 {} MB 上限。下一步：先用看图工具压缩或另存为 JPEG 后再选择。",
            meta.len() as f64 / (1024.0 * 1024.0),
            MAX_BYTES / (1024 * 1024)
        ));
    }

    if meta.len() == 0 {
        return Err("该文件为空。下一步：请选择另一张图片。".into());
    }

    let bytes = crate::image_decode::read_bounded(source).map_err(|e| e.to_string())?;
    let ext = detect_image_ext(&bytes).ok_or_else(|| {
        "该文件不是受支持的图片格式（支持 JPEG / PNG / WebP / GIF / BMP）。下一步：请选择另一张图片，或先另存为 PNG。"
            .to_string()
    })?;

    // 按内容哈希命名：同一张图重复选择只会产生一个副本，
    // 也避免用文件名当路径带来中文/特殊字符问题
    crate::image_decode::validate(&bytes)
        .map_err(|e| format!("该图片无法使用：{e}。下一步：缩小图片尺寸后重试。"))?;
    let hash = content_hash(&bytes);

    let dir = background_dir(data_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建背景目录失败：{e}"))?;

    let dest = dir.join(format!("{hash}.{ext}"));
    if dest.is_file() {
        let key = verified_copy_key(&dest, &bytes).ok_or(
            "已有背景副本在读取中变化或与所选图片内容不同。下一步：检查背景目录中的同名文件。",
        )?;
        crate::image_decode::wallpaper_from_verified_bytes(&dest, &key, &bytes);
        return Ok(dest.display().to_string());
    }
    // 旧版无前缀副本继续按内容复用，不生成升级后的重复文件，也不改动旧配置。
    if let Some((legacy, key)) = find_legacy_copy(&dir, ext, &bytes) {
        crate::image_decode::wallpaper_from_verified_bytes(&legacy, &key, &bytes);
        return Ok(legacy.display().to_string());
    }

    // 只发布独占临时文件，不替换另一进程已经安装的图片。
    let mut staged = crate::path_safety::StagedFile::create(&dest, ".background")
        .map_err(|error| format!("创建背景图临时文件失败：{error}"))?;
    staged
        .write_all(&bytes)
        .map_err(|error| format!("写入背景图失败：{error}"))?;
    // 缩略图必须绑定已写入的那一版文件，不能用发布后另一份文件的元数据代替。
    let written_key = CacheKey::from_path(staged.path()).map(|mut key| {
        key.path = dest.display().to_string();
        key
    });
    let key = match staged.publish(&dest, crate::path_safety::PublishMode::NoClobber) {
        Ok(()) => written_key,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Some(
            verified_copy_key(&dest, &bytes)
                .ok_or("并发安装的背景副本在读取中变化或与所选图片内容不同，未覆盖原件。")?,
        ),
        Err(error) => return Err(format!("保存背景图失败：{error}")),
    };

    if let Some(key) = key {
        crate::image_decode::wallpaper_from_verified_bytes(&dest, &key, &bytes);
    }
    Ok(dest.display().to_string())
}

fn verified_copy_key(path: &Path, bytes: &[u8]) -> Option<CacheKey> {
    let before = CacheKey::from_path(path)?;
    if before.len != bytes.len() as u64
        || crate::image_decode::read_bounded(path).ok()?.as_slice() != bytes
    {
        return None;
    }
    (CacheKey::from_path(path)? == before).then_some(before)
}

/// 兼容旧版十六进制文件名；这里只读取候选文件，绝不迁移、清理或删除副本。
fn find_legacy_copy(dir: &Path, ext: &str, bytes: &[u8]) -> Option<(PathBuf, CacheKey)> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find_map(|entry| {
            let path = entry.path();
            let stem = path.file_stem()?.to_str()?;
            if stem.len() != 16
                || !stem.bytes().all(|b| b.is_ascii_hexdigit())
                || path.extension()?.to_str()? != ext
            {
                return None;
            }
            let key = verified_copy_key(&path, bytes)?;
            Some((path, key))
        })
}

/// 删掉不再使用的背景副本。
///
/// 失败不算错误：数据目录里多一张没人引用的图片不会影响使用，
/// 而为了删掉它让「换背景」这个操作失败就不值了。
#[cfg(test)]
pub fn discard(path: &str, data_dir: &Path) {
    let p = Path::new(path);
    // 只删自己目录下的文件，避免配置被手改成指向别处后误删
    if p.parent() != Some(background_dir(data_dir).as_path()) {
        return;
    }
    let thumb = crate::image_decode::thumbnail_for_source(p);
    let _ = std::fs::remove_file(p);
    if let Some(thumb) = thumb {
        let _ = std::fs::remove_file(thumb);
    }
}

/// 从已读字节判断格式，返回规范扩展名。
fn detect_image_ext(head: &[u8]) -> Option<&'static str> {
    for (ext, sig) in SIGNATURES {
        if head.starts_with(sig) {
            return Some(ext);
        }
    }

    // WebP：RIFF....WEBP
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some("webp");
    }

    None
}

/// 带版本的稳定文件指纹；算法不随编译器或平台变化。
/// 旧副本仍可按原配置与协议读取，不批量改名或删除已有壁纸。
fn content_hash(bytes: &[u8]) -> String {
    let value = triage_core::fingerprint::fingerprint(bytes);
    format!("v2-fnv1a64-{value:016x}")
}

/* ───────────────────────── 命令 ───────────────────────── */

/// 选择并应用一张背景图。
///
/// 传空字符串表示清除背景。
///
/// ## 输入校验
///
/// `path` 是用户从文件对话框选的，但仍然要过 `validate::existing_file`：
///
/// - 挡住 `\\?\` 设备路径与 UNC 共享——`std::fs::read` 在那些路径上
///   要么失败、要么慢到让界面卡住，而错误信息是系统级的，用户看不懂；
/// - 挡住系统关键目录（往 `C:\Windows` 里写副本是明确的误操作）；
/// - 顺带把「文件不存在」的报错换成中文的、带下一步的说明。
///
/// **这不是白名单**：用户想用自己的壁纸，路径在哪都行。
/// 详见 `validate` 模块头。
#[tauri::command]
pub async fn set_background(
    app: tauri::AppHandle,
    path: String,
) -> Result<triage_config::BackgroundConfig, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        set_background_state(state.inner(), &path)
    })
    .await
    .map_err(|error| format!("背景图片安装任务未完成：{error}"))?
}

fn set_background_state(
    state: &AppState,
    path: &str,
) -> Result<triage_config::BackgroundConfig, String> {
    let _background_guard = state
        .background_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let data_dir = state.data_dir().to_path_buf();

    if path.trim().is_empty() {
        let cfg = state.try_mutate_config(|c| {
            c.ui.background = triage_config::BackgroundConfig {
                enabled: false,
                file: None,
                ..c.ui.background.clone()
            };
        })?;
        return Ok(cfg.ui.background);
    }

    let source = crate::validate::existing_file(path)?;
    let dest = install(&source, &data_dir)?;

    let cfg = state.try_mutate_config(|c| {
        c.ui.background.file = Some(dest.clone());
        c.ui.background.enabled = true;
    })?;

    // 旧配置快照可能仍在其他调用中，保留副本避免并发写回悬空路径。
    Ok(cfg.ui.background)
}

/// 原子恢复外观默认值，保留引导及拖放等非外观偏好。
#[tauri::command]
pub fn reset_appearance_config(
    state: tauri::State<'_, AppState>,
) -> Result<triage_config::UiConfig, String> {
    let _background_guard = state
        .background_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cfg = state.try_mutate_config(reset_appearance_fields)?;
    Ok(cfg.ui)
}

fn reset_appearance_fields(cfg: &mut triage_config::Config) {
    let defaults = triage_config::UiConfig::default();
    cfg.ui.theme = defaults.theme;
    cfg.ui.density = defaults.density;
    cfg.ui.skin = defaults.skin;
    cfg.ui.material = defaults.material;
    cfg.ui.glass = defaults.glass;
    cfg.ui.lightweight = defaults.lightweight;
    cfg.ui.scale_percent = defaults.scale_percent;
    cfg.ui.compact_layout = defaults.compact_layout;
    cfg.ui.background = defaults.background;
    cfg.ui.wallpaper_appearance = defaults.wallpaper_appearance;
    cfg.ui.palette_mode = defaults.palette_mode;
    cfg.ui.custom_palette_hex = defaults.custom_palette_hex;
    cfg.ui.normalize_appearance();
}

/// 更新壁纸显示参数，不碰文件；旧卡片参数仍接收但统一固定。
/// 下划线参数名必须保持 snake_case，与前端 IPC 契约一致。
#[allow(clippy::too_many_arguments)]
#[tauri::command(rename_all = "snake_case")]
pub fn update_background_options(
    state: tauri::State<'_, AppState>,
    enabled: bool,
    fit: triage_config::BackgroundFit,
    dim: f32,
    blur: f32,
    opacity: f32,
    backdrop_blur: f32,
    card_opacity: f32,
) -> Result<triage_config::BackgroundConfig, String> {
    let cfg = state.try_mutate_config(|c| {
        c.ui.background.enabled = enabled;
        c.ui.background.fit = fit;
        c.ui.background.dim = dim;
        let _ = (blur, card_opacity);
        c.ui.background.opacity = opacity;
        c.ui.background.backdrop_blur = backdrop_blur;
        c.ui.normalize_appearance();
    })?;
    Ok(cfg.ui.background)
}

/// 从当前背景图推导自适应配色令牌。
///
/// 返回 `None` 表示「没有可用的自适应配色」：没设背景图、文件没了、
/// 图片解不开、或者这张图取不出有意义的色。
///
/// ⚠ **失败不返回 `Err`，而是 `Ok(None)`。**
/// 自适应配色是外观增强项，不是核心功能：它失败时用户应当看到
/// 「界面还是原来那套配色」，而不是一个弹窗。用 `Err` 会逼前端
/// 为一条永远不该出现的错误写 catch，那条 catch 又会掩盖真正的故障。
///
/// ⚠ **不在 `bg://` 协议路径里取色。**
/// okmain 在 256 边长图上约 100ms，放进协议处理器会阻塞图片加载——
/// 表现是「换了背景图之后界面白了一下」。这里走 `spawn_blocking`，
/// 既不占 UI 线程，也不碰协议响应路径。
///
/// 缓存键是「路径 + 长度 + 修改时间」：换图后自然失效，无需手动清理。
#[tauri::command]
pub async fn get_adaptive_palette(
    state: tauri::State<'_, AppState>,
) -> Result<Option<crate::palette::PaletteTokens>, String> {
    let bg = state.config().ui.background;
    let Some(path) = bg.active_file().map(std::path::Path::to_path_buf) else {
        return Ok(None);
    };

    let Some(key) = crate::palette::CacheKey::from_path(&path) else {
        return Ok(None);
    };

    // 命中缓存就直接返回。锁在读取后立刻释放——不要把锁带进 await，
    // 那会让并发的第二次调用一直等到取色结束。
    if let Ok(guard) = state.palette_cache().lock()
        && let Some((cached_key, cached)) = guard.as_ref()
        && cached_key == &key
    {
        tracing::debug!(tag = %key.short_tag(), "自适应配色命中缓存");
        return Ok(cached.clone());
    }

    // 取色本身是同步的重活，挪进 blocking 线程池。
    let task_path = path.clone();
    let task_key = key.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let tokens = crate::image_decode::wallpaper_for_key(&task_path, &task_key)
            .and_then(|image| crate::palette::palette_from_image(&image));
        (crate::palette::CacheKey::from_path(&task_path).as_ref() == Some(&task_key))
            .then_some(tokens)
    })
    .await;

    // join 失败（线程 panic）也按「取不出色」处理，不向用户抛错。
    let tokens = match result {
        Ok(Some(tokens)) => tokens,
        Ok(None) => return Ok(None),
        Err(e) => {
            tracing::warn!(error = %e, "取色线程异常，回落静态配色");
            return Ok(None);
        }
    };

    // 写回缓存。即使结果是 None 也缓存——否则每次调用都会重新解码一遍，
    // 而结论永远是「这张图取不出色」。
    if let Ok(mut guard) = state.palette_cache().lock() {
        *guard = Some((key, tokens.clone()));
    }

    if tokens.is_some() {
        tracing::debug!("自适应配色已推导");
    } else {
        tracing::debug!("这张背景图取不出自适应配色，界面沿用静态令牌");
    }

    Ok(tokens)
}

/// 从**用户指定的主色**推导整套配色令牌。
///
/// 与 `get_adaptive_palette` 共用同一个 `palette::tokens_from_accent`，
/// 因此「自动取色」与「手动选色」两条路的对比度校正完全一致——
/// 不存在「自动的安全、手动的会瞎」这种分裂。
///
/// ⚠ 这里刻意**不复用**自适应缓存：用户拖色板时色值每帧都变，
/// 而缓存键是背景文件元数据，根本对不上。这个推导是纯计算
/// （几十微秒），也不需要缓存。
///
/// `hex` 非法时返回 `None`，前端保持当前配色、不弹错——
/// 用户正在输入框里打字，中途的 `#7C6` 不是错误，只是还没输完。
#[tauri::command]
pub fn palette_from_accent(hex: String) -> Option<crate::palette::PaletteTokens> {
    let accent = crate::palette::parse_hex_for_check(&hex)?;
    Some(crate::palette::tokens_from_accent(accent))
}

/// 标题栏文字该用黑还是白。
///
/// 返回 `None` 表示「没法判断」：没设背景图、文件没了、解码失败。
/// 前端拿到 `None` 就保持默认（跟随主题的界面主文字色）。
///
/// ⚠ **失败不返回 `Err`，返回 `Ok(None)`。** 理由与 `get_adaptive_palette`
/// 相同：这是外观增强项，失败时用户应当看到「界面还是原来那样」，
/// 而不是一个弹窗。
///
/// ⚠⚠ **这条命令存在的唯一理由，是前端那条路走不通。** ⚠⚠
///
/// 前端原实现用 `<img>` + canvas `getImageData` 读像素，但图片来自
/// `http://bg.localhost`，而页面来源是 `tauri.localhost`（生产）或
/// `localhost:5273`（开发）——**不同源 ⇒ canvas 被污染 ⇒ `getImageData`
/// 抛 `SecurityError`**。那个异常被 `catch` 吞掉返回 `null`，
/// 于是标题栏反色**从来没生效过**，而且完全不报错。
///
/// 在 Rust 侧读文件字节算，走 `image` 解码，没有同源概念。
///
/// ⚠ 走 `spawn_blocking`：解码 + 缩放是同步重活，不能占 UI 线程。
///
/// 必须按壁纸不透明度、遮罩强度与主题底色计算合成色，不能只判断原图。
/// 标题栏没有数据卡的面板膜，因此这里的 `card_opacity` 固定为零，
/// 不随用户的数据卡透明度变化；合成顺序复用 `palette::ToneContext`。
///
/// ⚠ 关掉玻璃时壁纸完全不参与标题栏底色，
/// 标题栏恒压在面板色上，直接用面板色的亮度定档，不必解码图片。
#[tauri::command]
pub async fn get_titlebar_tone(
    state: tauri::State<'_, AppState>,
) -> Result<Option<crate::palette::TitlebarTone>, String> {
    use crate::palette::ToneContext;

    let cfg = state.config();
    let bg = cfg.ui.background;
    // 玻璃开关与材质无关：毛玻璃与液态玻璃都让壁纸透出，
    // 只有关掉玻璃（纯色界面）才完全不透图。
    let glass = cfg.ui.glass;
    let light = matches!(cfg.ui.theme, triage_config::Theme::Light);
    let surface = if light {
        crate::palette::SURFACE_LIGHT
    } else {
        crate::palette::SURFACE_DARK
    };

    // 纯色界面：壁纸被面板完全挡住，标题栏只看面板色。
    if !glass {
        return Ok(Some(crate::palette::tone_from_surface(surface)));
    }

    let Some(path) = bg.active_file().map(std::path::Path::to_path_buf) else {
        return Ok(None);
    };

    /*
     * ⚠⚠ 遮罩色与面板色必须**一起**按主题切换。 ⚠⚠
     *
     * 明色主题的遮罩是 `rgb(244 246 250)`（提亮），不是近黑（压暗）。
     * 只换 `surface` 而沿用近黑遮罩，算出的合成色会系统性偏暗，
     * 于是「白面板 + 亮壁纸」被判成该用白字 —— 白字压白底，彻底看不见。
     * 这就是用户报的「浅色版本也看不清」。
     */
    let ctx = ToneContext::for_theme(light);
    let ctx = ToneContext {
        bg_opacity: bg.effective_opacity(),
        bg_dim: bg.effective_dim(),
        // 标题栏与主骨架透明，没有数据卡的面板膜。
        card_opacity: 0.0,
        ..ctx
    };

    let result = tauri::async_runtime::spawn_blocking(move || {
        let image = crate::image_decode::wallpaper_optimized(&path)?;
        Some(crate::palette::tone_from_image_with_context(&image, ctx))
    })
    .await;

    Ok(match result {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "标题栏明暗判定线程异常，保持默认文字色");
            None
        }
    })
}

/// 已选背景图的地址，关闭壁纸时仍供设置页预览。
/// 只返回一个 URL 字符串，**不返回图片字节**——字节由 `bg://` 协议直传，
/// 见文件头的说明。没有可用背景时返回 `None`，前端回落到底色。
///
/// 地址形如 `http://bg.localhost/<文件名>?v=<版本戳>`：
/// - Windows / Android 上自定义协议落在 `<scheme>.localhost`，
///   这也是 Tauri 给自定义协议用的默认形式；
/// - `?v=` 让「换图但文件名相同」时浏览器不吃旧缓存。文件名本身是内容哈希，
///   理论上同内容即同名，但用户可能手工改配置指向别处，加上版本戳更稳。
#[tauri::command]
pub fn background_url(state: tauri::State<'_, AppState>) -> Option<String> {
    let bg = state.config().ui.background;
    let path = std::path::Path::new(bg.file.as_deref()?);
    let name = path.file_name()?.to_str()?;

    // 文件大小在这一步就挡掉：协议处理器虽然也会检查，
    // 但让前端尽早知道「这张图用不了」，比等到 CSS 加载失败更好归因。
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_BYTES || meta.len() == 0 {
        return None;
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();

    Some(format!("http://{PROTOCOL}.localhost/{name}?v={stamp}"))
}

/// 处理 `bg://` 协议的请求，返回图片字节。
///
/// 安全边界：**只服务背景目录下的文件，且扩展名必须在白名单内**。
/// 不接受请求里带任意路径——URL 的 path 段只能是文件名，
/// 拼回目录后再做一次 canonicalize 校验，防止 `..%2f` 之类的穿越。
pub fn serve_protocol(data_dir: &Path, request_path: &str) -> Result<(Vec<u8>, &'static str), ()> {
    // 去掉前导 `/`，并只取最后一段：任何多段路径都当作非法
    let raw = request_path.trim_start_matches('/');
    let name = raw.rsplit('/').next().ok_or(())?;
    if name.is_empty() || name.contains("..") || name.contains(':') {
        return Err(());
    }

    let dir = background_dir(data_dir);
    // 背景目录本身与最终文件都不接受符号链接/重解析点，防止 data/background
    // 被替换成指向用户目录的链接后读到目录外的图片。
    crate::path_safety::reject_link_ancestors(&dir).map_err(|_| ())?;
    let path = dir.join(name);
    let meta = std::fs::symlink_metadata(&path).map_err(|_| ())?;
    if !meta.is_file() || crate::path_safety::is_link_or_reparse(&meta) {
        return Err(());
    }
    let canonical = std::fs::canonicalize(&path).map_err(|_| ())?;
    let canonical_dir = std::fs::canonicalize(&dir).map_err(|_| ())?;
    if !canonical.starts_with(&canonical_dir) {
        return Err(());
    }

    // 扩展名白名单：只服务我们自己复制进来的那几种
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
    ) {
        return Err(());
    }

    let meta = std::fs::metadata(&path).map_err(|_| ())?;
    if meta.len() > MAX_BYTES || meta.len() == 0 {
        return Err(());
    }

    let bytes = crate::image_decode::read_bounded(&path).map_err(|_| ())?;
    crate::image_decode::validate(&bytes).map_err(|_| ())?;
    Ok((bytes, mime_for(&path)))
}

/// 按扩展名给 MIME 类型。扩展名来自我们自己复制时的规范化结果。
pub fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/jpeg",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("modtriage_bg_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 恢复外观保留其他配置() {
        let mut cfg = triage_config::Config::default();
        cfg.ui.first_run_done = true;
        cfg.ui.allow_drag_drop = false;
        cfg.ui.lightweight = true;
        cfg.ui.material = triage_config::Material::Liquid;
        cfg.ui.glass = false;
        cfg.ui.surface = Some(triage_config::SurfaceStyle::Solid);
        cfg.ui.background.blur = 1.0;
        cfg.ui.background.card_opacity = 0.0;
        cfg.ui.scale_percent = 80;
        cfg.ui.background.file = Some("旧图.png".into());
        cfg.ui.background.enabled = true;
        cfg.cache_ttl_secs = 1234;
        reset_appearance_fields(&mut cfg);
        assert!(cfg.ui.first_run_done);
        assert!(!cfg.ui.allow_drag_drop);
        assert!(!cfg.ui.lightweight);
        assert!(cfg.ui.glass);
        assert_eq!(cfg.ui.material, triage_config::Material::Frosted);
        assert!(cfg.ui.surface.is_none());
        assert_eq!(cfg.ui.scale_percent, 100);
        assert!(cfg.ui.compact_layout);
        assert!(cfg.ui.background.file.is_none());
        assert!(!cfg.ui.background.enabled);
        assert_eq!(cfg.cache_ttl_secs, 1234);
        assert_eq!(
            serde_json::to_value(&cfg.ui.background).unwrap(),
            serde_json::to_value(triage_config::BackgroundConfig::default()).unwrap()
        );
    }

    /// 小尺寸有效 PNG，同时覆盖文件头识别与尺寸校验。
    fn fake_png() -> Vec<u8> {
        let img = image::RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn 复制图片到数据目录() {
        let work = temp_dir("copy");
        let src = work.join("壁纸.png");
        std::fs::write(&src, fake_png()).unwrap();

        let data = work.join("data");
        let dest = install(&src, &data).expect("应当成功");

        assert!(Path::new(&dest).is_file());
        assert_eq!(Path::new(&dest).extension().unwrap(), "png");
        assert!(dest.contains("background"));
        assert!(
            crate::image_decode::thumbnail_for_source(Path::new(&dest))
                .is_some_and(|p| p.is_file()),
            "安装背景时应同时生成 256px 缩略图"
        );

        // 原图必须还在
        assert!(src.is_file());

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 同一张图重复选择只产生一个副本() {
        let work = temp_dir("dedupe");
        let src = work.join("a.png");
        std::fs::write(&src, fake_png()).unwrap();
        let data = work.join("data");

        let first = install(&src, &data).unwrap();
        let second = install(&src, &data).unwrap();
        assert_eq!(first, second, "同内容应当复用同一个副本");

        let count = std::fs::read_dir(data.join("background"))
            .unwrap()
            .flatten()
            .count();
        assert_eq!(count, 2, "原图与缩略图各一份，不应重复复制原图");
        assert!(
            crate::image_decode::thumbnail_for_source(Path::new(&first))
                .is_some_and(|p| p.is_file())
        );

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 背景指纹具有固定向量和版本前缀() {
        assert_eq!(content_hash(b""), "v2-fnv1a64-cbf29ce484222325");
        assert_eq!(content_hash(b"hello"), "v2-fnv1a64-a430d84680aabd0b");
    }

    #[test]
    fn 升级后复用旧版副本且原协议仍然可读() {
        let work = temp_dir("legacy");
        let source = work.join("新选择.png");
        let bytes = fake_png();
        std::fs::write(&source, &bytes).unwrap();
        let data = work.join("data");
        let dir = background_dir(&data);
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("0123456789abcdef.png");
        std::fs::write(&legacy, &bytes).unwrap();
        let chosen = install(&source, &data).unwrap();
        assert_eq!(Path::new(&chosen), legacy);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert!(crate::image_decode::thumbnail_for_source(&legacy).is_some_and(|p| p.is_file()));
        assert_eq!(
            serve_protocol(&data, "/0123456789abcdef.png").unwrap().0,
            bytes
        );
        let _ = std::fs::remove_dir_all(work);
    }

    #[test]
    fn 同名不同内容不被当作相同副本() {
        let work = temp_dir("collision");
        let source = work.join("选择.png");
        let bytes = fake_png();
        std::fs::write(&source, &bytes).unwrap();
        let data = work.join("data");
        let dir = background_dir(&data);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join(format!("{}.png", content_hash(&bytes)));
        std::fs::write(&dest, "不同内容".as_bytes()).unwrap();
        assert!(install(&source, &data).unwrap_err().contains("内容不同"));
        assert_eq!(std::fs::read(dest).unwrap(), "不同内容".as_bytes());
        let _ = std::fs::remove_dir_all(work);
    }

    #[test]
    fn 拒绝不是图片的文件() {
        let work = temp_dir("notimg");
        let src = work.join("note.txt");
        std::fs::write(&src, "这不是图片，只是一段文字".as_bytes()).unwrap();

        let err = install(&src, &work.join("data")).unwrap_err();
        assert!(err.contains("图片格式"), "实际：{err}");

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 拒绝超大文件() {
        let work = temp_dir("toobig");
        let src = work.join("huge.png");
        let mut v = fake_png();
        v.resize((MAX_BYTES + 1024) as usize, 0);
        std::fs::write(&src, v).unwrap();

        let err = install(&src, &work.join("data")).unwrap_err();
        assert!(err.contains("上限"), "实际：{err}");

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 拒绝空文件() {
        let work = temp_dir("empty");
        let src = work.join("empty.png");
        std::fs::write(&src, b"").unwrap();

        let err = install(&src, &work.join("data")).unwrap_err();
        assert!(err.contains("为空"), "实际：{err}");

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 识别常见图片格式() {
        let work = temp_dir("sig");

        let jpg = work.join("a.jpg");
        std::fs::write(&jpg, [0xFF, 0xD8, 0xFF, 0xE0, 0, 0]).unwrap();
        assert_eq!(detect_image_ext(&std::fs::read(&jpg).unwrap()), Some("jpg"));

        let png = work.join("b.png");
        std::fs::write(&png, fake_png()).unwrap();
        assert_eq!(detect_image_ext(&std::fs::read(&png).unwrap()), Some("png"));

        let webp = work.join("c.webp");
        let mut w = b"RIFF".to_vec();
        w.extend_from_slice(&[0, 0, 0, 0]);
        w.extend_from_slice(b"WEBP");
        std::fs::write(&webp, w).unwrap();
        assert_eq!(
            detect_image_ext(&std::fs::read(&webp).unwrap()),
            Some("webp")
        );

        let txt = work.join("d.png");
        std::fs::write(&txt, b"plain text pretending to be png").unwrap();
        assert_eq!(
            detect_image_ext(&std::fs::read(&txt).unwrap()),
            None,
            "扩展名不该被信任"
        );

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 协议只服务背景目录里的图片() {
        let work = temp_dir("proto");
        let data = work.join("data");
        let dir = background_dir(&data);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(dir.join("ok.png"), fake_png()).unwrap();
        std::fs::write(dir.join("note.txt"), b"not an image").unwrap();

        // 正常请求：带前导斜杠、带查询串（Tauri 会把 query 留在 uri 里）
        let (bytes, mime) = serve_protocol(&data, "/ok.png").expect("应当能读到");
        assert_eq!(mime, "image/png");
        assert_eq!(bytes, fake_png());

        // 扩展名不在白名单
        assert!(serve_protocol(&data, "/note.txt").is_err());

        // 路径穿越：无论写成什么样都不能跑出背景目录
        assert!(serve_protocol(&data, "/../config.json").is_err());
        assert!(serve_protocol(&data, "/..%2fconfig.json").is_err());
        assert!(serve_protocol(&data, "/C:/Windows/win.ini").is_err());

        // 不存在的文件
        assert!(serve_protocol(&data, "/missing.png").is_err());

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 协议拒绝超大与空文件() {
        let work = temp_dir("proto_big");
        let data = work.join("data");
        let dir = background_dir(&data);
        std::fs::create_dir_all(&dir).unwrap();

        let mut big = fake_png();
        big.resize((MAX_BYTES + 1024) as usize, 0);
        std::fs::write(dir.join("big.png"), big).unwrap();
        assert!(serve_protocol(&data, "/big.png").is_err(), "超上限不该服务");

        std::fs::write(dir.join("empty.png"), b"").unwrap();
        assert!(
            serve_protocol(&data, "/empty.png").is_err(),
            "空文件不该服务"
        );

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 只删自己目录下的文件() {
        let work = temp_dir("discard");
        let data = work.join("data");
        let keep = work.join("别动我.png");
        std::fs::write(&keep, b"x").unwrap();

        // 指向数据目录之外的文件：必须拒绝删
        discard(&keep.display().to_string(), &data);
        assert!(keep.is_file(), "不该删数据目录之外的文件");

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn 背景配置的数值被夹在合法区间() {
        // 逐项用结构体更新语法构造，而不是「先 default() 再逐个字段赋值」：
        // 后者隐含「其余字段都用默认值」这一约定，字段一多就容易漏。
        // 这里的断言全部是精确比较（total_cmp），因为 effective_* 返回的是
        // 常量边界值（0.0 / 1.0 / 默认值），不是算出来的浮点数——
        // 近似比较反而会掩盖「夹取写错」这类 bug。
        let dim = |v: f32| {
            triage_config::BackgroundConfig {
                dim: v,
                ..Default::default()
            }
            .effective_dim()
        };
        let blur = |v: f32| {
            triage_config::BackgroundConfig {
                blur: v,
                ..Default::default()
            }
            .effective_blur()
        };

        // 超出上限一律夹到 1.0
        assert!(dim(2.5).total_cmp(&1.0).is_eq());
        // 低于下限夹到 0.0
        assert!(dim(-3.0).total_cmp(&0.0).is_eq());
        // NaN 不能透传（透传会让 CSS 变量变成非法值），回落到默认
        assert_eq!(
            dim(f32::NAN).to_bits(),
            triage_config::BackgroundConfig::default().dim.to_bits()
        );

        assert_eq!(blur(9.0).to_bits(), 0.12_f32.to_bits());
        // 负无穷同样要夹住，否则 CSS 会拿到 -inf
        assert_eq!(
            blur(f32::NEG_INFINITY).to_bits(),
            triage_config::BackgroundConfig::default().blur.to_bits()
        );
    }

    /// 新增的显示参数同样走同一条夹取规则（`clamp01`）。
    ///
    /// 单独写一条而不是并进上一条：上一条只覆盖 dim / blur，
    /// 而新字段最容易出的错是「漏了 is_finite 判断」——
    /// NaN 直接进 CSS 变量会让整条声明非法，表现为「调了没反应」，
    /// 完全不报错。
    #[test]
    fn 新增的显示参数同样被夹在合法区间() {
        let d = || triage_config::BackgroundConfig::default();

        let opacity = |v: f32| {
            triage_config::BackgroundConfig {
                opacity: v,
                ..Default::default()
            }
            .effective_opacity()
        };
        let backdrop = |v: f32| {
            triage_config::BackgroundConfig {
                backdrop_blur: v,
                ..Default::default()
            }
            .effective_backdrop_blur()
        };

        // 上限
        assert!(opacity(3.0).total_cmp(&1.0).is_eq());
        assert!(backdrop(3.0).total_cmp(&1.0).is_eq());

        // 下限
        assert!(opacity(-1.0).total_cmp(&0.0).is_eq());
        assert!(backdrop(-1.0).total_cmp(&0.0).is_eq());

        // 非有限值回落到各自的默认
        assert_eq!(opacity(f32::NAN).to_bits(), d().opacity.to_bits());
        assert_eq!(
            backdrop(f32::INFINITY).to_bits(),
            d().backdrop_blur.to_bits()
        );
    }

    /// 旧配置（没有新字段）必须能读进来，并自动补上默认值。
    ///
    /// `#[serde(default)]` 在结构体上意味着「缺的字段用 Default::default()」，
    /// 但这条性质没有测试守着——删掉 `#[serde(default)]` 不会编译失败，
    /// 只会在用户升级后静默读不出配置、整份回落到默认（连数据源开关都丢）。
    #[test]
    fn 旧版配置缺新字段也能读() {
        let json = r#"{
            "enabled": true,
            "file": "C:/x/bg.png",
            "fit": "cover",
            "dim": 0.4,
            "blur": 0.6
        }"#;

        let bg: triage_config::BackgroundConfig =
            serde_json::from_str(json).expect("旧配置必须能读");

        assert!((bg.dim - 0.4).abs() < f32::EPSILON, "已有字段要保留原值");
        assert!((bg.blur - 0.12).abs() < f32::EPSILON, "卡片磨砂必须固定");

        let d = triage_config::BackgroundConfig::default();
        assert_eq!(bg.opacity.to_bits(), d.opacity.to_bits(), "新字段补默认");
        assert_eq!(
            bg.backdrop_blur.to_bits(),
            d.backdrop_blur.to_bits(),
            "新字段补默认"
        );
    }

    #[test]
    fn 没启用时不算有背景() {
        let work = temp_dir("active");
        let img = work.join("a.png");
        std::fs::write(&img, fake_png()).unwrap();

        let mut bg = triage_config::BackgroundConfig {
            enabled: false,
            file: Some(img.display().to_string()),
            ..Default::default()
        };
        assert!(bg.active_file().is_none(), "关掉时即使文件在也不算");

        bg.enabled = true;
        assert!(bg.active_file().is_some());

        // 文件被删掉后静默回落
        std::fs::remove_file(&img).unwrap();
        assert!(bg.active_file().is_none());

        let _ = std::fs::remove_dir_all(&work);
    }
}
