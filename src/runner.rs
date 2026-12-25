//! 双轨更新编排引擎：在线首装、增量更新、校验修复、隔离卸载、静默快检与启动器自更新交接。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use unbound_updater::{
    Ed25519ManifestVerifier, IncrementalUpdateRequest, MirrorArtifactFetcher, MirrorHttpClient,
    ProgressSink, SharedNetworkProfile, StagedUpdateReport, SystemProcessLauncher,
    ThrottledProgressReporter, UpdateCheckSummary, UpdateCoordinator, UpdateProgressSnapshot,
    build_rollback_backup_dir, commit_and_launch_updater, current_unix_secs,
    shared_mirror_race_cache,
};
use unbound_updater_core::{
    FileReplacement, FileTransactionOptions, ManifestSignatureVerifier, SemVer,
    UNBOUND_INSTALLER_RECEIPT_FILENAME, apply_file_transaction_with_options,
    cleanup_rollback_backups, parse_staged_manifest, sync_installer_receipt,
};

use crate::config::{LauncherConfig, ResolvedGameConfig, parse_release_channel, sanitize_app_id};

/// 当前启动器内建版本号（由 `Cargo.toml` / 发版流水线注入）。
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 隔离游戏目录内的独立游戏安装回执文件名。
pub const GAME_RECEIPT_FILENAME: &str = ".unbound-game-receipt.json";

/// 启动器运行期错误。
#[derive(Debug, Error)]
pub enum LauncherError {
    /// 配置文件错误。
    #[error(transparent)]
    Config(#[from] crate::config::ConfigError),
    /// 更新引擎错误。
    #[error("update failed: {0}")]
    Update(String),
    /// 进程拉起错误。
    #[error("failed to launch target executable `{path}`: {source}")]
    Spawn {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// 文件系统错误。
    #[error("filesystem I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

/// 单个游戏的本地安装状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameInstallState {
    /// 目标可执行文件不存在，尚未在线安装。
    NotInstalled,
    /// 已安装在本地，附带识别出的版本号。
    Installed { version: String },
}

/// 静默快检 / 远端检查结论。
#[derive(Debug, Clone)]
pub enum FastCheckOutcome {
    /// 跳过检查（禁用更新或用户指定 `--no-update-check`）。
    Skipped,
    /// 已是最新版本。
    UpToDate { current_version: String },
    /// 快检超时或断网，允许直接降级启动当前游戏。
    TimedOutOrOffline { reason: String },
    /// 检测到游戏新版本，但当前启动器版本低于 `min_launcher_version`，需先更新启动器。
    LauncherUpdateRequired {
        current_launcher_version: String,
        required_launcher_version: String,
        game_summary: UpdateCheckSummary,
    },
    /// 检测到游戏新版本（或本地尚未安装需要在线首装），当前启动器兼容，可直接下载/增量更新游戏。
    GameUpdateAvailable {
        current_game_version: String,
        summary: UpdateCheckSummary,
    },
}

/// `--check-only` 的 JSON 输出载荷。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckOnlyReport {
    pub launcher_version: String,
    pub current_game_version: String,
    pub status: String,
    pub target_game_version: Option<String>,
    pub min_launcher_version: Option<String>,
    pub download_bytes: Option<u64>,
    pub release_notes: Option<String>,
    pub detail: Option<String>,
}

/// 游戏安装回执 JSON 结构（保存在隔离游戏目录 `.unbound-game-receipt.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct GameReceipt {
    schema_version: u32,
    app_id: String,
    version: String,
    #[serde(default)]
    installed_files: Vec<String>,
}

/// 解析安装目录中 `.unbound-installer-receipt.json` 的最小只读视图。
#[derive(Debug, Deserialize)]
struct MinimalReceipt {
    #[serde(default)]
    version: Option<String>,
    #[cfg(test)]
    #[serde(default)]
    installed_files: Vec<String>,
}

