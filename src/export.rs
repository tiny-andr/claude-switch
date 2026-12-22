//! Model-config transfer (export and import) shared by the desktop Tools page and the CLI
//! schema validator.
//!
//! The payload is the same visible-provider document that `ClaudeSwitchCli export` writes
//! (schema 1). The GUI packages that document as a single `providers.json` entry inside a
//! ZIP archive. A non-empty password selects WinZip AES-256; an empty password produces a
//! normal, unencrypted ZIP. The archive is built in memory, written to a sibling temporary
//! file with private permissions, flushed, then atomically renamed over the target.
//!
//! Import accepts only that ZIP (encrypted or plain) or the same plaintext `providers.json`
//! written by the CLI. It decrypts and validates completely in memory before the service
//! merges entries into a cloned vault and saves once. Import never writes Claude's settings.
//!
//! Secrets: JSON, decrypted and archive buffers are zeroized on drop. Password and payload
//! bytes are never logged, and errors expose only a coarse category or an entry position.
//! Passing `None` or an empty password deliberately produces an unencrypted archive; the GUI
//! warns about that choice before export.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::model::{
    validate_context_windows, validate_output_tokens, validate_provider_draft, AppData, AuthMode,
    Provider, ProviderDraft,
};

pub const EXPORT_SCHEMA: u32 = 1;
/// Entry name inside the archive. Extract it and pass the file to `ClaudeSwitchCli import`.
pub const ARCHIVE_ENTRY: &str = "providers.json";
/// Generated archive names always look like `ClaudeSwitch-export-20261222-013045.zip`.
/// The stamp is local wall-clock time with one-second resolution (`YYYYMMDD-HHMMSS`).
pub const ARCHIVE_FILE_PREFIX: &str = "ClaudeSwitch-export-";
pub const ARCHIVE_FILE_SUFFIX: &str = ".zip";

/// Format a validated local timestamp into the generated archive file name.
pub fn archive_file_name(timestamp: &str) -> String {
    format!("{ARCHIVE_FILE_PREFIX}{timestamp}{ARCHIVE_FILE_SUFFIX}")
}

/// Current local wall-clock time for generated archive names, precise to the second.
/// Windows uses GetLocalTime (including the user's time zone and daylight-saving choice);
/// non-Windows library builds use UTC as a portable fallback for the GUI-only naming helper.
#[cfg(windows)]
pub fn current_export_timestamp() -> String {
    let mut now: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now); }
    format_archive_timestamp(now.wYear as u32, now.wMonth as u32, now.wDay as u32, now.wHour as u32, now.wMinute as u32, now.wSecond as u32)
}

#[cfg(not(windows))]
pub fn current_export_timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as u32;
    format_archive_timestamp(year, month, day, rem / 3_600, (rem % 3_600) / 60, rem % 60)
}

fn format_archive_timestamp(year: u32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> String {
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_archive_timestamp(text: &str) -> Option<(u32, u32, u32, u32, u32, u32)> {
    let bytes = text.as_bytes();
    if bytes.len() != 15 || bytes[8] != b'-' {
        return None;
    }
    let digits = |start: usize, end: usize| -> Option<u32> {
        let mut value = 0u32;
        for &b in &bytes[start..end] {
            if !b.is_ascii_digit() {
                return None;
            }
            value = value * 10 + u32::from(b - b'0');
        }
        Some(value)
    };
    if !bytes[..8].iter().all(u8::is_ascii_digit) || !bytes[9..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let (year, month, day, hour, minute, second) = (digits(0, 4)?, digits(4, 6)?, digits(6, 8)?, digits(9, 11)?, digits(11, 13)?, digits(13, 15)?);
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some((year, month, day, hour, minute, second))
}

fn increment_archive_timestamp(text: &str) -> Option<String> {
    let (mut year, mut month, mut day, mut hour, mut minute, mut second) = parse_archive_timestamp(text)?;
    second += 1;
    if second == 60 {
        second = 0;
        minute += 1;
        if minute == 60 {
            minute = 0;
            hour += 1;
            if hour == 24 {
                hour = 0;
                day += 1;
                if day > days_in_month(year, month) {
                    day = 1;
                    month += 1;
                    if month > 12 {
                        month = 1;
                        year = year.checked_add(1)?;
                        if year > 9999 {
                            return None;
                        }
                    }
                }
            }
        }
    }
    Some(format_archive_timestamp(year, month, day, hour, minute, second))
}

/// Whether `name` is exactly a generated `ClaudeSwitch-export-YYYYMMDD-HHMMSS.zip` name
/// with a real calendar date and time.
pub fn is_default_archive_file_name(name: &str) -> bool {
    name.strip_prefix(ARCHIVE_FILE_PREFIX)
        .and_then(|rest| rest.strip_suffix(ARCHIVE_FILE_SUFFIX))
        .and_then(parse_archive_timestamp)
        .is_some()
}

/// Freshly generated file name for a new export suggestion.
pub fn default_archive_file_name() -> String {
    archive_file_name(&current_export_timestamp())
}

/// Next suggestion after a generated default was actually exported. Normally this is simply
/// the current local second; if the previous default was exported in that same second (or the
/// wall clock moved backwards), advance the previous stamp by one second so the next export
/// gets a new archive name rather than immediately arming an overwrite.
pub fn next_default_archive_file_name(previous: &str) -> String {
    let now = current_export_timestamp();
    let previous_stamp = previous
        .strip_prefix(ARCHIVE_FILE_PREFIX)
        .and_then(|rest| rest.strip_suffix(ARCHIVE_FILE_SUFFIX))
        .filter(|stamp| parse_archive_timestamp(stamp).is_some());
    let stamp = match previous_stamp {
        Some(previous_stamp) if now.as_str() <= previous_stamp => increment_archive_timestamp(previous_stamp).unwrap_or(now),
        _ => now,
    };
    archive_file_name(&stamp)
}

/// Coarse, secret-free failure categories. Callers localize them for people.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportError {
    EmptyPath,
    InvalidPath,
    TargetExists,
    PermissionDenied,
    CreateDirectory,
    Write,
    Encode,
    Archive,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::EmptyPath => "export path is empty",
            Self::InvalidPath => "export path does not name a valid file",
            Self::TargetExists => "export target already exists",
            Self::PermissionDenied => "permission denied while writing the export",
            Self::CreateDirectory => "unable to create the export directory",
            Self::Write => "unable to write the export file",
            Self::Encode => "unable to encode the export document",
            Self::Archive => "unable to build the ZIP archive",
        };
        f.write_str(text)
    }
}

