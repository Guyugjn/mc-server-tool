//! 图片的有界读取、解码与壁纸缩略像素缓存。
//!
//! 缩略像素只保留当前一张壁纸；主题、压暗与透明度均在缓存之外合成。
//! 所有缓存调用都应放在阻塞线程池内，同步互斥用于合并并发的首次解码。

use std::io::{Cursor, Read};
use std::path::Path;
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

/// 为旧版已安装、尚无缩略图的壁纸补一份 256px 侧车；失败只影响下次启动再解码。
fn write_thumbnail(path: &Path, sample: &DecodedImage) {
    let thumb = path.with_extension("thumb.png");
    let Some(image) = image::RgbImage::from_raw(
        u32::from(sample.width),
        u32::from(sample.height),
        sample.pixels.clone(),
    ) else {
        return;
    };
    let _ = image.save(thumb);
}

fn thumbnail_is_fresh(source: &Path) -> bool {
    let thumb = source.with_extension("thumb.png");
    let (Ok(source_meta), Ok(thumb_meta)) = (std::fs::metadata(source), std::fs::metadata(&thumb))
    else {
        return false;
    };
    match (source_meta.modified(), thumb_meta.modified()) {
        (Ok(source_time), Ok(thumb_time)) => thumb_time >= source_time,
        _ => false,
    }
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

fn wallpaper_from(path: &Path, sample_path: &Path) -> Option<Arc<DecodedImage>> {
    let mut cache = WALLPAPER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = CacheKey::from_path(path)?;
    cache.get_or_load(key.clone(), || {
        let bytes = read_bounded(sample_path).ok()?;
        let image = decode_sample(&bytes)?;
        // 从原图回退时顺手补一份缩略图，下一次启动直接读小图。
        if sample_path == path {
            write_thumbnail(path, &image);
        }
        // 读取期间被替换时不发布与键不对应的像素。
        (CacheKey::from_path(path)? == key).then_some(image)
    })
}

/// 配色、标题栏、正文和诊断共享同一份缩略 RGB；失败同样缓存。
#[cfg(test)]
pub fn wallpaper(path: &Path) -> Option<Arc<DecodedImage>> {
    wallpaper_from(path, path)
}

/// 背景图专用：优先读安装时生成的 256px 缩略图，避免为小样本解码整张原图。
pub fn wallpaper_optimized(path: &Path) -> Option<Arc<DecodedImage>> {
    let sample_path = if thumbnail_is_fresh(path) {
        path.with_extension("thumb.png")
    } else {
        path.to_owned()
    };
    wallpaper_from(path, &sample_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
        let first = wallpaper(&path).unwrap();
        let second = wallpaper(&path).unwrap();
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
        let changed = wallpaper(&path).unwrap();
        assert!(!Arc::ptr_eq(&first, &changed));
        assert_eq!(&changed.pixels[..3], &[50, 100, 200]);
        std::fs::remove_file(&path).unwrap();
        assert!(wallpaper(&path).is_none());
        let _ = std::fs::remove_dir_all(dir);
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