/// 检测指定游戏在本地的安装状态（未安装 / 已安装及版本号）。
#[must_use]
pub fn detect_game_install_state(
    launcher_dir: &Path,
    game: &ResolvedGameConfig,
) -> GameInstallState {
    if !game.executable.is_file() {
        return GameInstallState::NotInstalled;
    }

    // 1. 优先读取隔离游戏目录内的 `.unbound-game-receipt.json`。
    let game_receipt = game.game_dir.join(GAME_RECEIPT_FILENAME);
    if let Ok(raw) = fs::read_to_string(&game_receipt)
        && let Ok(parsed) = serde_json::from_str::<MinimalReceipt>(&raw)
        && let Some(ver) = parsed.version
    {
        let trimmed = ver.trim();
        if !trimmed.is_empty() {
            return GameInstallState::Installed {
                version: trimmed.to_owned(),
            };
        }
    }

    // 2. 传统同目录布局回落读取 `.unbound-installer-receipt.json`。
    if game.legacy_layout {
        let receipt_path = launcher_dir.join(UNBOUND_INSTALLER_RECEIPT_FILENAME);
        if let Ok(raw) = fs::read_to_string(&receipt_path)
            && let Ok(parsed) = serde_json::from_str::<MinimalReceipt>(&raw)
            && let Some(ver) = parsed.version
        {
            let trimmed = ver.trim();
            if !trimmed.is_empty() {
                return GameInstallState::Installed {
                    version: trimmed.to_owned(),
                };
            }
        }
    }

    let fallback = game.fallback_version.trim();
    GameInstallState::Installed {
        version: if fallback.is_empty() {
            "0.0.0".to_owned()
        } else {
            fallback.to_owned()
        },
    }
}

/// 解析已安装游戏版本号（兼容单游戏入口：未安装时返回 `0.0.0`，否则优先回执、回落 `fallback_version`）。
#[must_use]
pub fn detect_current_game_version(install_dir: &Path, config: &LauncherConfig) -> String {
    let game = config.primary_game(install_dir);
    match detect_game_install_state(install_dir, &game) {
        GameInstallState::Installed { version } => version,
        GameInstallState::NotInstalled => {
            // 若可执行文件尚未落盘但传统回执已存在（例如单测场景），保持兼容回读。
            if game.legacy_layout {
                let receipt_path = install_dir.join(UNBOUND_INSTALLER_RECEIPT_FILENAME);
                if let Ok(raw) = fs::read_to_string(&receipt_path)
                    && let Ok(parsed) = serde_json::from_str::<MinimalReceipt>(&raw)
                    && let Some(ver) = parsed.version
                {
                    let trimmed = ver.trim();
                    if !trimmed.is_empty() {
                        return trimmed.to_owned();
                    }
                }
            }
            "0.0.0".to_owned()
        }
    }
}

/// 读取现有安装回执中的文件列表（缺失时返回空列表）。
#[cfg(test)]
fn read_existing_receipt_files(install_dir: &Path) -> Vec<String> {
    let receipt_path = install_dir.join(UNBOUND_INSTALLER_RECEIPT_FILENAME);
    if let Ok(raw) = fs::read_to_string(&receipt_path)
        && let Ok(parsed) = serde_json::from_str::<MinimalReceipt>(&raw)
    {
        return parsed.installed_files;
    }
    Vec::new()
}

/// 解析指定应用 ID 的更新工作缓存目录（优先 `%LOCALAPPDATA%/<app_id>/updates`）。
#[must_use]
pub fn resolve_updates_dir_for_id(fallback_root: &Path, app_id: &str) -> PathBuf {
    let safe_id = sanitize_app_id(app_id);
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
        && !local_app_data.is_empty()
    {
        return PathBuf::from(local_app_data).join(&safe_id).join("updates");
    }
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join(&safe_id).join("updates");
    }
    fallback_root.join(".unbound-updates").join(&safe_id)
}

/// 解析更新工作缓存目录（兼容单游戏签名）。
#[must_use]
pub fn resolve_updates_dir(install_dir: &Path, config: &LauncherConfig) -> PathBuf {
    resolve_updates_dir_for_id(install_dir, &config.primary_game(install_dir).id)
}

/// 判断当前启动器版本是否低于游戏清单要求的 `min_launcher_version`。
#[must_use]
pub fn launcher_upgrade_required(
    current_launcher_version: &str,
    min_launcher_version: Option<&str>,
) -> Option<String> {
    let min_raw = min_launcher_version?.trim();
    if min_raw.is_empty() {
        return None;
    }
    let current = SemVer::parse(current_launcher_version).ok()?;
    let required = SemVer::parse(min_raw).ok()?;
    if current < required {
        Some(min_raw.to_owned())
    } else {
        None
    }
}

/// 构造可选 Ed25519 验签器。
fn build_verifier(
    hex_opt: Option<&str>,
) -> Result<Option<Arc<dyn ManifestSignatureVerifier + Send + Sync>>, LauncherError> {
    let Some(raw) = hex_opt else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let verifier = Ed25519ManifestVerifier::from_public_key_hex(Some(trimmed))
        .ok_or_else(|| LauncherError::Update("invalid Ed25519 public key".to_owned()))?;
    Ok(Some(Arc::new(verifier)))
}

