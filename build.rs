//! 将应用清单嵌入可执行文件，仅用于选择视觉样式、DPI 感知和 asInvoker 权限声明；
//! 同时把 Cargo.toml 的版本号和 release-identity.json 的产品身份编译进主程序，
//! 让安装器文件名、更新校验、应用显示与 PE VERSIONINFO 共用同一来源。
//! 若构建机没有 rc.exe，则跳过资源编译，源码仍可正常构建与运行。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const IDENTITY_FILE: &str = "release-identity.json";

/// Machine-readable release identity shared with installer\build.ps1 and the Inno script.
struct ReleaseIdentity {
    product_name: String,
    publisher: String,
    project_url: String,
    executable_name: String,
    windows_platform: String,
    windows_arch: String,
    linux_platform: String,
    linux_arch: String,
    linux_archive_extension: String,
    manifest_platform: String,
    linux_manifest_platform: String,
}

fn identity_string(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| panic!("{IDENTITY_FILE}: missing non-empty string field {key:?}"))
        .to_string()
}

fn validate_identity(identity: &ReleaseIdentity) {
    let product = identity.product_name.as_bytes();
    let valid_product = !product.is_empty()
        && product.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && product.first().is_some_and(u8::is_ascii_alphanumeric)
        && product.last().is_some_and(u8::is_ascii_alphanumeric);
    assert!(valid_product, "{IDENTITY_FILE}: product_name must use only ASCII letters, digits, '.' and '-' with alphanumeric ends");
    assert_eq!(
        identity.executable_name,
        format!("{}.exe", identity.product_name),
        "{IDENTITY_FILE}: executable_name must be <product_name>.exe"
    );
    for (key, value) in [("publisher", &identity.publisher), ("project_url", &identity.project_url)] {
        assert!(
            value.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\'' | b'\\' | b'{' | b'}')),
            "{IDENTITY_FILE}: {key} contains characters unsafe for the build metadata inputs"
        );
    }
    assert!(identity.project_url.starts_with("https://"), "{IDENTITY_FILE}: project_url must be an absolute HTTPS URL");
    assert_eq!(identity.windows_platform, "win", "{IDENTITY_FILE}: this installer targets Windows with the lowercase 'win' platform tag");
    assert_eq!(identity.windows_arch, "x64", "{IDENTITY_FILE}: this installer targets the x64 architecture");
    assert_eq!(identity.linux_platform, "linux", "{IDENTITY_FILE}: the Linux CLI artifact uses the lowercase 'linux' platform tag");
    assert_eq!(identity.linux_arch, "x64", "{IDENTITY_FILE}: this Linux CLI artifact targets the x64 architecture");
    assert_eq!(identity.linux_archive_extension, "tar.gz", "{IDENTITY_FILE}: the Linux CLI artifact is a real gzip-compressed tar archive (tar.gz)");
    assert_eq!(identity.manifest_platform, "windows-x64", "{IDENTITY_FILE}: the update manifest platform id is windows-x64");
    assert_eq!(identity.linux_manifest_platform, "linux-x64", "{IDENTITY_FILE}: the Linux manifest platform id is linux-x64");
}

fn load_release_identity() -> ReleaseIdentity {
    println!("cargo:rerun-if-changed={IDENTITY_FILE}");
    let raw = fs::read_to_string(IDENTITY_FILE)
        .unwrap_or_else(|err| panic!("cannot read {IDENTITY_FILE} from the package root: {err}"));
    let value: serde_json::Value = serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("{IDENTITY_FILE} is not valid JSON: {err}"));
    assert_eq!(value.get("schema").and_then(serde_json::Value::as_u64), Some(1), "{IDENTITY_FILE}: expected schema 1");
    let identity = ReleaseIdentity {
        product_name: identity_string(&value, "product_name"),
        publisher: identity_string(&value, "publisher"),
        project_url: identity_string(&value, "project_url"),
        executable_name: identity_string(&value, "executable_name"),
        windows_platform: identity_string(&value, "windows_platform"),
        windows_arch: identity_string(&value, "windows_arch"),
        linux_platform: identity_string(&value, "linux_platform"),
        linux_arch: identity_string(&value, "linux_arch"),
        linux_archive_extension: identity_string(&value, "linux_archive_extension"),
        manifest_platform: identity_string(&value, "manifest_platform"),
        linux_manifest_platform: identity_string(&value, "linux_manifest_platform"),
    };
    validate_identity(&identity);
    identity
}

fn windows_kit_resource_compilers() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(base) = env::var(key) {
            let kits = Path::new(&base).join("Windows Kits");
            for version in ["10", "11"] {
                let bin = kits.join(version).join("bin");
                if let Ok(entries) = fs::read_dir(bin) {
                    let mut versions: Vec<PathBuf> =
                        entries.filter_map(Result::ok).map(|e| e.path()).collect();
                    versions.sort();
                    versions.reverse();
                    for dir in versions {
                        for arch in ["x64", "x86", "arm64"] {
                            let candidate = dir.join(arch).join("rc.exe");
                            if candidate.is_file() {
                                roots.push(candidate);
                            }
                        }
                    }
                }
            }
        }
    }
    roots
}

fn find_rc() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("RC_EXE") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    windows_kit_resource_compilers().into_iter().next()
}

