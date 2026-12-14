use super::*;
use std::io::{Cursor, Read, Seek, Write};

fn make_zip(entries: usize, resource: Option<&[u8]>, comment: &[u8]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for index in 0..entries {
        writer.start_file(format!("条目{index}"), options).unwrap();
        writer.write_all("数据".as_bytes()).unwrap();
    }
    if let Some(resource) = resource {
        writer.start_file("resource.bin", options).unwrap();
        writer.write_all(resource).unwrap();
    }
    writer
        .set_raw_comment(comment.to_vec().into_boxed_slice())
        .unwrap();
    writer.finish().unwrap().into_inner()
}

fn eocd(bytes: &[u8]) -> usize {
    bytes
        .windows(4)
        .rposition(|bytes| bytes == b"PK\x05\x06")
        .unwrap()
}

#[test]
fn 尾随换行兼容且实际内容完整可读() {
    let mut bytes = make_zip(2, None, b"");
    bytes.extend_from_slice(b"\r\n");
    let mut archive = open_limited_archive(Cursor::new(bytes)).unwrap();
    assert_eq!(archive.len(), 2);
    let mut data = String::new();
    archive
        .by_name("条目1")
        .unwrap()
        .read_to_string(&mut data)
        .unwrap();
    assert_eq!(data, "数据");
    // 虚拟区不改变原始数据；超越 EOF 的定位也不能溢出或 panic。
    let mut reader = archive.into_inner();
    reader.seek(SeekFrom::End(1)).unwrap();
    assert_eq!(reader.read(&mut [0; 8]).unwrap(), 0);
    assert!(reader.seek(SeekFrom::Start(u64::MAX)).is_ok());
    assert!(reader.seek(SeekFrom::Current(1)).is_err());
}

#[test]
fn 条目声明跨物理尾部不能用虚拟零填充通过校验() {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer.start_file("a", options).unwrap();
    writer.write_all(&[0; 64]).unwrap();
    let normal = writer.finish().unwrap().into_inner();
    let end = eocd(&normal);
    let central_start = dword(&normal[end..], 16) as usize;
    let mut central = normal[central_start..end].to_vec();
    let local_start = central.len() + 22;
    central[42..46].copy_from_slice(&(local_start as u32).to_le_bytes());
    let mut footer = normal[end..end + 22].to_vec();
    footer[16..20].copy_from_slice(&0u32.to_le_bytes());
    let local_data = 30 + usize::from(word(&normal, 26)) + usize::from(word(&normal, 28));
    let mut truncated = central;
    truncated.extend_from_slice(&footer);
    // 中央目录在前，局部头在后；声明64个零字节，但物理文件只剩1个。
    truncated.extend_from_slice(&normal[..=local_data]);
    let physical_len = truncated.len() as u64;
    let mut raw = zip::ZipArchive::new(Cursor::new(truncated.clone())).unwrap();
    assert!(
        raw.by_index(0)
            .unwrap()
            .read_to_end(&mut Vec::new())
            .is_err()
    );
    let mut archive = open_limited_archive(Cursor::new(truncated)).unwrap();
    let mut content = Vec::new();
    assert!(
        archive
            .by_index(0)
            .unwrap()
            .read_to_end(&mut content)
            .is_err()
    );
    assert!(content.len() < 64, "禁止从虚拟区补入63个零字节使CRC通过");
    let mut source = archive.into_inner();
    assert_eq!(source.seek(SeekFrom::End(0)).unwrap(), physical_len);
    source.seek(SeekFrom::Start(physical_len)).unwrap();
    assert_eq!(source.read(&mut [0; 128]).unwrap(), 0);
    source.seek(SeekFrom::End(-1)).unwrap();
    assert_eq!(source.read(&mut [0; 128]).unwrap(), 1);
    assert_eq!(source.read(&mut [0; 128]).unwrap(), 0);
}

#[test]
fn 二进制注释中的伪结束签名不成为外层限额() {
    let mut fake = vec![0; 22];
    fake[..4].copy_from_slice(b"PK\x05\x06");
    fake[10..12].copy_from_slice(&((MAX_ARCHIVE_ENTRIES + 1) as u16).to_le_bytes());
    let bytes = make_zip(2, None, &fake);
    let mut archive = open_limited_archive(Cursor::new(bytes)).unwrap();
    assert_eq!(archive.len(), 2);
    let mut data = Vec::new();
    archive.by_index(0).unwrap().read_to_end(&mut data).unwrap();
    assert_eq!(data, "数据".as_bytes());
}