/// 构造绑定指定网络档案的出站 HTTP 抓取器（复用 `unbound-ui` / `unbound-updater` 的代理、超时、镜像竞速与断点续传策略）。
fn build_fetcher_with_profile(
    profile: SharedNetworkProfile,
) -> Result<MirrorArtifactFetcher, LauncherError> {
    let ua = format!("unbound-engine-hub/{LAUNCHER_VERSION}");
    let client = MirrorHttpClient::new(profile, ua)
        .map_err(|err| LauncherError::Update(format!("failed to initialize HTTP client: {err}")))?
        .with_race_cache(shared_mirror_race_cache());
    Ok(MirrorArtifactFetcher::new(client))
}

/// 构造默认网络档案的出站 HTTP 抓取器（供无头 CLI 兼容入口使用）。
fn build_fetcher() -> Result<MirrorArtifactFetcher, LauncherError> {
    build_fetcher_with_profile(SharedNetworkProfile::default())
}

/// 为指定 [`ResolvedGameConfig`] 构造游戏轨道 `IncrementalUpdateRequest`。
pub fn build_resolved_game_update_request(
    launcher_dir: &Path,
    game: &ResolvedGameConfig,
    updater_helper: &str,
    current_game_version: &str,
) -> Result<IncrementalUpdateRequest, LauncherError> {
    let updates_dir = resolve_updates_dir_for_id(launcher_dir, &game.id).join("game");
    let manifest_override = game
        .update
        .manifest_url_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let asset_base = game
        .update
        .asset_base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_default();
    let github_repo = game
        .update
        .github_repo
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let verifier = build_verifier(game.update.ed25519_public_key_hex.as_deref())?;

    Ok(IncrementalUpdateRequest {
        target_platform: game.update.target_platform.clone(),
        asset_base_url: asset_base,
        manifest_url_override: manifest_override,
        current_version: current_game_version.to_owned(),
        app_dir: game.game_dir.clone(),
        updates_dir,
        updater_binary: launcher_dir.join(updater_helper),
        relaunch_exe: game.executable.clone(),
        signature_verifier: verifier,
        full_package_fallback: None,
        max_concurrent_downloads: 0,
        max_connections_per_file: 0,
        concurrency: None,
        github_repo,
        channel: parse_release_channel(&game.update.channel),
        channel_index_urls: Vec::new(),
        discovery_high_water_path: None,
    })
}

/// 构造游戏轨道 `IncrementalUpdateRequest`（单游戏兼容入口）。
pub fn build_game_update_request(
    install_dir: &Path,
    config: &LauncherConfig,
    current_game_version: &str,
) -> Result<IncrementalUpdateRequest, LauncherError> {
    let game = config.primary_game(install_dir);
    build_resolved_game_update_request(
        install_dir,
        &game,
        &config.launcher_update.updater_helper,
        current_game_version,
    )
}

/// 构造启动器轨道 `IncrementalUpdateRequest`。
pub fn build_launcher_update_request(
    install_dir: &Path,
    config: &LauncherConfig,
    current_exe: &Path,
) -> Result<IncrementalUpdateRequest, LauncherError> {
    let updates_dir =
        resolve_updates_dir_for_id(install_dir, "dev.unbound.engine-hub").join("self");
    let manifest_override = config
        .launcher_update
        .manifest_url_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let asset_base = config
        .launcher_update
        .asset_base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_default();
    let github_repo = config
        .launcher_update
        .github_repo
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let verifier = build_verifier(config.launcher_update.ed25519_public_key_hex.as_deref())?;

    Ok(IncrementalUpdateRequest {
        target_platform: config.launcher_update.target_platform.clone(),
        asset_base_url: asset_base,
        manifest_url_override: manifest_override,
        current_version: LAUNCHER_VERSION.to_owned(),
        app_dir: install_dir.to_path_buf(),
        updates_dir,
        updater_binary: install_dir.join(&config.launcher_update.updater_helper),
        relaunch_exe: current_exe.to_path_buf(),
        signature_verifier: verifier,
        full_package_fallback: None,
        max_concurrent_downloads: 0,
        max_connections_per_file: 0,
        concurrency: None,
        github_repo,
        channel: parse_release_channel(&config.launcher_update.channel),
        channel_index_urls: Vec::new(),
        discovery_high_water_path: None,
    })
}

