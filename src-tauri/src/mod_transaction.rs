//! 单层模组发布的保守事务基础。
//!
//! 调用方必须保证客户端目录与输出目录不重叠，并独占控制目录及其祖先：标准库
//! 无法消除路径检查与后续操作之间的竞态，也不能验证传入账本的可信来源。
//! 本模块不删除、替换或自动回滚任何文件；需要移除旧模组时直接拒绝，也拒绝
//! 多文件发布。单文件硬链接成功后若日志同步失败，会报错但目标可能已存在；
//! 事务目录、日志和暂存文件在成功或失败时均保留，须人工检查。暂存与目标是
//! 同一文件的硬链接，第三方修改任一链接会影响另一链接。不能抵御外部程序并发
//! 改写或更换路径，调用方必须保证独占。文件同步不等价于跨平台目录项断电
//! 持久化；网络文件系统和不支持硬链接的文件系统不在保证范围内。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

const TRANSACTION_DIR: &str = ".modtriage-transaction";
const MAX_JARS: usize = 4096;
const MAX_JAR_BYTES: u64 = 512 * 1024 * 1024;
const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum TransactionError {
    #[error("文件操作失败：{0}")]
    Io(#[from] io::Error),
    #[error("事务记录无效：{0}")]
    Record(#[from] serde_json::Error),
    #[error("事务被拒绝：{0}")]
    Rejected(String),
}

#[derive(Debug, Clone)]
pub struct NewJar {
    pub name: String,
    pub source: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    version: u8,
    previous: BTreeMap<String, String>,
    desired: BTreeMap<String, String>,
}

/// 已存在的事务目录是需要检查的证据，不代表一定能安全自动恢复。
#[derive(Debug)]
pub enum RecoveryStatus {
    Clear,
    Evidence {
        directory: PathBuf,
        journal: Option<String>,
    },
}

/// 构造该值不证明目录或账本可信；调用方负责建立并维持独占条件。
pub struct ModTransaction {
    mods: PathBuf,
    staging: PathBuf,
    journal: File,
    previous: BTreeMap<String, String>,
    planned: BTreeMap<String, String>,
    attempted: bool,
}

fn digest_hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        write!(&mut text, "{byte:02x}").expect("写入字符串不会失败");
    }
    text
}

fn reject(message: impl Into<String>) -> TransactionError {
    TransactionError::Rejected(message.into())
}

fn valid_name(name: &str) -> bool {
    let path = Path::new(name);
    let mut parts = path.components();
    let single = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes().last(), Some(b'1'..=b'9')));
    single
        && name.len() <= 240
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && name.to_ascii_lowercase().ends_with(".jar")
        && !reserved
}

fn validate_map(map: &BTreeMap<String, String>) -> Result<(), TransactionError> {
    if map.len() > MAX_JARS {
        return Err(reject("模组数量超过限制"));
    }
    let mut names = BTreeSet::new();
    for (name, hash) in map {
        if !valid_name(name)
            || hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !names.insert(name.to_lowercase())
        {
            return Err(reject(format!("文件名或摘要无效：{name}")));
        }
    }
    Ok(())
}

fn require_plain_dir(path: &Path) -> Result<(), TransactionError> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(reject(format!("不是普通目录：{}", path.display())));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(reject("目录是重解析点"));
        }
    }
    Ok(())
}

fn verify_existing(path: &Path, expected: &str) -> Result<(), TransactionError> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_JAR_BYTES {
        return Err(reject("账本文件不是合限普通文件"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(reject("账本文件是重解析点"));
        }
    }
    let mut file = File::open(path)?.take(MAX_JAR_BYTES + 1);
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = vec![0_u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > MAX_JAR_BYTES {
            return Err(reject("账本文件超出大小限制"));
        }
        hasher.update(&buffer[..count]);
    }
    if digest_hex(hasher.finalize()) != expected {
        return Err(reject(format!("账本文件摘要不匹配：{}", path.display())));
    }
    Ok(())
}

