use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use unbound_app::control_plane::{JobId, JobManager, JobState};
use unbound_app::{CapabilityRegistrar, InvocationActor, InvocationContext};
use unbound_settings::UpdateChannel;
use unbound_updater::progress::UpdateProgressPhase;
use unbound_updater::{
    Ed25519ManifestVerifier, IncrementalUpdateRequest, MirrorArtifactFetcher, MirrorHttpClient,
    ProgressSink, SharedNetworkProfile, StagedUpdateReport, ThrottledProgressReporter,
    UpdateCheckSummary, UpdateCoordinator, UpdateProgressSnapshot, build_rollback_backup_dir,
    current_unix_secs, shared_mirror_race_cache,
};
use unbound_updater_core::{
    FileReplacement, FileTransactionOptions, ManifestSignatureVerifier, SemVer,
    UNBOUND_INSTALLER_RECEIPT_FILENAME, apply_file_transaction_with_options,
    cleanup_rollback_backups, parse_staged_manifest,
};
use unbound_updater_ui::{
    AppUpdaterConfig, AppUpdaterRuntime, CAPABILITY_UPDATE_APPLY, CAPABILITY_UPDATE_CHECK,
    CAPABILITY_UPDATE_STATUS, UpdaterCapabilityProvider,
};

use crate::config::{
    DEFAULT_LAUNCHER_GITHUB_REPO, LauncherConfig, ResolvedGameConfig, parse_release_channel,
    sanitize_app_id,
};

pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const GAME_RECEIPT_FILENAME: &str = ".unbound-game-receipt.json";