/// 使用指定网络档案检查游戏的远端更新或在线首装信息（带超时保护，自动复用设置页代理与镜像池）。
pub fn check_game_update_with_profile(
    launcher_dir: &Path,
    game: &ResolvedGameConfig,
    updater_helper: &str,
    offline: bool,
    timeout: Duration,
    profile: SharedNetworkProfile,
) -> FastCheckOutcome {
    if offline || !game.has_update_source() {
        return FastCheckOutcome::Skipped;
    }

    let current_game_version = match detect_game_install_state(launcher_dir, game) {
        GameInstallState::Installed { version } => version,
        GameInstallState::NotInstalled => "0.0.0".to_owned(),
    };

    let req = match build_resolved_game_update_request(
        launcher_dir,
        game,
        updater_helper,
        &current_game_version,
    ) {
        Ok(req) => req,
        Err(err) => {
            return FastCheckOutcome::TimedOutOrOffline {
                reason: err.to_string(),
            };
        }
    };

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let res = (|| -> Result<UpdateCheckSummary, LauncherError> {
            let fetcher = build_fetcher_with_profile(profile)?;
            let reporter = ThrottledProgressReporter::new(Arc::new(|_| {}));
            let coord = UpdateCoordinator::new(reporter);
            coord
                .check_incremental_update(&fetcher, &req, None)
                .map_err(|err| LauncherError::Update(err.to_string()))
        })();
        let _ = tx.send(res);
    });

    match rx.recv_timeout(timeout) {
        Ok(Ok(summary)) => {
            if !summary.update_available {
                return FastCheckOutcome::UpToDate {
                    current_version: current_game_version,
                };
            }
            if let Some(required) =
                launcher_upgrade_required(LAUNCHER_VERSION, summary.min_launcher_version.as_deref())
            {
                return FastCheckOutcome::LauncherUpdateRequired {
                    current_launcher_version: LAUNCHER_VERSION.to_owned(),
                    required_launcher_version: required,
                    game_summary: summary,
                };
            }
            FastCheckOutcome::GameUpdateAvailable {
                current_game_version,
                summary,
            }
        }
        Ok(Err(err)) => FastCheckOutcome::TimedOutOrOffline {
            reason: err.to_string(),
        },
        Err(_) => FastCheckOutcome::TimedOutOrOffline {
            reason: format!(
                "update check timed out after {}ms; skipped",
                timeout.as_millis()
            ),
        },
    }
}

/// 检查指定游戏的远端更新或在线首装信息（默认网络档案兼容入口）。
pub fn check_game_update_with_timeout(
    launcher_dir: &Path,
    game: &ResolvedGameConfig,
    updater_helper: &str,
    offline: bool,
    timeout: Duration,
) -> FastCheckOutcome {
    check_game_update_with_profile(
        launcher_dir,
        game,
        updater_helper,
        offline,
        timeout,
        SharedNetworkProfile::default(),
    )
}

/// 执行带超时保护的静默快检（单游戏兼容入口）。
pub fn fast_check_game_update(
    install_dir: &Path,
    config: &LauncherConfig,
    offline: bool,
) -> FastCheckOutcome {
    let game = config.primary_game(install_dir);
    let timeout = Duration::from_millis(game.update.fast_check_timeout_ms.max(200));
    check_game_update_with_timeout(
        install_dir,
        &game,
        &config.launcher_update.updater_helper,
        offline,
        timeout,
    )
}

/// 独立检查启动器自身是否有可用更新。
pub fn check_launcher_self_update(
    install_dir: &Path,
    config: &LauncherConfig,
    current_exe: &Path,
) -> Result<Option<UpdateCheckSummary>, LauncherError> {
    if !config.launcher_update.enabled {
        return Ok(None);
    }
    let has_source = config
        .launcher_update
        .github_repo
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || config
            .launcher_update
            .manifest_url_override
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
    if !has_source {
        return Ok(None);
    }

    let req = build_launcher_update_request(install_dir, config, current_exe)?;
    let fetcher = build_fetcher()?;
    let reporter = ThrottledProgressReporter::new(Arc::new(|_| {}));
    let coord = UpdateCoordinator::new(reporter);
    let summary = coord
        .check_incremental_update(&fetcher, &req, None)
        .map_err(|err| LauncherError::Update(err.to_string()))?;
    if summary.update_available {
        Ok(Some(summary))
    } else {
        Ok(None)
    }
}

