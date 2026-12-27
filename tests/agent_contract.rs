//! Mechanical guards for release, installer and test-hook contracts that agents and
//! release notes rely on. These read repository metadata only; they never build, install,
//! touch the registry, or call real Claude/ClaudeSwitch data.

use claude_switch::upgrade::{
    installer_file_name, linux_archive_file_name, linux_release_asset_url, release_asset_url,
    EXECUTABLE_NAME, LINUX_ARCH_TAG, LINUX_ARCHIVE_EXTENSION, LINUX_MANIFEST_PLATFORM,
    LINUX_PLATFORM_TAG, MANIFEST_URL, PLATFORM, PRODUCT_NAME, PROJECT_URL, PUBLISHER,
    WINDOWS_ARCH_TAG, WINDOWS_PLATFORM_TAG,
};
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    std::env::var_os("CLAUDE_SWITCH_CONTRACT_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

fn repo_file(relative: &str) -> String {
    let path = repo_root().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn package_version(cargo_toml: &str) -> String {
    let mut in_package = false;
    for line in cargo_toml.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if in_package {
            if let Some(rest) = trimmed.strip_prefix("version") {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix('=') {
                    return rest.trim().trim_matches('"').to_string();
                }
            }
        }
    }
    panic!("[package] version missing from Cargo.toml");
}

fn locked_package_version(cargo_lock: &str, package: &str) -> String {
    let mut in_package = false;
    let mut name = String::new();
    for line in cargo_lock.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[[package]]";
            name.clear();
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(value) = trimmed.strip_prefix("name = ") {
            name = value.trim().trim_matches('"').to_string();
        } else if name == package {
            if let Some(value) = trimmed.strip_prefix("version = ") {
                return value.trim().trim_matches('"').to_string();
            }
        }
    }
    panic!("package {package:?} missing from Cargo.lock");
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let from = text.find(start).unwrap_or_else(|| panic!("missing {start:?}"));
    let rest = &text[from + start.len()..];
    let to = rest.find(end).unwrap_or_else(|| panic!("missing {end:?} after {start:?}"));
    &rest[..to]
}

fn release_identity() -> Value {
    serde_json::from_str(&repo_file("release-identity.json")).expect("release-identity.json must be valid JSON")
}