impl std::error::Error for ExportError {}

#[derive(Serialize)]
struct ExportProviderDto<'a> {
    name: &'a str,
    base_url: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    models_url: Option<&'a str>,
    auth: AuthMode,
    api_key: &'a str,
    models: &'a [String],
    default_model: &'a str,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    model_context_windows: &'a BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    model_output_tokens: &'a BTreeMap<String, u64>,
}

#[derive(Serialize)]
struct ExportFileDto<'a> {
    schema: u32,
    providers: Vec<ExportProviderDto<'a>>,
}

/// Serialize visible providers into the schema-1 pretty JSON document shared with the CLI.
/// Hidden legacy snapshots must already be filtered out by the caller (`visible_providers`).
pub fn encode_visible(visible: &[&Provider]) -> Result<Zeroizing<Vec<u8>>, ExportError> {
    let providers: Vec<ExportProviderDto<'_>> = visible
        .iter()
        .map(|provider| ExportProviderDto {
            name: &provider.name,
            base_url: &provider.base_url,
            models_url: provider.models_url.as_deref(),
            auth: provider.auth,
            api_key: &provider.api_key,
            models: &provider.models,
            default_model: provider.models.first().map(String::as_str).unwrap_or(""),
            model_context_windows: &provider.model_context_windows,
            model_output_tokens: &provider.model_output_tokens,
        })
        .collect();
    let file = ExportFileDto {
        schema: EXPORT_SCHEMA,
        providers,
    };
    let mut encoded = serde_json::to_vec_pretty(&file).map_err(|_| ExportError::Encode)?;
    encoded.push(b'\n');
    Ok(Zeroizing::new(encoded))
}

/// Result of one completed export. Contains no credentials or password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportOutcome {
    /// Actual archive path after directory/extension normalization.
    pub path: PathBuf,
    pub providers: usize,
    pub encrypted: bool,
}

/// Trim outer whitespace and one pair of surrounding double quotes (the form produced by
/// Explorer's "Copy as path"), then resolve a user-supplied target.
///
/// - An empty result is `EmptyPath`.
/// - An existing directory, or a path ending in a separator, receives a fresh generated name
///   `ClaudeSwitch-export-YYYYMMDD-HHMMSS.zip` using local wall-clock time.
/// - A target whose final extension is not `.zip` (case-insensitive) gets `.zip` appended;
///   other dots in the file name are preserved. Explicit file names are never renamed.
/// - Nothing is created, opened, or overwritten here.
pub fn resolve_target_path(input: &str) -> Result<PathBuf, ExportError> {
    resolve_target_path_with_default(input, &default_archive_file_name())
}

fn resolve_target_path_with_default(input: &str, default_file_name: &str) -> Result<PathBuf, ExportError> {
    let mut text = input.trim();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text = text[1..text.len() - 1].trim();
    }
    if text.is_empty() || text.chars().any(|c| c == '\0') {
        return Err(ExportError::EmptyPath);
    }
    let mut path = PathBuf::from(text);
    let ends_with_separator = text.ends_with(['/', '\\']);
    if ends_with_separator || fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false) {
        path.push(default_file_name);
        return Ok(path);
    }
    let missing_zip = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("zip"));
    if missing_zip {
        let mut name = path.file_name().ok_or(ExportError::InvalidPath)?.to_os_string();
        name.push(".zip");
        path.set_file_name(name);
    }
    if path.file_name().is_none() {
        return Err(ExportError::InvalidPath);
    }
    Ok(path)
}

fn archive_time_now() -> zip::DateTime {
    // DOS timestamps only need local-looking fields; UTC is safe and deterministic enough for
    // an archive listing. Civil date conversion after Howard Hinnant's days-from-civil inverse.
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    zip::DateTime::from_date_and_time(
        year as u16,
        month as u8,
        day as u8,
        (rem / 3_600) as u8,
        ((rem % 3_600) / 60) as u8,
        (rem % 60).min(58) as u8,
    )
    .unwrap_or_default()
}

/// Build the ZIP archive in memory. An empty or `None` password means no encryption.
pub fn build_archive(providers_json: &[u8], password: Option<&str>) -> Result<Zeroizing<Vec<u8>>, ExportError> {
    use std::io::Seek;
    use zip::write::SimpleFileOptions;
    use zip::{AesMode, CompressionMethod, ZipWriter};

    // Keep the password as a local borrow only for the duration of writing.
    let password = password.filter(|value| !value.is_empty());
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let mut options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o600)
        .last_modified_time(archive_time_now());
    if let Some(secret) = password {
        options = options.with_aes_encryption(AesMode::Aes256, secret);
    }
    writer.start_file(ARCHIVE_ENTRY, options).map_err(|_| ExportError::Archive)?;
    writer.write_all(providers_json).map_err(|_| ExportError::Archive)?;
    let mut cursor = writer.finish().map_err(|_| ExportError::Archive)?;
    cursor.flush().map_err(|_| ExportError::Archive)?;
    let _ = cursor.rewind();
    Ok(Zeroizing::new(cursor.into_inner()))
}

static EXPORT_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_path_for(target: &Path) -> PathBuf {
    let seq = EXPORT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let name = format!(".claude-switch-export-{}-{nanos:x}-{seq:x}.tmp", std::process::id());
    target.with_file_name(name)
}

fn map_write_io(err: &io::Error) -> ExportError {
    if err.kind() == io::ErrorKind::PermissionDenied {
        ExportError::PermissionDenied
    } else {
        ExportError::Write
    }
}

