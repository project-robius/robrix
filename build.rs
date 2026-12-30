fn main() {
    // Detect packaging builds: `cargo packager` sets the `CARGO_PACKAGER_FORMAT` env var.
    // Our Android release builds use `cargo makepad` instead, so they set `ROBRIX_PACKAGING_BUILD`.
    println!("cargo::rustc-check-cfg=cfg(packaging_build)");
    println!("cargo:rerun-if-env-changed=ROBRIX_PACKAGING_BUILD");
    let mut is_packaging_build = std::env::var_os("ROBRIX_PACKAGING_BUILD").is_some();
    // `build-macos-dmg.sh` sets that too, since `CARGO_PACKAGER_FORMAT` changes from "app" to "dmg" partway through,
    // and cargo would rebuild Robrix for that if we looked at it.
    if !is_packaging_build {
        println!("cargo:rerun-if-env-changed=CARGO_PACKAGER_FORMAT");
        is_packaging_build = std::env::var_os("CARGO_PACKAGER_FORMAT").is_some();
    }
    if is_packaging_build {
        println!("cargo:rustc-cfg=packaging_build");
    }

    // Note: `#[cfg(windows)]` checks the *host* OS, not the *target*.
    // We must check the target env at runtime to avoid running this
    // when cross-compiling (e.g., building for Android on a Windows CI runner).
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    // On macOS, we can run Robrix as an ad-hoc codesigned app,
    // which allows certain system features to work (speech recognition, location, etc).
    // See also the `.cargo/config.toml` file that overrides what `cargo run` does.
    if target_os == "macos" {
        let plist = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("packaging/macos/Info.plist");
        println!("cargo:rerun-if-changed=packaging/macos/Info.plist");
        // Cargo can reuse these linker arguments across checkouts sharing a target
        // directory. Keep the embedded plist there, so a removed checkout cannot
        // leave incremental links pointing at a missing source file.
        let embedded_plist = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap())
            .join("Info.plist");
        std::fs::copy(&plist, &embedded_plist)
            .expect("Failed to copy macOS Info.plist into the build output directory");
        println!("cargo:rustc-link-arg-bin=robrix=-Wl,-sectcreate,__TEXT,__info_plist,{}", embedded_plist.display());
    }

    if target_os == "windows" {
        #[cfg(windows)]
        {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("resources/icon.ico");
            // Explicit VERSIONINFO fields. Without these, Windows shows
            // "Unknown publisher" in the UAC/SmartScreen install prompt
            // (CompanyName/LegalCopyright are empty by default), and the
            // ProductName/FileDescription fall back to the lowercase crate
            // name "robrix" instead of the product name.
            res.set("CompanyName", "GOSIM Foundation");
            res.set("ProductName", "Robrix");
            res.set("FileDescription", "Robrix - Matrix chat client");
            res.set("LegalCopyright", "Copyright - 2023-2026 Project Robius");
            res.compile().expect("Failed to compile Windows resources");
        }
    }

    // Get version info about Robrix, the matrix SDK, and testflight.
    println!("cargo:rerun-if-changed=Cargo.lock");
    let (sdk_version, sdk_git_rev, sdk_url) = read_matrix_sdk_info();
    println!("cargo:rustc-env=MATRIX_SDK_VERSION={sdk_version}");
    println!("cargo:rustc-env=MATRIX_SDK_GIT_REV={sdk_git_rev}");
    println!("cargo:rustc-env=MATRIX_SDK_URL={sdk_url}");

    let (robrix_git_rev, robrix_url) = read_robrix_git_info();
    println!("cargo:rustc-env=ROBRIX_GIT_COMMIT_HASH={robrix_git_rev}");
    println!("cargo:rustc-env=ROBRIX_GIT_COMMIT_URL={robrix_url}");

    println!("cargo:rerun-if-env-changed=TESTFLIGHT_BUILD_NUMBER");
    let testflight_build = std::env::var("TESTFLIGHT_BUILD_NUMBER").unwrap_or_default();
    println!("cargo:rustc-env=TESTFLIGHT_BUILD_NUMBER={testflight_build}");
}

/// Returns Robrix's own current git commit info as a commit hash and a permalink.
fn read_robrix_git_info() -> (String, String) {
    // Tell cargo to re-run when HEAD changes, which git logs in this file. We don't use `.git/HEAD`
    // and the branch's file, because one of them often doesn't exist (e.g., in a git worktree),
    // and then cargo would rebuild Robrix every time.
    if let Some(head_log) = run_git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo:rerun-if-changed={head_log}");
    }

    let Some(full_sha) = run_git(&["rev-parse", "HEAD"]).filter(|sha| sha.len() >= 8) else {
        return (String::new(), String::new());
    };
    let short_rev: String = full_sha.chars().take(8).collect();
    let url = format!("https://github.com/project-robius/robrix/tree/{full_sha}");
    (short_rev, url)
}

/// Runs git and returns what it printed, or `None` if it failed.
fn run_git(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git").args(args).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Parses Cargo.lock to find the resolved version of `matrix-sdk`.
///
/// Returns `(version, short_git_rev, url)`.
fn read_matrix_sdk_info() -> (String, String, String) {
    let Ok(lockfile_text) = std::fs::read_to_string("Cargo.lock") else {
        return (String::new(), String::new(), String::new());
    };
    let Ok(lockfile) = toml::from_str::<toml::Value>(&lockfile_text) else {
        return (String::new(), String::new(), String::new());
    };

    let Some(pkg) = lockfile
        .get("package")
        .and_then(|p| p.as_array())
        .and_then(|pkgs| {
            pkgs.iter().find(|p| {
                p.get("name").and_then(|n| n.as_str()) == Some("matrix-sdk")
            })
        })
    else {
        return (String::new(), String::new(), String::new());
    };

    let version = pkg
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let source = pkg.get("source").and_then(|s| s.as_str()).unwrap_or("");

    // Git sources look like `git+<repo-url>?<query>#<full-commit>`.
    // The repo URL is the prefix before `?` or `#`; the commit is after `#`.
    let (git_rev, url) = if let Some(rest) = source.strip_prefix("git+") {
        let (left, full_commit) = rest.rsplit_once('#').unwrap_or((rest, ""));
        let base = left.split_once('?').map_or(left, |(b, _)| b);
        let short_rev: String = full_commit.chars().take(8).collect();
        let url = if full_commit.is_empty() {
            base.to_string()
        } else {
            format!("{base}/tree/{full_commit}")
        };
        (short_rev, url)
    } else if !version.is_empty() {
        // Registry/path/other sources: fall back to the crates.io URL.
        (String::new(), format!("https://crates.io/crates/matrix-sdk/{version}"))
    } else {
        (String::new(), String::new())
    };

    (version, git_rev, url)
}
