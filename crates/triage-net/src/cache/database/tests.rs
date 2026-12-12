use super::*;

fn legacy_path(dir: &Path, digest: u64) -> std::path::PathBuf {
    dir.join(format!("v2-fnv1a64-{digest:016x}.json"))
}

#[test]
fn 共享占用冲突只在windows上按可重试处理() {
    let 共享冲突 = std::io::Error::from_raw_os_error(32);
    let 锁定冲突 = std::io::Error::from_raw_os_error(33);
    assert_eq!(transient_sharing(&共享冲突), cfg!(windows));
    assert_eq!(transient_sharing(&锁定冲突), cfg!(windows));
    assert!(!transient_sharing(&std::io::Error::from(
        std::io::ErrorKind::NotFound
    )));
    assert!(transient_attach_conflict(&Error::Io(共享冲突)));
    assert!(transient_attach_conflict(&Error::Database(
        redb::Error::Io(std::io::Error::from_raw_os_error(33))
    )));
    assert!(!transient_attach_conflict(&Error::Io(
        std::io::Error::from(std::io::ErrorKind::PermissionDenied)
    )));
}

#[test]
fn 未知或外部格式同名库不覆盖且旧查询文件保留() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join(QUERY_DATABASE_FILE);
    let old = legacy_path(dir.path(), 1);
    let ttl = Duration::from_hours(1);
    std::fs::write(&old, "仍可沿用").unwrap();
    for unknown in [b"".as_slice(), "其他用途的数据".as_bytes()] {
        std::fs::write(&db_path, unknown).unwrap();
        assert!(Store::prepare(dir.path(), ttl).is_err());
        assert_eq!(std::fs::read(&db_path).unwrap(), unknown);
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "仍可沿用");
    }
}

#[test]
fn 两个实例同时建库仍共享且清除不拆库() {
    let dir = tempfile::tempdir().unwrap();
    let ttl = Duration::from_hours(1);
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let (first, second) = (&barrier, &barrier);
        let path = dir.path();
        let first = scope.spawn(move || {
            first.wait();
            let mut store = Store::open(path, true).unwrap().unwrap();
            store.put(1, "甲", ttl, SystemTime::now()).unwrap();
            store
        });
        let second = scope.spawn(move || {
            second.wait();
            let mut store = Store::open(path, true).unwrap().unwrap();
            store.put(2, "乙", ttl, SystemTime::now()).unwrap();
            store
        });
        let mut first = first.join().unwrap();
        let second = second.join().unwrap();
        assert_eq!(first.get(2, ttl).unwrap().unwrap().value, "乙");
        assert_eq!(second.get(1, ttl).unwrap().unwrap().value, "甲");
        let mut report = CacheClearReport::default();
        clear(path, Some(&mut first), &mut report);
        assert_eq!(report.failed_files, 0);
        assert_eq!(report.disk_entries, 2);
        assert_eq!(report.disk_files, 0);
        assert!(second.get(1, ttl).unwrap().is_none());
        核对磁盘用量(&second, (0, 0));
        assert!(path.join(QUERY_DATABASE_FILE).is_file());
        assert_eq!(std::fs::read_dir(path).unwrap().count(), 1);
    });
}

#[test]
fn 旧缓存提交前数据库故障不得删除原文件() {
    let dir = tempfile::tempdir().unwrap();
    let ttl = Duration::from_hours(1);
    let mut store = Store::open(dir.path(), true).unwrap().unwrap();
    let competing = Store::open(dir.path(), false).unwrap().unwrap();
    let old = legacy_path(dir.path(), 3);
    std::fs::write(&old, "迁移正文").unwrap();
    let name = old.file_name().unwrap();
    let entry = read_legacy(&store.folder, name, 3, ttl).unwrap().unwrap();
    let blocker = begin_write(&competing.database).unwrap();
    assert!(store.migrate(vec![entry], ttl).is_err());
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "迁移正文");
    drop(blocker);
    assert!(store.get(3, ttl).unwrap().is_none());
}

