//! 独立的本机凭据存储；不属于常规配置或可导出报告。

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};

/// 仅位于程序本机数据目录，不随配置导出。
pub const FILE_NAME: &str = "local-credentials.json";
const MIN_KEY_BYTES: usize = 16;
const MAX_KEY_BYTES: usize = 4096;
const MAX_FILE_BYTES: u64 = 16 * 1024;
static STORE_LOCK: Mutex<()> = Mutex::new(());
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 前端只可读取配置与指纹查询授权状态，不能读取密钥。
#[derive(Clone, Copy, Default, Serialize)]
pub struct CredentialStatus {
    pub configured: bool,
    pub scan_allowed: bool,
}

/// 仅交给官方接口请求使用；不提供调试输出或序列化能力。
pub struct CurseForgeCredential(String);

impl CurseForgeCredential {
    /// 仅供导入后端组装官方请求使用，不得记录日志或返回给前端。
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredCredentials {
    curseforge_api_key: String,
    /// 旧版凭据只授权导入备用；不得从常规配置推断扫描用途。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    scan_allowed: bool,
}

fn validate_key(value: &str) -> Result<(), String> {
    if !(MIN_KEY_BYTES..=MAX_KEY_BYTES).contains(&value.len())
        || !value.bytes().all(|byte| byte.is_ascii_graphic())
        || HeaderValue::from_str(value).is_err()
    {
        return Err(
            "CurseForge 密钥应为 16 至 4096 字节的可见 ASCII 字符，不得含空格、换行或控制字符。"
                .into(),
        );
    }
    Ok(())
}

fn credential_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

fn check_existing_file(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(true),
        Ok(_) => Err("本机凭据路径不是普通文件，请检查数据目录。".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("无法检查本机凭据文件，请检查数据目录权限。".into()),
    }
}

fn load_unlocked(data_dir: &Path) -> Result<Option<StoredCredentials>, String> {
    let path = credential_path(data_dir);
    if !check_existing_file(&path)? {
        return Ok(None);
    }
    let file =
        File::open(path).map_err(|_| "无法读取本机凭据，请检查数据目录权限。".to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取本机凭据失败，请重新设置。".to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("本机凭据文件过大，请移除后重新设置。".into());
    }
    let stored: StoredCredentials = serde_json::from_slice(&bytes)
        .map_err(|_| "本机凭据文件格式无效，请移除后重新设置。".to_string())?;
    validate_key(&stored.curseforge_api_key)?;
    Ok(Some(stored))
}

fn load(data_dir: &Path) -> Result<Option<StoredCredentials>, String> {
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| "本机凭据暂时不可用，请重启程序。".to_string())?;
    load_unlocked(data_dir)
}

/// 导入官方备用仍沿用原授权，与扫描许可独立。
pub fn load_curseforge_credential(data_dir: &Path) -> Result<Option<CurseForgeCredential>, String> {
    Ok(load(data_dir)?.map(|stored| CurseForgeCredential(stored.curseforge_api_key)))
}

/// 仅允许当前明确授权的密钥参与官方文件指纹查询。
pub(crate) fn load_scan_key(data_dir: &Path) -> Result<Option<String>, String> {
    Ok(load(data_dir)?
        .filter(|stored| stored.scan_allowed)
        .map(|stored| stored.curseforge_api_key))
}

/// 仅返回状态，不返回旧密钥、长度或片段。
pub fn curseforge_credential_status(data_dir: &Path) -> Result<CredentialStatus, String> {
    Ok(
        load(data_dir)?.map_or_else(CredentialStatus::default, |stored| CredentialStatus {
            configured: true,
            scan_allowed: stored.scan_allowed,
        }),
    )
}

fn open_temporary(data_dir: &Path) -> Result<(PathBuf, File), String> {
    for _ in 0..100 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = data_dir.join(format!(
            ".{FILE_NAME}.{}.{sequence}.tmp",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("无法创建本机凭据临时文件，请检查数据目录权限。".into()),
        }
    }
    Err("本机凭据临时文件过多，请重启程序后重试。".into())
}