/// The fixed Inno artifact rule is `<product>-v<version>-<platform>-<arch>.exe`.
/// Product/platform/arch live only in release-identity.json; version lives only in
/// Cargo.toml. Every layer that builds, names, downloads or validates the installer must
/// derive the same result from those two sources.
#[test]
fn release_identity_is_the_single_source_for_installer_artifact_naming() {
    let identity = release_identity();
    assert_eq!(identity["schema"], 1);
    let product = identity["product_name"].as_str().expect("product_name string");
    let publisher = identity["publisher"].as_str().expect("publisher string");
    let project_url = identity["project_url"].as_str().expect("project_url string");
    let executable = identity["executable_name"].as_str().expect("executable_name string");
    let platform = identity["windows_platform"].as_str().expect("windows_platform string");
    let arch = identity["windows_arch"].as_str().expect("windows_arch string");
    let manifest_platform = identity["manifest_platform"].as_str().expect("manifest_platform string");
    let linux_platform = identity["linux_platform"].as_str().expect("linux_platform string");
    let linux_arch = identity["linux_arch"].as_str().expect("linux_arch string");
    let linux_archive_extension = identity["linux_archive_extension"].as_str().expect("linux_archive_extension string");
    let linux_manifest_platform = identity["linux_manifest_platform"].as_str().expect("linux_manifest_platform string");

    // Lock the official product identity and the skill's lowercase win/x64 and linux/x64 filename tags.
    assert_eq!(product, "ClaudeSwitch");
    assert_eq!(publisher, "tiny-andr");
    assert_eq!(project_url, "https://github.com/tiny-andr/claude-switch");
    assert_eq!(executable, "ClaudeSwitch.exe");
    assert_eq!((platform, arch), ("win", "x64"));
    assert_eq!(manifest_platform, "windows-x64");
    assert_eq!((linux_platform, linux_arch), ("linux", "x64"));
    assert_eq!(linux_archive_extension, "tar.gz");
    assert_eq!(linux_manifest_platform, "linux-x64");
    assert!(product.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')));
    assert!(!product.contains([' ', '_']));

    // build.rs compiles the JSON identity into the library; production and tests see the same values.
    assert_eq!(PRODUCT_NAME, product);
    assert_eq!(PUBLISHER, publisher);
    assert_eq!(PROJECT_URL, project_url);
    assert_eq!(EXECUTABLE_NAME, executable);
    assert_eq!((WINDOWS_PLATFORM_TAG, WINDOWS_ARCH_TAG), (platform, arch));
    assert_eq!((LINUX_PLATFORM_TAG, LINUX_ARCH_TAG), (linux_platform, linux_arch));
    assert_eq!(LINUX_ARCHIVE_EXTENSION, linux_archive_extension);
    assert_eq!(PLATFORM, manifest_platform);
    assert_eq!(LINUX_MANIFEST_PLATFORM, linux_manifest_platform);
    assert_eq!(MANIFEST_URL, format!("{project_url}/releases/latest/download/latest.json"));

    let version = package_version(&repo_file("Cargo.toml"));
    let expected_name = format!("{product}-v{version}-{platform}-{arch}.exe");
    let expected_url = format!("{project_url}/releases/download/v{version}/{expected_name}");
    assert_eq!(expected_name, format!("ClaudeSwitch-v{version}-win-x64.exe"));
    assert_eq!(installer_file_name(&version), expected_name);
    assert_eq!(release_asset_url(&version), expected_url);
    // The Linux CLI leaf is distributed as a real tar.gz archive with the same product/version
    // prefix, not a bare ELF and not a pretended .AppImage/.deb/renamed executable suffix.
    let expected_linux_name = format!("{product}-v{version}-{linux_platform}-{linux_arch}.{linux_archive_extension}");
    let expected_linux_url = format!("{project_url}/releases/download/v{version}/{expected_linux_name}");
    assert_eq!(expected_linux_name, format!("ClaudeSwitch-v{version}-linux-x64.tar.gz"));
    assert_eq!(linux_archive_file_name(&version), expected_linux_name);
    assert_eq!(linux_release_asset_url(&version), expected_linux_url);
    // The `v` belongs only to artifact tags and URL paths, never to numeric version metadata.
    assert!(!version.starts_with('v'));
    assert!(claude_switch::upgrade::valid_numeric_release(&version));

    // No second hand-written product/platform/arch naming template in these layers.
    let build_rs = repo_file("build.rs");
    for required in [
        "const IDENTITY_FILE: &str = \"release-identity.json\";",
        "cargo:rustc-env={key}={value}",
        "CLAUDE_SWITCH_PRODUCT_NAME", "CLAUDE_SWITCH_PUBLISHER", "CLAUDE_SWITCH_PROJECT_URL",
        "CLAUDE_SWITCH_EXECUTABLE_NAME", "CLAUDE_SWITCH_WINDOWS_PLATFORM",
        "CLAUDE_SWITCH_WINDOWS_ARCH", "CLAUDE_SWITCH_MANIFEST_PLATFORM",
        "CLAUDE_SWITCH_LINUX_PLATFORM", "CLAUDE_SWITCH_LINUX_ARCH",
        "CLAUDE_SWITCH_LINUX_ARCHIVE_EXTENSION", "CLAUDE_SWITCH_LINUX_MANIFEST_PLATFORM",
        r#"VALUE \"OriginalFilename\", \"{executable}\""#, r#"VALUE \"ProductName\", \"{product}\""#,
    ] {
        assert!(build_rs.contains(required), "build.rs lost shared-identity derivation: missing {required}");
    }
    assert!(!build_rs.contains("\"ClaudeSwitch\"") && !build_rs.contains("ClaudeSwitch.exe"), "build.rs must not hardcode the product/executable name");

    let iss = repo_file("installer/ClaudeSwitch.iss");
    // Version and every identity define are required inputs. A missing /D must stop the Inno
    // preprocessor with #error; no fallback literal may silently supply a stale version or identity.
    for define in ["AppVersion", "ProductName", "AppExeName", "PublisherName", "ProjectUrl", "WindowsPlatform", "WindowsArch"] {
        let guard = format!("#ifndef {define}\n  #error {define} is required; build with installer\\build.ps1");
        assert!(iss.contains(&guard), "Inno script must reject a missing /D{define} with #error and point at installer\\build.ps1");
    }
    assert!(!iss.contains("#define AppVersion \""), "Inno script must not hardcode a fallback AppVersion");
    assert!(!iss.contains(&format!("#define AppVersion \"{version}\"")), "Inno script must not pin the current version as a default");
    for required in [
        "AppName={#ProductName}", "AppPublisher={#PublisherName}",
        "OutputBaseFilename={#ProductName}-v{#AppVersion}-{#WindowsPlatform}-{#WindowsArch}",
        "DefaultDirName={localappdata}\\Programs\\{#ProductName}",
        "UninstallDisplayIcon={app}\\{#AppExeName}", "UninstallDisplayName={#ProductName}",
    ] {
        assert!(iss.contains(required), "Inno script must take identity from the shared defines: missing {required}");
    }
    let non_comment_iss: String = iss.lines().filter(|line| !line.trim_start().starts_with(';')).collect::<Vec<_>>().join("\n");
    assert!(!non_comment_iss.contains("ClaudeSwitch-v") && !non_comment_iss.contains("-win-x64"), "Inno directives/code must not hardcode the artifact name; only the comment may show the current example");
    assert!(!non_comment_iss.contains("{#AppName}") && !non_comment_iss.contains("{#AppPublisher}") && !non_comment_iss.contains("{#AppUrl}"), "Inno still references retired hand-written identity defines");

    let upgrade = repo_file("src/upgrade.rs");
    for required in [
        "pub const PRODUCT_NAME: &str = env!(\"CLAUDE_SWITCH_PRODUCT_NAME\");",
        "pub const WINDOWS_PLATFORM_TAG: &str = env!(\"CLAUDE_SWITCH_WINDOWS_PLATFORM\");",
        "pub const WINDOWS_ARCH_TAG: &str = env!(\"CLAUDE_SWITCH_WINDOWS_ARCH\");",
        "format!(\"{PRODUCT_NAME}-v{version}-{WINDOWS_PLATFORM_TAG}-{WINDOWS_ARCH_TAG}.exe\")",
        "valid_numeric_release(version) && name == installer_file_name(version)",
        "asset.platform != PLATFORM || !valid_asset_name(&info.version, &asset.name)",
        "pub const LINUX_PLATFORM_TAG: &str = env!(\"CLAUDE_SWITCH_LINUX_PLATFORM\");",
        "pub const LINUX_ARCH_TAG: &str = env!(\"CLAUDE_SWITCH_LINUX_ARCH\");",
        "pub const LINUX_ARCHIVE_EXTENSION: &str = env!(\"CLAUDE_SWITCH_LINUX_ARCHIVE_EXTENSION\");",
        "format!(\"{PRODUCT_NAME}-v{version}-{LINUX_PLATFORM_TAG}-{LINUX_ARCH_TAG}.{LINUX_ARCHIVE_EXTENSION}\")",
    ] {
        assert!(upgrade.contains(required), "update validator must derive and enforce the canonical installer name: missing {required}");
    }
    let production = upgrade.split("#[cfg(test)]").next().unwrap_or(&upgrade);
    assert!(!production.contains("\"ClaudeSwitch-v") && !production.contains("format!(\"ClaudeSwitch"), "production update code must not hardcode a second installer naming template");

    // The local update manifest is a generated, git-ignored build artifact. When present in
    // this working tree it must name/URL the same artifact and fingerprint the final bytes.
    let manifest_path = repo_root().join("dist").join("latest.json");
    if manifest_path.is_file() {
        let manifest: Value = serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read dist/latest.json")).expect("dist/latest.json JSON");
        assert_eq!(manifest["version"].as_str(), Some(version.as_str()), "dist/latest.json version must equal Cargo.toml without a v prefix");
        let assets = manifest["assets"].as_array().expect("latest.json assets array");
        assert_eq!(assets.len(), 2, "dist/latest.json must list exactly the final Windows installer and Linux CLI archive");
        let windows: Vec<&Value> = assets.iter()
            .filter(|asset| asset["platform"].as_str() == Some(manifest_platform)).collect();
        assert_eq!(windows.len(), 1, "dist/latest.json must contain exactly one windows-x64 asset");
        let asset = windows[0];
        assert_eq!(asset["name"].as_str(), Some(expected_name.as_str()), "dist/latest.json name must use the canonical derived artifact name");
        assert_eq!(asset["url"].as_str(), Some(expected_url.as_str()), "dist/latest.json URL must point at the same canonical artifact");
        let installer_path = repo_root().join("dist").join(&expected_name);
        if installer_path.is_file() {
            let bytes = fs::read(&installer_path).expect("read final installer for manifest contract");
            assert_eq!(asset["size"].as_u64(), Some(bytes.len() as u64), "dist/latest.json size must describe the final installer bytes");
            assert_eq!(asset["sha256"].as_str(), Some(claude_switch::upgrade::sha256_hex(&bytes).as_str()), "dist/latest.json sha256 must describe the final installer bytes");
        }
        // The Linux CLI is listed under its own platform id with the canonical .tar.gz name and
        // the fingerprint of the real archive bytes. It is informational for the release page:
        // the Windows self-updater still selects only the windows-x64 installer entry.
        let linux: Vec<&Value> = assets.iter()
            .filter(|asset| asset["platform"].as_str() == Some(linux_manifest_platform)).collect();
        assert_eq!(linux.len(), 1, "dist/latest.json must contain exactly one linux-x64 asset");
        let linux_asset = linux[0];
        assert_eq!(linux_asset["name"].as_str(), Some(expected_linux_name.as_str()), "dist/latest.json Linux name must use the canonical derived tar.gz archive name");
        assert_eq!(linux_asset["url"].as_str(), Some(expected_linux_url.as_str()), "dist/latest.json Linux URL must point at the same canonical archive");
        let archive_path = repo_root().join("dist").join(&expected_linux_name);
        assert!(archive_path.is_file(), "dist/latest.json lists the Linux archive but it is missing: {}", archive_path.display());
        let archive_bytes = fs::read(&archive_path).expect("read final Linux archive for manifest contract");
        assert_eq!(linux_asset["size"].as_u64(), Some(archive_bytes.len() as u64), "dist/latest.json Linux size must describe the final tar.gz bytes");
        assert_eq!(linux_asset["sha256"].as_str(), Some(claude_switch::upgrade::sha256_hex(&archive_bytes).as_str()), "dist/latest.json Linux sha256 must describe the final tar.gz bytes");
        // Lock the real distribution format, not merely its suffix: gzip -> USTAR -> one regular
        // file `ClaudeSwitch` with mode 0755 whose payload is an x86_64 ELF executable. A bare
        // ELF renamed with an extension, a zip or a placeholder text file cannot satisfy this.
        assert_eq!(&archive_bytes[..2], &[0x1f, 0x8b], "dist Linux archive must be real gzip data");
        let mut tar_bytes = Vec::new();
        flate2::read::GzDecoder::new(archive_bytes.as_slice()).read_to_end(&mut tar_bytes).expect("dist Linux archive must decompress as gzip");
        assert!(tar_bytes.len() >= 512, "gzip payload is too short to be a tar archive");
        let header = &tar_bytes[..512];
        let field = |range: std::ops::Range<usize>| -> &str {
            std::str::from_utf8(&header[range]).expect("ASCII tar header field").trim_end_matches('\0').trim()
        };
        assert_eq!(field(0..100), "ClaudeSwitch", "archive must contain ClaudeSwitch, the product-named Linux executable");
        assert_eq!(field(100..108), "0000755", "archive member must keep executable mode 0755 for owner/group/other");
        assert_eq!(field(257..263), "ustar", "archive must be a real USTAR tar");
        assert_eq!(&header[156..157], b"0", "archive member must be a regular file");
        let elf_size = usize::from_str_radix(field(124..136), 8).expect("octal tar member size");
        let data_end = 512 + elf_size;
        assert!(elf_size > 0 && data_end <= tar_bytes.len(), "archive member payload is truncated");
        assert!(tar_bytes.len() >= 512 + elf_size.next_multiple_of(512), "archive member payload padding is missing");
        let elf = &tar_bytes[512..data_end];
        assert_eq!(&elf[..4], b"\x7fELF", "archive payload must be an ELF executable, not text or a wrapper script");
        assert_eq!((elf[4], elf[5]), (2, 1), "payload must be little-endian ELF64");
        assert_eq!(u16::from_le_bytes([elf[18], elf[19]]), 62, "payload must be x86_64 (EM_X86_64)");
        assert!(matches!(u16::from_le_bytes([elf[16], elf[17]]), 2 | 3), "payload must be an executable ELF");
        assert_eq!(tar_bytes[data_end..].iter().filter(|b| **b != 0).count(), 0, "archive must contain only the single ELF member and zero padding");
    }
}

#[test]
fn release_version_is_consistent_across_all_metadata_sources() {
    let cargo = repo_file("Cargo.toml");
    let version = package_version(&cargo);
    assert!(!version.is_empty());
    assert_eq!(locked_package_version(&repo_file("Cargo.lock"), "claude-switch"), version);

    let manifest = repo_file("resources/app.manifest");
    assert!(
        manifest.contains(&format!("version=\"{version}.0\"")),
        "resources/app.manifest must carry the four-part package version {version}.0"
    );

    let iss = repo_file("installer/ClaudeSwitch.iss");
    assert!(
        iss.contains("#ifndef AppVersion\n  #error AppVersion is required; build with installer\\build.ps1"),
        "installer must refuse to compile without the Cargo.toml version passed by build.ps1"
    );
    assert!(
        !iss.contains("#define AppVersion"),
        "installer must not define or fall back to a hardcoded AppVersion; {version} comes only from Cargo.toml"
    );

    let cli_doc = repo_file("docs/cli.md");
    let first_line = cli_doc.lines().next().unwrap_or_default();
    assert!(
        first_line.contains(&format!("v{version}")),
        "docs/cli.md title must carry the current version {version}: {first_line}"
    );
    let build_rs = repo_file("build.rs");
    for required in [
        "1 VERSIONINFO", "CARGO_PKG_VERSION_MAJOR", "CARGO_PKG_VERSION_MINOR", "CARGO_PKG_VERSION_PATCH",
        "OriginalFilename", "release-identity.json", "CLAUDE_SWITCH_PRODUCT_NAME",
        "CLAUDE_SWITCH_PUBLISHER", "CLAUDE_SWITCH_EXECUTABLE_NAME", "CLAUDE_SWITCH_WINDOWS_PLATFORM",
        "CLAUDE_SWITCH_WINDOWS_ARCH",
    ] {
        assert!(build_rs.contains(required), "main executable VERSIONINFO/identity generation must derive from the shared sources and stay linked: missing {required}");
    }
}

#[test]
fn installer_packages_the_single_release_binary_and_readme_for_the_current_user() {
    let iss = repo_file("installer/ClaudeSwitch.iss");
    for required in [
        "AppName={#ProductName}",
        "AppPublisher={#PublisherName}",
        "DefaultDirName={localappdata}\\Programs\\{#ProductName}",
        "PrivilegesRequired=lowest",
        "UsedUserAreasWarning=no",
        "ArchitecturesAllowed=x64compatible",
        "ArchitecturesInstallIn64BitMode=x64compatible",
        "MinVersion=10.0.17763",
        "OutputDir={#OutputDir}",
        "#define OutputDir \"..\\dist\"",
        "OutputBaseFilename={#ProductName}-v{#AppVersion}-{#WindowsPlatform}-{#WindowsArch}",
        "SetupIconFile={#SetupIcon}",
        "#define SetupIcon \"..\\resources\\app.ico\"",
        "UninstallDisplayIcon={app}\\{#AppExeName}",
        "UninstallDisplayName={#ProductName}",
        "VersionInfoVersion={#AppVersion}.0",
        "VersionInfoProductVersion={#AppVersion}",
        "VersionInfoCompany={#PublisherName}",
        "VersionInfoDescription={#ProductName} Setup",
        "VersionInfoProductName={#ProductName}",
        "Compression=lzma2/max",
        "SolidCompression=yes",
        "WizardStyle=modern",
        "DisableProgramGroupPage=yes",
        "DisableWelcomePage=no",
        "AllowUNCPath=no",
        "CloseApplications=no",
        "RestartApplications=no",
    ] {
        assert!(iss.contains(required), "installer lost required setup directive: {required}");
    }
    assert!(!iss.lines().any(|line| line.trim_start().starts_with("AppMutex=")), "AppMutex must not replace the [Code] exit policies");

    let files = between(&iss, "[Files]", "[InstallDelete]");
    let sources: Vec<&str> = files
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("Source:"))
        .collect();
    assert_eq!(
        sources,
        vec![
            "Source: \"{#ReleaseFilesDir}\\{#AppExeName}\"; DestDir: \"{app}\"; Flags: ignoreversion",
            "Source: \"..\\README.md\"; DestDir: \"{app}\"; Flags: ignoreversion",
        ],
        "installer [Files] must contain exactly the single merged release exe and the English README"
    );
    for forbidden in [".pdb", "research", "tmp\\", ".zip", "src\\"] {
        assert!(
            !files.to_ascii_lowercase().contains(&forbidden.to_ascii_lowercase()),
            "installer [Files] must not package {forbidden:?}"
        );
    }

    let install_delete = between(&iss, "[InstallDelete]", "[Icons]");
    assert!(
        install_delete.contains("Type: files; Name: \"{app}\\ClaudeSwitchCli.exe\""),
        "installer must remove the retired side-by-side CLI left behind by older installs"
    );

    let icons = between(&iss, "[Icons]", "[Run]");
    let start_menu = icons
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("Name: \"{autoprograms}"))
        .expect("installer must create a Start Menu shortcut");
    assert!(!start_menu.contains("Tasks:"), "Start Menu shortcut must always be created");
    let desktop = icons
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("Name: \"{autodesktop}"))
        .expect("installer must define the optional desktop shortcut");
    assert!(desktop.contains("Tasks: desktopicon"), "desktop shortcut must stay optional");
    let tasks = between(&iss, "[Tasks]", "[Files]");
    let task_lines: Vec<&str> = tasks.lines().map(str::trim).filter(|line| line.starts_with("Name:")).collect();
    assert_eq!(task_lines.len(), 2, "task page must offer exactly the desktop shortcut and opt-in autostart");
    let desktop_task = task_lines.iter().find(|line| line.starts_with("Name: \"desktopicon\"")).expect("desktop shortcut task missing");
    assert!(desktop_task.contains("Description: \"{cm:CreateDesktopIcon}\""), "desktop task must use the localized Inno description");
    assert!(!desktop_task.contains("unchecked") && !desktop_task.contains("Flags:"), "desktop shortcut task must be checked by default: {desktop_task}");
    let autostart_task = task_lines.iter().find(|line| line.starts_with("Name: \"autostart\"")).expect("autostart task missing");
    assert!(autostart_task.contains("Description: \"{cm:AutostartTask}\""), "autostart task must use a localized description");
    assert!(autostart_task.contains("Flags: unchecked"), "autostart task must be unchecked by default: {autostart_task}");

    let registry = between(&iss, "[Registry]", "[Run]");
    let registry_lines: Vec<&str> = registry.lines().map(str::trim).filter(|line| line.starts_with("Root:")).collect();
    assert_eq!(registry_lines.len(), 1, "installer may write only the optional per-user Run value");
    let run_entry = registry_lines[0];
    for required in [
        "Root: HKCU;",
        "Subkey: \"Software\\Microsoft\\Windows\\CurrentVersion\\Run\";",
        "ValueType: string;",
        "ValueName: \"{#AutostartValueName}\";",
        "ValueData: \"\"\"{app}\\{#AppExeName}\"\" --autostart\";",
        "Tasks: autostart;",
        "Flags: uninsdeletevalue",
    ] {
        assert!(run_entry.contains(required), "Run registration missing {required:?}: {run_entry}");
    }
    assert!(!iss.contains("HKLM") && !iss.contains("HKCU64"), "installer and uninstaller must stay in the current user's registry hive");

    let run = between(&iss, "[Run]", "[Code]");
    let run_lines: Vec<&str> = run.lines().map(str::trim).filter(|line| line.starts_with("Filename:")).collect();
    assert_eq!(run_lines.len(), 2, "expected finish-page launch plus the explicit silent-upgrade relaunch only");
    let finish_launch = run_lines[0];
    for required in ["Flags: nowait postinstall skipifsilent", "Filename: \"{app}\\{#AppExeName}\"", "WorkingDir: \"{app}\""] {
        assert!(finish_launch.contains(required), "finish-page launch missing {required}: {finish_launch}");
    }
    assert!(!finish_launch.contains("unchecked"), "finish-page launch must be checked by default");
    let relaunch = run_lines[1];
    for required in ["Filename: \"{app}\\{#AppExeName}\"", "WorkingDir: \"{app}\"", "Flags: nowait;", "Check: RelaunchRequested"] {
        assert!(relaunch.contains(required), "silent-upgrade relaunch missing {required}: {relaunch}");
    }
    assert!(!relaunch.contains("postinstall") && !relaunch.contains("skipifsilent"), "relaunch must be governed only by /RELAUNCH=1");

    for key in [
        "english.AutostartTask=",
        "chinesesimplified.AutostartTask=",
    ] {
        assert!(iss.contains(key), "missing custom task message: {key}");
    }
    assert!(
        iss.contains("RegDeleteValue(HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Run', '{#AutostartValueName}')"),
        "uninstaller must remove the app's own Run registration"
    );
    assert!(
        iss.contains("RegDeleteValue(HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run', '{#AutostartValueName}')"),
        "uninstaller must remove the app's own StartupApproved record"
    );
}

