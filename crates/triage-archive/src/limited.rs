//! 分配目录对象前检查实际结构，并把 ZIP 解析器固定在已检查的候选上。

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::{
    ArchiveError, MAX_ARCHIVE_BYTES, MAX_ARCHIVE_ENTRIES, MAX_DIRECTORY_BYTES, check_limit,
};

const END_SIZE: usize = 22;
const SEARCH_BYTES: u64 = 65_558;
// 比 ZIP 库的整个 EOCD 搜索窗口更长；原文件内的签名不可能参与二次选择。
const PADDING: u64 = 128 * 1024;
const MAX_PREFLIGHT_BYTES: u64 = 2 * MAX_ARCHIVE_BYTES + 4 * 1024 * 1024;

/// 只读归档视图：元数据解析期间隔离唯一结束记录；条目读取仅暴露原文件长度。
/// 构造器与底层读取器均不公开，调用方不能绕过候选固定规则。
#[derive(Debug)]
pub struct PreparedReader<R> {
    inner: Arc<Mutex<R>>,
    length: u64,
    position: u64,
    footer: [u8; END_SIZE],
    directory_start: u64,
    directory: Arc<[u8]>,
    budget: Arc<ReadBudget>,
}

#[derive(Debug)]
struct ReadBudget {
    active: AtomicBool,
    remaining: AtomicU64,
    exhausted: AtomicBool,
    limit: u64,
}

impl ReadBudget {
    fn new(limit: u64) -> Self {
        Self {
            active: AtomicBool::new(true),
            remaining: AtomicU64::new(limit),
            exhausted: AtomicBool::new(false),
            limit,
        }
    }

    fn reserve(&self, count: usize) -> io::Result<()> {
        if !self.active.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut left = self.remaining.load(Ordering::Relaxed);
        loop {
            // 额度不足时不扣减，只留下耗尽标记：调用方据此返回超限错误。
            let Some(next) = left.checked_sub(count as u64) else {
                self.exhausted.store(true, Ordering::Relaxed);
                return Err(io::Error::other("归档目录预检累计读取超过上限"));
            };
            match self.remaining.compare_exchange_weak(
                left,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(()),
                // 并发扣减时重读最新余额再试，不会扣多也不会扣少。
                Err(actual) => left = actual,
            }
        }
    }
}

struct BudgetReader<'a, R> {
    inner: &'a mut R,
    budget: &'a ReadBudget,
}

impl<R: Read> Read for BudgetReader<'_, R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        self.budget.reserve(output.len())?;
        self.inner.read(output)
    }
}

impl<R: Seek> Seek for BudgetReader<'_, R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}

impl<R> PreparedReader<R> {
    fn virtual_len(&self) -> u64 {
        if self.budget.active.load(Ordering::Relaxed) {
            self.length + PADDING + END_SIZE as u64
        } else {
            self.length
        }
    }
}

impl<R: Read + Seek> Read for PreparedReader<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let available = self.virtual_len().saturating_sub(self.position);
        let count = output
            .len()
            .min(usize::try_from(available).unwrap_or(usize::MAX));
        if count == 0 {
            return Ok(0);
        }
        self.budget.reserve(count)?;
        let directory_end = self.directory_start + self.directory.len() as u64;
        if self.position >= self.directory_start && self.position < directory_end {
            let count = count.min((directory_end - self.position) as usize);
            let start = (self.position - self.directory_start) as usize;
            output[..count].copy_from_slice(&self.directory[start..start + count]);
            self.position += count as u64;
            return Ok(count);
        }
        if self.position < self.length {
            let mut count = count.min((self.length - self.position) as usize);
            if self.position < self.directory_start {
                count = count.min((self.directory_start - self.position) as usize);
            }
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| io::Error::other("归档读取锁已损坏"))?;
            inner.seek(SeekFrom::Start(self.position))?;
            let read = inner.read(&mut output[..count])?;
            self.position += read as u64;
            return Ok(read);
        }
        let footer_start = self.length + PADDING;
        if self.position < footer_start {
            let count = count.min((footer_start - self.position) as usize);
            output[..count].fill(0);
            self.position += count as u64;
            return Ok(count);
        }
        let offset = (self.position - footer_start) as usize;
        output[..count].copy_from_slice(&self.footer[offset..offset + count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl<R> Seek for PreparedReader<R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let next = match position {
            SeekFrom::Start(value) => Some(value),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
            SeekFrom::End(delta) => self.virtual_len().checked_add_signed(delta),
        }
        .ok_or_else(|| invalid("归档定位越界"))?;
        self.position = next;
        Ok(next)
    }
}