/// Write `bytes` to `target` through a private sibling temp file and atomic rename.
/// With `overwrite == false`, both an early check and the final rename refuse to replace an
/// existing target (`TargetExists`). On any failure the temporary file is removed.
pub fn write_atomic(target: &Path, bytes: &[u8], overwrite: bool) -> Result<(), ExportError> {
    if target.file_name().is_none() {
        return Err(ExportError::InvalidPath);
    }
    match fs::symlink_metadata(target) {
        Ok(meta) if meta.is_dir() => return Err(ExportError::InvalidPath),
        Ok(_) if !overwrite => return Err(ExportError::TargetExists),
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(map_write_io(&err)),
    }
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| {
                if err.kind() == io::ErrorKind::PermissionDenied {
                    ExportError::PermissionDenied
                } else {
                    ExportError::CreateDirectory
                }
            })?;
        }
    }

    let mut temp: Option<PathBuf> = None;
    for _ in 0..8 {
        let candidate = temp_path_for(target);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(mut file) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if fs::set_permissions(&candidate, fs::Permissions::from_mode(0o600)).is_err() {
                        drop(file);
                        let _ = fs::remove_file(&candidate);
                        return Err(ExportError::PermissionDenied);
                    }
                }
                let write_result = file.write_all(bytes).and_then(|_| file.sync_all());
                drop(file);
                if let Err(err) = write_result {
                    let _ = fs::remove_file(&candidate);
                    return Err(map_write_io(&err));
                }
                temp = Some(candidate);
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(map_write_io(&err)),
        }
    }
    let Some(temp) = temp else {
        return Err(ExportError::Write);
    };

    if !overwrite {
        match fs::symlink_metadata(target) {
            Ok(meta) => {
                let _ = fs::remove_file(&temp);
                return Err(if meta.is_dir() { ExportError::InvalidPath } else { ExportError::TargetExists });
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                let _ = fs::remove_file(&temp);
                return Err(map_write_io(&err));
            }
        }
    }
    if let Err(err) = fs::rename(&temp, target) {
        let _ = fs::remove_file(&temp);
        // A directory that appeared at the target cannot be replaced by a file rename.
        if fs::symlink_metadata(target).map(|m| m.is_dir()).unwrap_or(false) {
            return Err(ExportError::InvalidPath);
        }
        return Err(map_write_io(&err));
    }
    Ok(())
}

/// Encode, optionally encrypt, and atomically write the archive for `visible` providers.
pub fn export_visible(
    visible: &[&Provider],
    target: &Path,
    password: Option<&str>,
    overwrite: bool,
) -> Result<ExportOutcome, ExportError> {
    let json = encode_visible(visible)?;
    let encrypted = password.is_some_and(|value| !value.is_empty());
    let archive = build_archive(&json, password)?;
    write_atomic(target, &archive, overwrite)?;
    Ok(ExportOutcome {
        path: target.to_path_buf(),
        providers: visible.len(),
        encrypted,
    })
}

/// Upper bound for both the transfer file and its decoded `providers.json`. The CLI applies the
/// same limit to plaintext imports and exports.
pub const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportFormat {
    Zip,
    Json,
}

/// Coarse, secret-free failure categories. `InvalidProvider` / `DefaultModel*` / `AddProvider`
/// carry only the 1-based entry position and a validator sentence that never includes a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportError {
    EmptyPath,
    InvalidPath,
    NotFound,
    NotAFile,
    PermissionDenied,
    TooLarge,
    Read,
    InvalidJson { line: usize, column: usize },
    UnsupportedSchema { found: u32 },
    InvalidProvider { position: usize, reason: String },
    InvalidDefaultModel { position: usize },
    DefaultModelNotListed { position: usize },
    AddProvider { position: usize, reason: String },
    /// The merged vault could not be persisted; the live in-memory vault was left unchanged.
    SaveFailed,
    PasswordRequired,
    WrongPassword,
    UnsupportedArchive,
    InvalidArchive,
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPath => f.write_str("import path is empty"),
            Self::InvalidPath => f.write_str("import path is not valid"),
            Self::NotFound => f.write_str("import file was not found"),
            Self::NotAFile => f.write_str("import source is not a regular file"),
            Self::PermissionDenied => f.write_str("permission denied while reading the import"),
            Self::TooLarge => f.write_str("import file is too large"),
            Self::Read => f.write_str("unable to read the import file"),
            Self::InvalidJson { .. } => f.write_str("import document is not schema 1 JSON"),
            Self::UnsupportedSchema { .. } => f.write_str("unsupported import schema version"),
            Self::InvalidProvider { .. } => f.write_str("an imported provider entry is invalid"),
            Self::InvalidDefaultModel { .. } => f.write_str("an imported default model is invalid"),
            Self::DefaultModelNotListed { .. } => f.write_str("an imported default model is not listed"),
            Self::AddProvider { .. } => f.write_str("unable to merge an imported provider"),
            Self::SaveFailed => f.write_str("unable to save the imported providers to the vault"),
            Self::PasswordRequired => f.write_str("archive password is required"),
            Self::WrongPassword => f.write_str("archive password is incorrect or data is damaged"),
            Self::UnsupportedArchive => f.write_str("archive compression or encryption is unsupported"),
            Self::InvalidArchive => f.write_str("not a valid single-entry providers.json archive"),
        }
    }
}

impl std::error::Error for ImportError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportFile {
    schema: u32,
    providers: Vec<ImportProvider>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportProvider {
    name: String,
    base_url: String,
    #[serde(default)]
    models_url: Option<String>,
    auth: AuthMode,
    api_key: String,
    models: Vec<String>,
    #[serde(default)]
    default_model: Option<String>,
    #[serde(default)]
    model_context_windows: BTreeMap<String, u64>,
    #[serde(default)]
    model_output_tokens: BTreeMap<String, u64>,
}

/// One decoded entry, not yet validated or merged. Deliberately has no `Debug`/`Clone`.
pub struct ImportEntry {
    pub draft: ProviderDraft,
    pub default_model: Option<String>,
    pub model_context_windows: BTreeMap<String, u64>,
    pub model_output_tokens: BTreeMap<String, u64>,
}

/// A completely decoded and parsed source. Entries are validated and merged only by
/// `merge_imported` on a cloned vault, so a bad entry never partly changes the live library.
pub struct ImportDocument {
    pub entries: Vec<ImportEntry>,
    pub format: ImportFormat,
    /// True only for an actually encrypted ZIP entry. Plain ZIPs and JSON report false even
    /// when the caller happened to type a password.
    pub encrypted: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub imported: usize,
    pub skipped: usize,
    pub renamed: usize,
}

/// Trim outer whitespace and one pair of surrounding double quotes, as for export paths.
/// This only resolves the textual path; the file is inspected by `load_import_document`.
pub fn resolve_import_path(input: &str) -> Result<PathBuf, ImportError> {
    let mut text = input.trim();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text = text[1..text.len() - 1].trim();
    }
    if text.is_empty() {
        return Err(ImportError::EmptyPath);
    }
    if text.chars().any(|c| c == '\0') {
        return Err(ImportError::InvalidPath);
    }
    Ok(PathBuf::from(text))
}