#[test]
fn installer_handshake_matches_the_running_gui_contract() {
    let iss = repo_file("installer/ClaudeSwitch.iss");
    let instance = repo_file("src/instance.rs");
    assert!(instance.contains("pub const MAIN_WINDOW_CLASS: &str = \"ClaudeSwitch.Ui.Main\";"));
    assert!(instance.contains("pub const WM_EXIT_FOR_UPDATE: u32 = WM_APP + 0x72;"));
    assert!(instance.contains("const INSTANCE_MUTEX_NAME: &str = \"Local\\\\ClaudeSwitch.SingleInstance.v1\";"));
    for required in [
        "#define AppWindowClass \"ClaudeSwitch.Ui.Main\"",
        "#define AppExitMessage \"$8072\"",
        "#define AppLivenessMutex \"Local\\ClaudeSwitch.SingleInstance.v1\"",
        "WM_EXIT_FOR_UPDATE = {#AppExitMessage};",
        "FindWindowByClassName('{#AppWindowClass}')",
        "WinPostMessage(Window, WM_EXIT_FOR_UPDATE, 0, 0)",
        "CheckForMutexes('{#AppLivenessMutex}')",
    ] {
        assert!(iss.contains(required), "installer/app handshake contract missing {required:?}");
    }
    assert!(iss.contains("#define AutostartValueName \"ClaudeSwitch\""));
    let app = repo_file("src/autostart.rs");
    assert!(app.contains("pub const VALUE_NAME: &str = \"ClaudeSwitch\";"));
    assert!(app.contains("pub const LAUNCH_FLAG: &str = \"--autostart\";"));
    for legacy in ["ApiOpenProcess", "ApiWaitForSingleObject", "ApiSleep", "WaitForProcessExit", "WaitForWindowExit", "RunningAppBlocked", "ClaudeWindowClass", "ClaudeExitMessage"] {
        assert!(!iss.contains(legacy), "retired installer handshake symbol still present: {legacy}");
    }
    assert!(!iss.to_ascii_lowercase().contains("taskkill"));
    assert!(!iss.to_ascii_lowercase().contains("stop-process"));
}

