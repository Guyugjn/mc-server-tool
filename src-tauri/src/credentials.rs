//! 本机凭据存储。便携目录内的旧明文只检测是否存在，不读取或迁移。

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Mutex;

use reqwest::header::HeaderValue;
use serde::Serialize;

/// 旧版明文文件名，仅用于提示、显式移除和出厂重置。
pub const FILE_NAME: &str = "local-credentials.json";
const MIN_KEY_BYTES: usize = 16;
// Windows 通用凭据允许 2560 字节，其中一字节为独立扫描授权。
const MAX_KEY_BYTES: usize = 2559;
const LEGACY_BLOCKED: &str = "旧版明文本机凭据已停用，请在设置中移除后重新保存。";
static STORE_LOCK: Mutex<()> = Mutex::new(());

/// 前端只可读取配置、扫描授权及旧文件存在状态，不能读取密钥。
#[derive(Clone, Copy, Serialize)]
pub struct CredentialStatus {
    pub configured: bool,
    pub scan_allowed: bool,
    pub legacy_present: bool,
    pub storage_supported: bool,
}

/// 仅交给官方接口请求使用；不提供调试输出或序列化能力。
pub struct CurseForgeCredential(String);

impl CurseForgeCredential {
    /// 仅供导入后端组装官方请求使用，不得记录日志或返回给前端。
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

struct StoredCredential {
    key: String,
    scan_allowed: bool,
}

impl StoredCredential {
    fn decode(mut bytes: Vec<u8>) -> Result<Self, String> {
        let scan_allowed = match bytes.first() {
            Some(0) => false,
            Some(1) => true,
            _ => return Err("安全凭据格式无效，请移除后重新设置。".into()),
        };
        bytes.remove(0);
        let key = String::from_utf8(bytes).map_err(|_| "安全凭据格式无效，请移除后重新设置。")?;
        validate_key(&key)?;
        Ok(Self { key, scan_allowed })
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(1 + self.key.len());
        bytes.push(u8::from(self.scan_allowed));
        bytes.extend_from_slice(self.key.as_bytes());
        bytes
    }
}

fn validate_key(value: &str) -> Result<(), String> {
    if !(MIN_KEY_BYTES..=MAX_KEY_BYTES).contains(&value.len())
        || !value.bytes().all(|byte| byte.is_ascii_graphic())
        || HeaderValue::from_str(value).is_err()
    {
        return Err(
            "CurseForge 密钥应为 16 至 2559 字节的可见 ASCII 字符，不得含空格、换行或控制字符。"
                .into(),
        );
    }
    Ok(())
}

trait CredentialStore {
    fn supported(&self) -> bool;
    fn read(&self) -> Result<Option<Vec<u8>>, String>;
    fn write(&self, secret: &[u8]) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

#[cfg(windows)]
struct PlatformStore<'a> {
    data_dir: &'a Path,
}

#[cfg(windows)]
impl PlatformStore<'_> {
    fn entry(&self) -> Result<Option<keyring_core::Entry>, String> {
        use std::collections::HashMap;
        use std::fmt::Write as _;
        use std::os::windows::ffi::OsStrExt;

        use keyring_core::api::CredentialStoreApi;
        use sha2::{Digest, Sha256};

        let directory = match self.data_dir.canonicalize() {
            Ok(directory) => directory,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("无法定位本机凭据对应的数据目录。".into()),
        };
        let mut digest = Sha256::new();
        for unit in directory.as_os_str().encode_wide() {
            digest.update(unit.to_le_bytes());
        }
        let mut target = String::from("MCServerTool:curseforge:v1:");
        for byte in digest.finalize() {
            write!(&mut target, "{byte:02x}").map_err(|_| "无法编码本机凭据条目标识。")?;
        }
        let modifiers = HashMap::from([("target", target.as_str()), ("persistence", "Local")]);
        // 显式指定 Windows 本机、当前用户保存，不使用可能漫游的默认 Enterprise。
        let store = windows_native_keyring_store::Store::new()
            .map_err(|_| "Windows 凭据管理器暂时不可用。")?;
        store
            .build("MCServerTool", "CurseForge", Some(&modifiers))
            .map(Some)
            .map_err(|_| "无法初始化 Windows 本机凭据条目。".into())
    }
}

