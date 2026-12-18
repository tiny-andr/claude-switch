//! 本地加密数据仓库。
//!
//! 整个 `AppData` 经 Windows DPAPI（CurrentUser 作用域）加密后落盘：磁盘上只有
//! 固定头部（magic + version）与 DPAPI 密文，不出现明文 JSON、Key 或模型名。

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData,
};
use zeroize::{Zeroize, Zeroizing};

use crate::model::AppData;

/// 文件头固定 magic，用于快速拒绝非本工具数据。
const FILE_MAGIC: [u8; 8] = *b"CLSWVLT1";
/// 当前密文文件格式版本。
const FILE_VERSION: u32 = 1;
const HEADER_LEN: usize = FILE_MAGIC.len() + 4;

/// 固定应用 entropy（不是秘密）：同一 Windows 用户下的其他程序不知道它就无法直接解密。
const DPAPI_ENTROPY: &[u8] = b"claude-switch.vault.dpapi.v1";

/// 明文 JSON 的尺寸上限。
const MAX_PLAINTEXT_BYTES: usize = 16 * 1024 * 1024;
/// DPAPI 密文的尺寸上限（相对明文有少量头部开销）。
const MAX_CIPHERTEXT_BYTES: usize = MAX_PLAINTEXT_BYTES + 64 * 1024;
const MAX_FILE_BYTES: usize = HEADER_LEN + MAX_CIPHERTEXT_BYTES;

pub struct Vault {
    path: PathBuf,
}

impl Vault {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 文件不存在 → `Ok(AppData::default())`（不创建文件/目录）；
    /// 读取、解密、解析或完整性校验失败 → 中文 `Err`，不泄漏密文或明文。
    pub fn load(&self) -> Result<AppData, String> {
        let Some(bytes) = read_vault_file(&self.path)? else {
            return Ok(AppData::default());
        };
        let ciphertext = split_envelope(&bytes)?;
        let plaintext = Zeroizing::new(dpapi_unprotect(ciphertext)?);
        let data: AppData = serde_json::from_slice(&plaintext)
            .map_err(|_| "本地数据损坏：解密后的内容无法解析".to_string())?;
        data.validate_integrity()?;
        Ok(data)
    }

    /// 校验完整性 → JSON → DPAPI 加密 → 同目录临时文件（仅密文）→ 原子替换。
    pub fn save(&self, data: &AppData) -> Result<(), String> {
        data.validate_integrity()
            .map_err(|err| format!("拒绝保存无效的本地数据：{err}"))?;
        if self.path.file_name().is_none() {
            return Err("本地数据文件路径无效".to_string());
        }

        let plaintext = Zeroizing::new(
            serde_json::to_vec(data).map_err(|_| "本地数据序列化失败".to_string())?,
        );
        if plaintext.len() > MAX_PLAINTEXT_BYTES {
            return Err("本地数据过大，无法保存".to_string());
        }
        let ciphertext = dpapi_protect(&plaintext)?;

        let mut envelope = Vec::with_capacity(HEADER_LEN + ciphertext.len());
        envelope.extend_from_slice(&FILE_MAGIC);
        envelope.extend_from_slice(&FILE_VERSION.to_le_bytes());
        envelope.extend_from_slice(&ciphertext);

        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|err| {
                    format!("无法创建本地数据目录（错误码 {}）", os_error_code(&err))
                })?;
            }
        }
        write_atomic(&self.path, &envelope)
    }
}

/// 默认路径：`%LOCALAPPDATA%\ClaudeSwitch\state.dat`（不创建目录）。
pub fn default_vault_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "无法确定本地应用数据目录：未设置 LOCALAPPDATA".to_string())?;
    Ok(PathBuf::from(base).join("ClaudeSwitch").join("state.dat"))
}

fn os_error_code(err: &std::io::Error) -> i32 {
    err.raw_os_error().unwrap_or(0)
}