#[test]
fn installer_uses_gentle_setup_exit_and_forced_uninstall_cleanup_only() {
    let iss = repo_file("installer/ClaudeSwitch.iss");
    let code = &iss[iss.find("[Code]").expect("[Code] section")..];
    let wait = between(code, "function WaitForPidToExit", "function AskAppToExit");
    let ask = between(code, "function AskAppToExit", "function IsInstalledImage");
    let terminate = between(code, "function TerminateInstalledProcesses", "function PrepareToInstall");
    let prepare = between(code, "function PrepareToInstall", "function InitializeUninstall");
    let init_uninstall = between(code, "function InitializeUninstall", "function RelaunchRequested");
    let uninstall_step = &code[code.find("procedure CurUninstallStepChanged").expect("CurUninstallStepChanged procedure")..];

    // WaitForPidToExit: only a signaled process object counts as exited. An OpenProcess failure
    // is success only for "no such process"; access denied means liveness is UNKNOWN and fails.
    for required in [
        "ProcessHandle := WinOpenProcess(PROCESS_SYNCHRONIZE, False, ProcessId);",
        "if ProcessHandle = 0 then",
        "LastError := WinGetLastError;",
        "Result := LastError = ERROR_INVALID_PARAMETER;",
        "WaitResult := WinWaitForSingleObject(ProcessHandle, TimeoutMs);",
        "WinCloseHandle(ProcessHandle);",
        "Result := WaitResult = WAIT_SIGNALED;",
    ] {
        assert!(wait.contains(required), "WaitForPidToExit lost signaled/handle-failure semantics: {required}");
    }
    assert!(!wait.contains("MsgBox") && !wait.contains("Terminate"), "waiting must not prompt or kill");
    for constant in [
        "SELF_UPDATE_WAIT_MS = 120000;",
        "INTERACTIVE_EXIT_WAIT_MS = 30000;",
        "KILL_WAIT_MS = 10000;",
        "WAIT_SIGNALED = 0;",
        "ERROR_INVALID_PARAMETER = 87;",
    ] {
        assert!(code.contains(constant), "wait/kill timeout or status constant changed: {constant}");
    }

    // AskAppToExit: private WM_APP message to the anchor window + lifecycle-mutex probe for a
    // windowless but live instance; wait for the process object, never force-kill.
    for required in [
        "Window := FindWindowByClassName('{#AppWindowClass}');",
        "Result := not CheckForMutexes('{#AppLivenessMutex}');",
        "WinThreadProcessId(Window, ProcessId);",
        "if not WinPostMessage(Window, WM_EXIT_FOR_UPDATE, 0, 0) then",
        "Result := WaitForPidToExit(ProcessId, TimeoutMs);",
    ] {
        assert!(ask.contains(required), "AskAppToExit lost graceful handshake step: {required}");
    }
    assert!(ask.matches("Result := not CheckForMutexes('{#AppLivenessMutex}');").count() >= 2, "both no-window and vanished-window paths must refuse to guess from a live mutex");
    assert!(!ask.to_ascii_lowercase().contains("terminate"), "AskAppToExit must never force-kill");
    assert!(!ask.contains("taskkill") && !ask.contains("Stop-Process"));

    // Setup: /WAITPID waits for the exiting updater process; manual install/upgrade uses the
    // graceful message handshake. Timeout aborts before files are touched, never escalates.
    for required in [
        "LauncherPid := StrToIntDef(ExpandConstant('{param:WAITPID|}'), 0);",
        "if not WaitForPidToExit(LauncherPid, SELF_UPDATE_WAIT_MS) then",
        "Result := CustomMessage('WaitForExitFailed');",
        "if not AskAppToExit(INTERACTIVE_EXIT_WAIT_MS) then",
        "Result := CustomMessage('AppMustExit');",
    ] {
        assert!(prepare.contains(required), "PrepareToInstall lost expected handshake/failure branch: {required}");
    }
    let prepare_lower = prepare.to_ascii_lowercase();
    for forbidden in ["terminateprocess", "winterminateprocess", "taskkill", "stop-process", "terminateinstalledprocesses", "regdeletevalue", "msgbox"] {
        assert!(!prepare_lower.contains(forbidden), "PrepareToInstall must stay gentle and silent on abort; found {forbidden}");
    }
    assert_eq!(iss.matches("WinTerminateProcess(ProcessHandle, 1);").count(), 1, "there must be exactly one termination call site");
    let terminate_call = code.find("WinTerminateProcess(ProcessHandle, 1);").unwrap();
    assert!(terminate_call > code.find("function TerminateInstalledProcesses").unwrap() && terminate_call < code.find("function PrepareToInstall").unwrap(), "only uninstall cleanup may terminate processes");

    // Uninstaller: InitializeUninstall only returns True. After confirmation, enumerate every
    // process, match full images under {app}, TerminateProcess each, wait for signaled, and
    // refuse to continue if any target could not be stopped.
    for required in [
        "Result := True;",
    ] {
        assert!(init_uninstall.contains(required), "InitializeUninstall lost its unconditional True result");
    }
    for forbidden in ["msgbox", "findwindow", "postmessage", "askapptoexit", "terminate", "raiseexception", "regdelete", "checkformutexes", "sleep"] {
        assert!(!init_uninstall.to_ascii_lowercase().contains(forbidden), "InitializeUninstall must not clean up, prompt, wait or kill before confirmation; found {forbidden}");
    }
    for required in [
        "Snapshot := WinCreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);",
        "if Snapshot = INVALID_HANDLE_VALUE then",
        "Result := False;",
        "if (Entry.th32ProcessID <> 0) and (Entry.th32ProcessID <> CurrentPid) then",
        "ProcessHandle := WinOpenProcess(PROCESS_TERMINATE or PROCESS_SYNCHRONIZE or PROCESS_QUERY_LIMITED_INFORMATION, False, Entry.th32ProcessID);",
        "if WinQueryFullProcessImageName(ProcessHandle, 0, ImagePath, ImageSize) then",
        "if (Copy(FileName, 1, 5) <> 'unins') and IsInstalledImage(ImagePath) then",
        "WinTerminateProcess(ProcessHandle, 1);",
        "WaitResult := WinWaitForSingleObject(ProcessHandle, KILL_WAIT_MS);",
        "if WaitResult <> WAIT_SIGNALED then",
        "until not WinProcess32Next(Snapshot, Entry);",
        "WinCloseHandle(Snapshot);",
    ] {
        assert!(terminate.contains(required), "TerminateInstalledProcesses lost required enumeration/kill/wait/failure handling: {required}");
    }
    assert!(terminate.matches("Result := False;").count() >= 4, "snapshot, image query, open, and wait failures must each refuse a partial uninstall");
    assert!(!terminate.contains("WinPostMessage") && !terminate.contains("AskAppToExit") && !terminate.contains("MsgBox"), "uninstall termination must not ask the app or the user for permission");
    assert!(!terminate.contains("Sleep("), "kill cleanup must wait on process handles, not sleep");
    assert!(!iss.contains("taskkill") && !iss.contains("Stop-Process"), "the installer must not use shell process-name killers");

    let kill_check = uninstall_step.find("if not TerminateInstalledProcesses then").expect("uninstall kill guard");
    let abort = uninstall_step.find("RaiseException(CustomMessage('UninstallKillFailed'));").expect("uninstall abort on failed kill");
    let run_delete = uninstall_step.find("RegDeleteValue(HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Run', '{#AutostartValueName}');").expect("uninstall Run cleanup");
    let approved_delete = uninstall_step.find("RegDeleteValue(HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run', '{#AutostartValueName}');").expect("uninstall StartupApproved cleanup");
    assert!(uninstall_step.contains("if UninstallStep = usUninstall then"));
    assert!(kill_check < abort && abort < run_delete && run_delete < approved_delete, "uninstall must terminate/verify before removing registrations, then clear Run and StartupApproved");
    for required in [
        "ERROR_INVALID_PARAMETER = 87;",
    ] {
        assert!(code.contains(required));
    }
}