fn append_record(file: &mut File, record: &str) -> Result<(), TransactionError> {
    file.write_all(record.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}

/// 只检查固定事务目录，不会清除或修改证据。
pub fn inspect_recovery(mods: &Path) -> Result<RecoveryStatus, TransactionError> {
    require_plain_dir(mods)?;
    let directory = mods.join(TRANSACTION_DIR);
    match fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(RecoveryStatus::Clear),
        Err(error) => Err(error.into()),
        Ok(metadata) => {
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Err(reject("事务证据位置不是普通目录"));
            }
            require_plain_dir(&directory)?;
            let path = directory.join("intent.log");
            let journal = match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
                Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
                    let mut bytes = Vec::new();
                    File::open(path)?
                        .take(MAX_LOG_BYTES + 1)
                        .read_to_end(&mut bytes)?;
                    if bytes.len() as u64 > MAX_LOG_BYTES {
                        return Err(reject("事务日志超出大小限制，已保留证据"));
                    }
                    Some(String::from_utf8(bytes).map_err(|_| reject("事务日志不是有效 UTF-8"))?)
                }
                Ok(_) => return Err(reject("事务日志不是普通文件")),
            };
            Ok(RecoveryStatus::Evidence { directory, journal })
        }
    }
}

impl ModTransaction {
    /// `previous` 必须来自调用方已认证的账本；缺失账本不等于允许认领现有文件。
    /// 任何删减或更换旧条目的计划均被拒绝，空目标也不会触发清理。
    pub fn begin(
        mods: &Path,
        previous: &BTreeMap<String, String>,
        desired: &BTreeMap<String, String>,
    ) -> Result<Self, TransactionError> {
        require_plain_dir(mods)?;
        validate_map(previous)?;
        validate_map(desired)?;
        if previous
            .iter()
            .any(|(name, hash)| desired.get(name) != Some(hash))
        {
            return Err(reject("当前实现不支持清理或替换旧模组"));
        }
        let mut folded = BTreeMap::new();
        for name in previous.keys().chain(desired.keys()) {
            let key = name.to_lowercase();
            if let Some(old) = folded.insert(key, name)
                && old != name
            {
                return Err(reject("模组名称存在大小写别名"));
            }
        }
        for (name, hash) in previous {
            verify_existing(&mods.join(name), hash)?;
        }
        let staging = mods.join(TRANSACTION_DIR);
        fs::create_dir(&staging).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                reject("检测到未处理事务或冲突，已保留证据")
            } else {
                error.into()
            }
        })?;
        let mut journal = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(staging.join("intent.log"))?;
        let intent = Intent {
            version: 1,
            previous: previous.clone(),
            desired: desired.clone(),
        };
        append_record(&mut journal, &serde_json::to_string(&intent)?)?;
        Ok(Self {
            mods: mods.to_path_buf(),
            staging,
            journal,
            previous: previous.clone(),
            planned: desired.clone(),
            attempted: false,
        })
    }

    /// 完整暂存并校验所有输入，再以硬链接无覆盖发布。失败保留全部证据。
    /// 本方法不得重入；每个事务实例只允许调用一次。
    pub fn publish(&mut self, jars: &[NewJar]) -> Result<(), TransactionError> {
        if self.attempted {
            return Err(reject("事务已尝试发布，须检查证据"));
        }
        self.attempted = true;
        let mut additions = BTreeMap::new();
        for jar in jars {
            if self.planned.get(&jar.name) != Some(&jar.sha256)
                || additions.insert(jar.name.clone(), &jar.source).is_some()
            {
                return Err(reject("发布清单与事务意图不一致"));
            }
        }
        let expected: BTreeSet<_> = self
            .planned
            .keys()
            .filter(|name| !self.previous.contains_key(*name))
            .collect();
        if additions.keys().collect::<BTreeSet<_>>() != expected {
            return Err(reject("发布清单未覆盖全部新增模组"));
        }
        if additions.len() > 1 {
            return Err(reject("暂不支持多文件发布：失败回滚尚未实现"));
        }
        for (name, hash) in &self.previous {
            verify_existing(&self.mods.join(name), hash)?;
        }
        validate_map(&self.planned)?;
        append_record(&mut self.journal, "开始暂存")?;
        for (name, source) in &additions {
            let meta = fs::symlink_metadata(source)?;
            if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_JAR_BYTES {
                return Err(reject(format!("来源不是合限普通文件：{name}")));
            }
            let mut input = File::open(source)?.take(MAX_JAR_BYTES + 1);
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.staging.join(name))?;
            let mut hasher = Sha256::new();
            let mut total = 0_u64;
            let mut buffer = vec![0_u8; 65536];
            loop {
                let n = input.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > MAX_JAR_BYTES {
                    return Err(reject("模组大小超过限制"));
                }
                output.write_all(&buffer[..n])?;
                hasher.update(&buffer[..n]);
            }
            output.sync_all()?;
            let digest = digest_hex(hasher.finalize());
            if self.planned.get(name) != Some(&digest) {
                return Err(reject(format!("模组摘要不匹配：{name}")));
            }
        }
        for name in additions.keys() {
            append_record(
                &mut self.journal,
                &format!("准备发布 {}", serde_json::to_string(name)?),
            )?;
            fs::hard_link(self.staging.join(name), self.mods.join(name))?;
            append_record(
                &mut self.journal,
                &format!("已发布 {}", serde_json::to_string(name)?),
            )?;
        }
        append_record(&mut self.journal, "发布结束")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "mod-transaction-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).expect("创建隔离目录");
            Self(path)
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).expect("清理隔离测试目录");
        }
    }
    fn hash(bytes: &[u8]) -> String {
        digest_hex(Sha256::digest(bytes))
    }
    fn map(name: &str, data: &[u8]) -> BTreeMap<String, String> {
        BTreeMap::from([(name.to_owned(), hash(data))])
    }

    #[test]
    fn 拒绝清理或替换旧文件() {
        let dir = TestDir::new();
        fs::write(dir.0.join("旧.jar"), "旧".as_bytes()).expect("写入旧文件");
        let result =
            ModTransaction::begin(&dir.0, &map("旧.jar", "旧".as_bytes()), &BTreeMap::new());
        assert!(matches!(result, Err(TransactionError::Rejected(_))));
        assert_eq!(
            fs::read(dir.0.join("旧.jar")).expect("读取旧文件"),
            "旧".as_bytes()
        );
        assert!(matches!(
            inspect_recovery(&dir.0).expect("检查事务"),
            RecoveryStatus::Clear
        ));
    }

    #[test]
    fn 发布并保留日志与暂存() {
        let dir = TestDir::new();
        let src = dir.0.join("来源");
        fs::write(&src, "内容".as_bytes()).expect("写入来源");
        let desired = map("模组.jar", "内容".as_bytes());
        let mut tx = ModTransaction::begin(&dir.0, &BTreeMap::new(), &desired).expect("开始事务");
        tx.publish(&[NewJar {
            name: "模组.jar".into(),
            source: src,
            sha256: hash("内容".as_bytes()),
        }])
        .expect("发布");
        assert_eq!(
            fs::read(dir.0.join("模组.jar")).expect("读取"),
            "内容".as_bytes()
        );
        assert!(
            matches!(inspect_recovery(&dir.0).expect("检测"), RecoveryStatus::Evidence { journal: Some(log), .. } if log.contains("发布结束"))
        );
    }

    #[test]
    fn 冲突不覆盖且保留证据() {
        let dir = TestDir::new();
        let src = dir.0.join("来源");
        fs::write(&src, "新".as_bytes()).expect("来源");
        fs::write(dir.0.join("模组.jar"), "用户文件".as_bytes()).expect("目标");
        let mut tx =
            ModTransaction::begin(&dir.0, &BTreeMap::new(), &map("模组.jar", "新".as_bytes()))
                .expect("开始");
        assert!(matches!(
            tx.publish(&[NewJar {
                name: "模组.jar".into(),
                source: src,
                sha256: hash("新".as_bytes())
            }]),
            Err(TransactionError::Io(_))
        ));
        assert_eq!(
            fs::read(dir.0.join("模组.jar")).expect("读取"),
            "用户文件".as_bytes()
        );
        assert!(matches!(
            inspect_recovery(&dir.0).expect("检查"),
            RecoveryStatus::Evidence { .. }
        ));
    }

    #[test]
    fn 摘要不符不发布() {
        let dir = TestDir::new();
        let src = dir.0.join("来源");
        fs::write(&src, "变更".as_bytes()).expect("来源");
        let mut tx = ModTransaction::begin(
            &dir.0,
            &BTreeMap::new(),
            &map("模组.jar", "原始".as_bytes()),
        )
        .expect("开始");
        assert!(matches!(
            tx.publish(&[NewJar {
                name: "模组.jar".into(),
                source: src,
                sha256: hash("原始".as_bytes())
            }]),
            Err(TransactionError::Rejected(_))
        ));
        assert!(!dir.0.join("模组.jar").exists());
    }

    #[test]
    fn 旧文件摘要不符拒绝开始() {
        let dir = TestDir::new();
        fs::write(dir.0.join("旧.jar"), "用户数据".as_bytes()).expect("写入旧文件");
        let previous = map("旧.jar", "原始内容".as_bytes());
        assert!(matches!(
            ModTransaction::begin(&dir.0, &previous, &previous),
            Err(TransactionError::Rejected(_))
        ));
        assert_eq!(
            fs::read(dir.0.join("旧.jar")).expect("读取旧文件"),
            "用户数据".as_bytes()
        );
        assert!(matches!(
            inspect_recovery(&dir.0).expect("检查"),
            RecoveryStatus::Clear
        ));
    }

    #[test]
    fn 开始后旧文件变化拒绝发布() {
        let dir = TestDir::new();
        fs::write(dir.0.join("旧.jar"), "原始".as_bytes()).expect("写入旧文件");
        let previous = map("旧.jar", "原始".as_bytes());
        let mut desired = previous.clone();
        desired.insert("新.jar".into(), hash("新".as_bytes()));
        let source = dir.0.join("来源");
        fs::write(&source, "新".as_bytes()).expect("来源");
        let mut tx = ModTransaction::begin(&dir.0, &previous, &desired).expect("开始");
        fs::write(dir.0.join("旧.jar"), "已变化".as_bytes()).expect("修改旧文件");
        assert!(matches!(
            tx.publish(&[NewJar {
                name: "新.jar".into(),
                source,
                sha256: hash("新".as_bytes())
            }]),
            Err(TransactionError::Rejected(_))
        ));
        assert!(!dir.0.join("新.jar").exists());
    }

    #[test]
    fn 清单不完整及多文件均拒绝() {
        let dir = TestDir::new();
        let desired = BTreeMap::from([
            ("甲.jar".into(), hash("甲".as_bytes())),
            ("乙.jar".into(), hash("乙".as_bytes())),
        ]);
        let mut tx = ModTransaction::begin(&dir.0, &BTreeMap::new(), &desired).expect("开始");
        assert!(matches!(
            tx.publish(&[]),
            Err(TransactionError::Rejected(_))
        ));
        assert!(!dir.0.join("甲.jar").exists());
        let dir2 = TestDir::new();
        let mut tx2 = ModTransaction::begin(&dir2.0, &BTreeMap::new(), &desired).expect("开始");
        let jars = [
            NewJar {
                name: "甲.jar".into(),
                source: dir2.0.join("甲"),
                sha256: hash("甲".as_bytes()),
            },
            NewJar {
                name: "乙.jar".into(),
                source: dir2.0.join("乙"),
                sha256: hash("乙".as_bytes()),
            },
        ];
        assert!(matches!(
            tx2.publish(&jars),
            Err(TransactionError::Rejected(_))
        ));
        assert!(!dir2.0.join("甲.jar").exists());
    }

    #[test]
    fn 遍历与别名被拒绝() {
        let dir = TestDir::new();
        assert!(matches!(
            ModTransaction::begin(&dir.0, &BTreeMap::new(), &map("../外部.jar", b"x")),
            Err(TransactionError::Rejected(_))
        ));
        let aliases = BTreeMap::from([("A.jar".into(), hash(b"a")), ("a.jar".into(), hash(b"a"))]);
        assert!(matches!(
            ModTransaction::begin(&dir.0, &BTreeMap::new(), &aliases),
            Err(TransactionError::Rejected(_))
        ));
    }
}