/// 使用指定网络档案在线首装或增量更新游戏（自动继承代理、镜像池与自适应并发策略）。
pub fn install_or_update_game_with_profile(
    launcher_dir: &Path,
    game: &ResolvedGameConfig,
    updater_helper: &str,
    force_verify_repair: bool,
    profile: SharedNetworkProfile,
    progress_sink: ProgressSink,
) -> Result<StagedUpdateReport, LauncherError> {
    let current_game_version = if force_verify_repair {
        "0.0.0".to_owned()
    } else {
        match detect_game_install_state(launcher_dir, game) {
            GameInstallState::Installed { version } => version,
            GameInstallState::NotInstalled => "0.0.0".to_owned(),
        }
    };
    fs::create_dir_all(&game.game_dir)?;
    let mut req = build_resolved_game_update_request(
        launcher_dir,
        game,
        updater_helper,
        &current_game_version,
    )?;
    req.concurrency = Some(profile.download.resolve_concurrency());
    let fetcher = build_fetcher_with_profile(profile)?;
    let reporter = ThrottledProgressReporter::new(progress_sink);
    let coord = UpdateCoordinator::new(reporter);

    let report = coord
        .stage_incremental_update(&fetcher, &req, None)
        .map_err(|err| LauncherError::Update(err.to_string()))?;

    apply_staged_resolved_game_update(launcher_dir, game, &report)?;
    Ok(report)
}

/// 在线首装或增量更新指定游戏（默认网络档案兼容入口）。
pub fn install_or_update_game(
    launcher_dir: &Path,
    game: &ResolvedGameConfig,
    updater_helper: &str,
    force_verify_repair: bool,
    progress_sink: ProgressSink,
) -> Result<StagedUpdateReport, LauncherError> {
    install_or_update_game_with_profile(
        launcher_dir,
        game,
        updater_helper,
        force_verify_repair,
        SharedNetworkProfile::default(),
        progress_sink,
    )
}

/// 将已暂存的游戏更新原地原子替换到 `game.game_dir`，并写入隔离游戏回执。
pub fn apply_staged_resolved_game_update(
    launcher_dir: &Path,
    game: &ResolvedGameConfig,
    report: &StagedUpdateReport,
) -> Result<(), LauncherError> {
    fs::create_dir_all(&game.game_dir)?;

    let raw_manifest = fs::read_to_string(&report.handoff.staged_manifest_path)?;
    let staged = parse_staged_manifest(&raw_manifest)
        .map_err(|err| LauncherError::Update(format!("failed to parse staged manifest: {err}")))?;

    let mut replacements = Vec::with_capacity(staged.entries.len());
    let mut rel_files = Vec::with_capacity(staged.entries.len());
    for entry in &staged.entries {
        let staged_path = Path::new(&entry.staged_path);
        let staged_full = if staged_path.is_absolute() {
            staged_path.to_path_buf()
        } else {
            report.handoff.staging_dir.join(staged_path)
        };
        rel_files.push(entry.relative_path.clone());
        replacements.push(FileReplacement {
            staged: staged_full,
            dest: game.game_dir.join(&entry.relative_path),
            expected_sha256: Some(entry.sha256.clone()),
            executable: entry.executable,
        });
    }
    let removals: Vec<PathBuf> = staged
        .removed_files
        .iter()
        .map(|rel| game.game_dir.join(rel))
        .collect();

    let updates_dir = resolve_updates_dir_for_id(launcher_dir, &game.id).join("game");
    let rollback_dir =
        build_rollback_backup_dir(&updates_dir, &report.target_version, current_unix_secs());
    let tx_opts = FileTransactionOptions {
        backup_dir: Some(rollback_dir),
        target_root: Some(game.game_dir.clone()),
        ..FileTransactionOptions::default()
    };

    apply_file_transaction_with_options(&replacements, &removals, &tx_opts).map_err(|err| {
        LauncherError::Update(format!("game file transaction failed (rolled back): {err}"))
    })?;

    // 写入游戏目录独立回执 `.unbound-game-receipt.json`。
    let game_receipt = GameReceipt {
        schema_version: 1,
        app_id: game.id.clone(),
        version: report.target_version.clone(),
        installed_files: rel_files,
    };
    if let Ok(json) = serde_json::to_string_pretty(&game_receipt) {
        let _ = fs::write(game.game_dir.join(GAME_RECEIPT_FILENAME), json);
    }

    // 传统单游戏同目录布局下同步安装回执与 Windows ARP 版本号。
    if game.legacy_layout {
        let replaced_paths: Vec<PathBuf> = replacements.iter().map(|r| r.dest.clone()).collect();
        let _ = sync_installer_receipt(
            launcher_dir,
            Some(&report.target_version),
            &replaced_paths,
            &removals,
        );
    }

    let _ = cleanup_rollback_backups(&game.game_dir);
    let _ = fs::remove_dir_all(&report.staging_dir);
    Ok(())
}