#[test]
fn installer_languages_and_custom_messages_cover_every_listed_locale() {
    let iss = repo_file("installer/ClaudeSwitch.iss");
    let languages = between(&iss, "[Languages]", "[CustomMessages]");
    let listed: Vec<String> = languages
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("Name:"))
        .map(|line| line.split('"').nth(1).expect("quoted language name").to_string())
        .collect();
    assert_eq!(listed, vec!["english".to_string(), "chinesesimplified".to_string()], "installer languages must match the app's complete English and Simplified Chinese locales");
    let messages = between(&iss, "[CustomMessages]", "[Tasks]");
    for lang in &listed {
        for key in ["AutostartTask", "WaitForExitFailed", "AppMustExit", "UninstallKillFailed"] {
            let prefix = format!("{lang}.{key}=");
            let value = messages.lines().map(str::trim).find_map(|line| line.strip_prefix(&prefix)).unwrap_or_else(|| panic!("missing {prefix} in [CustomMessages]"));
            assert!(!value.trim().is_empty(), "{prefix} must not be empty");
            assert!(!value.contains("AcmeApp") && !value.contains("example.com"), "{prefix} must not retain template placeholders");
        }
    }
    // Every runtime CustomMessage('...') lookup must exist for every listed language.
    let mut rest = iss.as_str();
    let mut referenced = Vec::new();
    while let Some(start) = rest.find("CustomMessage('") {
        let after = &rest[start + "CustomMessage('".len()..];
        let end = after.find("')").expect("closed CustomMessage key");
        referenced.push(after[..end].to_string());
        rest = &after[end + 2..];
    }
    assert!(referenced.iter().any(|k| k == "UninstallKillFailed"));
    assert!(referenced.iter().any(|k| k == "AppMustExit"));
    for key in referenced {
        for lang in &listed {
            let prefix = format!("{lang}.{key}=");
            assert!(messages.lines().map(str::trim).any(|line| line.starts_with(&prefix)), "CustomMessage({key:?}) lacks {lang} text");
        }
    }
    assert!(!iss.contains("RunningAppBlocked") && !iss.contains("WaitForExitTimedOut"), "retired installer-only error keys must not linger");
}

