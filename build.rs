//! 将应用清单嵌入可执行文件，仅用于选择视觉样式、DPI 感知和 asInvoker 权限声明。
//! 若构建机没有 rc.exe，则跳过清单编译，源码仍可正常构建与运行。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

fn main() {
    println!("cargo:rerun-if-changed=resources/app.rc");
    println!("cargo:rerun-if-changed=resources/app.ico");
    println!("cargo:rerun-if-changed=resources/app.manifest");
    println!("cargo:rerun-if-env-changed=RC_EXE");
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
}