fn last_error_code() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// 读取整个数据文件。返回 `Ok(None)` 表示文件不存在（不创建任何东西）。
fn read_vault_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(format!(
                "无法读取本地数据文件（错误码 {}）",
                os_error_code(&err)
            ))
        }
    };
    let metadata = file
        .metadata()
        .map_err(|err| format!("无法读取本地数据文件信息（错误码 {}）", os_error_code(&err)))?;
    if !metadata.is_file() {
        return Err("本地数据路径不是普通文件".to_string());
    }
    if metadata.len() > MAX_FILE_BYTES as u64 {
        return Err("本地数据文件过大，已拒绝读取".to_string());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    let mut limited = file.take(MAX_FILE_BYTES as u64 + 1);
    limited
        .read_to_end(&mut bytes)
        .map_err(|err| format!("无法读取本地数据文件（错误码 {}）", os_error_code(&err)))?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err("本地数据文件过大，已拒绝读取".to_string());
    }
    Ok(Some(bytes))
}

/// 校验固定头部并返回密文切片。
fn split_envelope(bytes: &[u8]) -> Result<&[u8], String> {
    if bytes.len() < HEADER_LEN || &bytes[..FILE_MAGIC.len()] != FILE_MAGIC.as_slice() {
        return Err("本地数据格式无效或已损坏".to_string());
    }
    let version = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if version != FILE_VERSION {
        return Err(format!("不支持的本地数据格式版本：{version}"));
    }
    let ciphertext = &bytes[HEADER_LEN..];
    if ciphertext.is_empty() {
        return Err("本地数据损坏：缺少密文".to_string());
    }
    if ciphertext.len() > MAX_CIPHERTEXT_BYTES {
        return Err("本地数据文件过大，已拒绝读取".to_string());
    }
    Ok(ciphertext)
}

fn dpapi_blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    }
}

/// DPAPI CurrentUser 加密（`CRYPTPROTECT_UI_FORBIDDEN`，带固定应用 entropy）。
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    if plaintext.len() > MAX_PLAINTEXT_BYTES || plaintext.len() > u32::MAX as usize {
        return Err("本地数据过大，无法保存".to_string());
    }
    let input = dpapi_blob(plaintext);
    let entropy = dpapi_blob(DPAPI_ENTROPY);
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            &entropy,
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(format!(
            "本地数据加密失败（DPAPI 错误码 {}）",
            last_error_code()
        ));
    }
    let ciphertext = dpapi_take_output(&mut output)?;
    if ciphertext.len() > MAX_CIPHERTEXT_BYTES {
        return Err("本地数据过大，无法保存".to_string());
    }
    Ok(ciphertext)
}

/// DPAPI 解密。返回的明文 Vec 由调用方用 `Zeroizing` 包住。
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    if ciphertext.is_empty() || ciphertext.len() > MAX_CIPHERTEXT_BYTES {
        return Err("本地数据损坏：密文长度无效".to_string());
    }
    let input = dpapi_blob(ciphertext);
    let entropy = dpapi_blob(DPAPI_ENTROPY);
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            &entropy,
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(format!(
            "本地数据解密失败：数据已损坏、被篡改或不属于当前 Windows 用户（DPAPI 错误码 {}）",
            last_error_code()
        ));
    }
    let mut plaintext = dpapi_take_output(&mut output)?;
    if plaintext.len() > MAX_PLAINTEXT_BYTES {
        plaintext.zeroize();
        return Err("本地数据解密结果过大，已拒绝".to_string());
    }
    Ok(plaintext)
}