#[test]
fn 旧缓存残留不会回填覆盖更新值或复活已失效条目() {
    let dir = tempfile::tempdir().unwrap();
    let ttl = Duration::from_hours(1);
    let old = legacy_path(dir.path(), 4);
    std::fs::write(&old, "旧结果").unwrap();
    let mut store = Store::prepare(dir.path(), ttl).unwrap().unwrap();
    assert_eq!(store.get(4, ttl).unwrap().unwrap().value, "旧结果");
    核对磁盘用量(&store, (1, "旧结果".len() as u64));
    store.put(4, "新的结果", ttl, SystemTime::now()).unwrap();
    核对磁盘用量(&store, (1, "新的结果".len() as u64));
    std::fs::write(&old, "旧结果").unwrap();
    let fresh = Store::prepare(dir.path(), ttl).unwrap().unwrap();
    assert_eq!(fresh.get(4, ttl).unwrap().unwrap().value, "新的结果");
    fresh.invalidate(4, "新的结果", ttl).unwrap();
    核对磁盘用量(&fresh, (0, 0));
    std::fs::write(&old, "旧结果").unwrap();
    let reopened = Store::prepare(dir.path(), ttl).unwrap().unwrap();
    assert!(reopened.get(4, ttl).unwrap().is_none());
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "旧结果");
}

fn 核对磁盘用量(store: &Store, expected: (u64, u64)) {
    let tx = store.database.begin_read().unwrap();
    let usage = tx.open_table(USAGE).unwrap();
    assert_eq!(usage.get(()).unwrap().unwrap().value(), expected);
    let rows = tx.open_table(ROWS).unwrap();
    let age = tx.open_table(AGE).unwrap();
    assert_eq!(rows.len().unwrap(), expected.0);
    assert_eq!(age.len().unwrap(), expected.0);
    let sum: u64 = rows
        .iter()
        .unwrap()
        .map(|row| {
            let (key, value) = row.unwrap();
            let (seconds, nanos, body) = value.value();
            let size = body.len() as u64;
            assert_eq!(
                age.get((seconds, nanos, key.value()))
                    .unwrap()
                    .unwrap()
                    .value(),
                size
            );
            size
        })
        .sum();
    assert_eq!(sum, expected.1);
}

#[test]
fn 升级已发布的三表库后保留时间正文及迁移凭条() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(QUERY_DATABASE_FILE);
    let ttl = Duration::from_hours(1);
    let (sec, nanos) = stamp(SystemTime::now() - Duration::from_mins(1)).unwrap();
    let original = "旧库实存正文".as_bytes();
    let first = builder().create(&path).unwrap();
    let tx = begin_write(&first).unwrap();
    tx.open_table(ROWS)
        .unwrap()
        .insert(1, (sec, nanos, original))
        .unwrap();
    tx.open_table(AGE)
        .unwrap()
        .insert((sec, nanos, 1), original.len() as u64)
        .unwrap();
    tx.open_table(LEGACY_SEEN).unwrap().insert(1, ()).unwrap();
    tx.commit().unwrap();
    first.close().unwrap();

    let mut store = Store::open(dir.path(), false).unwrap().unwrap();
    assert_eq!(
        store.get(1, ttl).unwrap().unwrap().value.as_bytes(),
        original
    );
    assert_eq!(
        store
            .database
            .begin_read()
            .unwrap()
            .list_tables()
            .unwrap()
            .count(),
        3
    );
    store.put(2, "追加", ttl, SystemTime::now()).unwrap();
    let independent = Store::open(dir.path(), false).unwrap().unwrap();
    核对磁盘用量(&independent, (2, (original.len() + "追加".len()) as u64));
    let tx = independent.database.begin_read().unwrap();
    let rows = tx.open_table(ROWS).unwrap();
    assert_eq!(
        rows.get(1).unwrap().unwrap().value(),
        (sec, nanos, original)
    );
    assert!(
        tx.open_table(LEGACY_SEEN)
            .unwrap()
            .get(1)
            .unwrap()
            .is_some()
    );
    // 历史程序仅接受三张表；它会因新增用量表而拒绝附加，不清除记录。
    assert_eq!(
        tx.list_tables()
            .unwrap()
            .filter(|table| ![ROWS.name(), AGE.name(), LEGACY_SEEN.name()].contains(&table.name()))
            .map(|table| table.name().to_owned())
            .collect::<Vec<_>>(),
        [USAGE.name()]
    );
}