#[cfg(windows)]
impl CredentialStore for PlatformStore<'_> {
    fn supported(&self) -> bool {
        true
    }

    fn read(&self) -> Result<Option<Vec<u8>>, String> {
        let Some(entry) = self.entry()? else {
            return Ok(None);
        };
        match entry.get_secret() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(_) => Err("无法读取 Windows 本机凭据，请重试或移除后重新设置。".into()),
        }
    }

    fn write(&self, secret: &[u8]) -> Result<(), String> {
        std::fs::create_dir_all(self.data_dir).map_err(|_| "无法创建本机数据目录。")?;
        self.entry()?
            .ok_or("无法定位本机凭据对应的数据目录。")?
            .set_secret(secret)
            .map_err(|_| "无法保存到 Windows 凭据管理器。".into())
    }

    fn delete(&self) -> Result<(), String> {
        let Some(entry) = self.entry()? else {
            return Ok(());
        };
        match entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(_) => Err("无法从 Windows 凭据管理器移除本机凭据。".into()),
        }
    }
}

#[cfg(not(windows))]
struct PlatformStore;

#[cfg(not(windows))]
impl CredentialStore for PlatformStore {
    fn supported(&self) -> bool {
        false
    }

    fn read(&self) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }

    fn write(&self, _secret: &[u8]) -> Result<(), String> {
        Err("此平台不支持安全保存本机凭据。".into())
    }

    fn delete(&self) -> Result<(), String> {
        Ok(())
    }
}

fn with_locked_store<T>(
    data_dir: &Path,
    operation: impl FnOnce(&dyn CredentialStore) -> Result<T, String>,
) -> Result<T, String> {
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| "本机凭据暂时不可用，请重启程序。".to_string())?;
    #[cfg(windows)]
    let store = PlatformStore { data_dir };
    #[cfg(not(windows))]
    let store = {
        let _ = data_dir;
        PlatformStore
    };
    operation(&store)
}

fn legacy_present(data_dir: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(data_dir.join(FILE_NAME)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err("无法检查旧版明文凭据，请检查数据目录权限。".into()),
    }
}

fn load(data_dir: &Path, store: &dyn CredentialStore) -> Result<Option<StoredCredential>, String> {
    if legacy_present(data_dir)? {
        return Err(LEGACY_BLOCKED.into());
    }
    store.read()?.map(StoredCredential::decode).transpose()
}

fn status(
    store: &dyn CredentialStore,
    stored: Option<&StoredCredential>,
    legacy_present: bool,
) -> CredentialStatus {
    CredentialStatus {
        configured: stored.is_some(),
        scan_allowed: stored.is_some_and(|stored| stored.scan_allowed),
        legacy_present,
        storage_supported: store.supported(),
    }
}

fn read_status(data_dir: &Path, store: &dyn CredentialStore) -> Result<CredentialStatus, String> {
    if legacy_present(data_dir)? {
        return Ok(status(store, None, true));
    }
    let stored = store.read()?.map(StoredCredential::decode).transpose()?;
    Ok(status(store, stored.as_ref(), false))
}

fn save(
    store: &dyn CredentialStore,
    stored: &StoredCredential,
) -> Result<CredentialStatus, String> {
    store.write(&stored.encode())?;
    Ok(status(store, Some(stored), false))
}

fn save_new(
    data_dir: &Path,
    store: &dyn CredentialStore,
    api_key: String,
) -> Result<CredentialStatus, String> {
    validate_key(&api_key)?;
    if legacy_present(data_dir)? {
        return Err(LEGACY_BLOCKED.into());
    }
    save(
        store,
        &StoredCredential {
            key: api_key,
            scan_allowed: false,
        },
    )
}

fn set_scan_consent(
    data_dir: &Path,
    store: &dyn CredentialStore,
    allowed: bool,
) -> Result<CredentialStatus, String> {
    let mut stored = load(data_dir, store)?.ok_or("请先保存本机 CurseForge 密钥。")?;
    stored.scan_allowed = allowed;
    save(store, &stored)
}