/// Strict schema-1 parser shared with the CLI. Unknown or missing fields, a wrong schema and
/// malformed JSON are rejected before any entry reaches the vault.
pub fn parse_import_json(raw: &[u8]) -> Result<Vec<ImportEntry>, ImportError> {
    let file: ImportFile = serde_json::from_slice(raw).map_err(|err| ImportError::InvalidJson {
        line: err.line(),
        column: err.column(),
    })?;
    if file.schema != EXPORT_SCHEMA {
        return Err(ImportError::UnsupportedSchema { found: file.schema });
    }
    Ok(file
        .providers
        .into_iter()
        .map(|entry| ImportEntry {
            draft: ProviderDraft {
                name: entry.name,
                base_url: entry.base_url,
                models_url: entry.models_url.unwrap_or_default(),
                auth: entry.auth,
                api_key: entry.api_key,
                models: entry.models,
            },
            default_model: entry.default_model,
            model_context_windows: entry.model_context_windows,
            model_output_tokens: entry.model_output_tokens,
        })
        .collect())
}

fn read_import_io(err: &io::Error) -> ImportError {
    match err.kind() {
        io::ErrorKind::NotFound => ImportError::NotFound,
        io::ErrorKind::PermissionDenied => ImportError::PermissionDenied,
        _ => ImportError::Read,
    }
}

fn is_zip_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") || bytes.starts_with(b"PK\x07\x08")
}

fn decode_zip_import(bytes: &[u8], password: Option<&str>) -> Result<ImportDocument, ImportError> {
    let map_open = |err: zip::result::ZipError| match err {
        zip::result::ZipError::UnsupportedArchive(_) => ImportError::UnsupportedArchive,
        _ => ImportError::InvalidArchive,
    };
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(map_open)?;
    if archive.len() != 1 {
        return Err(ImportError::InvalidArchive);
    }
    let encrypted = {
        let raw = archive.by_index_raw(0).map_err(map_open)?;
        if raw.name() != ARCHIVE_ENTRY || raw.is_dir() {
            return Err(ImportError::InvalidArchive);
        }
        if raw.size() > MAX_IMPORT_BYTES as u64 {
            return Err(ImportError::TooLarge);
        }
        raw.encrypted()
    };
    let secret = password.filter(|value| !value.is_empty());
    if encrypted && secret.is_none() {
        return Err(ImportError::PasswordRequired);
    }
    let opened = if encrypted {
        archive.by_index_decrypt(0, secret.unwrap_or("").as_bytes()).map_err(|err| match err {
            zip::result::ZipError::InvalidPassword => ImportError::WrongPassword,
            zip::result::ZipError::UnsupportedArchive(_) => ImportError::UnsupportedArchive,
            _ => ImportError::InvalidArchive,
        })
    } else {
        archive.by_index(0).map_err(map_open)
    };
    let mut entry = match opened {
        Ok(entry) => entry,
        Err(err) => return Err(err),
    };
    let mut json = Zeroizing::new(Vec::new());
    let read = (&mut entry).take(MAX_IMPORT_BYTES as u64 + 1).read_to_end(&mut *json);
    drop(entry);
    if read.is_err() {
        // AES authenticates while decrypting; a tag/decompression failure here means the
        // passphrase was wrong (or the encrypted bytes were damaged). Never echo either.
        return Err(if encrypted { ImportError::WrongPassword } else { ImportError::InvalidArchive });
    }
    if json.len() > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let entries = parse_import_json(&json)?;
    Ok(ImportDocument { entries, format: ImportFormat::Zip, encrypted })
}

/// Decode a transfer file held in memory. ZIPs produced by the GUI contain exactly one
/// `providers.json` and may be unencrypted or password protected; anything without a ZIP
/// signature is parsed as the CLI's plaintext schema-1 JSON.
pub fn decode_import_bytes(bytes: &[u8], password: Option<&str>) -> Result<ImportDocument, ImportError> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge);
    }
    if is_zip_magic(bytes) {
        return decode_zip_import(bytes, password);
    }
    let entries = parse_import_json(bytes)?;
    Ok(ImportDocument { entries, format: ImportFormat::Json, encrypted: false })
}

/// Read a bounded import source from disk. `.zip` selects archive decoding even if the file is
/// corrupt; otherwise the bytes go through the shared ZIP-signature / JSON sniffer.
pub fn load_import_document(path: &Path, password: Option<&str>) -> Result<ImportDocument, ImportError> {
    let metadata = fs::metadata(path).map_err(|err| read_import_io(&err))?;
    if !metadata.is_file() {
        return Err(ImportError::NotAFile);
    }
    if metadata.len() > MAX_IMPORT_BYTES as u64 {
        return Err(ImportError::TooLarge);
    }
    let file = fs::File::open(path).map_err(|err| read_import_io(&err))?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(metadata.len() as usize));
    file.take(MAX_IMPORT_BYTES as u64 + 1).read_to_end(&mut *bytes).map_err(|err| read_import_io(&err))?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let zip_extension = path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
    if zip_extension && !is_zip_magic(&bytes) {
        return Err(ImportError::InvalidArchive);
    }
    decode_import_bytes(&bytes, password)
}