/// 下载、暂存并在 `game_dir` 原地应用游戏增量更新（单游戏兼容入口）。
pub fn download_and_apply_game_update(
    install_dir: &Path,
    config: &LauncherConfig,
    progress_sink: ProgressSink,
) -> Result<StagedUpdateReport, LauncherError> {
    let game = config.primary_game(install_dir);
    install_or_update_game(
        install_dir,
        &game,
        &config.launcher_update.updater_helper,
        false,
        progress_sink,
    )
}

/// 将已暂存的游戏更新原地原子替换到 `game_dir`（单游戏兼容入口）。
pub fn apply_staged_game_update_in_place(
    install_dir: &Path,
    config: &LauncherConfig,
    report: &StagedUpdateReport,
) -> Result<(), LauncherError> {
    let game = config.primary_game(install_dir);
    apply_staged_resolved_game_update(install_dir, &game, report)
}

/// 安全卸载隔离的游戏目录（绝不删除启动器本体目录）。
pub fn uninstall_game(launcher_dir: &Path, game: &ResolvedGameConfig) -> Result<(), LauncherError> {
    if !game.game_dir.exists() {
        return Ok(());
    }
    let canon_launcher = fs::canonicalize(launcher_dir).unwrap_or_else(|_| launcher_dir.into());
    let canon_game = fs::canonicalize(&game.game_dir).unwrap_or_else(|_| game.game_dir.clone());
    if canon_game == canon_launcher || canon_launcher.starts_with(&canon_game) {
        return Err(LauncherError::Update(
            "refusing to uninstall game directory that contains the launcher itself".to_owned(),
        ));
    }
    fs::remove_dir_all(&game.game_dir)?;
    Ok(())
}

/// 在系统文件管理器中打开指定目录。
pub fn open_folder_in_file_manager(dir: &Path) -> Result<(), LauncherError> {
    if !dir.exists() {
        fs::create_dir_all(dir)?;
    }
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("explorer.exe");
        c.arg(dir);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(dir);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(dir);
        c
    };
    cmd.spawn().map_err(|source| LauncherError::Spawn {
        path: dir.to_path_buf(),
        source,
    })?;
    Ok(())
}

/// 下载暂存启动器自更新，并交接给 `unbound-updater-helper.exe`（携带 `--skip-installer-version-sync`）。
pub fn download_and_handoff_launcher_update(
    install_dir: &Path,
    config: &LauncherConfig,
    current_exe: &Path,
    progress_sink: ProgressSink,
) -> Result<(), LauncherError> {
    if !config.launcher_update.enabled {
        return Err(LauncherError::Update(
            "launcher_update is disabled; cannot self-update launcher".to_owned(),
        ));
    }
    let req = build_launcher_update_request(install_dir, config, current_exe)?;
    let fetcher = build_fetcher()?;
    let reporter = ThrottledProgressReporter::new(progress_sink);
    let coord = UpdateCoordinator::new(reporter);

    let mut report = coord
        .stage_incremental_update(&fetcher, &req, None)
        .map_err(|err| LauncherError::Update(err.to_string()))?;

    // 关键约束：启动器自更新不得覆盖游戏版本号与 ARP DisplayVersion。
    report.handoff.skip_installer_version_sync = true;
    report
        .handoff
        .persist_atomic(&req.updates_dir)
        .map_err(|err| LauncherError::Update(err.to_string()))?;

    let launcher = SystemProcessLauncher;
    commit_and_launch_updater(&report.handoff, &req.updates_dir, &launcher, None).map_err(
        |err| LauncherError::Update(format!("failed to launch external updater helper: {err}")),
    )?;

    Ok(())
}

/// 拉起指定游戏进程并返回子进程句柄（供启动器监控运行状态与静默推迟更新通知）。
pub fn launch_game_process(game: &ResolvedGameConfig) -> Result<Child, LauncherError> {
    let mut cmd = Command::new(&game.executable);
    cmd.current_dir(&game.working_dir).args(&game.args);
    cmd.spawn().map_err(|source| LauncherError::Spawn {
        path: game.executable.clone(),
        source,
    })
}

/// 直接拉起目标游戏进程（不等待其退出，单游戏兼容入口）。
pub fn launch_game(install_dir: &Path, config: &LauncherConfig) -> Result<(), LauncherError> {
    let game = config.primary_game(install_dir);
    let _ = launch_game_process(&game)?;
    Ok(())
}