#[test]
fn 满库清期只访问过期与未来区间而不读取其余索引项() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), true).unwrap().unwrap();
    let now = SystemTime::now();
    let ttl = Duration::from_hours(1);
    let edge = now - ttl;
    // Windows 的系统时间分辨率是 100ns，用可跨平台表示的最小间隔测试边界。
    let delta = Duration::from_nanos(100);
    let tx = begin_write(&store.database).unwrap();
    let mut records = Records::open(&tx).unwrap();
    for digest in 0..MAX_DISK_ENTRIES as u64 {
        let time = match digest {
            0 => edge - delta,
            1 => now + delta,
            _ => edge,
        };
        records.insert(digest, stamp(time).unwrap(), b"a").unwrap();
    }
    records.save_usage().unwrap();
    drop(records);
    tx.commit().unwrap();
    核对磁盘用量(&store, (2048, 2048));

    let tx = begin_write(&store.database).unwrap();
    let mut records = Records::open(&tx).unwrap();
    assert_eq!(records.prune(now, ttl).unwrap(), 2);
    assert_eq!(records.prune(now, ttl).unwrap(), 0);
    assert_eq!(
        records.budget,
        DiskBudget {
            entries: 2046,
            bytes: 2046
        }
    );
    assert_eq!(records.timestamp(2).unwrap(), stamp(edge));
    records.save_usage().unwrap();
    drop(records);
    tx.commit().unwrap();
    核对磁盘用量(&store, (2046, 2046));

    let write_time = SystemTime::now();
    let ttl = Duration::from_hours(2);
    for digest in [3000, 3001, 3002] {
        store.put(digest, "b", ttl, write_time).unwrap();
    }
    assert!(
        store.get(2, ttl).unwrap().is_none(),
        "同时间按原年龄索引顺序淘汰最旧键"
    );
    assert!(store.get(3, ttl).unwrap().is_some());
    核对磁盘用量(&store, (2048, 2048));
}

#[test]
fn 事务取消后正文索引和用量一同回滚() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Store::open(dir.path(), true).unwrap().unwrap();
    let second = Store::open(dir.path(), false).unwrap().unwrap();
    let now = SystemTime::now();
    let (sec, nanos) = stamp(now).unwrap();
    let ttl = Duration::from_hours(1);
    first.put(1, "原值", ttl, now).unwrap();
    let tx = begin_write(&first.database).unwrap();
    let mut records = Records::open(&tx).unwrap();
    records.remove((sec, nanos, 1)).unwrap();
    records.insert(2, (sec, nanos), b"new").unwrap();
    records.save_usage().unwrap();
    drop(records);
    tx.abort().unwrap();
    assert_eq!(second.get(1, ttl).unwrap().unwrap().value, "原值");
    assert!(second.get(2, ttl).unwrap().is_none());
    核对磁盘用量(&second, (1, "原值".len() as u64));
    second.invalidate(1, "原值", ttl).unwrap();
    核对磁盘用量(&second, (0, 0));
}

#[test]
fn 批写按顺序更新同一条目且失败不会提交前半批() {
    let dir = tempfile::tempdir().unwrap();
    let mut writing = Store::open(dir.path(), true).unwrap().unwrap();
    let reading = Store::open(dir.path(), false).unwrap().unwrap();
    let now = SystemTime::now();
    let ttl = Duration::from_hours(1);
    writing
        .put_batch([(1, "旧值", now), (2, "保留", now), (1, "新值", now)], ttl)
        .unwrap();
    assert_eq!(reading.get(1, ttl).unwrap().unwrap().value, "新值");
    assert_eq!(reading.get(2, ttl).unwrap().unwrap().value, "保留");
    核对磁盘用量(&reading, (2, ("新值".len() + "保留".len()) as u64));

    let invalid = SystemTime::UNIX_EPOCH - Duration::from_secs(1);
    assert!(
        writing
            .put_batch([(1, "不能提交", now), (3, "无效写入", invalid)], ttl)
            .is_err()
    );
    assert_eq!(reading.get(1, ttl).unwrap().unwrap().value, "新值");
    assert!(reading.get(3, ttl).unwrap().is_none());
    核对磁盘用量(&reading, (2, ("新值".len() + "保留".len()) as u64));
}