struct Candidate {
    footer: [u8; END_SIZE],
    offset: u64,
    abuts: bool,
    directory_start: u64,
    directory: Vec<u8>,
    limit: Option<ArchiveError>,
}

/// 在分配名称/extra 字段之前限制实际目录，再由 ZIP 库校验完整元数据。
/// 返回的对象继续使用同一受控视图，不会重新选择原文件中的其他结束记录。
pub fn open_limited_archive<R: Read + Seek>(
    reader: R,
) -> Result<zip::ZipArchive<PreparedReader<R>>, ArchiveError> {
    open_with_budget(reader, MAX_PREFLIGHT_BYTES)
}

pub(super) fn open_with_budget<R: Read + Seek>(
    mut reader: R,
    read_limit: u64,
) -> Result<zip::ZipArchive<PreparedReader<R>>, ArchiveError> {
    let length = reader.seek(SeekFrom::End(0))?;
    check_limit("压缩体积", length, MAX_ARCHIVE_BYTES)?;
    let tail_length = length.min(SEARCH_BYTES) as usize;
    let tail_start = length - tail_length as u64;
    reader.seek(SeekFrom::Start(tail_start))?;
    let mut tail = vec![0; tail_length];
    reader.read_exact(&mut tail)?;
    let shared = Arc::new(Mutex::new(reader));
    let budget = Arc::new(ReadBudget::new(read_limit));
    let mut last_error = None;
    for at in (0..tail.len().saturating_sub(END_SIZE - 1)).rev() {
        if tail.get(at..at + 4) != Some(b"PK\x05\x06") {
            continue;
        }
        let mut footer = [0; END_SIZE];
        footer.copy_from_slice(&tail[at..at + END_SIZE]);
        let end = tail_start + at as u64;
        if end + END_SIZE as u64 + u64::from(word(&footer, 20)) > length {
            continue;
        }
        let candidate = {
            let mut source = shared.lock().map_err(|_| invalid("归档读取锁已损坏"))?;
            let mut bounded = BudgetReader {
                inner: &mut *source,
                budget: &budget,
            };
            let result = inspect(&mut bounded, end, footer);
            if budget.exhausted.load(Ordering::Relaxed) {
                return Err(preflight_limit(budget.limit));
            }
            result?
        };
        let Some(candidate) = candidate else { continue };
        let view = PreparedReader {
            inner: Arc::clone(&shared),
            length,
            position: 0,
            footer: candidate.footer,
            directory_start: candidate.directory_start,
            directory: candidate.directory.into(),
            budget: Arc::clone(&budget),
        };
        let config = zip::read::Config {
            archive_offset: zip::read::ArchiveOffset::Known(candidate.offset),
        };
        let result = zip::ZipArchive::with_config(config, view);
        if budget.exhausted.load(Ordering::Relaxed) {
            return Err(preflight_limit(budget.limit));
        }
        match result {
            Ok(archive) => {
                if let Some(limit) = candidate.limit {
                    return Err(limit);
                }
                budget.active.store(false, Ordering::Relaxed);
                return Ok(archive);
            }
            Err(zip::result::ZipError::Io(error))
                if error.kind() != io::ErrorKind::UnexpectedEof =>
            {
                return Err(error.into());
            }
            Err(error) if candidate.abuts => return Err(error.into()),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.map_or_else(
        || invalid("缺少有效 ZIP 中央目录").into(),
        ArchiveError::from,
    ))
}

fn inspect<R: Read + Seek>(
    reader: &mut R,
    end: u64,
    mut footer: [u8; END_SIZE],
) -> Result<Option<Candidate>, ArchiveError> {
    let entries = u64::from(word(&footer, 10));
    let directory = u64::from(dword(&footer, 12));
    let declared_start = u64::from(dword(&footer, 16));
    let needs_zip64 = entries == u64::from(u16::MAX)
        || directory == u64::from(u32::MAX)
        || declared_start == u64::from(u32::MAX);
    if needs_zip64 && has_zip64(reader, end)? {
        return Err(invalid("不支持 ZIP64 归档").into());
    }
    if word(&footer, 4) != 0 || word(&footer, 6) != 0 || u64::from(word(&footer, 8)) != entries {
        return Ok(None);
    }
    if declared_start > end || (entries != 0 && declared_start == end) {
        return Ok(None);
    }
    let abutting = end
        .checked_sub(directory)
        .filter(|start| *start >= declared_start);
    let start = if entries == 0 {
        end
    } else if let Some(start) = abutting
        && magic_at(reader, start, b"PK\x01\x02")?
    {
        start
    } else if let Some(start) = find_header(reader, declared_start, end)? {
        start
    } else {
        return Ok(None);
    };
    let offset = start - declared_start;
    let mut position = start;
    let mut frozen = Vec::new();
    for count in 0..entries {
        let Some(header_end) = position.checked_add(46).filter(|next| *next <= end) else {
            return reject_broken_chain(abutting == Some(start));
        };
        reader.seek(SeekFrom::Start(position))?;
        let mut header = [0; 46];
        reader.read_exact(&mut header)?;
        if &header[..4] != b"PK\x01\x02" {
            return reject_broken_chain(abutting == Some(start));
        }
        let variable = u64::from(word(&header, 28))
            + u64::from(word(&header, 30))
            + u64::from(word(&header, 32));
        let Some(next) = header_end.checked_add(variable).filter(|next| *next <= end) else {
            return reject_broken_chain(abutting == Some(start));
        };
        let limits = check_limit("条目数量", count + 1, MAX_ARCHIVE_ENTRIES)
            .and_then(|()| check_limit("中央目录体积", next - start, MAX_DIRECTORY_BYTES));
        if let Err(limit) = limits {
            let mut candidate = Candidate {
                footer,
                offset,
                abuts: abutting == Some(start),
                directory_start: start,
                directory: frozen,
                limit: Some(limit),
            };
            prepare_prefix(&mut candidate, count)?;
            return Ok(Some(candidate));
        }
        frozen.extend_from_slice(&header);
        let variable_start = frozen.len();
        frozen.resize(variable_start + variable as usize, 0);
        reader.read_exact(&mut frozen[variable_start..])?;
        position = next;
    }
    validate_snapshot(&frozen, entries)?;
    let limit = check_limit("中央目录体积", directory, MAX_DIRECTORY_BYTES).err();
    footer[20..22].fill(0);
    let mut candidate = Candidate {
        footer,
        offset,
        abuts: abutting == Some(start),
        directory_start: start,
        directory: frozen,
        limit,
    };
    if candidate.limit.is_some() {
        prepare_prefix(&mut candidate, entries)?;
    }
    Ok(Some(candidate))
}

fn reject_broken_chain(abuts: bool) -> Result<Option<Candidate>, ArchiveError> {
    if abuts {
        Err(invalid("紧贴结束记录的中央目录结构无效").into())
    } else {
        Ok(None)
    }
}

/// 前缀只用于发现已经发生的元数据错误，成功时仍返回原始超限错误。
fn prepare_prefix(candidate: &mut Candidate, entries: u64) -> io::Result<()> {
    validate_snapshot(&candidate.directory, entries)?;
    let entries = u16::try_from(entries).map_err(|_| invalid("目录前缀条目数越界"))?;
    let length =
        u32::try_from(candidate.directory.len()).map_err(|_| invalid("目录前缀体积越界"))?;
    candidate.footer[8..10].copy_from_slice(&entries.to_le_bytes());
    candidate.footer[10..12].copy_from_slice(&entries.to_le_bytes());
    candidate.footer[12..16].copy_from_slice(&length.to_le_bytes());
    candidate.footer[20..22].fill(0);
    Ok(())
}

fn has_zip64<R: Read + Seek>(reader: &mut R, end: u64) -> io::Result<bool> {
    if end < 20 {
        return Ok(false);
    }
    reader.seek(SeekFrom::Start(end - 20))?;
    let mut locator = [0; 20];
    reader.read_exact(&mut locator)?;
    if &locator[..4] != b"PK\x06\x07" || dword(&locator, 4) != 0 || dword(&locator, 16) != 1 {
        return Ok(false);
    }
    let target = u64::from_le_bytes(
        locator[8..16]
            .try_into()
            .map_err(|_| invalid("ZIP64定位长度无效"))?,
    );
    if target.checked_add(56).is_none_or(|next| next > end - 20) {
        return Ok(false);
    }
    reader.seek(SeekFrom::Start(target))?;
    let mut header = [0; 56];
    reader.read_exact(&mut header)?;
    Ok(&header[..4] == b"PK\x06\x06"
        && u64::from_le_bytes(
            header[4..12]
                .try_into()
                .map_err(|_| invalid("ZIP64长度无效"))?,
        ) >= 44)
}

fn validate_snapshot(bytes: &[u8], entries: u64) -> io::Result<()> {
    let mut position = 0usize;
    for _ in 0..entries {
        let header = bytes
            .get(position..position + 46)
            .ok_or_else(|| invalid("目录快照固定头不完整"))?;
        if &header[..4] != b"PK\x01\x02" {
            return Err(invalid("目录快照签名无效"));
        }
        let variable = usize::from(word(header, 28))
            + usize::from(word(header, 30))
            + usize::from(word(header, 32));
        position = position
            .checked_add(46 + variable)
            .filter(|next| *next <= bytes.len())
            .ok_or_else(|| invalid("目录快照可变字段越界"))?;
    }
    if position != bytes.len() {
        return Err(invalid("目录快照条目数不一致"));
    }
    Ok(())
}

fn find_header<R: Read + Seek>(reader: &mut R, start: u64, end: u64) -> io::Result<Option<u64>> {
    let mut position = start;
    let mut buffer = [0; 8192];
    while position + 4 <= end {
        reader.seek(SeekFrom::Start(position))?;
        let count = buffer.len().min((end - position) as usize);
        reader.read_exact(&mut buffer[..count])?;
        if let Some(index) = buffer[..count]
            .windows(4)
            .position(|bytes| bytes == b"PK\x01\x02")
        {
            return Ok(Some(position + index as u64));
        }
        position += (count - 3) as u64;
    }
    Ok(None)
}

fn magic_at<R: Read + Seek>(reader: &mut R, position: u64, magic: &[u8; 4]) -> io::Result<bool> {
    reader.seek(SeekFrom::Start(position))?;
    let mut bytes = [0; 4];
    match reader.read_exact(&mut bytes) {
        Ok(()) => Ok(&bytes == magic),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

fn word(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}
fn dword(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}
fn preflight_limit(limit: u64) -> ArchiveError {
    ArchiveError::Limit {
        resource: "预检读取量",
        actual: limit + 1,
        limit,
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
#[path = "limited_tests.rs"]
mod tests;