#[test]
fn 已选外层之后不再检查资源内嵌归档的结束记录() {
    let inner = make_zip((MAX_ARCHIVE_ENTRIES + 1) as usize, None, b"");
    let bytes = make_zip(1, Some(&inner), b"");
    assert!(bytes.len() < 8 * 1024 * 1024);
    let mut archive = open_limited_archive(Cursor::new(bytes)).unwrap();
    assert_eq!(archive.len(), 2);
    let mut recovered = Vec::new();
    archive
        .by_name("resource.bin")
        .unwrap()
        .read_to_end(&mut recovered)
        .unwrap();
    assert_eq!(recovered, inner);
}

#[test]
fn 真实条目上限在元数据分配之前拒绝且边界可读() {
    assert_eq!(MAX_ARCHIVE_ENTRIES, 60_000);
    for count in [MAX_ARCHIVE_ENTRIES, MAX_ARCHIVE_ENTRIES + 1] {
        let result = open_limited_archive(Cursor::new(make_zip(count as usize, None, b"")));
        if count == MAX_ARCHIVE_ENTRIES {
            assert_eq!(result.unwrap().len() as u64, count);
        } else {
            assert!(
                matches!(result, Err(ArchiveError::Limit { resource: "条目数量", actual, .. }) if actual == count)
            );
        }
    }
}

#[test]
fn 三万四千余条目的模组描述符仍可读取() {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for index in 0..34_226 {
        writer
            .start_file(format!("assets/{index}.dat"), options)
            .unwrap();
    }
    writer.start_file("fabric.mod.json", options).unwrap();
    writer
        .write_all(
            r#"{"schemaVersion":1,"id":"large_mod","version":"1.0.0","name":"大型模组"}"#
                .as_bytes(),
        )
        .unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    assert_eq!(
        open_limited_archive(Cursor::new(&bytes)).unwrap().len(),
        34_227
    );
    let parsed = crate::read_jar_from(
        Cursor::new(bytes),
        std::path::Path::new("large-mod.jar"),
        &crate::default_probes(),
    )
    .unwrap();
    assert_eq!(parsed.metadata.loader, triage_core::Loader::Fabric);
    assert_eq!(parsed.metadata.mod_id, "large_mod");
    assert_eq!(parsed.metadata.display_name, "大型模组");
    assert_eq!(parsed.metadata.origin.as_deref(), Some("fabric.mod.json"));
}

#[test]
fn 假末尾小目录失败后真实大目录仍必须拒绝() {
    let mut bytes = make_zip((MAX_ARCHIVE_ENTRIES + 1) as usize, None, b"");
    let real_end = eocd(&bytes);
    let mut fake = bytes[real_end..real_end + 22].to_vec();
    // 该候选声称只有一个条目，实际偏移指向一个损坏目录，解析器会回退。
    let damaged_start = bytes.len();
    bytes.extend_from_slice(b"not-a-central-directory");
    fake[8..10].copy_from_slice(&1u16.to_le_bytes());
    fake[10..12].copy_from_slice(&1u16.to_le_bytes());
    fake[12..16].copy_from_slice(&0u32.to_le_bytes());
    fake[16..20].copy_from_slice(&(damaged_start as u32).to_le_bytes());
    bytes.extend_from_slice(&fake);
    assert_eq!(
        zip::ZipArchive::new(Cursor::new(bytes.clone()))
            .unwrap()
            .len(),
        MAX_ARCHIVE_ENTRIES as usize + 1
    );
    assert!(matches!(
        open_limited_archive(Cursor::new(bytes)),
        Err(ArchiveError::Limit {
            resource: "条目数量",
            ..
        })
    ));
}

