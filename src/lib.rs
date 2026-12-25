//! `unbound-engine-hub` —— 基于 `unbound-ui` 的独立完整游戏启动器与双轨增量更新引擎。
//!
//! 职责边界：
//! - 启动器自身拥有独立的 Windows 安装包与自更新轨道（`unbound-updater-helper.exe`），不包含任何游戏文件；
//! - 游戏由启动器在线下载并隔离安装到 `%LOCALAPPDATA%\Unbound\Games\<app_id>`，支持增量更新、校验修复、卸载与启动；
//! - 集成 `unbound-ui` 标准侧边栏导航（`NavigationViewDesc`）、框架内置设置系统（`SettingsSystemBuilder`）与系统托盘后台定时轮询通知；
//! - 同时保留 `--check-only`、`--apply-headless`、`--no-launch`、`--offline`、`--config` 等 CLI 能力供自动化 E2E 与脚本使用。

pub mod catalog;
pub mod config;
pub mod runner;
#[cfg(feature = "gui")]
pub mod settings;
#[cfg(feature = "gui")]
pub mod tray;
#[cfg(feature = "gui")]
pub mod ui;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use config::LauncherConfig;
use runner::{
    CheckOnlyReport, FastCheckOutcome, LAUNCHER_VERSION, detect_current_game_version,
    download_and_apply_game_update, download_and_handoff_launcher_update, fast_check_game_update,
    launch_game, summarize_progress,
};

/// CLI 启动参数。
#[derive(Debug, Default)]
pub struct CliArgs {
    pub show_version: bool,
    pub config_path: Option<PathBuf>,
    pub offline: bool,
    pub check_only: bool,
    pub apply_headless: bool,
    pub no_launch: bool,
    pub minimized: bool,
}

impl CliArgs {
    /// 解析命令行参数。
    pub fn parse_from_env() -> Result<Self, String> {
        let mut args = std::env::args().skip(1);
        let mut out = Self::default();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "-V" | "--version" => out.show_version = true,
                "--offline" | "--no-update-check" => out.offline = true,
                "--check-only" => out.check_only = true,
                "--apply-headless" => out.apply_headless = true,
                "--no-launch" => out.no_launch = true,
                "--minimized" => out.minimized = true,
                "--config" => {
                    let val = args
                        .next()
                        .ok_or_else(|| "`--config` requires a file path".to_owned())?;
                    out.config_path = Some(PathBuf::from(val));
                }
                other => return Err(format!("unknown argument: {other}")),
            }
        }
        Ok(out)
    }
}

/// 启动器统一执行入口。
pub fn run_from_env() -> ExitCode {
    let cli = match CliArgs::parse_from_env() {
        Ok(cli) => cli,
        Err(err) => {
            eprintln!("unbound-engine-hub: {err}");
            return ExitCode::from(2);
        }
    };
    if cli.show_version {
        println!("unbound-engine-hub {LAUNCHER_VERSION}");
        return ExitCode::SUCCESS;
    }

    let current_exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => {
            eprintln!("unbound-engine-hub: failed to locate current executable: {err}");
            return ExitCode::FAILURE;
        }
    };
    let exe_dir = current_exe
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let (config_path, explicit_config) = match cli.config_path {
        Some(ref path) => (path.clone(), true),
        None => (exe_dir.join("launcher.toml"), false),
    };
    let install_dir = config_path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or(exe_dir);

    let config = if explicit_config {
        match LauncherConfig::from_file(&config_path) {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("unbound-engine-hub: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        match LauncherConfig::from_file_or_default(&config_path) {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("unbound-engine-hub: {err}");
                return ExitCode::FAILURE;
            }
        }
    };

    // 无头检查 / 无头安装更新 / 不拉起模式走纯 CLI 路径（供 E2E 与自动化脚本调用）。
    if cli.check_only || cli.apply_headless || cli.no_launch {
        return run_headless_cli(&cli, &install_dir, &current_exe, &config);
    }

    #[cfg(feature = "gui")]
    {
        let opts = ui::LauncherWindowOptions {
            launcher_dir: install_dir,
            current_exe,
            config,
            offline: cli.offline,
            start_minimized: cli.minimized,
        };
        match ui::run_launcher_window(opts) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("unbound-engine-hub: {err}");
                ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(feature = "gui"))]
    {
        run_headless_cli(&cli, &install_dir, &current_exe, &config)
    }
}