/// 复制 DPAPI 输出 blob 的内容，随后清零并 `LocalFree` 原缓冲。
fn dpapi_take_output(output: &mut CRYPT_INTEGER_BLOB) -> Result<Vec<u8>, String> {
    let ptr = output.pbData;
    let len = output.cbData as usize;
    if ptr.is_null() {
        output.cbData = 0;
        return Err("DPAPI 未返回数据".to_string());
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
    unsafe {
        std::slice::from_raw_parts_mut(ptr, len).zeroize();
        LocalFree(ptr as *mut core::ffi::c_void);
    }
    output.pbData = std::ptr::null_mut();
    output.cbData = 0;
    if bytes.is_empty() {
        return Err("DPAPI 返回了空数据".to_string());
    }
    Ok(bytes)
}

fn temp_path_for(path: &Path) -> PathBuf {
    static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let seq = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let name = format!(".claude-switch-{}-{nanos:x}-{seq:x}.tmp", std::process::id());
    path.with_file_name(name)
}

/// 同目录临时文件（`create_new`，仅密文）→ `sync_all` → 原子替换；任何失败清理临时文件。
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut temp: Option<PathBuf> = None;
    for _ in 0..8 {
        let candidate = temp_path_for(path);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                let write_result = file.write_all(bytes).and_then(|_| file.sync_all());
                drop(file);
                if let Err(err) = write_result {
                    let _ = fs::remove_file(&candidate);
                    return Err(format!(
                        "写入本地数据临时文件失败（错误码 {}）",
                        os_error_code(&err)
                    ));
                }
                temp = Some(candidate);
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!(
                    "无法创建本地数据临时文件（错误码 {}）",
                    os_error_code(&err)
                ))
            }
        }
    }
    let Some(temp) = temp else {
        return Err("无法创建本地数据临时文件：重名重试已用尽".to_string());
    };
    if let Err(err) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!(
            "替换本地数据文件失败（错误码 {}）",
            os_error_code(&err)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuthMode, FieldChange, PendingOperation, ProviderDraft, SwitchRecord};

    const TEST_KEY: &str = "sk-vault-test-secret-0123456789";
    const TEST_NAME: &str = "极光测试供应商";
    const TEST_MODEL: &str = "claude-vault-test-model";

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "claude-switch-vault-{}-{tag}-{nanos:x}-{seq:x}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn sample_record(provider_id: u64, provider_name: &str, model: &str) -> SwitchRecord {
        SwitchRecord {
            created_at: "2026-12-18 15:00:00".to_string(),
            provider_id,
            provider_name: provider_name.to_string(),
            model: model.to_string(),
            changes: vec![
                FieldChange {
                    env_key: "ANTHROPIC_BASE_URL".to_string(),
                    before: Some("https://old.vault-test.example".to_string()),
                    after: Some("https://api.vault-test.example".to_string()),
                },
                FieldChange {
                    env_key: "ANTHROPIC_MODEL".to_string(),
                    before: Some("old-vault-model".to_string()),
                    after: Some(model.to_string()),
                },
            ],
        }
    }

    fn sample_data(with_history: bool) -> AppData {
        let mut data = AppData::default();
        let id = data
            .add_provider(ProviderDraft {
                name: TEST_NAME.to_string(),
                base_url: "https://api.vault-test.example".to_string(),
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: TEST_KEY.to_string(),
                models: vec![TEST_MODEL.to_string(), "claude-vault-test-alt".to_string()],
            })
            .unwrap();
        if with_history {
            data.push_record(sample_record(id, TEST_NAME, TEST_MODEL));
        }
        data
    }

    fn assert_same(a: &AppData, b: &AppData) {
        assert_eq!(
            serde_json::to_value(a).unwrap(),
            serde_json::to_value(b).unwrap()
        );
    }

    fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
        !needle.is_empty() && haystack.windows(needle.len()).any(|window| window == needle)
    }

    #[test]
    fn roundtrip_without_pending() {
        let dir = TestDir::new("roundtrip");
        let path = dir.path.join("state.dat");
        let vault = Vault::new(path.clone());
        assert_eq!(vault.path(), path.as_path());

        let data = sample_data(true);
        vault.save(&data).unwrap();
        let loaded = vault.load().unwrap();
        assert_same(&data, &loaded);
        assert_eq!(loaded.history.len(), 1);
        assert!(loaded.pending.is_none());
        assert_eq!(loaded.providers[0].api_key, TEST_KEY);
        assert_eq!(loaded.providers[0].models[0], TEST_MODEL);
    }

    #[test]
    fn roundtrip_with_pending_apply_and_undo() {
        let dir = TestDir::new("pending");
        let vault = Vault::new(dir.path.join("state.dat"));
        let base = sample_data(true);
        let id = base.providers[0].id;

        let mut apply = base.clone();
        apply.pending = Some(PendingOperation::Apply {
            record: sample_record(id, TEST_NAME, "claude-vault-test-alt"),
        });
        vault.save(&apply).unwrap();
        let loaded = vault.load().unwrap();
        assert!(matches!(
            loaded.pending.as_ref(),
            Some(PendingOperation::Apply { .. })
        ));
        assert_same(&apply, &loaded);

        let mut undo = base.clone();
        undo.pending = Some(PendingOperation::Undo {
            record: sample_record(id, TEST_NAME, TEST_MODEL),
        });
        vault.save(&undo).unwrap();
        let loaded = vault.load().unwrap();
        assert!(matches!(
            loaded.pending.as_ref(),
            Some(PendingOperation::Undo { .. })
        ));
        assert_same(&undo, &loaded);
    }

    #[test]
    fn disk_bytes_contain_no_plaintext_and_no_temp_files() {
        let dir = TestDir::new("bytes");
        let path = dir.path.join("state.dat");
        let vault = Vault::new(path.clone());
        vault.save(&sample_data(true)).unwrap();

        let raw = fs::read(&path).unwrap();
        assert!(raw.starts_with(&FILE_MAGIC));
        assert_eq!(
            u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]),
            FILE_VERSION
        );
        for needle in [
            TEST_KEY.as_bytes(),
            TEST_NAME.as_bytes(),
            TEST_MODEL.as_bytes(),
            b"api_key",
            b"providers",
        ] {
            assert!(
                !contains_bytes(&raw, needle),
                "密文文件中出现了明文片段：{:?}",
                String::from_utf8_lossy(needle)
            );
        }

        let entries: Vec<_> = fs::read_dir(&dir.path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0], path);
        let bytes = fs::read(&entries[0]).unwrap();
        assert!(!contains_bytes(&bytes, TEST_KEY.as_bytes()));
        assert!(!contains_bytes(&bytes, TEST_NAME.as_bytes()));
        assert!(!contains_bytes(&bytes, TEST_MODEL.as_bytes()));
    }

    #[test]
    fn missing_file_returns_default_without_creating_anything() {
        let dir = TestDir::new("missing");
        let path = dir.path.join("nested").join("state.dat");
        let vault = Vault::new(path.clone());
        let loaded = vault.load().unwrap();
        assert_same(&AppData::default(), &loaded);
        assert!(!path.exists());
        assert!(!dir.path.join("nested").exists());
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 0);
    }

    #[test]
    fn corrupt_truncated_tampered_data_errors() {
        let dir = TestDir::new("corrupt");
        let path = dir.path.join("state.dat");
        let vault = Vault::new(path.clone());
        vault.save(&sample_data(true)).unwrap();
        let good = fs::read(&path).unwrap();

        // 不是本格式的任意内容。
        fs::write(&path, b"not a claude-switch vault").unwrap();
        let err = vault.load().unwrap_err();
        assert!(!err.is_empty());
        assert!(!err.contains(TEST_KEY));

        // 空文件。
        fs::write(&path, b"").unwrap();
        assert!(vault.load().is_err());

        // 只有文件头、没有密文。
        fs::write(&path, &good[..HEADER_LEN]).unwrap();
        assert!(vault.load().is_err());

        // 截断密文。
        fs::write(&path, &good[..good.len() / 2]).unwrap();
        let err = vault.load().unwrap_err();
        assert!(err.contains("本地数据"));
        assert!(!err.contains(TEST_KEY));

        // 篡改密文中的一个字节。
        let mut tampered = good.clone();
        let middle = HEADER_LEN + (good.len() - HEADER_LEN) / 2;
        tampered[middle] ^= 0x5a;
        fs::write(&path, &tampered).unwrap();
        let err = vault.load().unwrap_err();
        assert!(err.contains("本地数据"));
        assert!(!err.contains(TEST_KEY));

        // 不支持的格式版本。
        let mut bad_version = good.clone();
        bad_version[8] = 2;
        fs::write(&path, &bad_version).unwrap();
        let err = vault.load().unwrap_err();
        assert!(err.contains("版本"));

        // 损坏前的数据仍能正常读回。
        fs::write(&path, &good).unwrap();
        assert_same(&sample_data(true), &vault.load().unwrap());
    }

    #[test]
    fn invalid_appdata_save_fails_without_touching_existing_file() {
        let dir = TestDir::new("invalid");
        let path = dir.path.join("state.dat");
        let vault = Vault::new(path.clone());
        let good = sample_data(true);
        vault.save(&good).unwrap();
        let before = fs::read(&path).unwrap();

        let mut bad_version = good.clone();
        bad_version.version = 99;
        let mut bad_next_id = good.clone();
        bad_next_id.next_id = 0;
        let mut bad_record = good.clone();
        bad_record.history[0].changes[0].after = bad_record.history[0].changes[0].before.clone();

        for bad in [&bad_version, &bad_next_id, &bad_record] {
            let err = vault.save(bad).unwrap_err();
            assert!(err.contains("本地数据"));
            assert_eq!(fs::read(&path).unwrap(), before);
        }

        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);
        assert_same(&good, &vault.load().unwrap());
    }

    #[test]
    fn continuous_saves_replace_atomically() {
        let dir = TestDir::new("continuous");
        let path = dir.path.join("state.dat");
        let vault = Vault::new(path.clone());
        let mut data = AppData::default();
        vault.save(&data).unwrap();

        for i in 0..4u64 {
            let name = format!("连续测试供应商{i}");
            let model = format!("claude-vault-continuous-{i}");
            let id = data
                .add_provider(ProviderDraft {
                    name: name.clone(),
                    base_url: "https://api.vault-test.example".to_string(),
                    models_url: String::new(),
                    auth: if i % 2 == 0 {
                        AuthMode::Bearer
                    } else {
                        AuthMode::ApiKey
                    },
                    api_key: format!("sk-vault-continuous-secret-{i:04}"),
                    models: vec![model.clone()],
                })
                .unwrap();
            assert_eq!(id, i + 1);
            data.push_record(sample_record(id, &name, &model));
            vault.save(&data).unwrap();
            assert_same(&data, &vault.load().unwrap());
            assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);
        }
        assert_eq!(vault.load().unwrap().providers.len(), 4);
    }

    #[test]
    fn save_creates_missing_directory() {
        let dir = TestDir::new("mkdir");
        let path = dir.path.join("a").join("b").join("state.dat");
        let vault = Vault::new(path.clone());
        assert!(!dir.path.join("a").exists());
        vault.save(&sample_data(false)).unwrap();
        assert!(path.exists());
        assert_same(&sample_data(false), &vault.load().unwrap());
    }

    #[test]
    fn oversized_plaintext_is_rejected() {
        let huge = vec![0u8; MAX_PLAINTEXT_BYTES + 1];
        let err = dpapi_protect(&huge).unwrap_err();
        assert!(err.contains("过大"));
    }

    #[test]
    fn default_path_is_below_localappdata() {
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            assert_eq!(
                default_vault_path().unwrap(),
                PathBuf::from(base).join("ClaudeSwitch").join("state.dat")
            );
        }
    }
}