fn oversized_candidate(invalid_extra: bool) -> Vec<u8> {
    let mut payload = Vec::new();
    for index in 0..=MAX_ARCHIVE_ENTRIES {
        let name = format!("resource-entry-{index}");
        let mut header = [0; 46];
        header[..4].copy_from_slice(b"PK\x01\x02");
        header[4..6].copy_from_slice(&20u16.to_le_bytes());
        header[6..8].copy_from_slice(&20u16.to_le_bytes());
        header[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        if invalid_extra && index == 0 {
            header[30..32].copy_from_slice(&4u16.to_le_bytes());
        }
        payload.extend_from_slice(&header);
        payload.extend_from_slice(name.as_bytes());
        if invalid_extra && index == 0 {
            payload.extend_from_slice(&[0x99, 0x99, 0xff, 0xff]);
        }
    }
    let mut bytes = make_zip(1, Some(&payload), &[0; 22]);
    let start = bytes
        .windows(4)
        .position(|bytes| bytes == b"PK\x01\x02")
        .unwrap();
    let tail = bytes.len() - 22;
    let mut footer = [0; 22];
    footer[..4].copy_from_slice(b"PK\x05\x06");
    footer[8..10].copy_from_slice(&((MAX_ARCHIVE_ENTRIES + 1) as u16).to_le_bytes());
    footer[10..12].copy_from_slice(&((MAX_ARCHIVE_ENTRIES + 1) as u16).to_le_bytes());
    footer[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    footer[16..20].copy_from_slice(&(start as u32).to_le_bytes());
    bytes[tail..].copy_from_slice(&footer);
    bytes
}

#[test]
fn 超限前缀已确定元数据非法时允许回退真实合限外层() {
    let bytes = oversized_candidate(true);
    assert_eq!(
        zip::ZipArchive::new(Cursor::new(bytes.clone()))
            .unwrap()
            .len(),
        2
    );
    let mut archive = open_limited_archive(Cursor::new(bytes)).unwrap();
    assert_eq!(archive.len(), 2);
    let mut text = String::new();
    archive
        .by_name("条目0")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "数据");
}

#[test]
fn 有效非紧贴超限目录不能偷偷退成更早的小目录() {
    let bytes = oversized_candidate(false);
    assert_eq!(
        zip::ZipArchive::new(Cursor::new(bytes.clone()))
            .unwrap()
            .len(),
        MAX_ARCHIVE_ENTRIES as usize + 1
    );
    assert!(matches!(
        open_limited_archive(Cursor::new(bytes)),
        Err(ArchiveError::Limit {
            resource: "条目数量",
            ..
        })
    ));
}

#[test]
fn 前置自解压字节的偏移固定后仍可读取文件() {
    let normal = make_zip(1, None, b"");
    let mut bytes = b"SFX-prefix\0".to_vec();
    bytes.extend_from_slice(&normal);
    let mut archive = open_limited_archive(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    archive
        .by_index(0)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "数据");
    assert_eq!(archive.offset(), 11);
}

#[test]
fn 损坏的偏移和目录变量长度不能靠虚拟尾部补零变为可读() {
    let normal = make_zip(1, None, b"");
    let end = eocd(&normal);
    let central = dword(&normal[end..], 16) as usize;
    let mut offset = normal.clone();
    offset[end + 16..end + 20].copy_from_slice(&(end as u32 + 1).to_le_bytes());
    assert!(open_limited_archive(Cursor::new(offset)).is_err());
    let mut length = normal;
    length[central + 28..central + 30].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(open_limited_archive(Cursor::new(length)).is_err());
}

#[test]
fn 真实目录体积超限和zip64继续明确拒绝() {
    let mut bytes = make_zip(1, None, b"");
    let end = eocd(&bytes);
    bytes[end + 12..end + 16].copy_from_slice(&((MAX_DIRECTORY_BYTES + 1) as u32).to_le_bytes());
    assert!(matches!(
        open_limited_archive(Cursor::new(bytes)),
        Err(ArchiveError::Limit {
            resource: "中央目录体积",
            ..
        })
    ));
    let bytes = make_zip(1, None, b"");
    let end = eocd(&bytes);
    let mut zip64 = bytes[..end].to_vec();
    let mut record = [0; 56];
    record[..4].copy_from_slice(b"PK\x06\x06");
    record[4..12].copy_from_slice(&44u64.to_le_bytes());
    zip64.extend_from_slice(&record);
    let mut locator = [0; 20];
    locator[..4].copy_from_slice(b"PK\x06\x07");
    locator[8..16].copy_from_slice(&(end as u64).to_le_bytes());
    locator[16..20].copy_from_slice(&1u32.to_le_bytes());
    zip64.extend_from_slice(&locator);
    let mut footer = bytes[end..].to_vec();
    footer[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
    zip64.extend_from_slice(&footer);
    assert!(
        open_limited_archive(Cursor::new(zip64))
            .unwrap_err()
            .to_string()
            .contains("不支持 ZIP64")
    );
}

#[test]
fn 普通候选之前的伪zip64定位器只当注释数据() {
    let mut comment = vec![0; 20];
    comment[..4].copy_from_slice(b"PK\x06\x07");
    let mut fake = [0; 22];
    fake[..4].copy_from_slice(b"PK\x05\x06");
    fake[8..10].copy_from_slice(&2u16.to_le_bytes());
    fake[10..12].copy_from_slice(&2u16.to_le_bytes());
    comment.extend_from_slice(&fake);
    let bytes = make_zip(2, None, &comment);
    assert_eq!(
        zip::ZipArchive::new(Cursor::new(bytes.clone()))
            .unwrap()
            .len(),
        2
    );
    assert_eq!(open_limited_archive(Cursor::new(bytes)).unwrap().len(), 2);
}

struct CountingReader {
    cursor: Cursor<Vec<u8>>,
    count: Arc<AtomicU64>,
}
impl Read for CountingReader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let read = self.cursor.read(output)?;
        self.count.fetch_add(read as u64, Ordering::Relaxed);
        Ok(read)
    }
}
impl Seek for CountingReader {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.cursor.seek(position)
    }
}

