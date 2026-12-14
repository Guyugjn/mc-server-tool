//! 有界流式读取与取消检查的共享实现。
//!
//! 文件摘要、复制前校验和导入解包都用同一套读循环，避免各模块对取消、
//! 中断重试和大小上限的处理慢慢分叉。

use std::io::{ErrorKind, Read};

#[derive(Debug)]
pub enum StreamError {
    /// 调用方要求停止。
    Cancelled,
    /// 读取字节数超过上限。
    LimitExceeded,
    /// 底层读取失败。
    Io(std::io::Error),
    /// 逐块处理回调失败。
    Visit(String),
}

/// 按块读取，检查取消并限制总字节数；每读一块调用一次 `visit`。
///
/// `limit` 是硬上限，超过即返回 [`StreamError::LimitExceeded`]，
/// 不会把超限字节交给 `visit`。读取遇到 `Interrupted` 会重试。
pub fn read_limited<R: Read>(
    mut reader: R,
    buffer_size: usize,
    limit: u64,
    cancelled: impl Fn() -> bool,
    mut visit: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, StreamError> {
    if cancelled() {
        return Err(StreamError::Cancelled);
    }
    let mut buffer = vec![0_u8; buffer_size.max(1)];
    let mut total = 0_u64;
    loop {
        if cancelled() {
            return Err(StreamError::Cancelled);
        }
        let count = match reader.read(&mut buffer) {
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(StreamError::Io(error)),
        };
        if count == 0 {
            break;
        }
        total = total
            .checked_add(count as u64)
            .ok_or(StreamError::LimitExceeded)?;
        if total > limit {
            return Err(StreamError::LimitExceeded);
        }
        visit(&buffer[..count]).map_err(StreamError::Visit)?;
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 超限时不把越界字节交给回调() {
        let mut seen = Vec::new();
        let error = read_limited(
            std::io::Cursor::new([1, 2, 3]),
            2,
            2,
            || false,
            |chunk| {
                seen.extend_from_slice(chunk);
                Ok(())
            },
        )
        .unwrap_err();
        assert!(matches!(error, StreamError::LimitExceeded));
        assert!(seen.len() <= 2);
    }

    #[test]
    fn 取消会停止读取() {
        let checks = std::cell::Cell::new(0);
        let error = read_limited(
            std::io::Cursor::new([1, 2, 3, 4]),
            2,
            10,
            || {
                checks.set(checks.get() + 1);
                checks.get() > 1
            },
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(matches!(error, StreamError::Cancelled));
    }

    #[test]
    fn 中断后重试并完整处理() {
        struct Flaky {
            chunks: std::collections::VecDeque<Result<&'static [u8], ErrorKind>>,
        }
        impl Read for Flaky {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                match self.chunks.pop_front() {
                    Some(Ok(bytes)) => {
                        buf[..bytes.len()].copy_from_slice(bytes);
                        Ok(bytes.len())
                    }
                    Some(Err(kind)) => Err(std::io::Error::from(kind)),
                    None => Ok(0),
                }
            }
        }
        let mut reader = Flaky {
            chunks: [Ok(&b"ab"[..]), Err(ErrorKind::Interrupted), Ok(&b"cd"[..])].into(),
        };
        let mut seen = Vec::new();
        let total = read_limited(
            &mut reader,
            8,
            10,
            || false,
            |chunk| {
                seen.extend_from_slice(chunk);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(total, 4);
        assert_eq!(seen, b"abcd");
    }
}