/// 格式化人类可读字节体积。
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// 构造无头进度快照描述。
#[must_use]
pub fn summarize_progress(snapshot: &UpdateProgressSnapshot) -> String {
    let pct = (snapshot.progress.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u32;
    if let Some(total) = snapshot.total_bytes {
        format!(
            "{}% ({}/{})",
            pct,
            format_bytes(snapshot.downloaded_bytes),
            format_bytes(total)
        )
    } else {
        format!("{pct}%")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unbound_updater::{
        HANDOFF_SCHEMA_VERSION, PendingUpdateHandoff, StagedReplacementEntry,
        StagedTransactionManifest, UpdateDeltaMetrics,
    };
    use unbound_updater_core::{STAGED_MANIFEST_SCHEMA_VERSION, sha256_hex};

    #[test]
    fn launcher_upgrade_gate_compares_semver_accurately() {
        assert_eq!(launcher_upgrade_required("0.1.0", None), None);
        assert_eq!(launcher_upgrade_required("0.1.0", Some("0.1.0")), None);
        assert_eq!(launcher_upgrade_required("0.2.0", Some("0.1.5")), None);
        assert_eq!(
            launcher_upgrade_required("0.1.0", Some("0.2.0")),
            Some("0.2.0".to_owned())
        );
    }

    #[test]
    fn detects_not_installed_and_uninstalls_safely() {
        let dir = tempfile::tempdir().unwrap();
        let launcher_dir = dir.path().join("launcher");
        let game_dir = dir.path().join("games").join("demo");
        fs::create_dir_all(&launcher_dir).unwrap();

        let game = ResolvedGameConfig {
            id: "dev.unbound.demo".to_owned(),
            name: "Demo".to_owned(),
            name_zh: None,
            description: String::new(),
            description_zh: None,
            game_dir: game_dir.clone(),
            executable: game_dir.join("demo.exe"),
            working_dir: game_dir.clone(),
            fallback_version: "0.0.0".to_owned(),
            args: Vec::new(),
            update: Default::default(),
            legacy_layout: false,
        };

        assert_eq!(
            detect_game_install_state(&launcher_dir, &game),
            GameInstallState::NotInstalled
        );

        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("demo.exe"), b"bin").unwrap();
        fs::write(
            game_dir.join(GAME_RECEIPT_FILENAME),
            r#"{"schema_version":1,"app_id":"dev.unbound.demo","version":"0.2.1","installed_files":["demo.exe"]}"#,
        )
        .unwrap();

        assert_eq!(
            detect_game_install_state(&launcher_dir, &game),
            GameInstallState::Installed {
                version: "0.2.1".to_owned()
            }
        );

        uninstall_game(&launcher_dir, &game).unwrap();
        assert!(!game_dir.exists());
        assert!(launcher_dir.exists());
    }

    #[test]
    fn in_place_game_update_replaces_game_files_and_syncs_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let install_dir = dir.path();
        let game_dir = install_dir.join("game");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(install_dir.join("unbound-launcher.exe"), b"launcher-bin").unwrap();
        fs::write(install_dir.join("launcher.toml"), b"schema_version = 1\n").unwrap();
        fs::write(game_dir.join("survivor-demo.exe"), b"old-game-v1").unwrap();

        // 写入初始安装回执（v0.1.0）
        let receipt_path = install_dir.join(UNBOUND_INSTALLER_RECEIPT_FILENAME);
        fs::write(
            &receipt_path,
            serde_json::json!({
                "schema_version": 1,
                "app_id": "dev.unbound.survivor-demo",
                "version": "0.1.0",
                "installed_files": [
                    "unbound-launcher.exe",
                    "launcher.toml",
                    "game/survivor-demo.exe"
                ]
            })
            .to_string(),
        )
        .unwrap();

        let cfg = LauncherConfig {
            schema_version: 1,
            app: crate::config::AppSection {
                id: "dev.unbound.survivor-demo".to_owned(),
                name: "Survivor Demo".to_owned(),
                executable: "game/survivor-demo.exe".to_owned(),
                working_dir: Some("game".to_owned()),
                game_dir: "game".to_owned(),
                fallback_version: "0.1.0".to_owned(),
                args: Vec::new(),
            },
            game_update: crate::config::GameUpdateSection {
                enabled: true,
                github_repo: None,
                channel: "stable".to_owned(),
                target_platform: "windows-x64".to_owned(),
                manifest_url_override: None,
                asset_base_url: None,
                ed25519_public_key_hex: None,
                fast_check_timeout_ms: 3000,
                auto_launch_when_up_to_date: true,
            },
            games: Vec::new(),
            launcher_update: Default::default(),
            ui: Default::default(),
            catalog: Default::default(),
            explicit_local_games: false,
            loaded_from_file: true,
        };
        assert_eq!(detect_current_game_version(install_dir, &cfg), "0.1.0");

        // 构造模拟暂存目录与 manifest.json（v0.2.0）
        let staging_dir = install_dir.join(".staging-test");
        fs::create_dir_all(&staging_dir).unwrap();
        let new_bytes = b"new-game-v2-binary";
        fs::write(staging_dir.join("survivor-demo.exe"), new_bytes).unwrap();
        let staged_manifest_path = staging_dir.join("manifest.json");
        let staged_manifest = StagedTransactionManifest {
            schema_version: STAGED_MANIFEST_SCHEMA_VERSION,
            target_version: "0.2.0".to_owned(),
            entries: vec![StagedReplacementEntry {
                relative_path: "survivor-demo.exe".to_owned(),
                staged_path: staging_dir.join("survivor-demo.exe"),
                sha256: sha256_hex(new_bytes),
                executable: true,
            }],
            removed_files: Vec::new(),
        };
        staged_manifest
            .write_to_path(&staged_manifest_path)
            .unwrap();

        let report = StagedUpdateReport {
            target_version: "0.2.0".to_owned(),
            delta: UpdateDeltaMetrics {
                download_bytes: new_bytes.len() as u64,
                full_package_bytes: new_bytes.len() as u64,
                saved_bytes: 0,
                savings_ratio: 0.0,
                skipped_components: 0,
                is_incremental: true,
            },
            delta_applied_paths: vec![],
            fallback_single_file_paths: vec![],
            full_file_downloaded_paths: vec!["survivor-demo.exe".to_owned()],
            skipped_count: 0,
            staging_dir: staging_dir.clone(),
            handoff: PendingUpdateHandoff {
                schema_version: HANDOFF_SCHEMA_VERSION,
                target_version: "0.2.0".to_owned(),
                staging_dir,
                staged_manifest_path,
                target_dir: game_dir.clone(),
                relaunch_exe: game_dir.join("survivor-demo.exe"),
                updater_binary: install_dir.join("unbound-updater-helper.exe"),
                log_file: install_dir.join("updater.log"),
                created_at_unix_secs: 1,
                expires_at_unix_secs: 9_999_999_999,
                requires_elevation: false,
                skip_installer_version_sync: false,
            },
        };

        apply_staged_game_update_in_place(install_dir, &cfg, &report).unwrap();

        assert_eq!(
            fs::read(game_dir.join("survivor-demo.exe")).unwrap(),
            new_bytes
        );
        assert_eq!(detect_current_game_version(install_dir, &cfg), "0.2.0");
        let files = read_existing_receipt_files(install_dir);
        assert!(files.contains(&"unbound-launcher.exe".to_owned()));
        assert!(files.contains(&"game/survivor-demo.exe".to_owned()));
    }

    #[test]
    fn default_two_demos_have_isolated_install_and_update_cache_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let launcher_dir = dir.path().join("hub");
        fs::create_dir_all(&launcher_dir).unwrap();

        let cfg = LauncherConfig::default_standalone();
        let games = cfg.resolve_games(&launcher_dir);
        assert_eq!(games.len(), 2);

        let update_dirs: std::collections::HashSet<PathBuf> = games
            .iter()
            .map(|g| resolve_updates_dir_for_id(&launcher_dir, &g.id))
            .collect();
        assert_eq!(update_dirs.len(), 2);

        // 仅在临时目录模拟第 2 个 Demo 安装，验证互不干扰。
        let isolated_root = dir.path().join("demos");
        let isolated_games: Vec<ResolvedGameConfig> = games
            .into_iter()
            .map(|mut g| {
                let gdir = isolated_root.join(sanitize_app_id(&g.id));
                let exe_name = g.executable.file_name().unwrap().to_os_string();
                g.game_dir = gdir.clone();
                g.executable = gdir.join(exe_name);
                g.working_dir = gdir;
                g
            })
            .collect();

        fs::create_dir_all(&isolated_games[1].game_dir).unwrap();
        fs::write(&isolated_games[1].executable, b"diorama-bin").unwrap();
        fs::write(
            isolated_games[1].game_dir.join(GAME_RECEIPT_FILENAME),
            r#"{"schema_version":1,"app_id":"dev.unbound.diorama-demo","version":"0.3.0","installed_files":["diorama-demo.exe"]}"#,
        )
        .unwrap();

        assert_eq!(
            detect_game_install_state(&launcher_dir, &isolated_games[0]),
            GameInstallState::NotInstalled
        );
        assert_eq!(
            detect_game_install_state(&launcher_dir, &isolated_games[1]),
            GameInstallState::Installed {
                version: "0.3.0".to_owned()
            }
        );
    }
}
