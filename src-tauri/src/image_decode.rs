//! 图片的有界读取、解码与壁纸缩略像素缓存。
//!
//! 缩略像素只保留当前一张壁纸；主题、压暗与透明度均在缓存之外合成。
//! 所有缓存调用都应放在阻塞线程池内，同步互斥用于合并并发的首次解码。

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use image::{DynamicImage, ImageReader, Limits};

use crate::palette::{CacheKey, DecodedImage};

pub const MAX_ENCODED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_EDGE: u32 = 16_384;
const MAX_PIXELS: u64 = 36_000_000;
const MAX_ALLOC: u64 = 256 * 1024 * 1024;
const SAMPLE_EDGE: u32 = 256;

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("图片文件超过 32 MB 上限")]
    EncodedLimit,
    #[error("图片尺寸超过上限（单边 16384 像素、总计 3600 万像素）")]
    Dimensions,
    #[error("读取图片失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("图片解码失败：{0}")]
    Image(#[from] image::ImageError),
}

/// 即使文件在读取期间增长，也不会无限读入内存。
pub fn read_bounded(path: &Path) -> Result<Vec<u8>, DecodeError> {
    let file = std::fs::File::open(path)?;
    if file.metadata()?.len() > MAX_ENCODED_BYTES {
        return Err(DecodeError::EncodedLimit);
    }
    let mut bytes = Vec::new();
    file.take(MAX_ENCODED_BYTES + 1).read_to_end(&mut bytes)?;
    check_encoded_len(bytes.len())?;
    Ok(bytes)
}

fn check_encoded_len(len: usize) -> Result<(), DecodeError> {
    if u64::try_from(len).unwrap_or(u64::MAX) > MAX_ENCODED_BYTES {
        return Err(DecodeError::EncodedLimit);
    }
    Ok(())
}

fn limited_reader(bytes: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>, DecodeError> {
    check_encoded_len(bytes.len())?;
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    Ok(reader)
}

fn check_dimensions(width: u32, height: u32) -> Result<(), DecodeError> {
    if width == 0
        || height == 0
        || width > MAX_EDGE
        || height > MAX_EDGE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(DecodeError::Dimensions);
    }
    Ok(())
}

/// 只读取图片头并检查尺寸，不分配完整像素缓冲。
pub fn validate(bytes: &[u8]) -> Result<(), DecodeError> {
    let (width, height) = limited_reader(bytes)?.into_dimensions()?;
    check_dimensions(width, height)
}

/// 在分配完整像素缓冲前检查尺寸；解码器另有分配额度限制。
pub fn decode(bytes: &[u8]) -> Result<DynamicImage, DecodeError> {
    validate(bytes)?;
    Ok(limited_reader(bytes)?.decode()?)
}

/// 完整解码后再缩略，不声称解码期降采样或恒定峰值内存。
pub fn decode_sample(bytes: &[u8]) -> Option<DecodedImage> {
    let img = decode(bytes).ok()?;
    let rgb = img.thumbnail(SAMPLE_EDGE, SAMPLE_EDGE).to_rgb8();
    Some(DecodedImage {
        width: u16::try_from(rgb.width()).ok()?,
        height: u16::try_from(rgb.height()).ok()?,
        pixels: rgb.into_raw(),
    })
}

/// 侧车同时绑定完整原文件名和文件版本；无法确认修改时间时不使用磁盘缓存。
fn thumbnail_path(source: &Path, key: &CacheKey) -> Option<PathBuf> {
    if key.modified_ns == 0 {
        return None;
    }
    let mut name = source.file_name()?.to_os_string();
    name.push(format!(".v2-{:x}-{:x}.thumb.png", key.len, key.modified_ns));
    Some(source.with_file_name(name))
}

#[cfg(test)]
pub(crate) fn thumbnail_for_source(source: &Path) -> Option<PathBuf> {
    thumbnail_path(source, &CacheKey::from_path(source)?)
}