/// Validate every entry and merge into `data` using the CLI's documented rules: an identical
/// name + base URL + auth + key is skipped; same name + base URL with different auth/key is
/// added under `name (2)`, `name (3)`, …; anything else is added unchanged. Callers must work
/// on a clone and save the vault only after this returns `Ok`, so an error writes nothing.
pub fn merge_imported(data: &mut AppData, entries: Vec<ImportEntry>) -> Result<ImportCounts, ImportError> {
    let mut counts = ImportCounts::default();
    for (index, entry) in entries.into_iter().enumerate() {
        let position = index + 1;
        let ImportEntry {
            draft,
            default_model,
            mut model_context_windows,
            mut model_output_tokens,
        } = entry;
        let mut normalized = validate_provider_draft(&draft)
            .map_err(|reason| ImportError::InvalidProvider { position, reason })?;
        if let Some(default) = default_model {
            let default = default.trim();
            if default.is_empty() || default.chars().any(char::is_control) {
                return Err(ImportError::InvalidDefaultModel { position });
            }
            let Some(found) = normalized.models.iter().position(|model| model == default) else {
                return Err(ImportError::DefaultModelNotListed { position });
            };
            if found > 0 {
                let value = normalized.models.remove(found);
                normalized.models.insert(0, value);
            }
        }

        let identical = data.providers.iter().any(|existing| {
            existing.name == normalized.name
                && existing.base_url == normalized.base_url
                && existing.auth == normalized.auth
                && existing.api_key == normalized.api_key
        });
        if identical {
            counts.skipped += 1;
            continue;
        }
        let same_name_base = data
            .providers
            .iter()
            .any(|existing| existing.name == normalized.name && existing.base_url == normalized.base_url);
        let final_name = if same_name_base {
            counts.renamed += 1;
            unique_renamed_name(data, &normalized.name)
        } else {
            normalized.name.clone()
        };
        let draft = ProviderDraft {
            name: final_name,
            base_url: normalized.base_url.clone(),
            models_url: normalized.models_url.clone().unwrap_or_default(),
            auth: normalized.auth,
            api_key: normalized.api_key.clone(),
            models: normalized.models.clone(),
        };
        validate_context_windows(&normalized.models, &model_context_windows)
            .map_err(|reason| ImportError::InvalidProvider { position, reason })?;
        validate_output_tokens(&normalized.models, &model_output_tokens)
            .map_err(|reason| ImportError::InvalidProvider { position, reason })?;
        let added = data
            .add_provider(draft)
            .map_err(|reason| ImportError::AddProvider { position, reason })?;
        if !model_context_windows.is_empty() {
            data.set_provider_context_windows(added, std::mem::take(&mut model_context_windows))
                .map_err(|reason| ImportError::AddProvider { position, reason })?;
        }
        if !model_output_tokens.is_empty() {
            data.set_provider_output_tokens(added, std::mem::take(&mut model_output_tokens))
                .map_err(|reason| ImportError::AddProvider { position, reason })?;
        }
        counts.imported += 1;
    }
    Ok(counts)
}