#[test]
fn autostart_is_opt_in_only_the_installer_task_and_explicit_settings_toggle_write_run() {
    let ui = repo_file("src/ui.rs");
    let init = between(&ui, "fn init_autostart(&mut self) {", "/// 从注册表重新读取");
    assert!(!init.contains("enable_current(") && !init.contains("write_run") && !init.contains("enable_command"), "GUI startup must never create a Run entry: {init}");
    let toggle = between(&ui, "fn on_autostart_clicked(&mut self) {", "/// Bring the main window back");
    assert!(toggle.contains("autostart::enable_current()"), "the explicit Settings toggle must still enable autostart");
    let decision = between(&ui, "fn startup_registration_action(", "/// Whether this GUI launch should begin hidden");
    assert!(decision.contains("StartupRegistrationAction::KeepRegistryState"), "existing registry state must be preserved");
    assert!(!ui.contains("DefaultAutostart::Enable"), "retired first-run autostart enable branch must stay gone");
}

#[test]
fn release_script_builds_locked_binaries_before_compiling_and_hashing_the_installer() {
    let script = repo_file("installer/build.ps1");
    let line = |pred: &dyn Fn(&str) -> bool| script.lines().position(|l| pred(l.trim())).expect("required command step missing from build.ps1");
    let build = line(&|l| l == "cargo build --release --locked");
    let iscc = line(&|l| l.starts_with("& $Iscc \"/DAppVersion=$version\""));
    let hash = line(&|l| l.starts_with("$hash = (Get-FileHash"));
    assert!(build < iscc && iscc < hash, "build.ps1 must build, package, then hash");
    assert!(!script.contains("Compress-Archive"), "portable zip packaging must stay retired");
    for required in [
        "$identityPath = Join-Path $root 'release-identity.json'",
        "\"/DAppVersion=$version\"",
        "$productName = [string]$identity.product_name",
        "$windowsPlatform = [string]$identity.windows_platform",
        "$windowsArch = [string]$identity.windows_arch",
        "\"/DProductName=$productName\"",
        "\"/DAppExeName=$executableName\"",
        "\"/DPublisherName=$publisherName\"",
        "\"/DProjectUrl=$projectUrl\"",
        "\"/DWindowsPlatform=$windowsPlatform\"",
        "\"/DWindowsArch=$windowsArch\"",
    ] {
        assert!(script.contains(required), "build.ps1 must read release-identity.json and forward its validated values to ISCC: missing {required}");
    }
    assert!(
        script.lines().any(|l| l.trim() == "$name = \"$productName-v$version-$windowsPlatform-$windowsArch.exe\""),
        "installer artifact name must be derived from the shared identity and Cargo.toml version, never hardcoded"
    );
    assert!(script.contains("target\\release\\$executableName"), "release executable path must come from the identity's executable_name");
    assert!(!script.contains("ClaudeSwitch-v$version"), "build.ps1 must not keep a second hand-written product naming template");
    // Version is read from [package], checked before use, and the release exe must be freshly
    // produced and explicitly present before ISCC is invoked; the output includes all audit fields.
    assert!(script.contains("[package]"), "build.ps1 must scope version extraction to [package]");
    let strict = r#"if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$')"#;
    let strict_line = script.lines().position(|l| l.trim().starts_with(strict)).expect("strict canonical numeric x.y.z validation missing");
    let build2 = line(&|l| l == "cargo build --release --locked");
    let release_check = script.lines().position(|l| l.contains("if (-not (Test-Path -LiteralPath $releaseExe -PathType Leaf))")).expect("post-build release executable existence check missing");
    let release_nonempty = script.lines().position(|l| l.trim() == "if ($builtExe.Length -le 0) { throw \"release executable is empty: $releaseExe\" }").expect("post-build release executable non-empty check missing");
    assert!(strict_line < build2 && build2 < release_check && release_check < release_nonempty && release_nonempty < iscc, "version validation and locked build plus explicit release exe existence/non-empty checks must precede packaging");
    assert!(script.contains("if ($file.LastWriteTimeUtc -lt $compileStarted.AddSeconds(-1))"), "installer must be proven to come from this compilation");
    for field in ["Version  = $version", "Path     = $file.FullName", "Size     = $file.Length", "SHA256   = $hash", "Modified = $file.LastWriteTime"] {
        assert!(script.contains(field), "build output missing {field}");
    }
    for placeholder in ["AcmeApp", "example.com", "00000000-0000-4000-8000-000000000000"] {
        assert!(!repo_file("installer/ClaudeSwitch.iss").contains(placeholder), "installer still has placeholder {placeholder}");
    }
}