fn clear(data_dir: &Path, store: &dyn CredentialStore) -> Result<CredentialStatus, String> {
    let legacy = data_dir.join(FILE_NAME);
    let old_file = match std::fs::symlink_metadata(&legacy) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => true,
        Ok(_) => return Err("旧版凭据路径不是普通文件，请手动检查数据目录。".into()),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(_) => return Err("无法检查旧版明文凭据，请检查数据目录权限。".into()),
    };
    store.delete()?;
    if old_file {
        match std::fs::remove_file(legacy) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err("移除旧版明文凭据失败，请检查数据目录权限。".into()),
        }
    }
    Ok(status(store, None, false))
}

/// 导入官方接口的授权独立于扫描许可。
pub fn load_curseforge_credential(data_dir: &Path) -> Result<Option<CurseForgeCredential>, String> {
    with_locked_store(data_dir, |store| {
        Ok(load(data_dir, store)?.map(|stored| CurseForgeCredential(stored.key)))
    })
}

/// 仅允许当前明确授权的密钥参与官方文件指纹查询。
pub(crate) fn load_scan_key(data_dir: &Path) -> Result<Option<String>, String> {
    with_locked_store(data_dir, |store| {
        Ok(load(data_dir, store)?
            .filter(|stored| stored.scan_allowed)
            .map(|stored| stored.key))
    })
}

/// 仅返回状态，不返回旧密钥、长度或片段。
pub fn curseforge_credential_status(data_dir: &Path) -> Result<CredentialStatus, String> {
    with_locked_store(data_dir, |store| read_status(data_dir, store))
}

/// 只写系统凭据；更换密钥时撤销此前扫描授权。
pub fn set_curseforge_credential(
    data_dir: &Path,
    api_key: String,
) -> Result<CredentialStatus, String> {
    with_locked_store(data_dir, |store| save_new(data_dir, store, api_key))
}

/// 不经导入/导出配置单独设置扫描授权。
pub fn set_curseforge_scan_consent(
    data_dir: &Path,
    allowed: bool,
) -> Result<CredentialStatus, String> {
    with_locked_store(data_dir, |store| set_scan_consent(data_dir, store, allowed))
}