fn unique_renamed_name(data: &AppData, base_name: &str) -> String {
    const MAX_NAME_CHARS: usize = 80;
    let mut n: u64 = 2;
    loop {
        let suffix = format!(" ({n})");
        let keep = MAX_NAME_CHARS.saturating_sub(suffix.chars().count());
        let mut candidate: String = base_name.chars().take(keep).collect();
        candidate.push_str(&suffix);
        if !data.providers.iter().any(|existing| existing.name == candidate) {
            return candidate;
        }
        n = n.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE_KEY: &str = "sk-ant-test-not-a-real-export-key-000";
    const FAKE_KEY_2: &str = "sk-ant-test-not-a-real-export-key-111";

    fn sample() -> Vec<Provider> {
        vec![
            Provider {
                id: 7,
                name: "Work".into(),
                base_url: "https://api.example.com/anthropic".into(),
                models_url: Some("https://api.example.com/v1".into()),
                auth: AuthMode::Bearer,
                api_key: FAKE_KEY.into(),
                models: vec!["claude-opus-5-5".into(), "claude-sonnet-5-5".into()],
                model_context_windows: Default::default(),
                model_output_tokens: Default::default(),
            },
            Provider {
                id: 9,
                name: "Lab".into(),
                base_url: "https://lab.example.com".into(),
                models_url: None,
                auth: AuthMode::ApiKey,
                api_key: FAKE_KEY_2.into(),
                models: vec!["lab-model".into()],
                model_context_windows: Default::default(),
                model_output_tokens: Default::default(),
            },
        ]
    }

    fn sandbox(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("claude-switch-export-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn document_matches_cli_schema_and_hides_internal_fields() {
        let providers = sample();
        let visible: Vec<&Provider> = providers.iter().collect();
        let json = encode_visible(&visible).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(value["schema"], 1);
        let entries = value["providers"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["name"], "Work");
        assert_eq!(entries[0]["models_url"], "https://api.example.com/v1");
        assert_eq!(entries[0]["default_model"], "claude-opus-5-5");
        assert_eq!(entries[0]["api_key"], FAKE_KEY);
        assert!(entries[1].get("models_url").is_none());
        for forbidden in ["id", "history", "pending", "settings", "injector"] {
            assert!(entries[0].get(forbidden).is_none(), "internal field leaked: {forbidden}");
        }
        assert!(json.ends_with(b"\n"));
    }

    #[test]
    fn verified_context_windows_round_trip_and_invalid_import_metadata_is_rejected() {
        let mut providers = sample();
        providers[0].model_context_windows.insert("claude-sonnet-5-5".into(), 1_000_000);
        providers[0].model_context_windows.insert("claude-opus-5-5".into(), 200_000);
        providers[0].model_output_tokens.insert("claude-sonnet-5-5".into(), 393_216);
        let json = encode_visible(&[&providers[0]]).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(value["providers"][0]["model_context_windows"]["claude-sonnet-5-5"], 1_000_000);
        assert_eq!(value["providers"][0]["model_output_tokens"]["claude-sonnet-5-5"], 393_216);
        let entries = parse_import_json(&json).unwrap();
        let mut data = AppData::default();
        let counts = merge_imported(&mut data, entries).unwrap();
        assert_eq!(counts.imported, 1);
        let imported = data.providers.iter().find(|p| p.name == "Work").unwrap();
        assert_eq!(imported.model_context_windows.get("claude-opus-5-5"), Some(&200_000));
        assert_eq!(imported.model_context_windows.get("claude-sonnet-5-5"), Some(&1_000_000));
        assert_eq!(imported.model_output_tokens.get("claude-sonnet-5-5"), Some(&393_216));
        // An empty map is omitted on export, preserving the old document shape for plain providers.
        let plain = encode_visible(&[&providers[1]]).unwrap();
        let plain_value: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert!(plain_value["providers"][0].get("model_context_windows").is_none());
        assert!(plain_value["providers"][0].get("model_output_tokens").is_none());

        let mut bad = value.clone();
        bad["providers"][0]["model_context_windows"] = serde_json::json!({"not-listed-model": 131072});
        let entries = parse_import_json(bad.to_string().as_bytes()).unwrap();
        let mut fresh = AppData::default();
        assert!(matches!(merge_imported(&mut fresh, entries), Err(ImportError::InvalidProvider { position: 1, .. })));
        assert!(fresh.providers.is_empty(), "metadata validation must happen on the cloned vault before merge commits");
        let mut bad_value = value;
        bad_value["providers"][0]["model_context_windows"] = serde_json::json!({"claude-sonnet-5-5": 5});
        let entries = parse_import_json(bad_value.to_string().as_bytes()).unwrap();
        assert!(matches!(merge_imported(&mut fresh, entries), Err(ImportError::InvalidProvider { position: 1, .. })));

        for invalid_output in [serde_json::json!({"claude-sonnet-5-5": 0}), serde_json::json!({"claude-sonnet-5-5": 128}), serde_json::json!({"not-listed": 8192})] {
            let mut bad_output = serde_json::from_slice::<serde_json::Value>(&encode_visible(&[&providers[0]]).unwrap()).unwrap();
            bad_output["providers"][0]["model_output_tokens"] = invalid_output;
            let entries = parse_import_json(bad_output.to_string().as_bytes()).unwrap();
            assert!(matches!(merge_imported(&mut fresh, entries), Err(ImportError::InvalidProvider { position: 1, .. })));
        }
    }

    #[test]
    fn encrypted_archive_round_trips_with_aes_and_rejects_wrong_password() {
        let providers = sample();
        let visible: Vec<&Provider> = providers.iter().collect();
        let json = encode_visible(&visible).unwrap();
        let password = "fake-zip-pass-中文-!@#";
        let archive = build_archive(&json, Some(password)).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(archive.as_slice())).unwrap();
        assert_eq!(zip.len(), 1);
        assert_eq!(zip.by_index_raw(0).unwrap().name(), ARCHIVE_ENTRY);
        assert!(zip.by_index_raw(0).unwrap().encrypted());
        {
            let mut entry = zip.by_index_decrypt(0, password.as_bytes()).unwrap();
            assert!(entry.encrypted(), "non-empty password must encrypt the entry");
            assert_eq!(entry.compression(), zip::CompressionMethod::Deflated);
            let mut decoded = String::new();
            entry.read_to_string(&mut decoded).unwrap();
            assert_eq!(decoded.as_bytes(), json.as_slice());
        }
        assert!(zip.by_index_decrypt(0, b"wrong-password").is_err());
        assert!(zip.by_index(0).is_err(), "encrypted entry needs a password");
    }

    #[test]
    fn blank_password_produces_a_plain_readable_zip() {
        let providers = sample();
        let visible: Vec<&Provider> = providers.iter().collect();
        let json = encode_visible(&visible).unwrap();
        for password in [None, Some("")] {
            let archive = build_archive(&json, password).unwrap();
            let mut zip = zip::ZipArchive::new(Cursor::new(archive.as_slice())).unwrap();
            let mut entry = zip.by_index(0).unwrap();
            assert!(!entry.encrypted(), "blank password must not encrypt");
            let mut decoded = String::new();
            entry.read_to_string(&mut decoded).unwrap();
            assert_eq!(decoded.as_bytes(), json.as_slice());
        }
    }

    #[test]
    fn target_resolution_trims_and_normalizes_directory_and_extension() {
        let dir = sandbox("resolve");
        assert_eq!(resolve_target_path("   "), Err(ExportError::EmptyPath));
        assert_eq!(resolve_target_path("\"\""), Err(ExportError::EmptyPath));
        let dir_text = dir.to_string_lossy().into_owned();
        let generated = archive_file_name("20261222-013045");
        assert_eq!(generated, "ClaudeSwitch-export-20261222-013045.zip");
        assert_eq!(resolve_target_path_with_default(&format!("\"{dir_text}\""), &generated).unwrap(), dir.join(&generated));
        assert_eq!(resolve_target_path_with_default(&format!("{dir_text}\\"), &generated).unwrap(), dir.join(&generated));
        // The public resolver picks a real local timestamp; explicit names and extensions
        // are still governed only by the caller's text.
        for resolved in [resolve_target_path(&dir_text).unwrap(), resolve_target_path(&format!("{dir_text}\\")).unwrap()] {
            assert_eq!(resolved.parent(), Some(dir.as_path()));
            let name = resolved.file_name().unwrap().to_str().unwrap();
            assert!(is_default_archive_file_name(name), "directory targets receive a second-precision generated name: {name}");
        }
        let base = dir.join("my.backup");
        assert_eq!(resolve_target_path(&base.to_string_lossy()).unwrap(), dir.join("my.backup.zip"));
        assert_eq!(resolve_target_path(&dir.join("A.ZIP").to_string_lossy()).unwrap(), dir.join("A.ZIP"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamp_archive_names_are_local_second_precision_and_advance_cleanly() {
        let before = current_export_timestamp();
        let name = default_archive_file_name();
        let after = current_export_timestamp();
        assert!(name == archive_file_name(&before) || name == archive_file_name(&after), "default name uses the current local wall clock: {name}");
        assert!(is_default_archive_file_name(&name) && name.len() == 39);
        assert_eq!(name, format!("ClaudeSwitch-export-{}.zip", &name[20..35]));
        for bad in ["ClaudeSwitch-export.zip", "ClaudeSwitch-export-20261322-013045.zip", "ClaudeSwitch-export-20260230-013045.zip", "ClaudeSwitch-export-20261222-240000.zip", "ClaudeSwitch-export-20261222-013060.zip", "Other-20261222-013045.zip"] {
            assert!(!is_default_archive_file_name(bad), "not a valid generated name: {bad}");
        }
        // Carry rules for the rotating suggestion; includes minute/hour/day/month/year
        // boundaries and Gregorian leap years.
        for (from, to) in [
            ("20261222-013045", "20261222-013046"),
            ("20261222-013059", "20261222-013100"),
            ("20261222-235959", "20261223-000000"),
            ("20261231-235959", "20270101-000000"),
            ("20240228-235959", "20240229-000000"),
            ("20230228-235959", "20230301-000000"),
            ("20240229-235959", "20240301-000000"),
            ("20991231-235959", "21000101-000000"),
        ] {
            assert_eq!(increment_archive_timestamp(from).as_deref(), Some(to), "increment {from}");
        }
        assert_eq!(increment_archive_timestamp("20261222-013045").unwrap().len(), 15);
        assert!(increment_archive_timestamp("20261222-0130xx").is_none());

        // After a successful auto-named export the next suggestion is always different,
        // even within the same wall-clock second.
        let previous = archive_file_name(&current_export_timestamp());
        let next = next_default_archive_file_name(&previous);
        assert!(is_default_archive_file_name(&next));
        assert_ne!(next, previous);
        let explicit = "my.custom.zip";
        assert!(is_default_archive_file_name(&next_default_archive_file_name(explicit)));
    }

    #[test]
    fn atomic_export_refuses_existing_target_without_overwrite_and_leaves_no_temp_files() {
        let dir = sandbox("atomic");
        let providers = sample();
        let visible: Vec<&Provider> = providers.iter().collect();
        let target = dir.join("nested").join("config.zip");
        let first = export_visible(&visible, &target, Some("fake-pass"), false).unwrap();
        assert_eq!(first, ExportOutcome { path: target.clone(), providers: 2, encrypted: true });
        let original = fs::read(&target).unwrap();
        assert!(original.len() > 32);
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1, "temp file is gone");

        // Without overwrite the existing archive is untouched.
        assert_eq!(export_visible(&visible, &target, None, false), Err(ExportError::TargetExists));
        assert_eq!(fs::read(&target).unwrap(), original);
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);

        // With overwrite the new archive replaces it and is readable as a plain zip.
        let second = export_visible(&visible, &target, None, true).unwrap();
        assert!(!second.encrypted);
        let replaced = fs::read(&target).unwrap();
        assert_ne!(replaced, original);
        let mut zip = zip::ZipArchive::new(Cursor::new(replaced)).unwrap();
        let mut entry = zip.by_name(ARCHIVE_ENTRY).unwrap();
        assert!(!entry.encrypted());
        let mut decoded = String::new();
        entry.read_to_string(&mut decoded).unwrap();
        assert!(decoded.contains("Lab"));
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn directories_are_never_replaced_by_a_file() {
        let dir = sandbox("dir-target");
        let target = dir.join("occupied");
        fs::create_dir(&target).unwrap();
        let err = write_atomic(&target, b"data", true).unwrap_err();
        assert_eq!(err, ExportError::InvalidPath);
        assert!(target.is_dir());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_decodes_plain_and_encrypted_archives_and_cli_json_into_the_same_entries() {
        let providers = sample();
        let visible: Vec<&Provider> = providers.iter().collect();
        let json = encode_visible(&visible).unwrap();
        let password = "fake-import-pass-中文";
        let plain = build_archive(&json, None).unwrap();
        let encrypted = build_archive(&json, Some(password)).unwrap();

        let plain_doc = decode_import_bytes(&plain, None).unwrap();
        assert_eq!((plain_doc.format, plain_doc.encrypted, plain_doc.entries.len()), (ImportFormat::Zip, false, 2));
        let mut data = AppData::default();
        let first = merge_imported(&mut data, plain_doc.entries).unwrap();
        assert_eq!(first, ImportCounts { imported: 2, skipped: 0, renamed: 0 });
        assert_eq!(data.providers.len(), 2);
        assert_eq!(data.providers[0].name, "Work");
        assert_eq!(data.providers[0].api_key, FAKE_KEY);
        assert_eq!(data.providers[0].models_url.as_deref(), Some("https://api.example.com/v1"));
        assert_eq!(data.providers[0].models, vec!["claude-opus-5-5", "claude-sonnet-5-5"]);
        assert_eq!(data.providers[1].name, "Lab");
        assert_eq!(data.providers[1].auth, AuthMode::ApiKey);
        assert!(data.providers[1].models_url.is_none());

        // A password supplied for a plain archive is ignored; the document is reported plain.
        let encrypted_doc = decode_import_bytes(&encrypted, Some(password)).unwrap();
        assert_eq!((encrypted_doc.format, encrypted_doc.encrypted), (ImportFormat::Zip, true));
        let again = merge_imported(&mut data, encrypted_doc.entries).unwrap();
        assert_eq!(again, ImportCounts { imported: 0, skipped: 2, renamed: 0 }, "identical providers are skipped");

        let json_doc = decode_import_bytes(&json, Some("unused-for-json")).unwrap();
        assert_eq!((json_doc.format, json_doc.encrypted), (ImportFormat::Json, false));
        let mut empty = AppData::default();
        assert_eq!(merge_imported(&mut empty, json_doc.entries).unwrap().imported, 2);
        assert_eq!(empty.providers[1].api_key, FAKE_KEY_2);
    }

    #[test]
    fn encrypted_import_requires_the_right_password_and_never_echoes_it() {
        let providers = sample();
        let visible: Vec<&Provider> = providers.iter().collect();
        let json = encode_visible(&visible).unwrap();
        let password = "fake-right-passphrase";
        let wrapped = build_archive(&json, Some(password)).unwrap();
        for none in [None, Some("")] {
            let err = decode_import_bytes(&wrapped, none).err().unwrap();
            assert_eq!(err, ImportError::PasswordRequired);
            assert!(!err.to_string().contains(password));
        }
        let err = decode_import_bytes(&wrapped, Some("fake-wrong-passphrase")).err().unwrap();
        assert_eq!(err, ImportError::WrongPassword);
        assert!(!err.to_string().contains("fake-wrong-passphrase"));
        assert!(!err.to_string().contains(FAKE_KEY));
        assert!(decode_import_bytes(&wrapped[..wrapped.len() / 2], Some(password)).is_err(), "truncated archive is rejected");
        assert!(decode_import_bytes(&wrapped, Some(password)).is_ok());
    }

    #[test]
    fn import_rejects_bad_documents_and_enforces_the_cli_rename_rules() {
        assert!(matches!(decode_import_bytes(b"{not json", None), Err(ImportError::InvalidJson { .. })));
        let wrong_schema = br#"{"schema":2,"providers":[]}"#;
        assert_eq!(decode_import_bytes(wrong_schema, None).err(), Some(ImportError::UnsupportedSchema { found: 2 }));
        let unknown = br#"{"schema":1,"providers":[{"name":"X","base_url":"https://x.example","auth":"bearer","api_key":"fake","models":["m"],"id":7}]}"#;
        assert!(matches!(decode_import_bytes(unknown, None), Err(ImportError::InvalidJson { .. })));

        let raw = br##"{"schema":1,"providers":[
            {"name":"Work","base_url":"https://api.example.com/anthropic","auth":"bearer","api_key":"sk-ant-test-not-a-real-export-key-000","models":["claude-opus-5-5","claude-sonnet-5-5"]},
            {"name":"Work","base_url":"https://api.example.com/anthropic","auth":"bearer","api_key":"sk-ant-test-not-real-renamed-key","models":["m2","m1"],"default_model":"m1"},
            {"name":"Work","base_url":"https://api.example.com/anthropic","auth":"api_key","api_key":"sk-ant-test-not-a-real-export-key-000","models":["m"]},
            {"name":"New","base_url":"https://new.example.com","auth":"bearer","api_key":"sk-ant-test-not-real-new-key","models":["n"]}
        ]}"##;
        let mut data = AppData::default();
        assert_eq!(data.add_provider(ProviderDraft {
            name: "Work".into(), base_url: "https://api.example.com/anthropic".into(), models_url: String::new(),
            auth: AuthMode::Bearer, api_key: FAKE_KEY.into(), models: vec!["old".into()],
        }).unwrap(), 1);
        let history_before = data.history.len();
        let entries = parse_import_json(raw).unwrap();
        let counts = merge_imported(&mut data, entries).unwrap();
        assert_eq!(counts, ImportCounts { imported: 3, skipped: 1, renamed: 2 });
        let names: Vec<&str> = data.providers.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["Work", "Work (2)", "Work (3)", "New"]);
        assert_eq!(data.providers[1].api_key, "sk-ant-test-not-real-renamed-key");
        assert_eq!(data.providers[1].models, vec!["m1", "m2"], "default_model moves to the first slot");
        assert_eq!(data.providers[2].auth, AuthMode::ApiKey);
        assert_eq!(data.history.len(), history_before);
    }

    #[test]
    fn invalid_entries_are_classified_without_echoing_the_key_and_zip_layout_is_strict() {
        let invalid = br#"{"schema":1,"providers":[{"name":"OK","base_url":"https://ok.example.com","auth":"bearer","api_key":"sk-ant-test-not-real-first","models":["m"]},{"name":"Bad","base_url":"https://bad.example.com","auth":"bearer","api_key":"sk-ant-test-secret-must-not-appear","models":[]}]}"#;
        let entries = parse_import_json(invalid).unwrap();
        let err = merge_imported(&mut AppData::default(), entries).err().unwrap();
        assert!(matches!(&err, ImportError::InvalidProvider { position: 2, .. }));
        assert!(!format!("{err:?} {err}").contains("must-not-appear"));
        let bad_default = br#"{"schema":1,"providers":[{"name":"A","base_url":"https://a.example.com","auth":"bearer","api_key":"sk-ant-test-not-real-a","models":["m1"],"default_model":"m2"}]}"#;
        let entries = parse_import_json(bad_default).unwrap();
        assert_eq!(merge_imported(&mut AppData::default(), entries).err(), Some(ImportError::DefaultModelNotListed { position: 1 }));

        use std::io::Write as _;
        let mut bytes = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut bytes);
            let opt = zip::write::SimpleFileOptions::default();
            writer.start_file("other.json", opt).unwrap();
            writer.write_all(b"{}").unwrap();
            writer.start_file(ARCHIVE_ENTRY, opt).unwrap();
            writer.write_all(br#"{"schema":1,"providers":[]}"#).unwrap();
            writer.finish().unwrap();
        }
        assert_eq!(decode_import_bytes(bytes.get_ref(), None).err(), Some(ImportError::InvalidArchive));
        let mut not_zip = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut not_zip);
            writer.start_file(ARCHIVE_ENTRY, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(b"not json").unwrap();
            writer.finish().unwrap();
        }
        assert!(matches!(decode_import_bytes(not_zip.get_ref(), None), Err(ImportError::InvalidJson { .. })));
    }

    #[test]
    fn import_path_resolution_and_bounded_chinese_file_read() {
        assert_eq!(resolve_import_path("  "), Err(ImportError::EmptyPath));
        assert_eq!(resolve_import_path("a\0b"), Err(ImportError::InvalidPath));
        let dir = sandbox("导入读取");
        let dir = dir.join("中文归档");
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("加密 归档.zip");
        let providers = sample();
        let visible: Vec<&Provider> = providers.iter().collect();
        export_visible(&visible, &target, Some("假密码-中文"), false).unwrap();
        let quoted = format!("\"{}\"", target.to_string_lossy());
        let resolved = resolve_import_path(&quoted).unwrap();
        assert_eq!(resolved, target);
        let doc = load_import_document(&resolved, Some("假密码-中文")).unwrap();
        assert!(doc.encrypted && doc.entries.len() == 2);
        assert_eq!(load_import_document(&dir, None).err(), Some(ImportError::NotAFile));
        let missing = dir.join("不存在.zip");
        assert_eq!(load_import_document(&missing, None).err(), Some(ImportError::NotFound));
        fs::write(dir.join("corrupt.zip"), b"not a zip at all").unwrap();
        assert_eq!(load_import_document(&dir.join("corrupt.zip"), None).err(), Some(ImportError::InvalidArchive));
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }
}