/// 写入独占的同目录临时文件；发布失败只丢弃本次生成的临时文件。
fn write_thumbnail(
    path: &Path,
    key: &CacheKey,
    target: &Path,
    sample: &DecodedImage,
) -> Option<()> {
    use image::ImageEncoder;

    let mut staged = crate::path_safety::StagedFile::create(target, ".thumbnail").ok()?;
    image::codecs::png::PngEncoder::new(staged.file())
        .write_image(
            &sample.pixels,
            u32::from(sample.width),
            u32::from(sample.height),
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    staged.sync().ok()?;
    if CacheKey::from_path(path).as_ref() != Some(key) {
        return None;
    }
    staged
        .publish(target, crate::path_safety::PublishMode::Replace)
        .ok()?;
    Some(())
}

#[derive(Default)]
struct WallpaperCache {
    entry: Option<(CacheKey, Option<Arc<DecodedImage>>)>,
}

impl WallpaperCache {
    fn get_or_load(
        &mut self,
        key: CacheKey,
        load: impl FnOnce() -> Option<DecodedImage>,
    ) -> Option<Arc<DecodedImage>> {
        if let Some((cached_key, image)) = &self.entry
            && cached_key == &key
        {
            return image.clone();
        }
        let image = load().map(Arc::new);
        self.entry = Some((key, image.clone()));
        image
    }
}

static WALLPAPER: LazyLock<Mutex<WallpaperCache>> =
    LazyLock::new(|| Mutex::new(WallpaperCache::default()));

fn wallpaper_from(
    path: &Path,
    expected_key: Option<&CacheKey>,
    verified_bytes: Option<&[u8]>,
) -> Option<Arc<DecodedImage>> {
    let mut cache = WALLPAPER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = CacheKey::from_path(path)?;
    if expected_key.is_some_and(|expected| *expected != key) {
        return None;
    }
    let image = cache.get_or_load(key.clone(), || {
        load_wallpaper_sample(path, &key, verified_bytes)
    });
    // 命中旧缓存时也不能向正在更换原图的请求发布旧版本。
    (CacheKey::from_path(path)? == key)
        .then_some(image)
        .flatten()
}

fn load_wallpaper_sample(
    path: &Path,
    key: &CacheKey,
    verified_bytes: Option<&[u8]>,
) -> Option<DecodedImage> {
    let target = thumbnail_path(path, key);
    if let Some(target) = &target
        && let Ok(metadata) = std::fs::symlink_metadata(target)
        && metadata.is_file()
        && !crate::path_safety::is_link_or_reparse(&metadata)
    {
        if let Some(sample) = read_bounded(target)
            .ok()
            .and_then(|bytes| decode_sample(&bytes))
        {
            return (CacheKey::from_path(path).as_ref() == Some(key)).then_some(sample);
        }
        tracing::warn!(tag = %key.short_tag(), "壁纸缩略图不可读或已损坏，回退原图");
    }

    let sample = match verified_bytes {
        Some(bytes) => decode_sample(bytes),
        None => decode_sample(&read_bounded(path).ok()?),
    }?;
    if CacheKey::from_path(path).as_ref() != Some(key) {
        return None;
    }
    if let Some(target) = &target
        && write_thumbnail(path, key, target, &sample).is_none()
    {
        tracing::debug!(tag = %key.short_tag(), "壁纸缩略图未写入，继续使用原图样本");
    }
    Some(sample)
}

/// 配色、标题栏与正文共享缩略样本；优先读取当前版本的 256px 缩略图。
pub fn wallpaper_optimized(path: &Path) -> Option<Arc<DecodedImage>> {
    wallpaper_from(path, None, None)
}

pub(crate) fn wallpaper_for_key(path: &Path, key: &CacheKey) -> Option<Arc<DecodedImage>> {
    wallpaper_from(path, Some(key), None)
}

/// 安装流程已核对副本字节。键不再匹配时，不为另一版图片发布这个样本。
pub(crate) fn wallpaper_from_verified_bytes(path: &Path, key: &CacheKey, bytes: &[u8]) {
    let _ = wallpaper_from(path, Some(key), Some(bytes));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 全局壁纸缓存只有一个槽位；并行跑测试时几条用到它的用例会互相顶掉，
    /// 造成「同一路径连续两次调用拿到的不是同一份像素」这种假失败。
    /// 这里只让用到全局缓存的用例彼此串行，不改变生产代码。
    static 壁纸测试锁: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn 持壁纸锁() -> std::sync::MutexGuard<'static, ()> {
        壁纸测试锁
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn key(path: &str, len: u64, modified_ns: u128) -> CacheKey {
        CacheKey {
            path: path.into(),
            len,
            modified_ns,
        }
    }

    fn pixel() -> DecodedImage {
        DecodedImage {
            width: 1,
            height: 1,
            pixels: vec![200, 100, 50],
        }
    }

    #[test]
    fn 同一壁纸的配色标题栏正文及合成参数共用一次解码() {
        let mut cache = WallpaperCache::default();
        let calls = AtomicUsize::new(0);
        let mut first = None;
        for step in 0..20 {
            let image = cache
                .get_or_load(key("壁纸.png", 100, 10), || {
                    calls.fetch_add(1, Ordering::Relaxed);
                    Some(pixel())
                })
                .unwrap();
            if let Some(first) = &first {
                assert!(Arc::ptr_eq(first, &image));
            } else {
                first = Some(image.clone());
            }
            let ctx = crate::palette::ToneContext {
                bg_opacity: step as f32 / 20.0,
                ..crate::palette::ToneContext::for_theme(false)
            };
            let _ = crate::palette::tone_from_image_with_context(&image, ctx);
            let _ = crate::palette::palette_from_image(&image);
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn 路径长度或修改时间变化均会失效且只保留一项() {
        let mut cache = WallpaperCache::default();
        let calls = AtomicUsize::new(0);
        for key in [
            key("甲", 1, 1),
            key("乙", 1, 1),
            key("乙", 2, 1),
            key("乙", 2, 2),
            key("甲", 1, 1),
        ] {
            cache.get_or_load(key, || {
                calls.fetch_add(1, Ordering::Relaxed);
                Some(pixel())
            });
        }
        assert_eq!(calls.load(Ordering::Relaxed), 5);
        assert_eq!(cache.entry.as_ref().unwrap().0.path, "甲");
    }

    #[test]
    fn 解码失败缓存到文件变化为止() {
        let mut cache = WallpaperCache::default();
        assert!(cache.get_or_load(key("损坏图", 1, 1), || None).is_none());
        assert!(
            cache
                .get_or_load(key("损坏图", 1, 1), || panic!("失败项不应重试"))
                .is_none()
        );
        assert!(
            cache
                .get_or_load(key("损坏图", 1, 2), || Some(pixel()))
                .is_some()
        );
    }

    #[test]
    fn 并发首次请求只执行一次解码() {
        let cache = Mutex::new(WallpaperCache::default());
        let calls = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let image = cache.lock().unwrap().get_or_load(key("并发", 1, 1), || {
                        calls.fetch_add(1, Ordering::Relaxed);
                        Some(pixel())
                    });
                    assert!(image.is_some());
                });
            }
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn 尺寸和像素上限拒绝压缩炸弹但允许八千壁纸() {
        assert!(check_dimensions(7680, 4320).is_ok());
        assert!(matches!(
            check_dimensions(16_385, 1),
            Err(DecodeError::Dimensions)
        ));
        assert!(matches!(
            check_dimensions(8000, 8000),
            Err(DecodeError::Dimensions)
        ));
        assert!(matches!(
            check_dimensions(0, 10),
            Err(DecodeError::Dimensions)
        ));
        assert!(matches!(
            check_encoded_len((MAX_ENCODED_BYTES + 1) as usize),
            Err(DecodeError::EncodedLimit)
        ));
    }

    #[test]
    fn 文件缓存复用像素且文件修改或删除后失效() {
        let _guard = 持壁纸锁();
        let dir = std::env::temp_dir().join(format!(
            "modtriage_image_cache_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("壁纸.png");
        image::RgbImage::from_pixel(2, 2, image::Rgb([200, 100, 50]))
            .save(&path)
            .unwrap();
        let first = wallpaper_optimized(&path).unwrap();
        let second = wallpaper_optimized(&path).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        image::RgbImage::from_pixel(2, 2, image::Rgb([50, 100, 200]))
            .save(&path)
            .unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(10)),
        )
        .unwrap();
        drop(file);
        let changed = wallpaper_optimized(&path).unwrap();
        assert!(!Arc::ptr_eq(&first, &changed));
        assert_eq!(&changed.pixels[..3], &[50, 100, 200]);
        std::fs::remove_file(&path).unwrap();
        assert!(wallpaper_optimized(&path).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn 损坏的缩略图回退原图并在正确键下重建() {
        let _guard = 持壁纸锁();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("壁纸.png");
        let other = dir.path().join("壁纸.bmp");
        image::RgbImage::from_pixel(3, 2, image::Rgb([70, 110, 150]))
            .save(&source)
            .unwrap();
        image::RgbImage::from_pixel(3, 2, image::Rgb([5, 12, 17]))
            .save(&other)
            .unwrap();
        let legacy = source.with_extension("thumb.png");
        std::fs::write(&legacy, b"\x89PNG").unwrap();
        let thumb = thumbnail_for_source(&source).unwrap();
        let other_thumb = thumbnail_for_source(&other).unwrap();
        std::fs::write(&thumb, b"\x89PNG").unwrap();
        let original = std::fs::read(&source).unwrap();
        let other_image = wallpaper_optimized(&other).unwrap();
        let other_bytes = std::fs::read(&other_thumb).unwrap();

        let restored = wallpaper_optimized(&source).unwrap();
        let decoded = decode_sample(&std::fs::read(&thumb).unwrap()).unwrap();
        assert_eq!(restored.pixels, decoded.pixels);
        assert_eq!(&restored.pixels[..3], &[70, 110, 150]);
        assert_eq!(&other_image.pixels[..3], &[5, 12, 17]);
        assert_eq!(std::fs::read(&other_thumb).unwrap(), other_bytes);
        assert_eq!(std::fs::read(&source).unwrap(), original);
        assert_eq!(std::fs::read(&legacy).unwrap(), b"\x89PNG");
    }

    #[test]
    fn 原图变更后不以旧键发布或覆盖新一版缩略图() {
        let _guard = 持壁纸锁();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("壁纸.png");
        image::RgbImage::from_pixel(1, 1, image::Rgb([70, 110, 150]))
            .save(&source)
            .unwrap();
        let old_key = CacheKey::from_path(&source).unwrap();
        let old_thumb = thumbnail_path(&source, &old_key).unwrap();
        image::RgbImage::from_pixel(20, 15, image::Rgb([21, 22, 33]))
            .save(&source)
            .unwrap();
        let new_thumb = thumbnail_for_source(&source).unwrap();
        assert_ne!(old_thumb, new_thumb);
        let current = wallpaper_optimized(&source).unwrap();
        let new_bytes = std::fs::read(&new_thumb).unwrap();
        assert!(wallpaper_for_key(&source, &old_key).is_none());
        wallpaper_from_verified_bytes(&source, &old_key, "不再适用的旧数据".as_bytes());
        assert!(write_thumbnail(&source, &old_key, &old_thumb, &pixel()).is_none());
        assert!(!old_thumb.exists());
        assert_eq!(std::fs::read(&new_thumb).unwrap(), new_bytes);
        assert_eq!(&current.pixels[..3], &[21, 22, 33]);
    }

    #[test]
    fn 超大文件在分配完整字节缓冲之前拒绝() {
        let path = std::env::temp_dir().join(format!(
            "modtriage_image_limit_{}_{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_ENCODED_BYTES + 1).unwrap();
        drop(file);
        assert!(matches!(
            read_bounded(&path),
            Err(DecodeError::EncodedLimit)
        ));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn 超像素的有效小体积图片在像素解码前拒绝() {
        let img = image::GrayImage::from_pixel(6100, 6100, image::Luma([0]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        let bytes = out.into_inner();
        assert!(bytes.len() < 1024 * 1024);
        assert!(matches!(decode(&bytes), Err(DecodeError::Dimensions)));
        assert!(decode_sample(&bytes).is_none());
    }
}