#[derive(Debug, Error)]
pub enum LauncherError {
    #[error(transparent)]
    Config(#[from] crate::config::ConfigError),
    #[error("update failed: {0}")]
    Update(String),
    #[error("failed to launch target executable `{path}`: {source}")]
    Spawn {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("filesystem I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameInstallState {
    NotInstalled,
    Installed { version: String },
}

#[derive(Debug, Clone)]
pub enum FastCheckOutcome {
    Skipped,
    UpToDate {
        current_version: String,
    },
    TimedOutOrOffline {
        reason: String,
    },
    LauncherUpdateRequired {
        current_launcher_version: String,
        required_launcher_version: String,
        game_summary: UpdateCheckSummary,
    },
    GameUpdateAvailable {
        current_game_version: String,
        summary: UpdateCheckSummary,
    },
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GameReceipt {
    schema_version: u32,
    app_id: String,
    version: String,
    #[serde(default)]
    installed_files: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct MinimalReceipt {
    #[serde(default)]
    version: Option<String>,
    #[cfg(test)]
    #[serde(default)]
    installed_files: Vec<String>,
}

#[must_use]
pub fn detect_game_install_state(
    launcher_dir: &Path,
    game: &ResolvedGameConfig,
) -> GameInstallState {
    if !game.executable.is_file() {
        return GameInstallState::NotInstalled;
    }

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

#[must_use]
pub fn detect_current_game_version(install_dir: &Path, config: &LauncherConfig) -> String {
    let game = config.primary_game(install_dir);
    match detect_game_install_state(install_dir, &game) {
        GameInstallState::Installed { version } => version,
        GameInstallState::NotInstalled => {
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

#[must_use]
pub fn resolve_updates_dir(install_dir: &Path, config: &LauncherConfig) -> PathBuf {
    resolve_updates_dir_for_id(install_dir, &config.primary_game(install_dir).id)
}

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

fn build_fetcher_with_profile(
    profile: SharedNetworkProfile,
) -> Result<MirrorArtifactFetcher, LauncherError> {
    let ua = format!("unbound-engine-hub/{LAUNCHER_VERSION}");
    let client = MirrorHttpClient::new(profile, ua)
        .map_err(|err| LauncherError::Update(format!("failed to initialize HTTP client: {err}")))?
        .with_race_cache(shared_mirror_race_cache());
    Ok(MirrorArtifactFetcher::new(client))
}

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

#[must_use]
pub fn build_launcher_updater_config(
    launcher_dir: &Path,
    current_exe: &Path,
    config: &LauncherConfig,
    waker: Option<Arc<dyn Fn() + Send + Sync>>,
) -> AppUpdaterConfig {
    let repo = config
        .launcher_update
        .github_repo
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LAUNCHER_GITHUB_REPO);
    let updates_dir =
        resolve_updates_dir_for_id(launcher_dir, "dev.unbound.engine-hub").join("self");
    let channel = match config
        .launcher_update
        .channel
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "preview" | "prerelease" | "beta" => UpdateChannel::Preview,
        _ => UpdateChannel::Stable,
    };

    let mut updater_cfg = AppUpdaterConfig::new(
        repo,
        "Unbound Engine Hub",
        LAUNCHER_VERSION,
        &config.launcher_update.updater_helper,
    )
    .with_channel(channel)
    .with_paths(
        launcher_dir.to_path_buf(),
        updates_dir,
        current_exe.to_path_buf(),
    )
    .with_ed25519_public_key_hex(config.launcher_update.ed25519_public_key_hex.as_deref());

    if let Some(cb) = waker {
        updater_cfg = updater_cfg.with_wake(cb);
    }
    updater_cfg
}

pub fn build_launcher_updater_runtime(
    launcher_dir: &Path,
    current_exe: &Path,
    config: &LauncherConfig,
    waker: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Result<Arc<AppUpdaterRuntime>, LauncherError> {
    let updater_cfg = build_launcher_updater_config(launcher_dir, current_exe, config, waker);
    let runtime = AppUpdaterRuntime::new_deferred(updater_cfg)
        .map_err(|err| LauncherError::Update(err.to_string()))?;
    Ok(Arc::new(runtime))
}

pub fn build_launcher_updater_provider(
    launcher_dir: &Path,
    current_exe: &Path,
    config: &LauncherConfig,
    jobs: JobManager,
) -> Result<UpdaterCapabilityProvider, LauncherError> {
    let runtime = build_launcher_updater_runtime(launcher_dir, current_exe, config, None)?;
    Ok(UpdaterCapabilityProvider::new(runtime, jobs))
}

pub fn register_updater_capability_provider(
    registrar: &mut CapabilityRegistrar,
    provider: UpdaterCapabilityProvider,
) {
    for (name, handler) in provider.handlers() {
        registrar.register_handler(name, handler);
    }
    registrar.register_provider(provider);
}

pub fn await_updater_job(
    jobs: &JobManager,
    job_id: &str,
    timeout: Duration,
    progress_sink: Option<&ProgressSink>,
) -> Result<Value, LauncherError> {
    let job_id_typed = JobId::new(job_id.to_owned())
        .map_err(|err| LauncherError::Update(err.message().to_owned()))?;
    let deadline = Instant::now() + timeout;
    let mut last_percent: Option<u32> = None;
    loop {
        let snap = jobs
            .status(&job_id_typed)
            .map_err(|err| LauncherError::Update(err.message().to_owned()))?;
        let pct_bucket = (snap.progress.clamp(0.0, 1.0) * 100.0).round() as u32;
        if let Some(sink) = progress_sink
            && last_percent != Some(pct_bucket)
        {
            last_percent = Some(pct_bucket);
            sink(UpdateProgressSnapshot {
                job_id: 0,
                phase: UpdateProgressPhase::Downloading,
                progress: Some(snap.progress.clamp(0.0, 1.0)),
                downloaded_bytes: 0,
                total_bytes: None,
                bytes_per_sec: 0,
                stage_detail: snap.message.clone().unwrap_or_default(),
                active_mirror_name: None,
                active_source_count: None,
                active_threads: None,
            });
        }
        match snap.state {
            JobState::Succeeded => return Ok(snap.result.unwrap_or(Value::Null)),
            JobState::Failed => {
                let msg = snap
                    .error
                    .map(|err| err.message().to_owned())
                    .unwrap_or_else(|| "updater job failed".to_owned());
                return Err(LauncherError::Update(msg));
            }
            JobState::Cancelled => {
                return Err(LauncherError::Update("updater job cancelled".to_owned()));
            }
            JobState::Pending | JobState::Running => {
                if Instant::now() >= deadline {
                    let _ = jobs.cancel(&job_id_typed);
                    return Err(LauncherError::Update(format!(
                        "updater async job `{job_id}` timed out after {}ms",
                        timeout.as_millis()
                    )));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherSelfUpdateCheck {
    pub update_available: bool,
    pub current_version: String,
    pub target_version: Option<String>,
    pub detail: Value,
}

pub fn check_launcher_self_update(
    install_dir: &Path,
    config: &LauncherConfig,
    current_exe: &Path,
) -> Result<Option<LauncherSelfUpdateCheck>, LauncherError> {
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

    let jobs = JobManager::with_defaults();
    let provider = build_launcher_updater_provider(install_dir, current_exe, config, jobs.clone())?;
    let ctx = InvocationContext::new(InvocationActor::Cli, "hub-self-update-check");
    let invoked = provider
        .invoke(CAPABILITY_UPDATE_CHECK, &ctx, json!({}))
        .map_err(|err| LauncherError::Update(err.message().to_owned()))?;
    let result = if let Some(job_id) = invoked.get("job_id").and_then(Value::as_str) {
        await_updater_job(&jobs, job_id, Duration::from_secs(30), None)?
    } else {
        invoked
    };
    let status_val = provider
        .invoke(CAPABILITY_UPDATE_STATUS, &ctx, json!({}))
        .unwrap_or(Value::Null);
    let update_available = result
        .get("update_available")
        .and_then(Value::as_bool)
        .or_else(|| status_val.get("update_available").and_then(Value::as_bool))
        .unwrap_or(false);
    if !update_available {
        return Ok(None);
    }
    let target_version = result
        .get("target_version")
        .or_else(|| result.get("available_version"))
        .or_else(|| status_val.get("available_version"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(Some(LauncherSelfUpdateCheck {
        update_available: true,
        current_version: LAUNCHER_VERSION.to_owned(),
        target_version,
        detail: result,
    }))
}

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

    let game_receipt = GameReceipt {
        schema_version: 1,
        app_id: game.id.clone(),
        version: report.target_version.clone(),
        installed_files: rel_files,
    };
    if let Ok(json) = serde_json::to_string_pretty(&game_receipt) {
        let _ = fs::write(game.game_dir.join(GAME_RECEIPT_FILENAME), json);
    }

    if game.legacy_layout {
        let replaced_paths: Vec<PathBuf> = replacements.iter().map(|r| r.dest.clone()).collect();
        let _ = sync_legacy_installer_receipt(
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

pub fn apply_staged_game_update_in_place(
    install_dir: &Path,
    config: &LauncherConfig,
    report: &StagedUpdateReport,
) -> Result<(), LauncherError> {
    let game = config.primary_game(install_dir);
    apply_staged_resolved_game_update(install_dir, &game, report)
}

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

fn sync_legacy_installer_receipt(
    install_dir: &Path,
    new_version: Option<&str>,
    replaced_paths: &[PathBuf],
    removed_paths: &[PathBuf],
) -> std::io::Result<()> {
    let receipt_path = install_dir.join(UNBOUND_INSTALLER_RECEIPT_FILENAME);
    let raw = match fs::read_to_string(&receipt_path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut doc: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    if let Some(ver) = new_version
        && let Some(obj) = doc.as_object_mut()
    {
        obj.insert("version".to_owned(), Value::String(ver.to_owned()));
    }
    let mut files: Vec<String> = doc
        .get("installed_files")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    for rem in removed_paths {
        if let Ok(rel) = rem.strip_prefix(install_dir) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            files.retain(|f| f != &rel_str);
        }
    }
    for rep in replaced_paths {
        if let Ok(rel) = rep.strip_prefix(install_dir) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !files.contains(&rel_str) {
                files.push(rel_str);
            }
        }
    }
    if let Some(obj) = doc.as_object_mut() {
        obj.insert(
            "installed_files".to_owned(),
            Value::Array(files.into_iter().map(Value::String).collect()),
        );
    }
    if let Ok(serialized) = serde_json::to_string_pretty(&doc) {
        fs::write(&receipt_path, serialized)?;
    }
    Ok(())
}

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
    let jobs = JobManager::with_defaults();
    let provider = build_launcher_updater_provider(install_dir, current_exe, config, jobs.clone())?;
    let ctx = InvocationContext::new(InvocationActor::Cli, "hub-self-update-apply");
    let invoked = provider
        .invoke(
            CAPABILITY_UPDATE_APPLY,
            &ctx,
            json!({ "launchUpdater": true }),
        )
        .map_err(|err| LauncherError::Update(err.message().to_owned()))?;
    if let Some(job_id) = invoked.get("job_id").and_then(Value::as_str) {
        let _ = await_updater_job(
            &jobs,
            job_id,
            Duration::from_secs(600),
            Some(&progress_sink),
        )?;
    }
    Ok(())
}

pub fn launch_game_process(game: &ResolvedGameConfig) -> Result<Child, LauncherError> {
    let mut cmd = Command::new(&game.executable);
    cmd.current_dir(&game.working_dir).args(&game.args);
    cmd.spawn().map_err(|source| LauncherError::Spawn {
        path: game.executable.clone(),
        source,
    })
}

pub fn launch_game(install_dir: &Path, config: &LauncherConfig) -> Result<(), LauncherError> {
    let game = config.primary_game(install_dir);
    let _ = launch_game_process(&game)?;
    Ok(())
}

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

    #[test]
    fn updater_capability_provider_registers_and_handles_status() {
        let dir = tempfile::tempdir().unwrap();
        let launcher_dir = dir.path().join("hub");
        fs::create_dir_all(&launcher_dir).unwrap();
        let current_exe = launcher_dir.join("unbound-engine-hub");
        let cfg = LauncherConfig::default_standalone();

        let jobs = JobManager::with_defaults();
        let provider =
            build_launcher_updater_provider(&launcher_dir, &current_exe, &cfg, jobs).unwrap();
        let mut registrar = CapabilityRegistrar::new();
        register_updater_capability_provider(&mut registrar, provider.clone());

        let mut registry = unbound_app::capability::CapabilityRegistry::new();
        provider.register(&mut registry).unwrap();
        let caps: Vec<String> = registry
            .list()
            .into_iter()
            .map(|c| c.name.clone())
            .collect();
        assert!(caps.iter().any(|c| c == CAPABILITY_UPDATE_CHECK));
        assert!(caps.iter().any(|c| c == CAPABILITY_UPDATE_APPLY));
        assert!(caps.iter().any(|c| c == CAPABILITY_UPDATE_STATUS));

        let ctx = InvocationContext::new(InvocationActor::Cli, "test-status");
        let status = provider
            .invoke(CAPABILITY_UPDATE_STATUS, &ctx, json!({}))
            .expect("update.status must succeed");
        assert!(status.is_object());
    }
}