#[test]
fn linux_packager_rebuilds_the_locked_musl_target_and_writes_a_real_tar_gz() {
    let script = repo_file("installer/build-linux.ps1");
    for required in [
        "#requires -Version 7",
        r#"$versionMatch = [regex]::Match($packageBlock.Value, '(?m)^version\s*=\s*"([^"]+)"\s*(?:#.*)?$')"#,
        r#"if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$')"#,
        "$identityPath = Join-Path $root 'release-identity.json'",
        "$productName = [string]$identity.product_name",
        "$linuxPlatform = [string]$identity.linux_platform",
        "$linuxArch = [string]$identity.linux_arch",
        "$linuxArchiveExtension = [string]$identity.linux_archive_extension",
        "$linuxManifestPlatform = [string]$identity.linux_manifest_platform",
        "if ($linuxArchiveExtension -cne 'tar.gz')",
        "$target = 'x86_64-unknown-linux-musl'",
        "& cargo zigbuild --release --locked --offline --target $target",
        "& cargo build --release --locked --offline --target $target",
        "$name = \"$productName-v$version-$linuxPlatform-$linuxArch.$linuxArchiveExtension\"",
        "[System.Formats.Tar.TarWriter]::new($gzip, [System.Formats.Tar.TarEntryFormat]::Ustar, $true)",
        "[System.Formats.Tar.UstarTarEntry]::new([System.Formats.Tar.TarEntryType]::RegularFile, $productName)",
        "$entry.Mode = [System.IO.UnixFileMode]$execMode",
        "$entry.Uid = 0",
        "$entry.Gid = 0",
        "$hash = (Get-FileHash -LiteralPath $finalArchive -Algorithm SHA256).Hash.ToLowerInvariant()",
        "Path          = $file.FullName",
        "Size          = $file.Length",
        "SHA256        = $hash",
        "Modified      = $file.LastWriteTime",
    ] {
        assert!(script.contains(required), "Linux packager lost a required build/archive/audit step: missing {required}");
    }
    // The name is derived once from the shared identity and Cargo.toml version; the wrapper
    // format and its executable mode are written explicitly instead of being guessed by a rename.
    assert!(!script.contains("ClaudeSwitch-v$version") && !script.contains("$name = \"ClaudeSwitch"), "build-linux.ps1 must not hardcode a second artifact naming template");
    assert!(!script.contains("Compress-Archive") && !script.contains(".AppImage") && !script.contains(".deb"), "Linux packager must write the real tar.gz format only");
    assert!(script.contains("Get-Command cargo-zigbuild"), "Windows host guidance must locate cargo-zigbuild explicitly");
    assert!(script.contains("-ZigPath"), "script must document and accept the official zig compiler path");
    assert!(!script.contains(".exe\""), "Linux artifact naming must never append a Windows executable suffix");
}

