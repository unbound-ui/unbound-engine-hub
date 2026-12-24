//! `unbound-engine-hub` 可执行入口。

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(feature = "gui")]
fn default_crash_dir() -> std::path::PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(not(target_os = "windows"))]
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("unbound-engine-hub").join("crashes")
}

fn main() -> ExitCode {
    #[cfg(feature = "gui")]
    let _crash_runtime = {
        let crash_dir = default_crash_dir();
        let _ = std::fs::create_dir_all(&crash_dir);
        unbound_ui::crash::CrashRuntime::builder("unbound-engine-hub", crash_dir)
            .app_version(env!("CARGO_PKG_VERSION"))
            .preset(unbound_ui::crash::CrashPreset::DesktopApp)
            .issue_url("https://github.com/unbound-ui/unbound-engine-hub/issues/new")
            .install()
    };

    unbound_engine_hub::run_from_env()
}