#[test]
fn 多伪候选的累计读取受统一预算约束() {
    let mut fake = [0; 22];
    fake[..4].copy_from_slice(b"PK\x05\x06");
    fake[8..10].copy_from_slice(&3u16.to_le_bytes());
    fake[10..12].copy_from_slice(&3u16.to_le_bytes());
    let comment = fake.repeat(1000);
    let count = Arc::new(AtomicU64::new(0));
    let reader = CountingReader {
        cursor: Cursor::new(make_zip(2, None, &comment)),
        count: Arc::clone(&count),
    };
    let limit = 256 * 1024;
    assert!(matches!(
        open_with_budget(reader, limit),
        Err(ArchiveError::Limit {
            resource: "预检读取量",
            ..
        })
    ));
    assert!(count.load(Ordering::Relaxed) <= limit + SEARCH_BYTES);
}

struct MutatingReader {
    cursor: Cursor<Vec<u8>>,
    central: usize,
    trigger: u64,
    changed: Arc<AtomicBool>,
}
impl Read for MutatingReader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let position = self.cursor.position();
        let read = self.cursor.read(output)?;
        if position == self.trigger && !self.changed.swap(true, Ordering::Relaxed) {
            let bytes = self.cursor.get_mut();
            bytes[self.central..self.central + 4].fill(0);
            bytes[self.central + 28..self.central + 34].fill(255);
        }
        Ok(read)
    }
}
impl Seek for MutatingReader {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.cursor.seek(position)
    }
}

#[test]
fn 冻结目录后源文件原地改头不会改变实际解析字节() {
    let bytes = make_zip(1, None, b"");
    let end = eocd(&bytes);
    let central = dword(&bytes[end..], 16) as usize;
    let changed = Arc::new(AtomicBool::new(false));
    // 变长字段刚拷入快照时立即改写源CDFH，实际ZIP解析尚未开始。
    let source = MutatingReader {
        cursor: Cursor::new(bytes),
        central,
        trigger: (central + 46) as u64,
        changed: Arc::clone(&changed),
    };
    let mut archive = open_limited_archive(source).unwrap();
    let mut text = String::new();
    archive
        .by_index(0)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert!(changed.load(Ordering::Relaxed));
    assert_eq!(text, "数据");
    assert_eq!(archive.by_index(0).unwrap().name().unwrap(), "条目0");
}

#[test]
fn 真实底层读错误直接返回不能静默回退() {
    struct Broken(Cursor<Vec<u8>>, u64);
    impl Read for Broken {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            if self.0.position() == self.1 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "测试读失败",
                ));
            }
            self.0.read(output)
        }
    }
    impl Seek for Broken {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.0.seek(position)
        }
    }
    let mut bytes = make_zip(1, None, b"");
    let fail_at = u64::from(dword(&bytes[eocd(&bytes)..], 16)) + 1;
    bytes.insert(0, 0);
    assert!(
        matches!(open_limited_archive(Broken(Cursor::new(bytes), fail_at)), Err(ArchiveError::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied)
    );
}

#[test]
fn 检查包装保留签名并恢复原读取位置() {
    let mut reader = Cursor::new(make_zip(1, None, b""));
    crate::check_archive_limits(&mut reader).unwrap();
    assert_eq!(reader.position(), 0);
    let mut magic = [0; 4];
    reader.read_exact(&mut magic).unwrap();
    assert_eq!(&magic, b"PK\x03\x04");
}