#[test]
fn 查询库按实际正文总字节淘汰且覆盖不重复计数() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), true).unwrap().unwrap();
    let ttl = Duration::from_hours(1);
    let base = SystemTime::now() - Duration::from_mins(5);
    let body = "x".repeat(MAX_ENTRY_BYTES);
    let limit = MAX_DISK_BYTES / MAX_ENTRY_BYTES as u64;
    for digest in 0..=limit {
        store
            .put(digest, &body, ttl, base + Duration::from_secs(digest))
            .unwrap();
    }
    assert!(store.get(0, ttl).unwrap().is_none());
    assert!(store.get(1, ttl).unwrap().is_some());
    assert!(store.get(limit, ttl).unwrap().is_some());
    store.put(limit, "缩短", ttl, SystemTime::now()).unwrap();
    let mut report = CacheClearReport::default();
    clear(dir.path(), Some(&mut store), &mut report);
    assert_eq!(report.failed_files, 0);
    assert_eq!(report.disk_entries, limit);
    assert_eq!(
        report.disk_logical_bytes,
        (limit - 1) * MAX_ENTRY_BYTES as u64 + "缩短".len() as u64
    );
}

#[test]
fn 旧缓存硬链接不会进入库或被自动清理() {
    let dir = tempfile::tempdir().unwrap();
    let ttl = Duration::from_hours(1);
    let unknown = dir.path().join("保留数据.txt");
    let old = legacy_path(dir.path(), 5);
    std::fs::write(&unknown, "保留正文").unwrap();
    std::fs::hard_link(&unknown, &old).unwrap();
    assert!(Store::prepare(dir.path(), ttl).unwrap().is_none());
    let mut report = CacheClearReport::default();
    clear(dir.path(), None, &mut report);
    assert_eq!(report.failed_files, 1);
    assert_eq!(std::fs::read_to_string(&unknown).unwrap(), "保留正文");
    assert!(old.is_file());
}

#[cfg(windows)]
#[test]
fn 清除不能把正在迁移的旧句柄报告为成功() {
    let dir = tempfile::tempdir().unwrap();
    let ttl = Duration::from_hours(1);
    let mut store = Store::open(dir.path(), true).unwrap().unwrap();
    let old = legacy_path(dir.path(), 6);
    std::fs::write(&old, "并发旧值").unwrap();
    let entry = read_legacy(&store.folder, old.file_name().unwrap(), 6, ttl)
        .unwrap()
        .unwrap();
    let mut report = CacheClearReport::default();
    clear(dir.path(), Some(&mut store), &mut report);
    assert_eq!(report.failed_files, 1);
    drop(entry);
    let mut report = CacheClearReport::default();
    clear(dir.path(), Some(&mut store), &mut report);
    assert_eq!(report.failed_files, 0);
    assert_eq!(report.disk_files, 1);
    assert!(!old.exists());
}

#[test]
#[ignore = "仅运行在手动指定的隔离缓存副本；会迁移及清除已核验的旧查询文件"]
fn 实际旧查询缓存副本迁移() {
    let path = std::path::PathBuf::from(
        std::env::var_os("TRIAGE_QUERY_CACHE_FIXTURE").expect("需提供隔离测试副本"),
    );
    assert!(
        path.ancestors()
            .any(|ancestor| ancestor.file_name().is_some_and(|name| name == ".tmp-test")),
        "仅接受 .tmp-test 下的隔离副本"
    );
    assert!(
        !path.join(QUERY_DATABASE_FILE).exists(),
        "需要尚未迁移的旧格式副本"
    );
    let ttl = Duration::from_hours(3 * 24);
    let folder = Folder::open(&path, false).unwrap();
    let before = folder
        .entries()
        .unwrap()
        .map(std::result::Result::unwrap)
        .filter_map(|name| {
            legacy_digest(Path::new(&name)).and_then(|digest| {
                read_legacy(&folder, &name, digest, ttl)
                    .unwrap()
                    .map(|legacy| (digest, legacy.time, legacy.bytes))
            })
        })
        .collect::<Vec<_>>();
    assert_ne!(before.len(), 0, "隔离副本无有效旧查询缓存");
    let store = Store::prepare(&path, ttl).unwrap().unwrap();
    let tx = store.database.begin_read().unwrap();
    let rows = tx.open_table(ROWS).unwrap();
    let row_count = rows.len().unwrap();
    assert_eq!(row_count, before.len() as u64);
    let mut logical_bytes = 0;
    for (digest, time, body) in before {
        let row = rows.get(digest).unwrap().unwrap();
        assert_eq!(row.value(), (time.0, time.1, &body[..]));
        logical_bytes += body.len();
        #[cfg(windows)]
        assert!(!legacy_path(&path, digest).exists());
    }
    println!(
        "实际旧查询缓存迁移：{row_count} 条，正文 {logical_bytes} 字节，数据库文件 {} 字节，正文、真实修改时间逐条一致",
        store.file.metadata().unwrap().len()
    );
}
