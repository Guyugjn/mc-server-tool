//! `server-icon.png`：服务端列表里显示的那张小图标。
//!
//! 规则很简单，但要守三条：
//! 1. **只在用户指定时才生成**。不内置默认图——一个整合包作者没选图标，
//!    说明他不在乎；塞一张无关的默认图反而让人以为是自己的。
//! 2. **必须缩到 64×64**。Minecraft 只认这个尺寸，其它尺寸会被静默忽略，
//!    表现是「我明明放了图标但列表里没有」——最难查的那种。
//! 3. **缩放要平滑**。直接抽点会出锯齿，64×64 下尤其明显。

use std::path::Path;

/// 服务端图标的规定尺寸，由 Minecraft 客户端写死。
pub const ICON_SIZE: u32 = 64;

/// 图标的文件名，固定放在服务端目录根下。
pub(crate) use crate::diagnostic_names::SERVER_ICON_NAME as ICON_NAME;

/// 从用户选的图片生成 `server-icon.png`。
///
/// 返回写入的文件路径。输入不是图片、或解码失败时返回可读错误，
/// 而不是静默跳过——用户选了图却看不到效果，会以为程序没理他。
pub fn make_server_icon(source: &Path, out_dir: &Path) -> Result<std::path::PathBuf, String> {
    if !source.is_file() {
        return Err(format!(
            "图标文件不存在：{}。下一步：重新选一张图片。",
            source.display()
        ));
    }

    let img = crate::image_decode::read_bounded(source)
        .and_then(|bytes| crate::image_decode::decode(&bytes))
        .map_err(|e| {
            format!(
                "无法打开该图片（{}）：{e}。下一步：请选择 PNG 或 JPG 格式的图片。",
                source.file_name().map_or_else(
                    || source.display().to_string(),
                    |n| n.to_string_lossy().to_string()
                )
            )
        })?;

    // 用 Triangle 而不是 Nearest：64×64 太小，最近邻会出明显锯齿。
    // 也不用 Lanczos——它在锐利边缘会产生振铃，而图标多是扁平色块。
    let scaled = img.resize_exact(ICON_SIZE, ICON_SIZE, image::imageops::FilterType::Triangle);

    let dst = out_dir.join(ICON_NAME);
    scaled
        .save(&dst)
        .map_err(|e| format!("写入 {ICON_NAME} 失败：{e}"))?;

    // 写完复核尺寸：resize_exact 保证是 64×64，但「保证」值一次实测。
    // 尺寸不对的图标 Minecraft 会静默忽略，用户完全看不出问题在哪。
    let check = image::open(&dst).map_err(|e| format!("写出的 {ICON_NAME} 读不回来：{e}"))?;
    if check.width() != ICON_SIZE || check.height() != ICON_SIZE {
        return Err(format!(
            "生成的图标尺寸是 {}×{}，不是 {ICON_SIZE}×{ICON_SIZE}，Minecraft 会忽略它。",
            check.width(),
            check.height()
        ));
    }

    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "modtriage_icon_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 造一张纯色 PNG。
    fn make_png(dir: &Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
        let path = dir.join(name);
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 60, 60, 255]));
        img.save(&path).unwrap();
        path
    }

    #[test]
    fn 大图被缩到_64x64() {
        let dir = temp_dir("big");
        let src = make_png(&dir, "big.png", 512, 256);

        let out = make_server_icon(&src, &dir).expect("应当成功");
        let img = image::open(&out).unwrap();
        assert_eq!((img.width(), img.height()), (ICON_SIZE, ICON_SIZE));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 已经是_64x64_的图也能处理() {
        let dir = temp_dir("exact");
        let src = make_png(&dir, "exact.png", ICON_SIZE, ICON_SIZE);

        let out = make_server_icon(&src, &dir).expect("应当成功");
        let img = image::open(&out).unwrap();
        assert_eq!((img.width(), img.height()), (ICON_SIZE, ICON_SIZE));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 小图会被放大到_64x64() {
        let dir = temp_dir("small");
        let src = make_png(&dir, "small.png", 16, 16);

        let out = make_server_icon(&src, &dir).expect("应当成功");
        let img = image::open(&out).unwrap();
        assert_eq!(
            (img.width(), img.height()),
            (ICON_SIZE, ICON_SIZE),
            "小于 64 的图标也必须放大——Minecraft 只认 64×64，不会自己缩"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 非方形图不会被拉伸变形到离谱比例() {
        let dir = temp_dir("wide");
        let src = make_png(&dir, "wide.png", 200, 100);

        let out = make_server_icon(&src, &dir).expect("应当成功");
        let img = image::open(&out).unwrap();
        // resize_exact 会拉伸，但仍必须是 64×64 的正方形——
        // Minecraft 不接受非正方形，宁可变形也不能让图标失效
        assert_eq!((img.width(), img.height()), (ICON_SIZE, ICON_SIZE));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 不是图片时报可读错误() {
        let dir = temp_dir("notimg");
        let bogus = dir.join("fake.png");
        std::fs::write(&bogus, b"this is not an image").unwrap();

        let err = make_server_icon(&bogus, &dir).unwrap_err();
        assert!(err.contains("无法打开"), "错误要说清是什么问题：{err}");
        assert!(
            err.contains("下一步"),
            "错误必须给出下一步动作，否则用户只能干瞪眼：{err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 超大图标文件在读取像素前拒绝() {
        let dir = temp_dir("bounded");
        let source = dir.join("过大.png");
        let file = std::fs::File::create(&source).unwrap();
        file.set_len(crate::image_decode::MAX_ENCODED_BYTES + 1)
            .unwrap();
        drop(file);
        let error = make_server_icon(&source, &dir).unwrap_err();
        assert!(error.contains("32 MB 上限"), "{error}");
        assert!(error.contains("下一步"), "{error}");
        assert!(!dir.join(ICON_NAME).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn 文件不存在时报可读错误() {
        let dir = temp_dir("missing");
        let err = make_server_icon(&dir.join("nope.png"), &dir).unwrap_err();
        assert!(err.contains("不存在"));
        assert!(err.contains("下一步"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