/// Generate the VERSIONINFO script from Cargo's package environment and the shared release
/// identity so the release exe's product name and file/product version cannot drift from the
/// installer filename, PE metadata, or UI.
fn version_resource_script(out_dir: &Path, identity: &ReleaseIdentity) -> Option<PathBuf> {
    let major: u16 = env::var("CARGO_PKG_VERSION_MAJOR").ok()?.parse().ok()?;
    let minor: u16 = env::var("CARGO_PKG_VERSION_MINOR").ok()?.parse().ok()?;
    let patch: u16 = env::var("CARGO_PKG_VERSION_PATCH").ok()?.parse().ok()?;
    let short = format!("{major}.{minor}.{patch}");
    let file_version = format!("{major},{minor},{patch},0");
    let dotted = format!("{short}.0");
    let product = &identity.product_name;
    let executable = &identity.executable_name;
    let company = &identity.publisher;
    let script = format!(
        "1 VERSIONINFO\r\nFILEVERSION {file_version}\r\nPRODUCTVERSION {file_version}\r\nFILEFLAGSMASK 0x3fL\r\nFILEFLAGS 0x0L\r\nFILEOS 0x40004L\r\nFILETYPE 0x1L\r\nFILESUBTYPE 0x0L\r\nBEGIN\r\n    BLOCK \"StringFileInfo\"\r\n    BEGIN\r\n        BLOCK \"040904b0\"\r\n        BEGIN\r\n            VALUE \"CompanyName\", \"{company}\"\r\n            VALUE \"FileDescription\", \"{product}\"\r\n            VALUE \"FileVersion\", \"{dotted}\"\r\n            VALUE \"InternalName\", \"{product}\"\r\n            VALUE \"OriginalFilename\", \"{executable}\"\r\n            VALUE \"ProductName\", \"{product}\"\r\n            VALUE \"ProductVersion\", \"{short}\"\r\n        END\r\n    END\r\n    BLOCK \"VarFileInfo\"\r\n    BEGIN\r\n        VALUE \"Translation\", 0x409, 1200\r\n    END\r\nEND\r\n"
    );
    let path = out_dir.join("claude-switch-version.rc");
    fs::write(&path, script).ok()?;
    Some(path)
}

fn main() {
    println!("cargo:rerun-if-changed=resources/app.rc");
    println!("cargo:rerun-if-changed=resources/app.ico");
    println!("cargo:rerun-if-changed=resources/app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RC_EXE");
    for key in ["CARGO_PKG_VERSION", "CARGO_PKG_VERSION_MAJOR", "CARGO_PKG_VERSION_MINOR", "CARGO_PKG_VERSION_PATCH"] {
        println!("cargo:rerun-if-env-changed={key}");
    }

    // These are emitted on every target so the library's canonical installer naming and
    // manifest validator compile identically for host tests and release builds.
    let identity = load_release_identity();
    for (key, value) in [
        ("CLAUDE_SWITCH_PRODUCT_NAME", &identity.product_name),
        ("CLAUDE_SWITCH_PUBLISHER", &identity.publisher),
        ("CLAUDE_SWITCH_PROJECT_URL", &identity.project_url),
        ("CLAUDE_SWITCH_EXECUTABLE_NAME", &identity.executable_name),
        ("CLAUDE_SWITCH_WINDOWS_PLATFORM", &identity.windows_platform),
        ("CLAUDE_SWITCH_WINDOWS_ARCH", &identity.windows_arch),
        ("CLAUDE_SWITCH_LINUX_PLATFORM", &identity.linux_platform),
        ("CLAUDE_SWITCH_LINUX_ARCH", &identity.linux_arch),
        ("CLAUDE_SWITCH_LINUX_ARCHIVE_EXTENSION", &identity.linux_archive_extension),
        ("CLAUDE_SWITCH_MANIFEST_PLATFORM", &identity.manifest_platform),
        ("CLAUDE_SWITCH_LINUX_MANIFEST_PLATFORM", &identity.linux_manifest_platform),
    ] {
        println!("cargo:rustc-env={key}={value}");
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let Some(rc) = find_rc() else {
        println!("cargo:warning=未找到 rc.exe，跳过应用清单嵌入（不影响功能）");
        return;
    };
    let out_dir = match env::var("OUT_DIR") {
        Ok(v) => PathBuf::from(v),
        Err(_) => return,
    };
    let resource = out_dir.join("claude-switch.res");
    let source = Path::new("resources").join("app.rc");
    match Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg(&source)
        .status()
    {
        Ok(status) if status.success() && resource.is_file() => {
            // 只链接到可执行文件，不污染库或测试产物。
            println!("cargo:rustc-link-arg-bins={}", resource.display());
        }
        Ok(status) => {
            println!("cargo:warning=rc.exe 退出码 {status}，跳过应用清单嵌入");
        }
        Err(err) => {
            println!("cargo:warning=无法运行 rc.exe（{err}），跳过应用清单嵌入");
        }
    }

    let version_resource = out_dir.join("claude-switch-version.res");
    let Some(version_script) = version_resource_script(&out_dir, &identity) else {
        println!("cargo:warning=无法从 Cargo 包版本生成 VERSIONINFO，跳过主程序 PE 版本资源");
        return;
    };
    match Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&version_resource)
        .arg(&version_script)
        .status()
    {
        Ok(status) if status.success() && version_resource.is_file() => {
            println!("cargo:rustc-link-arg-bins={}", version_resource.display());
        }
        Ok(status) => {
            println!("cargo:warning=rc.exe 编译 VERSIONINFO 退出码 {status}，跳过主程序 PE 版本资源");
        }
        Err(err) => {
            println!("cargo:warning=无法为 VERSIONINFO 运行 rc.exe（{err}），跳过主程序 PE 版本资源");
        }
    }
}
