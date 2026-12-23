//! Mechanical guards for release, installer and test-hook contracts that agents and
//! release notes rely on. These read repository metadata only; they never build, install,
//! touch the registry, or call real Claude/ClaudeSwitch data.

use serde_json::Value;
use std::fs;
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
        iss.contains(&format!("#define AppVersion \"{version}\"")),
        "installer default AppVersion must match Cargo.toml ({version})"
    );

    let cli_doc = repo_file("docs/cli.md");
    let first_line = cli_doc.lines().next().unwrap_or_default();
    assert!(
        first_line.contains(&format!("v{version}")),
        "docs/cli.md title must carry the current version {version}: {first_line}"
    );
}

#[test]
fn installer_packages_the_single_release_binary_and_readme_for_the_current_user() {
    let iss = repo_file("installer/ClaudeSwitch.iss");
    for required in [
        "DefaultDirName={localappdata}\\Programs\\{#AppName}",
        "PrivilegesRequired=lowest",
        "OutputDir=..\\dist",
        "OutputBaseFilename=ClaudeSwitch-v{#AppVersion}-win-x64",
        "DisableProgramGroupPage=yes",
        "AllowUNCPath=no",
        "CloseApplications=no",
        "RestartApplications=no",
    ] {
        assert!(iss.contains(required), "installer lost required setup directive: {required}");
    }

    let files = between(&iss, "[Files]", "[InstallDelete]");
    let sources: Vec<&str> = files
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("Source:"))
        .collect();
    assert_eq!(
        sources,
        vec![
            "Source: \"..\\target\\release\\ClaudeSwitch.exe\"; DestDir: \"{app}\"; Flags: ignoreversion",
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
    assert!(tasks.contains("Name: \"desktopicon\""), "desktop shortcut task missing");
    assert!(tasks.contains("Flags: unchecked"), "desktop shortcut must be opt-in");

    assert!(
        iss.contains("RegDeleteValue(HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Run', 'ClaudeSwitch')"),
        "uninstaller must remove the app's own Run registration"
    );
    assert!(
        iss.contains("RegDeleteValue(HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run', 'ClaudeSwitch')"),
        "uninstaller must remove the app's own StartupApproved record"
    );
}

#[test]
fn installer_handshake_matches_the_running_gui_contract() {
    let iss = repo_file("installer/ClaudeSwitch.iss");
    let instance = repo_file("src/instance.rs");
    assert!(instance.contains("pub const MAIN_WINDOW_CLASS: &str = \"ClaudeSwitch.Ui.Main\";"));
    assert!(instance.contains("pub const WM_EXIT_FOR_UPDATE: u32 = WM_APP + 0x72;"));
    assert!(iss.contains("ClaudeWindowClass = 'ClaudeSwitch.Ui.Main';"));
    assert!(iss.contains("WM_EXIT_FOR_UPDATE = $8072;"));
    assert!(iss.contains("ApiPostMessageW(Hwnd, WM_EXIT_FOR_UPDATE, 0, 0);"));
    assert!(!iss.to_ascii_lowercase().contains("taskkill"));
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
    assert!(
        script.lines().any(|l| l.trim() == "$name = \"ClaudeSwitch-v$version-win-x64.exe\""),
        "installer artifact name must follow Cargo.toml version"
    );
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
fn codegraph_index_is_ignored_by_git() {
    let ignore = repo_file(".gitignore");
    assert!(
        ignore.lines().any(|line| matches!(line.trim(), "/.codegraph/" | ".codegraph/")),
        ".codegraph/ must be listed in .gitignore so local index files never enter commits"
    );
}
