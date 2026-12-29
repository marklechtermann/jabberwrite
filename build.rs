use std::process::Command;

fn main() {
    // Release builds (CI) use the plain Cargo version; everything else is a dev build.
    let version = env!("CARGO_PKG_VERSION");
    let full = if std::env::var_os("JABBERWRITE_RELEASE").is_some() {
        version.to_string()
    } else {
        let sha = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
        format!("{version}-dev+{sha}")
    };
    println!("cargo:rustc-env=JABBERWRITE_VERSION={full}");
    println!("cargo:rerun-if-env-changed=JABBERWRITE_RELEASE");
    // In a worktree `.git` is a file, so ask git for the reflog, which changes
    // with every commit and checkout.
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo:rerun-if-changed={log}");
    }

    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("ui/app.slint does not compile");

    #[cfg(windows)]
    windows_resources();
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !text.is_empty()).then_some(text)
}

/// Icon, version information and manifest of the `.exe`.
#[cfg(windows)]
fn windows_resources() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=packaging/windows/app.manifest");
    winresource::WindowsResource::new()
        .set_icon("icons/icon.ico")
        .set_manifest_file("packaging/windows/app.manifest")
        .set("ProductName", "Jabberwrite")
        .set("FileDescription", "Jabberwrite")
        .set("LegalCopyright", "Copyright 2026 Mark Lechtermann")
        .compile()
        .expect("cannot embed the Windows resources");
}