/// 以同目录临时文件原子替换，任何错误都不包含密钥或 JSON 原文。
pub fn set_curseforge_credential(
    data_dir: &Path,
    api_key: impl Into<String>,
) -> Result<CredentialStatus, String> {
    let api_key = api_key.into();
    validate_key(&api_key)?;
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| "本机凭据暂时不可用，请重启程序。".to_string())?;
    save_unlocked(
        data_dir,
        &StoredCredentials {
            curseforge_api_key: api_key,
            scan_allowed: false,
        },
    )
}

/// 不经导入/导出配置单独授权；更换或移除密钥后必须重新授权。
pub fn set_curseforge_scan_consent(
    data_dir: &Path,
    allowed: bool,
) -> Result<CredentialStatus, String> {
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| "本机凭据暂时不可用，请重启程序。".to_string())?;
    let mut stored = load_unlocked(data_dir)?.ok_or("请先保存本机 CurseForge 密钥。")?;
    stored.scan_allowed = allowed;
    save_unlocked(data_dir, &stored)
}

fn save_unlocked(data_dir: &Path, stored: &StoredCredentials) -> Result<CredentialStatus, String> {
    std::fs::create_dir_all(data_dir)
        .map_err(|_| "无法创建本机凭据目录，请检查写入权限。".to_string())?;
    let destination = credential_path(data_dir);
    check_existing_file(&destination)?;
    let (temporary, mut file) = open_temporary(data_dir)?;
    let result = (|| {
        serde_json::to_writer(&mut file, stored)
            .map_err(|_| "写入本机凭据失败，原凭据未更改。".to_string())?;
        file.flush()
            .and_then(|()| file.sync_all())
            .map_err(|_| "保存本机凭据失败，原凭据未更改。".to_string())?;
        drop(file);
        std::fs::rename(&temporary, destination)
            .map_err(|_| "替换本机凭据失败，原凭据未更改。".to_string())
    })();
    if let Err(error) = result {
        // 只清理本次独占创建的固定数据目录临时文件。
        let _ = std::fs::remove_file(temporary);
        return Err(error);
    }
    Ok(CredentialStatus {
        configured: true,
        scan_allowed: stored.scan_allowed,
    })
}