/// 显式移除当前安全凭据和已停用的旧版明文文件。
pub fn clear_curseforge_credential(data_dir: &Path) -> Result<CredentialStatus, String> {
    with_locked_store(data_dir, |store| clear(data_dir, store))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    const FIXTURE: &str = "only-test-fixture-not-a-real-key";
    const REPLACEMENT: &str = "only-test-fixture-replacement-key";

    #[derive(Default)]
    struct FakeStore {
        secret: RefCell<Option<Vec<u8>>>,
        fail: Cell<bool>,
        read_count: Cell<usize>,
    }

    impl CredentialStore for FakeStore {
        fn supported(&self) -> bool {
            true
        }

        fn read(&self) -> Result<Option<Vec<u8>>, String> {
            self.read_count.set(self.read_count.get() + 1);
            Ok(self.secret.borrow().clone())
        }

        fn write(&self, secret: &[u8]) -> Result<(), String> {
            if self.fail.get() {
                return Err("合成凭据写入失败".into());
            }
            self.secret.replace(Some(secret.to_vec()));
            Ok(())
        }

        fn delete(&self) -> Result<(), String> {
            if self.fail.get() {
                return Err("合成凭据移除失败".into());
            }
            self.secret.replace(None);
            Ok(())
        }
    }

    #[test]
    fn 保存替换删除不留下便携文件且状态只含布尔值() {
        let dir = tempfile::tempdir().unwrap();
        let store = FakeStore::default();
        let saved = save_new(dir.path(), &store, FIXTURE.into()).unwrap();
        assert_eq!(
            serde_json::to_value(saved).unwrap(),
            serde_json::json!({"configured": true, "scan_allowed": false, "legacy_present": false, "storage_supported": true})
        );
        assert_eq!(load(dir.path(), &store).unwrap().unwrap().key, FIXTURE);
        assert!(
            set_scan_consent(dir.path(), &store, true)
                .unwrap()
                .scan_allowed
        );
        assert!(
            !set_scan_consent(dir.path(), &store, false)
                .unwrap()
                .scan_allowed
        );
        set_scan_consent(dir.path(), &store, true).unwrap();
        assert!(
            !save_new(dir.path(), &store, REPLACEMENT.into())
                .unwrap()
                .scan_allowed
        );
        assert_eq!(load(dir.path(), &store).unwrap().unwrap().key, REPLACEMENT);
        assert!(!clear(dir.path(), &store).unwrap().configured);
        assert!(load(dir.path(), &store).unwrap().is_none());
        clear(dir.path(), &store).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn 旧明文停用且仅在显式清除时移除不继承授权() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let text =
            serde_json::json!({"curseforge_api_key": FIXTURE, "scan_allowed": true}).to_string();
        std::fs::write(&path, &text).unwrap();
        let store = FakeStore::default();

        let old_status = read_status(dir.path(), &store).unwrap();
        assert!(old_status.legacy_present);
        assert!(!old_status.configured);
        assert!(!old_status.scan_allowed);
        assert!(load(dir.path(), &store).is_err());
        assert!(set_scan_consent(dir.path(), &store, true).is_err());
        assert!(save_new(dir.path(), &store, REPLACEMENT.into()).is_err());
        assert_eq!(store.read_count.get(), 0);
        assert!(store.secret.borrow().is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

        store.fail.set(true);
        assert!(clear(dir.path(), &store).is_err());
        assert!(path.is_file());
        store.fail.set(false);
        assert!(!clear(dir.path(), &store).unwrap().legacy_present);
        assert!(!path.exists());
        assert!(
            !save_new(dir.path(), &store, REPLACEMENT.into())
                .unwrap()
                .scan_allowed
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn 非法输入与安全存储失败不泄露或替换已有凭据() {
        let dir = tempfile::tempdir().unwrap();
        let store = FakeStore::default();
        save_new(dir.path(), &store, FIXTURE.into()).unwrap();
        for invalid in [
            "短",
            "fixture test with spaces",
            "fixture-test\r\nfield",
            "",
            "short",
        ] {
            let error = save_new(dir.path(), &store, invalid.into()).err().unwrap();
            assert!(invalid.is_empty() || !error.contains(invalid));
        }
        assert!(validate_key(&"a".repeat(MAX_KEY_BYTES)).is_ok());
        assert!(validate_key(&"a".repeat(MAX_KEY_BYTES + 1)).is_err());
        store.fail.set(true);
        let error = save_new(dir.path(), &store, REPLACEMENT.into())
            .err()
            .unwrap();
        assert!(!error.contains(REPLACEMENT));
        assert_eq!(load(dir.path(), &store).unwrap().unwrap().key, FIXTURE);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn 损坏的安全记录失败关闭并且可移除() {
        let dir = tempfile::tempdir().unwrap();
        let store = FakeStore::default();
        for bytes in [vec![2], vec![1, 255], vec![0, b'a']] {
            store.secret.replace(Some(bytes));
            assert!(read_status(dir.path(), &store).is_err());
            assert!(load(dir.path(), &store).is_err());
        }
        assert!(!clear(dir.path(), &store).unwrap().configured);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "需要可写当前 Windows 登录会话；仅使用随机测试目录对应的合成条目"]
    fn windows原生凭据只存本机且不写便携目录() {
        struct EntryCleanup(keyring_core::Entry);
        impl Drop for EntryCleanup {
            fn drop(&mut self) {
                let _ = self.0.delete_credential();
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let store = PlatformStore {
            data_dir: dir.path(),
        };
        // 测试目录为独占随机路径；不枚举凭据，不使用产品数据目录。
        let entry = EntryCleanup(store.entry().unwrap().unwrap());
        assert!(matches!(
            entry.0.get_secret(),
            Err(keyring_core::Error::NoEntry)
        ));
        save_new(dir.path(), &store, FIXTURE.into()).unwrap();
        assert_eq!(entry.0.get_attributes().unwrap()["persistence"], "Local");
        assert_eq!(load(dir.path(), &store).unwrap().unwrap().key, FIXTURE);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        clear(dir.path(), &store).unwrap();
        assert!(matches!(
            entry.0.get_secret(),
            Err(keyring_core::Error::NoEntry)
        ));
    }

    #[test]
    fn 旧路径不是普通文件时不删除对象或覆盖凭据() {
        let dir = tempfile::tempdir().unwrap();
        let store = FakeStore::default();
        let path = dir.path().join(FILE_NAME);
        std::fs::create_dir(&path).unwrap();
        assert!(read_status(dir.path(), &store).unwrap().legacy_present);
        assert!(save_new(dir.path(), &store, FIXTURE.into()).is_err());
        assert!(clear(dir.path(), &store).is_err());
        assert!(path.is_dir());
    }
}