#[test]
fn test_hooks_feature_is_opt_in_and_empty() {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .current_dir(repo_root())
        .output()
        .expect("run cargo metadata");
    assert!(output.status.success(), "cargo metadata failed: {}", String::from_utf8_lossy(&output.stderr));
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("cargo metadata JSON");
    let package = metadata["packages"]
        .as_array()
        .and_then(|packages| packages.iter().find(|p| p["name"] == "claude-switch"))
        .expect("claude-switch package in metadata");
    let features = package["features"].as_object().expect("package features map");
    assert_eq!(
        features.get("default").and_then(Value::as_array).map(Vec::len),
        Some(0),
        "default feature set must stay empty so release binaries never include test hooks"
    );
    assert_eq!(
        features.get("test-hooks").and_then(Value::as_array).map(Vec::len),
        Some(0),
        "test-hooks feature must not pull in dependencies or other features"
    );
    assert_eq!(
        features.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["default", "test-hooks"],
        "unexpected Cargo feature added; review test-hook isolation before changing this contract"
    );
    assert!(repo_file("Cargo.toml").contains("test-hooks = []"));
}

#[test]
fn separate_cli_binary_target_is_retired_and_user_docs_point_at_the_main_exe() {
    let cargo = repo_file("Cargo.toml");
    assert_eq!(cargo.matches("[[bin]]").count(), 1, "only the ClaudeSwitch executable target may be built");
    assert!(!cargo.contains("ClaudeSwitchCli"), "Cargo.toml must not define or mention the retired CLI binary target");
    assert!(
        !repo_root().join("src/bin/ClaudeSwitchCli.rs").exists(),
        "the separate CLI entrypoint must stay deleted; CLI behavior lives in the library and is dispatched by src/main.rs"
    );
    let main = repo_file("src/main.rs");
    assert!(main.contains("claude_switch::cli::run(args)"), "main exe must hand CLI arguments to the shared console entry");
    assert!(main.contains("claude_switch::cli::args_launch_gui(&args)"), "main exe must keep GUI launch detection in the testable CLI module");
    for doc in ["README.md", "README.zh-CN.md", "docs/cli.md"] {
        let text = repo_file(doc);
        assert!(!text.contains("ClaudeSwitchCli"), "{doc} still tells users to run or install the retired ClaudeSwitchCli binary");
    }
}

#[test]
fn codegraph_index_and_release_artifacts_are_ignored_by_git() {
    let ignore = repo_file(".gitignore");
    assert!(
        ignore.lines().any(|line| matches!(line.trim(), "/.codegraph/" | ".codegraph/")),
        ".codegraph/ must be listed in .gitignore so local index files never enter commits"
    );
    assert!(ignore.lines().any(|line| line.trim() == "/dist/"), "compiled installers and manifests in dist/ must be ignored by the repository itself");
}