/// 删除本机凭据；文件不存在时同样视为已移除。
pub fn clear_curseforge_credential(data_dir: &Path) -> Result<CredentialStatus, String> {
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| "本机凭据暂时不可用，请重启程序。".to_string())?;
    let path = credential_path(data_dir);
    if check_existing_file(&path)? {
        std::fs::remove_file(path)
            .map_err(|_| "移除本机凭据失败，请检查数据目录权限。".to_string())?;
    }
    Ok(CredentialStatus::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "only-test-fixture-not-a-real-key";
    const REPLACEMENT: &str = "only-test-fixture-replacement-key";

    struct TestDirectory(PathBuf);
    impl TestDirectory {
        fn new() -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("测试时钟有效")
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("凭据单测-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&path).expect("创建测试目录");
            Self(path)
        }
    }
    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn 状态只含布尔且保存替换删除均不回传密钥() {
        let dir = TestDirectory::new();
        assert!(
            !curseforge_credential_status(&dir.0)
                .expect("空状态")
                .configured
        );
        let saved = set_curseforge_credential(&dir.0, FIXTURE).expect("保存");
        assert_eq!(
            serde_json::to_value(saved).expect("序列化状态"),
            serde_json::json!({"configured": true, "scan_allowed": false})
        );
        let credential = load_curseforge_credential(&dir.0)
            .expect("读取")
            .expect("存在");
        assert_eq!(credential.as_str(), FIXTURE);
        set_curseforge_credential(&dir.0, REPLACEMENT).expect("替换");
        assert_eq!(
            load_curseforge_credential(&dir.0)
                .expect("读取")
                .expect("存在")
                .as_str(),
            REPLACEMENT
        );
        assert_eq!(std::fs::read_dir(&dir.0).expect("目录").count(), 1);
        clear_curseforge_credential(&dir.0).expect("移除");
        assert!(load_curseforge_credential(&dir.0).expect("读取").is_none());
        clear_curseforge_credential(&dir.0).expect("重复移除");
    }

    #[test]
    fn 旧密钥保留导入用途而扫描须独立授权且可撤销() {
        let dir = TestDirectory::new();
        assert!(set_curseforge_scan_consent(&dir.0, true).is_err());
        // 旧文件没有扫描用途；普通配置即使含同名字段也不参与授权。
        std::fs::write(dir.0.join("config.json"), br#"{"scan_allowed":true}"#).unwrap();
        std::fs::write(
            dir.0.join(FILE_NAME),
            serde_json::json!({"curseforge_api_key": FIXTURE}).to_string(),
        )
        .unwrap();
        assert!(!curseforge_credential_status(&dir.0).unwrap().scan_allowed);
        assert!(load_scan_key(&dir.0).unwrap().is_none());
        assert_eq!(
            load_curseforge_credential(&dir.0)
                .unwrap()
                .unwrap()
                .as_str(),
            FIXTURE
        );

        let allowed = set_curseforge_scan_consent(&dir.0, true).unwrap();
        assert_eq!(
            serde_json::to_value(allowed).unwrap(),
            serde_json::json!({"configured":true,"scan_allowed":true})
        );
        assert_eq!(load_scan_key(&dir.0).unwrap().as_deref(), Some(FIXTURE));
        set_curseforge_scan_consent(&dir.0, false).unwrap();
        assert!(load_scan_key(&dir.0).unwrap().is_none());
        assert_eq!(
            load_curseforge_credential(&dir.0)
                .unwrap()
                .unwrap()
                .as_str(),
            FIXTURE
        );

        set_curseforge_scan_consent(&dir.0, true).unwrap();
        set_curseforge_credential(&dir.0, REPLACEMENT).unwrap();
        assert!(load_scan_key(&dir.0).unwrap().is_none());
        set_curseforge_scan_consent(&dir.0, true).unwrap();
        clear_curseforge_credential(&dir.0).unwrap();
        assert!(load_scan_key(&dir.0).unwrap().is_none());
    }

    #[test]
    fn 非法请求头与长度均拒绝且错误不包含输入() {
        let dir = TestDirectory::new();
        for invalid in [
            "",
            "short",
            "test-fixture\r\nInjected: x",
            "test-fixture\t-tab",
            "test-fixture key with space",
            "测试中文不能作为密钥",
        ] {
            let Err(error) = set_curseforge_credential(&dir.0, invalid) else {
                panic!("非法输入不应保存")
            };
            if !invalid.is_empty() {
                assert!(!error.contains(invalid));
            }
        }
        assert!(validate_key(&"a".repeat(MAX_KEY_BYTES)).is_ok());
        assert!(validate_key(&"a".repeat(MAX_KEY_BYTES + 1)).is_err());
        assert_eq!(std::fs::read_dir(&dir.0).expect("目录").count(), 0);
    }

    #[test]
    fn 损坏或超大文件不泄露原文且可移除() {
        let dir = TestDirectory::new();
        let path = dir.0.join(FILE_NAME);
        std::fs::write(&path, format!("{{\"curseforge_api_key\": \"{FIXTURE}")).expect("损坏夹具");
        let error = load_curseforge_credential(&dir.0).err().expect("格式错误");
        assert!(!error.contains(FIXTURE));
        std::fs::write(
            &path,
            vec![b'a'; usize::try_from(MAX_FILE_BYTES + 1).expect("上限")],
        )
        .expect("超大夹具");
        assert!(load_curseforge_credential(&dir.0).is_err());
        clear_curseforge_credential(&dir.0).expect("移除损坏文件");
    }

    #[test]
    fn 拒绝非法新值时保留已有凭据() {
        let dir = TestDirectory::new();
        set_curseforge_credential(&dir.0, FIXTURE).expect("保存测试凭据");
        assert!(set_curseforge_credential(&dir.0, "test-fixture\r\nInjected: x").is_err());
        assert_eq!(
            load_curseforge_credential(&dir.0)
                .expect("读取")
                .expect("存在")
                .as_str(),
            FIXTURE
        );
        assert_eq!(std::fs::read_dir(&dir.0).expect("目录").count(), 1);
    }

    #[test]
    fn 非普通凭据路径拒绝写入且不遗留临时文件() {
        let dir = TestDirectory::new();
        std::fs::create_dir(dir.0.join(FILE_NAME)).expect("占位目录");
        assert!(set_curseforge_credential(&dir.0, FIXTURE).is_err());
        assert_eq!(std::fs::read_dir(&dir.0).expect("目录").count(), 1);
    }
}