fn run_headless_cli(
    cli: &CliArgs,
    install_dir: &std::path::Path,
    current_exe: &std::path::Path,
    config: &LauncherConfig,
) -> ExitCode {
    let current_game_version = detect_current_game_version(install_dir, config);
    let outcome = fast_check_game_update(install_dir, config, cli.offline);

    if cli.check_only {
        let report = match &outcome {
            FastCheckOutcome::Skipped => CheckOnlyReport {
                launcher_version: LAUNCHER_VERSION.to_owned(),
                current_game_version,
                status: "skipped".to_owned(),
                target_game_version: None,
                min_launcher_version: None,
                download_bytes: None,
                release_notes: None,
                detail: None,
            },
            FastCheckOutcome::UpToDate { current_version } => CheckOnlyReport {
                launcher_version: LAUNCHER_VERSION.to_owned(),
                current_game_version: current_version.clone(),
                status: "up_to_date".to_owned(),
                target_game_version: Some(current_version.clone()),
                min_launcher_version: None,
                download_bytes: Some(0),
                release_notes: None,
                detail: None,
            },
            FastCheckOutcome::TimedOutOrOffline { reason } => CheckOnlyReport {
                launcher_version: LAUNCHER_VERSION.to_owned(),
                current_game_version,
                status: "offline_or_timeout".to_owned(),
                target_game_version: None,
                min_launcher_version: None,
                download_bytes: None,
                release_notes: None,
                detail: Some(reason.clone()),
            },
            FastCheckOutcome::LauncherUpdateRequired {
                required_launcher_version,
                game_summary,
                ..
            } => CheckOnlyReport {
                launcher_version: LAUNCHER_VERSION.to_owned(),
                current_game_version,
                status: "launcher_update_required".to_owned(),
                target_game_version: Some(game_summary.target_version.clone()),
                min_launcher_version: Some(required_launcher_version.clone()),
                download_bytes: Some(game_summary.delta.download_bytes),
                release_notes: game_summary.release_notes.clone(),
                detail: None,
            },
            FastCheckOutcome::GameUpdateAvailable { summary, .. } => CheckOnlyReport {
                launcher_version: LAUNCHER_VERSION.to_owned(),
                current_game_version,
                status: "game_update_available".to_owned(),
                target_game_version: Some(summary.target_version.clone()),
                min_launcher_version: summary.min_launcher_version.clone(),
                download_bytes: Some(summary.delta.download_bytes),
                release_notes: summary.release_notes.clone(),
                detail: None,
            },
        };
        if let Ok(json) = serde_json::to_string_pretty(&report) {
            println!("{json}");
        }
        return ExitCode::SUCCESS;
    }

    match outcome {
        FastCheckOutcome::Skipped
        | FastCheckOutcome::UpToDate { .. }
        | FastCheckOutcome::TimedOutOrOffline { .. } => {
            if cli.no_launch {
                return ExitCode::SUCCESS;
            }
            match launch_game(install_dir, config) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("unbound-engine-hub: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        FastCheckOutcome::GameUpdateAvailable { .. } if cli.apply_headless => {
            let sink = Arc::new(|snap| {
                eprintln!("[unbound-engine-hub] {}", summarize_progress(&snap));
            });
            match download_and_apply_game_update(install_dir, config, sink) {
                Ok(report) => {
                    println!("updated game to {}", report.target_version);
                    if cli.no_launch {
                        ExitCode::SUCCESS
                    } else {
                        match launch_game(install_dir, config) {
                            Ok(()) => ExitCode::SUCCESS,
                            Err(err) => {
                                eprintln!("unbound-engine-hub: {err}");
                                ExitCode::FAILURE
                            }
                        }
                    }
                }
                Err(err) => {
                    eprintln!("unbound-engine-hub: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        FastCheckOutcome::LauncherUpdateRequired { .. } if cli.apply_headless => {
            let sink = Arc::new(|snap| {
                eprintln!("[unbound-engine-hub] {}", summarize_progress(&snap));
            });
            match download_and_handoff_launcher_update(install_dir, config, current_exe, sink) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("unbound-engine-hub: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            if cli.no_launch {
                ExitCode::SUCCESS
            } else {
                match launch_game(install_dir, config) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(err) => {
                        eprintln!("unbound-engine-hub: {err}");
                        ExitCode::FAILURE
                    }
                }
            }
        }
    }
}
