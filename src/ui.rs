use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use unbound_abi::{Align, Dim, Edges, RawNodeDesc};
use unbound_app::control_plane::{ControlPlaneConfig, ControlPlanePolicy, JobManager};
use unbound_app::{
    AppContext, AppEvent, AppVersionInfo, Application, CapabilityRegistrar, DirtyFlags,
    EventOutcome, GracefulExitDecision, HostProfile, SectionDensity, ViewBuilder, WindowCommand,
    WindowedRunOptions, run_windowed_with_options,
};
use unbound_icons::FluentIcon;
use unbound_math::Rect;
use unbound_platform::{
    TaskbarProgressState, TrayEvent, WindowBackdropMaterial, WindowConfig, WindowCornerPreference,
    WindowPosition, system_prefers_dark_mode,
};
use unbound_theme::Token;
use unbound_widgets::{
    AlertDesc, BadgeDesc, BadgeVariant, ButtonDesc, ButtonSize, ButtonVariant,
    NAVIGATION_VIEW_SETTINGS_ID, NavigationViewBackButtonVisible, NavigationViewDesc,
    NavigationViewItem, NavigationViewItemHeader, NavigationViewMenuItem,
    NavigationViewPaneDisplayMode, NavigationViewState, ProgressDesc, RichTextLineDesc, Severity,
    TitleBarBackdropMode, TitleBarDesc,
};

use crate::catalog::{
    DemoCatalog, default_catalog_cache_path, effective_catalog_settings, load_initial_catalog,
    refresh_catalog_with_client, refresh_catalog_with_fallback, resolve_merged_games,
};
use crate::config::{LauncherConfig, ResolvedGameConfig};
use crate::demo_lifecycle::{
    DEFAULT_GRACEFUL_EXIT_TIMEOUT, DEFAULT_HEALTH_PROBE_TIMEOUT, DemoHealthStatus, DemoStopOutcome,
    probe_demo_pid_health, stop_demo_process,
};
use crate::runner::{
    FastCheckOutcome, GameInstallState, LAUNCHER_VERSION, check_game_update_with_profile,
    detect_game_install_state, format_bytes, install_or_update_game_with_profile,
    launch_game_process, open_folder_in_file_manager, register_updater_capability_provider,
    uninstall_game,
};
use crate::settings::{LauncherCloseAction, LauncherSettingsHost};
use crate::tray::{
    LauncherTray, TRAY_MENU_CHECK_UPDATES, TRAY_MENU_PLAY_PRIMARY, TRAY_MENU_QUIT,
    TRAY_MENU_SETTINGS, TRAY_MENU_SHOW_HIDE,
};

const WINDOW_WIDTH: u32 = 1000;
const WINDOW_HEIGHT: u32 = 660;
const MIN_WINDOW_WIDTH: u32 = 800;
const MIN_WINDOW_HEIGHT: u32 = 540;
const TITLE_BAR_HEIGHT: f32 = 38.0;
const NAV_PANE_WIDTH: f32 = 248.0;
const PRIMARY_CTA_MIN_WIDTH: f32 = 148.0;

const EVT_DRAIN: u64 = 1;
const EVT_TRAY: u64 = 2;
const EVT_TICK: u64 = 3;

const NAV_GAME_BASE: u64 = 1_000;

mod keys {
    pub const ROOT_COLUMN: u64 = 1;
    pub const BODY_ROW: u64 = 2;
    pub const NAV_VIEW: u64 = 20;
    pub const CONTENT_PANE: u64 = 25;
    pub const CONTENT_SCROLL: u64 = 26;
    pub const PAGE_HEADER: u64 = 31;
    pub const STATUS_BADGE: u64 = 33;
    pub const ACTION_ROW: u64 = 40;
    pub const BTN_PRIMARY: u64 = 41;
    pub const BTN_SECONDARY: u64 = 42;
    pub const TOOL_ROW: u64 = 50;
    pub const BTN_VERIFY: u64 = 51;
    pub const BTN_OPEN_FOLDER: u64 = 52;
    pub const BTN_UNINSTALL: u64 = 53;
    pub const SECTION_STACK: u64 = 55;
    pub const SEC_OVERVIEW: u64 = 56;
    pub const SEC_NOTES: u64 = 57;
    pub const PROGRESS_PANEL: u64 = 60;
    pub const PROGRESS_STATUS: u64 = 61;
    pub const PROGRESS_DETAIL: u64 = 62;
    pub const PROGRESS_BAR: u64 = 63;
    pub const META_CARD: u64 = 64;
    pub const META_VERSION_ROW: u64 = 65;
    pub const META_VERSION_LABEL: u64 = 66;
    pub const META_VERSION_VALUE: u64 = 67;
    pub const META_PATH_ROW: u64 = 68;
    pub const META_PATH_LABEL: u64 = 69;
    pub const META_PATH_VALUE: u64 = 71;
    pub const ALERT_BOX: u64 = 70;
    pub const NOTES_CARD: u64 = 80;
    pub const NOTES_LINE_BASE: u64 = 8_000;
    pub const EMPTY_STATE_CARD: u64 = 98;
    pub const EMPTY_STATE_TEXT: u64 = 99;
}

#[derive(Debug, Clone)]
pub struct LauncherWindowOptions {
    pub launcher_dir: PathBuf,
    pub current_exe: PathBuf,
    pub config: LauncherConfig,
    pub offline: bool,
    pub start_minimized: bool,
}

#[derive(Debug, Clone)]
enum GameStatusKind {
    ReadyToInstall,
    InstalledReady {
        version: String,
    },
    Checking,
    Verifying,
    Updating,
    Installing,
    Running,
    Uninstalled,
    OfflineInstalled {
        version: String,
    },
    OfflineNotInstalled,
    UpToDate {
        version: String,
    },
    CheckSkippedInstalled {
        version: String,
    },
    UnreachableServer,
    LauncherUpdateRequired {
        game_version: String,
        required_launcher_version: String,
    },
    UpdateAvailable {
        target_version: String,
        download_bytes: u64,
        installed: bool,
    },
    TaskDone {
        version: String,
    },
    TaskFailed,
}

#[derive(Debug, Clone)]
enum DetailKind {
    None,
    Connecting,
    DownloadBytes { downloaded: u64, total: Option<u64> },
    DownloadSize(u64),
}

#[derive(Debug, Clone)]
enum WorkerMessage {
    CatalogRefreshed {
        catalog: Option<DemoCatalog>,
    },
    GameChecked {
        game_id: String,
        install_state: GameInstallState,
        outcome: Box<FastCheckOutcome>,
        background: bool,
    },
    GameProgress {
        game_id: String,
        ratio: f32,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    GameTaskDone {
        game_id: String,
        install_state: GameInstallState,
        target_version: String,
    },
    GameTaskFailed {
        game_id: String,
        error: String,
    },
}

#[derive(Debug, Clone)]
struct GameRuntimeState {
    config: ResolvedGameConfig,
    install_state: GameInstallState,
    check_outcome: Option<FastCheckOutcome>,
    checking: bool,
    busy: bool,
    progress: f32,
    status: GameStatusKind,
    detail: DetailKind,
    error_message: Option<String>,
    release_notes: Option<String>,
}

impl GameRuntimeState {
    fn new(launcher_dir: &std::path::Path, config: ResolvedGameConfig) -> Self {
        let install_state = detect_game_install_state(launcher_dir, &config);
        let status = match &install_state {
            GameInstallState::NotInstalled => GameStatusKind::ReadyToInstall,
            GameInstallState::Installed { version } => GameStatusKind::InstalledReady {
                version: version.clone(),
            },
        };
        Self {
            config,
            install_state,
            check_outcome: None,
            checking: false,
            busy: false,
            progress: 0.0,
            status,
            detail: DetailKind::None,
            error_message: None,
            release_notes: None,
        }
    }

    fn has_game_update(&self) -> bool {
        matches!(
            self.check_outcome,
            Some(FastCheckOutcome::GameUpdateAvailable { .. })
        )
    }

    fn requires_launcher_update(&self) -> Option<&str> {
        match &self.check_outcome {
            Some(FastCheckOutcome::LauncherUpdateRequired {
                required_launcher_version,
                ..
            }) => Some(required_launcher_version.as_str()),
            _ => None,
        }
    }

    fn is_installed(&self) -> bool {
        matches!(self.install_state, GameInstallState::Installed { .. })
    }

    fn format_status(&self, zh: bool) -> String {
        match &self.status {
            GameStatusKind::ReadyToInstall => {
                if zh {
                    "尚未安装，可在线下载并安装最新版本。".to_owned()
                } else {
                    "Ready to download and install online.".to_owned()
                }
            }
            GameStatusKind::InstalledReady { version } => {
                if zh {
                    format!("已安装 v{version}，可直接启动。")
                } else {
                    format!("Installed v{version}. Ready to play.")
                }
            }
            GameStatusKind::Checking => {
                if zh {
                    "正在检查版本更新…".to_owned()
                } else {
                    "Checking for updates...".to_owned()
                }
            }
            GameStatusKind::Verifying => {
                if zh {
                    "正在校验并修复游戏文件…".to_owned()
                } else {
                    "Verifying and repairing game files...".to_owned()
                }
            }
            GameStatusKind::Updating => {
                if zh {
                    "正在下载并应用游戏更新…".to_owned()
                } else {
                    "Downloading and applying game update...".to_owned()
                }
            }
            GameStatusKind::Installing => {
                if zh {
                    "正在下载并安装游戏…".to_owned()
                } else {
                    "Downloading and installing game...".to_owned()
                }
            }
            GameStatusKind::Running => {
                if zh {
                    "游戏正在运行中…".to_owned()
                } else {
                    "Game is running...".to_owned()
                }
            }
            GameStatusKind::Uninstalled => {
                if zh {
                    "已卸载，可随时重新在线安装。".to_owned()
                } else {
                    "Uninstalled. Ready to install online.".to_owned()
                }
            }
            GameStatusKind::OfflineInstalled { version } => {
                if zh {
                    format!("已安装 v{version}（离线模式）。")
                } else {
                    format!("Installed v{version} (offline mode).")
                }
            }
            GameStatusKind::OfflineNotInstalled => {
                if zh {
                    "当前处于离线模式，联网后可下载安装。".to_owned()
                } else {
                    "Offline mode. Connect to download.".to_owned()
                }
            }
            GameStatusKind::UpToDate { version } => {
                if zh {
                    format!("已是最新版本（v{version}），可直接启动。")
                } else {
                    format!("Up to date (v{version}). Ready to play.")
                }
            }
            GameStatusKind::CheckSkippedInstalled { version } => {
                if zh {
                    format!("已安装 v{version}（已跳过远端更新检查）。")
                } else {
                    format!("Installed v{version} (check skipped).")
                }
            }
            GameStatusKind::UnreachableServer => {
                if zh {
                    "暂时无法连接到更新服务器。".to_owned()
                } else {
                    "Unable to reach update server.".to_owned()
                }
            }
            GameStatusKind::LauncherUpdateRequired {
                game_version,
                required_launcher_version,
            } => {
                if zh {
                    format!(
                        "游戏 v{game_version} 需要 Unbound Engine Hub v{required_launcher_version} 或更高版本。"
                    )
                } else {
                    format!(
                        "Game v{game_version} requires Hub v{required_launcher_version} or newer."
                    )
                }
            }
            GameStatusKind::UpdateAvailable {
                target_version,
                download_bytes,
                installed,
            } => {
                let size = format_bytes(*download_bytes);
                if *installed {
                    if zh {
                        format!("发现新版本 v{target_version}（下载大小 {size}）。")
                    } else {
                        format!("Update v{target_version} available ({size}).")
                    }
                } else if zh {
                    format!("最新版本 v{target_version} 已就绪，可立即安装（{size}）。")
                } else {
                    format!("Latest v{target_version} ready to install ({size}).")
                }
            }
            GameStatusKind::TaskDone { version } => {
                if zh {
                    format!("已就绪（v{version}），可直接启动。")
                } else {
                    format!("Ready (v{version}).")
                }
            }
            GameStatusKind::TaskFailed => {
                if zh {
                    "操作失败（原有本地文件已完整保留）。".to_owned()
                } else {
                    "Operation failed (previous files kept intact).".to_owned()
                }
            }
        }
    }
}

fn format_detail(detail: &DetailKind, zh: bool) -> Option<String> {
    match detail {
        DetailKind::None => None,
        DetailKind::Connecting => Some(if zh {
            "正在连接发布服务器…".to_owned()
        } else {
            "Connecting to release server...".to_owned()
        }),
        DetailKind::DownloadBytes { downloaded, total } => {
            let dl = format_bytes(*downloaded);
            Some(if let Some(t) = total {
                let tot = format_bytes(*t);
                if zh {
                    format!("已下载 {dl} / {tot}")
                } else {
                    format!("Downloaded {dl} / {tot}")
                }
            } else if zh {
                format!("已下载 {dl}")
            } else {
                format!("Downloaded {dl}")
            })
        }
        DetailKind::DownloadSize(bytes) => {
            let size = format_bytes(*bytes);
            Some(if zh {
                format!("预计下载大小：{size}")
            } else {
                format!("Download size: {size}")
            })
        }
    }
}

struct LauncherAppState {
    games: Vec<GameRuntimeState>,
    selected_nav_id: u64,
    window_width: f32,
    window_height: f32,
    window_hidden: bool,
    last_poll_at: Instant,
    running_game_index: Option<usize>,
    catalog_refreshing: bool,
}

impl LauncherAppState {
    fn selected_game_index(&self) -> Option<usize> {
        if self.selected_nav_id >= NAV_GAME_BASE
            && self.selected_nav_id < NAV_GAME_BASE + (self.games.len() as u64)
        {
            Some((self.selected_nav_id - NAV_GAME_BASE) as usize)
        } else {
            None
        }
    }

    fn any_update_available(&self, has_launcher_update: bool) -> bool {
        has_launcher_update
            || self
                .games
                .iter()
                .any(|g| g.has_game_update() || g.requires_launcher_update().is_some())
    }
}

struct StandaloneLauncherApp {
    options: LauncherWindowOptions,
    settings: LauncherSettingsHost,
    catalog_cache_path: PathBuf,
    tray: Option<LauncherTray>,
    queue: Arc<Mutex<VecDeque<WorkerMessage>>>,
    running_child: Arc<Mutex<Option<(usize, Child)>>>,
    running_demo_health: Arc<Mutex<Option<DemoHealthStatus>>>,
    last_health_probe: Option<Instant>,
    updater_job_manager: JobManager,
    shutdown_flag: Arc<AtomicBool>,
    poll_interval: Option<Duration>,
}

impl StandaloneLauncherApp {
    fn new(options: LauncherWindowOptions) -> Self {
        let system_dark = system_prefers_dark_mode().unwrap_or(false);
        let settings = LauncherSettingsHost::load_default_with_updater(
            system_dark,
            &options.launcher_dir,
            &options.current_exe,
            &options.config,
            None,
        );
        Self::with_settings_and_cache(options, settings, default_catalog_cache_path())
    }

    fn with_settings_and_cache(
        options: LauncherWindowOptions,
        settings: LauncherSettingsHost,
        catalog_cache_path: PathBuf,
    ) -> Self {
        let poll_interval = if options.offline || options.config.ui.poll_interval_minutes == 0 {
            None
        } else {
            Some(Duration::from_secs(
                options.config.ui.poll_interval_minutes.saturating_mul(60),
            ))
        };
        Self {
            options,
            settings,
            catalog_cache_path,
            tray: None,
            queue: Arc::new(Mutex::new(VecDeque::new())),
            running_child: Arc::new(Mutex::new(None)),
            running_demo_health: Arc::new(Mutex::new(None)),
            last_health_probe: None,
            updater_job_manager: JobManager::with_defaults(),
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            poll_interval,
        }
    }

    fn is_zh(&self) -> bool {
        self.settings.locale.is_zh()
    }

    fn is_game_running(&self) -> bool {
        self.running_child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    fn build_nav_desc(&self, state: &LauncherAppState) -> NavigationViewDesc {
        let zh = self.is_zh();
        let library_header = if zh { "应用与示例" } else { "Library" };
        let settings_label = if zh { "设置" } else { "Settings" };

        let mut menu_items = vec![NavigationViewMenuItem::Header(
            NavigationViewItemHeader::new(library_header),
        )];

        for (idx, game) in state.games.iter().enumerate() {
            let item =
                NavigationViewItem::new(NAV_GAME_BASE + idx as u64, game.config.display_name(zh))
                    .with_icon(FluentIcon::Play);
            menu_items.push(NavigationViewMenuItem::item(item));
        }

        let nav_rect = Rect::new(
            0.0,
            0.0,
            NAV_PANE_WIDTH,
            (state.window_height - TITLE_BAR_HEIGHT).max(200.0),
        );
        let mut desc = NavigationViewDesc::new(nav_rect, menu_items)
            .with_allow_reorder(false)
            .is_settings_visible(true)
            .settings_label(settings_label);
        desc.pane_display_mode = NavigationViewPaneDisplayMode::Left;
        desc.open_pane_length = NAV_PANE_WIDTH;
        desc.is_pane_open = true;
        desc.is_pane_toggle_button_visible = false;
        desc.is_back_button_visible = NavigationViewBackButtonVisible::Collapsed;
        desc.is_title_bar_auto_padding_enabled = false;
        desc.transparent_content = true;
        desc.selected_item_id = Some(state.selected_nav_id);
        desc
    }

    fn spawn_check_game(
        &self,
        state: &mut LauncherAppState,
        game_index: usize,
        background: bool,
        ctx: &AppContext,
    ) {
        let Some(game) = state.games.get_mut(game_index) else {
            return;
        };
        if game.checking || game.busy {
            return;
        }
        game.checking = true;
        if !background {
            game.error_message = None;
            game.status = GameStatusKind::Checking;
        }

        let launcher_dir = self.options.launcher_dir.clone();
        let game_cfg = game.config.clone();
        let game_id = game_cfg.id.clone();
        let helper = self.options.config.launcher_update.updater_helper.clone();
        let offline = self.options.offline;
        let timeout = Duration::from_secs(15);
        let profile = self.settings.active_network_profile();
        let queue = Arc::clone(&self.queue);
        let sender = ctx.event_sender();

        std::thread::spawn(move || {
            let install_state = detect_game_install_state(&launcher_dir, &game_cfg);
            let outcome = check_game_update_with_profile(
                &launcher_dir,
                &game_cfg,
                &helper,
                offline,
                timeout,
                profile,
            );
            queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push_back(WorkerMessage::GameChecked {
                    game_id,
                    install_state,
                    outcome: Box::new(outcome),
                    background,
                });
            if let Some(ref tx) = sender {
                let _ = tx.send_custom(EVT_DRAIN, String::new());
            }
        });
    }

    fn spawn_refresh_catalog(&self, state: &mut LauncherAppState, ctx: &AppContext) {
        if self.options.offline
            || self.options.config.is_legacy_single_app()
            || state.catalog_refreshing
        {
            return;
        }
        let settings = effective_catalog_settings(&self.options.config.catalog);
        if !settings.enabled {
            return;
        }
        state.catalog_refreshing = true;

        let cache_path = self.catalog_cache_path.clone();
        let download_client = self.settings.build_download_client().ok();
        let queue = Arc::clone(&self.queue);
        let sender = ctx.event_sender();

        std::thread::spawn(move || {
            let resolved = match download_client {
                Some(ref client) => refresh_catalog_with_client(client, &settings, &cache_path),
                None => refresh_catalog_with_fallback(&settings, &cache_path),
            };
            queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push_back(WorkerMessage::CatalogRefreshed {
                    catalog: Some(resolved.catalog),
                });
            if let Some(ref tx) = sender {
                let _ = tx.send_custom(EVT_DRAIN, String::new());
            }
        });
    }

    fn apply_catalog_update(
        &mut self,
        state: &mut LauncherAppState,
        catalog: &DemoCatalog,
        ctx: &AppContext,
    ) -> bool {
        let new_resolved =
            resolve_merged_games(&self.options.config, &self.options.launcher_dir, catalog);
        let unchanged = state.games.len() == new_resolved.len()
            && state
                .games
                .iter()
                .zip(&new_resolved)
                .all(|(existing, next)| existing.config == *next);
        if unchanged {
            return false;
        }

        let selected_game_id = state
            .selected_game_index()
            .and_then(|idx| state.games.get(idx))
            .map(|g| g.config.id.clone());
        let running_game_id = state
            .running_game_index
            .and_then(|idx| state.games.get(idx))
            .map(|g| g.config.id.clone());

        let mut prev_by_id: HashMap<String, GameRuntimeState> = state
            .games
            .drain(..)
            .map(|g| (g.config.id.clone(), g))
            .collect();

        let mut next_games = Vec::with_capacity(new_resolved.len());
        let mut newly_added_indices = Vec::new();
        for (idx, cfg) in new_resolved.into_iter().enumerate() {
            if let Some(mut existing) = prev_by_id.remove(&cfg.id) {
                existing.config = cfg;
                next_games.push(existing);
            } else {
                next_games.push(GameRuntimeState::new(&self.options.launcher_dir, cfg));
                newly_added_indices.push(idx);
            }
        }
        state.games = next_games;

        if let Some(ref sel_id) = selected_game_id {
            if let Some(new_idx) = state.games.iter().position(|g| g.config.id == *sel_id) {
                state.selected_nav_id = NAV_GAME_BASE + new_idx as u64;
            } else if !state.games.is_empty() {
                state.selected_nav_id = NAV_GAME_BASE;
            }
        }

        if let Some(ref run_id) = running_game_id {
            let new_run_idx = state.games.iter().position(|g| g.config.id == *run_id);
            state.running_game_index = new_run_idx;
            let mut guard = self
                .running_child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((ref mut stored_idx, _)) = *guard
                && let Some(idx) = new_run_idx
            {
                *stored_idx = idx;
            }
        }

        if !self.options.offline {
            for new_idx in newly_added_indices {
                self.spawn_check_game(state, new_idx, true, ctx);
            }
        }
        self.refresh_tray_ui(state);
        true
    }

    fn spawn_check_all(
        &mut self,
        state: &mut LauncherAppState,
        background: bool,
        ctx: &AppContext,
    ) {
        state.last_poll_at = Instant::now();
        self.spawn_refresh_catalog(state, ctx);
        for idx in 0..state.games.len() {
            self.spawn_check_game(state, idx, background, ctx);
        }
        if !self.options.offline && !background {
            self.settings.trigger_launcher_update_check();
        }
    }

    fn spawn_install_or_update_game(
        &self,
        state: &mut LauncherAppState,
        game_index: usize,
        force_verify_repair: bool,
        ctx: &mut AppContext,
    ) {
        if state.running_game_index == Some(game_index) {
            return;
        }
        let Some(game) = state.games.get_mut(game_index) else {
            return;
        };
        if game.busy {
            return;
        }
        game.busy = true;
        game.progress = 0.0;
        game.error_message = None;
        game.status = if force_verify_repair {
            GameStatusKind::Verifying
        } else if game.is_installed() {
            GameStatusKind::Updating
        } else {
            GameStatusKind::Installing
        };
        game.detail = DetailKind::Connecting;

        ctx.push_window_command(WindowCommand::SetTaskbarProgress {
            completed: 0,
            total: 100,
            state: TaskbarProgressState::Indeterminate,
        });

        let launcher_dir = self.options.launcher_dir.clone();
        let game_cfg = game.config.clone();
        let game_id = game_cfg.id.clone();
        let helper = self.options.config.launcher_update.updater_helper.clone();
        let profile = self.settings.active_network_profile();
        let queue = Arc::clone(&self.queue);
        let sender = ctx.event_sender();

        std::thread::spawn(move || {
            let q_prog = Arc::clone(&queue);
            let s_prog = sender.clone();
            let prog_game_id = game_id.clone();
            let sink = Arc::new(move |snap: unbound_updater::UpdateProgressSnapshot| {
                q_prog
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push_back(WorkerMessage::GameProgress {
                        game_id: prog_game_id.clone(),
                        ratio: snap.progress.unwrap_or(0.0),
                        downloaded_bytes: snap.downloaded_bytes,
                        total_bytes: snap.total_bytes,
                    });
                if let Some(ref tx) = s_prog {
                    let _ = tx.send_custom(EVT_DRAIN, String::new());
                }
            });

            let msg = match install_or_update_game_with_profile(
                &launcher_dir,
                &game_cfg,
                &helper,
                force_verify_repair,
                profile,
                sink,
            ) {
                Ok(report) => {
                    let install_state = detect_game_install_state(&launcher_dir, &game_cfg);
                    WorkerMessage::GameTaskDone {
                        game_id,
                        install_state,
                        target_version: report.target_version,
                    }
                }
                Err(err) => WorkerMessage::GameTaskFailed {
                    game_id,
                    error: err.to_string(),
                },
            };

            queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push_back(msg);
            if let Some(ref tx) = sender {
                let _ = tx.send_custom(EVT_DRAIN, String::new());
            }
        });
    }

    fn launch_game_at(&self, state: &mut LauncherAppState, game_index: usize) {
        if self.is_game_running() {
            return;
        }
        let Some(game) = state.games.get_mut(game_index) else {
            return;
        };
        if game.busy || !game.is_installed() {
            return;
        }
        match launch_game_process(&game.config) {
            Ok(child) => {
                *self
                    .running_child
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((game_index, child));
                state.running_game_index = Some(game_index);
                game.error_message = None;
                game.status = GameStatusKind::Running;
            }
            Err(err) => {
                game.error_message = Some(err.to_string());
            }
        }
    }

    fn uninstall_game_at(&self, state: &mut LauncherAppState, game_index: usize) {
        if state.running_game_index == Some(game_index) {
            return;
        }
        let Some(game) = state.games.get_mut(game_index) else {
            return;
        };
        if game.busy {
            return;
        }
        match uninstall_game(&self.options.launcher_dir, &game.config) {
            Ok(()) => {
                game.install_state = GameInstallState::NotInstalled;
                game.check_outcome = None;
                game.error_message = None;
                game.status = GameStatusKind::Uninstalled;
                game.detail = DetailKind::None;
            }
            Err(err) => {
                game.error_message = Some(err.to_string());
            }
        }
    }

    fn stop_running_demo_gracefully(
        &mut self,
        state: Option<&mut LauncherAppState>,
        reason: &str,
    ) -> Option<DemoStopOutcome> {
        let taken = {
            let mut guard = self
                .running_child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.take()
        };
        let (idx, mut child) = taken?;
        let outcome = stop_demo_process(&mut child, reason, DEFAULT_GRACEFUL_EXIT_TIMEOUT, None);
        *self
            .running_demo_health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.last_health_probe = None;
        if let Some(app_state) = state {
            app_state.running_game_index = None;
            if let Some(game) = app_state.games.get_mut(idx) {
                game.install_state =
                    detect_game_install_state(&self.options.launcher_dir, &game.config);
                game.status = match &game.install_state {
                    GameInstallState::Installed { version } => GameStatusKind::InstalledReady {
                        version: version.clone(),
                    },
                    GameInstallState::NotInstalled => GameStatusKind::ReadyToInstall,
                };
            }
        }
        Some(outcome)
    }

    fn poll_running_child(&mut self, state: &mut LauncherAppState) -> bool {
        let mut active_pid: Option<u32> = None;
        let exited = {
            let mut guard = self
                .running_child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((idx, ref mut child)) = *guard {
                match child.try_wait() {
                    Ok(Some(_)) | Err(_) => {
                        *guard = None;
                        Some(idx)
                    }
                    Ok(None) => {
                        active_pid = Some(child.id());
                        None
                    }
                }
            } else {
                None
            }
        };

        if let Some(idx) = exited {
            state.running_game_index = None;
            *self
                .running_demo_health
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            self.last_health_probe = None;
            if let Some(game) = state.games.get_mut(idx) {
                game.install_state =
                    detect_game_install_state(&self.options.launcher_dir, &game.config);
                game.status = match &game.install_state {
                    GameInstallState::Installed { version } => GameStatusKind::InstalledReady {
                        version: version.clone(),
                    },
                    GameInstallState::NotInstalled => GameStatusKind::ReadyToInstall,
                };
            }
            let zh = self.is_zh();
            if let Some(ref mut tray) = self.tray {
                tray.flush_deferred_notifications(zh);
            }
            return true;
        }

        if let Some(pid) = active_pid {
            let should_probe = self
                .last_health_probe
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
            if should_probe {
                self.last_health_probe = Some(Instant::now());
                let health_slot = Arc::clone(&self.running_demo_health);
                std::thread::spawn(move || {
                    let status = probe_demo_pid_health(pid, None, DEFAULT_HEALTH_PROBE_TIMEOUT);
                    *health_slot
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(status);
                });
            }
        }
        false
    }

    fn refresh_tray_ui(&self, state: &LauncherAppState) {
        if let Some(ref tray) = self.tray {
            let zh = self.is_zh();
            let primary_name = state
                .games
                .first()
                .map_or(if zh { "游戏" } else { "Game" }, |g| {
                    g.config.display_name(zh)
                });
            let has_update = state.any_update_available(self.settings.has_launcher_update());
            let tooltip = if has_update {
                if zh {
                    "Unbound Engine Hub - 有可用更新"
                } else {
                    "Unbound Engine Hub - Update available"
                }
            } else {
                "Unbound Engine Hub"
            };
            tray.set_attention(has_update, tooltip);
            tray.refresh_menu(state.window_hidden, primary_name, has_update, zh);
        }
    }

    fn show_window(&self, state: &mut LauncherAppState, ctx: &mut AppContext) {
        state.window_hidden = false;
        ctx.push_window_command(WindowCommand::SetVisible(true));
        ctx.push_window_command(WindowCommand::ActivateForeground);
        self.refresh_tray_ui(state);
    }

    fn hide_to_tray(&self, state: &mut LauncherAppState, ctx: &mut AppContext) {
        state.window_hidden = true;
        ctx.push_window_command(WindowCommand::HideAfterCleanPresent);
        self.refresh_tray_ui(state);
    }

    fn exit_launcher(&mut self, ctx: &mut AppContext) {
        let _ = self.stop_running_demo_gracefully(None, "hub_exit_launcher");
        self.shutdown_flag.store(true, Ordering::Relaxed);
        self.settings.on_exit();
        ctx.push_window_command(WindowCommand::ExitApp);
    }

    fn handle_tray_events(&mut self, state: &mut LauncherAppState, ctx: &mut AppContext) -> bool {
        let events = match &self.tray {
            Some(tray) => tray.drain_events(),
            None => return false,
        };
        if events.is_empty() {
            return false;
        }
        for ev in events {
            match ev {
                TrayEvent::Activated { .. } | TrayEvent::DoubleClicked { .. } => {
                    self.show_window(state, ctx);
                }
                TrayEvent::MenuCommand { menu_id, .. } => match menu_id {
                    id if id == TRAY_MENU_SHOW_HIDE => {
                        if state.window_hidden {
                            self.show_window(state, ctx);
                        } else {
                            self.hide_to_tray(state, ctx);
                        }
                    }
                    id if id == TRAY_MENU_PLAY_PRIMARY => {
                        if let Some(primary) = state.games.first() {
                            if primary.has_game_update() || !primary.is_installed() {
                                state.selected_nav_id = NAV_GAME_BASE;
                                self.show_window(state, ctx);
                                self.spawn_install_or_update_game(state, 0, false, ctx);
                            } else {
                                self.launch_game_at(state, 0);
                            }
                        }
                    }
                    id if id == TRAY_MENU_CHECK_UPDATES => {
                        self.spawn_check_all(state, false, ctx);
                    }
                    id if id == TRAY_MENU_SETTINGS => {
                        state.selected_nav_id = NAVIGATION_VIEW_SETTINGS_ID;
                        self.show_window(state, ctx);
                    }
                    id if id == TRAY_MENU_QUIT => {
                        self.exit_launcher(ctx);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        true
    }

    fn drain_worker_messages(
        &mut self,
        state: &mut LauncherAppState,
        ctx: &mut AppContext,
    ) -> bool {
        let messages: Vec<WorkerMessage> = {
            let mut guard = self
                .queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.drain(..).collect()
        };
        if messages.is_empty() {
            return false;
        }
        let game_running = self.is_game_running();

        for msg in messages {
            match msg {
                WorkerMessage::CatalogRefreshed { catalog } => {
                    state.catalog_refreshing = false;
                    if let Some(ref refreshed) = catalog {
                        let _ = self.apply_catalog_update(state, refreshed, ctx);
                    }
                }
                WorkerMessage::GameChecked {
                    game_id,
                    install_state,
                    outcome,
                    background,
                } => {
                    let mut notify_info: Option<(String, String, String, u64)> = None;
                    if let Some(game) = state.games.iter_mut().find(|g| g.config.id == game_id) {
                        game.checking = false;
                        game.install_state = install_state;
                        match outcome.as_ref() {
                            FastCheckOutcome::Skipped => {
                                game.status = match &game.install_state {
                                    GameInstallState::Installed { version } => {
                                        GameStatusKind::OfflineInstalled {
                                            version: version.clone(),
                                        }
                                    }
                                    GameInstallState::NotInstalled => {
                                        GameStatusKind::OfflineNotInstalled
                                    }
                                };
                            }
                            FastCheckOutcome::UpToDate { current_version } => {
                                game.error_message = None;
                                game.status = GameStatusKind::UpToDate {
                                    version: current_version.clone(),
                                };
                                game.detail = DetailKind::None;
                            }
                            FastCheckOutcome::TimedOutOrOffline { reason } => {
                                if !background {
                                    game.error_message = Some(reason.clone());
                                }
                                game.status = match &game.install_state {
                                    GameInstallState::Installed { version } => {
                                        GameStatusKind::CheckSkippedInstalled {
                                            version: version.clone(),
                                        }
                                    }
                                    GameInstallState::NotInstalled => {
                                        GameStatusKind::UnreachableServer
                                    }
                                };
                            }
                            FastCheckOutcome::LauncherUpdateRequired {
                                required_launcher_version,
                                game_summary,
                                ..
                            } => {
                                game.release_notes = None;
                                game.status = GameStatusKind::LauncherUpdateRequired {
                                    game_version: game_summary.target_version.clone(),
                                    required_launcher_version: required_launcher_version.clone(),
                                };
                                game.detail =
                                    DetailKind::DownloadSize(game_summary.delta.download_bytes);
                            }
                            FastCheckOutcome::GameUpdateAvailable { summary, .. } => {
                                game.error_message = None;
                                game.release_notes = None;
                                let installed = game.is_installed();
                                game.status = GameStatusKind::UpdateAvailable {
                                    target_version: summary.target_version.clone(),
                                    download_bytes: summary.delta.download_bytes,
                                    installed,
                                };
                                game.detail = DetailKind::None;
                                if installed {
                                    notify_info = Some((
                                        game.config.id.clone(),
                                        game.config
                                            .display_name(self.settings.locale.is_zh())
                                            .to_owned(),
                                        summary.target_version.clone(),
                                        summary.delta.download_bytes,
                                    ));
                                }
                            }
                        }
                        game.check_outcome = Some(*outcome);
                    }
                    let zh = self.is_zh();
                    if let (Some((id, name, ver, bytes)), Some(tray)) =
                        (notify_info, self.tray.as_mut())
                    {
                        tray.notify_game_update(&id, &name, &ver, bytes, game_running, zh);
                    }
                    self.refresh_tray_ui(state);
                }
                WorkerMessage::GameProgress {
                    game_id,
                    ratio,
                    downloaded_bytes,
                    total_bytes,
                } => {
                    if let Some(game) = state.games.iter_mut().find(|g| g.config.id == game_id) {
                        game.progress = ratio.clamp(0.0, 1.0);
                        game.detail = DetailKind::DownloadBytes {
                            downloaded: downloaded_bytes,
                            total: total_bytes,
                        };
                    }
                    ctx.push_window_command(WindowCommand::SetTaskbarProgress {
                        completed: (ratio.clamp(0.0, 1.0) * 100.0).round() as u64,
                        total: 100,
                        state: TaskbarProgressState::Normal,
                    });
                }
                WorkerMessage::GameTaskDone {
                    game_id,
                    install_state,
                    target_version,
                } => {
                    if let Some(game) = state.games.iter_mut().find(|g| g.config.id == game_id) {
                        game.busy = false;
                        game.progress = 1.0;
                        game.install_state = install_state.clone();
                        game.check_outcome = match install_state {
                            GameInstallState::Installed { version } => {
                                Some(FastCheckOutcome::UpToDate {
                                    current_version: version,
                                })
                            }
                            GameInstallState::NotInstalled => None,
                        };
                        game.status = GameStatusKind::TaskDone {
                            version: target_version,
                        };
                        game.detail = DetailKind::None;
                        game.error_message = None;
                    }
                    ctx.push_window_command(WindowCommand::SetTaskbarProgress {
                        completed: 0,
                        total: 0,
                        state: TaskbarProgressState::NoProgress,
                    });
                    self.refresh_tray_ui(state);
                }
                WorkerMessage::GameTaskFailed { game_id, error } => {
                    if let Some(game) = state.games.iter_mut().find(|g| g.config.id == game_id) {
                        game.busy = false;
                        game.error_message = Some(error);
                        game.status = GameStatusKind::TaskFailed;
                    }
                    ctx.push_window_command(WindowCommand::SetTaskbarProgress {
                        completed: 0,
                        total: 0,
                        state: TaskbarProgressState::Error,
                    });
                }
            }
        }
        true
    }
}

fn draw_text(ui: &mut ViewBuilder<'_>, key: u64, text: &str, size: f32, weight: u16, color: Token) {
    let mut desc = RichTextLineDesc::new(Rect::ZERO, text, Vec::new()).with_default_color(color);
    desc.base_style.font_size = size;
    desc.base_style.weight = weight;
    ui.rich_text_line(key, desc);
}

fn draw_text_wrapped(
    ui: &mut ViewBuilder<'_>,
    key: u64,
    text: &str,
    size: f32,
    weight: u16,
    color: Token,
) {
    let mut desc = RichTextLineDesc::wrapped(text, Vec::new()).with_default_color(color);
    desc.base_style.font_size = size;
    desc.base_style.weight = weight;
    ui.rich_text_line(key, desc);
}

fn fluent_card(gap: f32, padding: f32) -> RawNodeDesc {
    let mut card = RawNodeDesc::container()
        .column()
        .gap(gap)
        .padding(Edges::all(padding))
        .radius(8.0)
        .fill_token(u32::from(Token::CARD_BG.raw()))
        .border(u32::from(Token::CARD_BORDER.raw()), 1.0);
    card.width = Dim::percent(100.0);
    card.min_width = Dim::px(0.0);
    card
}

fn render_meta_row(
    ui: &mut ViewBuilder<'_>,
    row_key: u64,
    label_key: u64,
    value_key: u64,
    label: &str,
    value: &str,
) {
    let mut row_desc = RawNodeDesc::container()
        .row()
        .width(Dim::percent(100.0))
        .align(Align::Center)
        .gap(16.0);
    row_desc.min_width = Dim::px(0.0);
    ui.container(row_key, row_desc, |rv| {
        let mut label_layout = RawNodeDesc::container().width(Dim::px(112.0));
        label_layout.flex_shrink = 0.0;
        rv.container(label_key.wrapping_add(0x10_0000), label_layout, |lc| {
            draw_text(lc, label_key, label, 12.0, 400, Token::TEXT_SECONDARY);
        });

        let mut val_layout = RawNodeDesc::container();
        val_layout.flex_grow = 1.0;
        val_layout.min_width = Dim::px(0.0);
        rv.container(value_key.wrapping_add(0x10_0000), val_layout, |vc| {
            draw_text_wrapped(vc, value_key, value, 13.0, 400, Token::TEXT_PRIMARY);
        });
    });
}

fn render_game_detail_page(
    view: &mut ViewBuilder<'_>,
    game: &GameRuntimeState,
    is_running: bool,
    zh: bool,
) {
    let (badge_label, badge_variant) = if is_running {
        (
            if zh {
                "运行中".to_owned()
            } else {
                "Running".to_owned()
            },
            BadgeVariant::Success,
        )
    } else if game.busy {
        (
            if zh {
                "处理中".to_owned()
            } else {
                "Working".to_owned()
            },
            BadgeVariant::Primary,
        )
    } else if let Some(req_ver) = game.requires_launcher_update() {
        (
            if zh {
                format!("需 Hub v{req_ver}")
            } else {
                format!("Needs Hub v{req_ver}")
            },
            BadgeVariant::Warning,
        )
    } else if let Some(FastCheckOutcome::GameUpdateAvailable { summary, .. }) = &game.check_outcome
    {
        (
            if game.is_installed() {
                if zh {
                    format!("可更新 v{}", summary.target_version)
                } else {
                    format!("Update v{}", summary.target_version)
                }
            } else if zh {
                format!("v{} 可安装", summary.target_version)
            } else {
                format!("v{} available", summary.target_version)
            },
            BadgeVariant::Primary,
        )
    } else {
        match &game.install_state {
            GameInstallState::NotInstalled => (
                if zh {
                    "未安装".to_owned()
                } else {
                    "Not installed".to_owned()
                },
                BadgeVariant::Neutral,
            ),
            GameInstallState::Installed { version } => {
                (format!("v{version}"), BadgeVariant::Neutral)
            }
        }
    };

    view.navigation_content_page_default(keys::CONTENT_SCROLL, |v| {
        v.page_header(
            keys::PAGE_HEADER,
            game.config.display_name(zh),
            game.config.display_description(zh),
            &[],
            |actions| {
                actions.badge(
                    keys::STATUS_BADGE,
                    BadgeDesc::tag(badge_label).variant(badge_variant),
                );
            },
        );

        v.row_center(keys::ACTION_ROW, 10.0, |av| {
            let primary_label = if is_running {
                if zh { "运行中…" } else { "Running..." }
            } else if game.busy {
                if zh { "处理中…" } else { "Working..." }
            } else if game.requires_launcher_update().is_some() {
                if zh { "更新启动器" } else { "Update Hub" }
            } else if !game.is_installed() {
                if zh { "立即安装" } else { "Install" }
            } else if game.has_game_update() {
                if zh {
                    "更新并启动"
                } else {
                    "Update & Play"
                }
            } else if zh {
                "开始游玩"
            } else {
                "Play"
            };

            let primary_btn = ButtonDesc::new(Rect::ZERO, primary_label)
                .with_variant(ButtonVariant::Primary)
                .with_size(ButtonSize::Lg)
                .with_loading(is_running || game.busy);
            let mut primary_layout = RawNodeDesc::container();
            primary_layout.min_width = Dim::px(PRIMARY_CTA_MIN_WIDTH);
            primary_layout.flex_shrink = 0.0;
            av.add_with_layout(keys::BTN_PRIMARY, primary_layout, primary_btn);

            if game.is_installed()
                && !is_running
                && !game.busy
                && (game.has_game_update() || game.requires_launcher_update().is_some())
            {
                let sec_label = if zh {
                    "直接启动当前版本"
                } else {
                    "Launch current"
                };
                av.button(
                    keys::BTN_SECONDARY,
                    ButtonDesc::new(Rect::ZERO, sec_label)
                        .with_variant(ButtonVariant::Secondary)
                        .with_size(ButtonSize::Lg),
                );
            } else if !game.busy {
                let sec_label = if zh {
                    "检查更新"
                } else {
                    "Check for updates"
                };
                let sec_btn = ButtonDesc::new(Rect::ZERO, sec_label)
                    .with_variant(ButtonVariant::Secondary)
                    .with_size(ButtonSize::Lg)
                    .with_loading(game.checking);
                av.button(keys::BTN_SECONDARY, sec_btn);
            }
        });

        if game.is_installed() && !is_running && !game.busy {
            v.row_center(keys::TOOL_ROW, 8.0, |tv| {
                tv.button(
                    keys::BTN_VERIFY,
                    ButtonDesc::new(
                        Rect::ZERO,
                        if zh {
                            "校验与修复"
                        } else {
                            "Verify & repair"
                        },
                    )
                    .with_variant(ButtonVariant::Subtle)
                    .with_size(ButtonSize::Sm),
                );
                tv.button(
                    keys::BTN_OPEN_FOLDER,
                    ButtonDesc::new(Rect::ZERO, if zh { "打开目录" } else { "Open folder" })
                        .with_variant(ButtonVariant::Subtle)
                        .with_size(ButtonSize::Sm),
                );
                tv.button(
                    keys::BTN_UNINSTALL,
                    ButtonDesc::new(Rect::ZERO, if zh { "卸载" } else { "Uninstall" })
                        .with_variant(ButtonVariant::Subtle)
                        .with_size(ButtonSize::Sm),
                );
            });
        }

        let status_text = game.format_status(zh);
        let detail_text = format_detail(&game.detail, zh);
        let version_value = match &game.install_state {
            GameInstallState::Installed { version } => format!("v{version}"),
            GameInstallState::NotInstalled => {
                if zh {
                    "尚未安装".to_owned()
                } else {
                    "Not installed".to_owned()
                }
            }
        };
        let path_value = game.config.game_dir.display().to_string();

        v.section_stack(keys::SECTION_STACK, SectionDensity::Spacious, |stack| {
            stack.section(
                keys::SEC_OVERVIEW,
                if zh {
                    "状态与安装信息"
                } else {
                    "Status & installation"
                },
                |sec| {
                    sec.item(keys::PROGRESS_PANEL, |iv| {
                        iv.container(keys::META_CARD, fluent_card(12.0, 20.0), |pv| {
                            draw_text_wrapped(
                                pv,
                                keys::PROGRESS_STATUS,
                                &status_text,
                                14.0,
                                600,
                                Token::TEXT_PRIMARY,
                            );
                            if let Some(ref detail) = detail_text {
                                draw_text_wrapped(
                                    pv,
                                    keys::PROGRESS_DETAIL,
                                    detail,
                                    12.0,
                                    400,
                                    Token::TEXT_SECONDARY,
                                );
                            }
                            if game.busy {
                                pv.progress(
                                    keys::PROGRESS_BAR,
                                    ProgressDesc::new(Rect::ZERO).value(game.progress),
                                );
                            }
                            render_meta_row(
                                pv,
                                keys::META_VERSION_ROW,
                                keys::META_VERSION_LABEL,
                                keys::META_VERSION_VALUE,
                                if zh {
                                    "当前版本"
                                } else {
                                    "Installed version"
                                },
                                &version_value,
                            );
                            render_meta_row(
                                pv,
                                keys::META_PATH_ROW,
                                keys::META_PATH_LABEL,
                                keys::META_PATH_VALUE,
                                if zh { "安装目录" } else { "Install folder" },
                                &path_value,
                            );
                        });
                    });
                },
            );

            if let Some(ref notes) = game.release_notes {
                let trimmed = notes.trim();
                if !trimmed.is_empty() {
                    stack.section(
                        keys::SEC_NOTES,
                        if zh { "更新说明" } else { "Release notes" },
                        |sec| {
                            sec.item(keys::NOTES_CARD, |iv| {
                                iv.container(keys::NOTES_CARD + 1, fluent_card(6.0, 20.0), |nv| {
                                    for (idx, line) in trimmed.lines().take(24).enumerate() {
                                        draw_text_wrapped(
                                            nv,
                                            keys::NOTES_LINE_BASE + idx as u64,
                                            line,
                                            13.0,
                                            400,
                                            Token::TEXT_SECONDARY,
                                        );
                                    }
                                });
                            });
                        },
                    );
                }
            }
        });

        if let Some(ref err) = game.error_message {
            v.alert(
                keys::ALERT_BOX,
                AlertDesc::new(Rect::ZERO, Severity::Warning, err),
            );
        }
    });
}

fn render_empty_library_page(view: &mut ViewBuilder<'_>, zh: bool) {
    view.navigation_content_page_default(keys::CONTENT_SCROLL, |v| {
        v.container(keys::EMPTY_STATE_CARD, fluent_card(8.0, 24.0), |cv| {
            draw_text_wrapped(
                cv,
                keys::EMPTY_STATE_TEXT,
                if zh {
                    "尚未配置任何托管应用或示例，请检查 launcher.toml 配置。"
                } else {
                    "No managed apps or demos configured. Check launcher.toml."
                },
                14.0,
                400,
                Token::TEXT_SECONDARY,
            );
        });
    });
}

impl Application for StandaloneLauncherApp {
    type State = LauncherAppState;

    fn register_capabilities(&self, registrar: &mut CapabilityRegistrar) {
        if let Some(provider) = self
            .settings
            .updater_capability_provider(self.updater_job_manager.clone())
        {
            register_updater_capability_provider(registrar, provider);
        }
    }

    fn app_version_info(&self) -> Option<AppVersionInfo> {
        Some(AppVersionInfo::new("unbound-engine-hub", LAUNCHER_VERSION))
    }

    fn on_health_check(&self, state: &Self::State, _ctx: &AppContext) -> Option<serde_json::Value> {
        let running_pid = self
            .running_child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|(idx, child)| (*idx, child.id()));
        let demo_health = self
            .running_demo_health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        Some(json!({
            "launcherVersion": LAUNCHER_VERSION,
            "gameCount": state.games.len(),
            "updaterReady": self.settings.updater_runtime().is_some(),
            "runningDemo": running_pid.map(|(idx, pid)| json!({
                "index": idx,
                "pid": pid,
                "health": demo_health,
            })),
        }))
    }

    fn on_graceful_exit(
        &mut self,
        state: &mut Self::State,
        _ctx: &mut AppContext,
    ) -> GracefulExitDecision {
        let _ = self.stop_running_demo_gracefully(Some(state), "hub_graceful_exit");
        GracefulExitDecision::Allow
    }

    fn on_app_exit(&mut self, state: &mut Self::State, _ctx: &mut AppContext) {
        let _ = self.stop_running_demo_gracefully(Some(state), "hub_app_exit");
        self.shutdown_flag.store(true, Ordering::Relaxed);
        self.settings.on_exit();
    }

    fn init(&mut self, ctx: &mut AppContext) -> Self::State {
        self.settings.sync_to_context(ctx);
        let theme = self.settings.effective_theme();

        let initial_catalog = load_initial_catalog(&self.catalog_cache_path);
        let resolved_games = resolve_merged_games(
            &self.options.config,
            &self.options.launcher_dir,
            &initial_catalog.catalog,
        );
        let games: Vec<GameRuntimeState> = resolved_games
            .into_iter()
            .map(|g| GameRuntimeState::new(&self.options.launcher_dir, g))
            .collect();
        let zh = self.is_zh();
        let primary_name = games
            .first()
            .map_or(if zh { "Unbound 游戏" } else { "Unbound Game" }, |g| {
                g.config.display_name(zh)
            })
            .to_owned();

        let tray_sender = ctx.event_sender();
        let tray_waker: Option<Arc<dyn Fn() + Send + Sync>> = tray_sender.map(|tx| {
            Arc::new(move || {
                let _ = tx.send_custom(EVT_TRAY, String::new());
            }) as Arc<dyn Fn() + Send + Sync>
        });
        let tray = LauncherTray::mount_default(theme, &primary_name, zh, tray_waker);
        if tray.is_mounted() {
            self.tray = Some(tray);
        }

        if let Some(tick_tx) = ctx.event_sender() {
            let shutdown = Arc::clone(&self.shutdown_flag);
            std::thread::spawn(move || {
                while !shutdown.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(1));
                    if shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    if !tick_tx.send_custom(EVT_TICK, String::new()) {
                        break;
                    }
                }
            });
        }

        let mut state = LauncherAppState {
            games,
            selected_nav_id: NAV_GAME_BASE,
            window_width: WINDOW_WIDTH as f32,
            window_height: WINDOW_HEIGHT as f32,
            window_hidden: self.options.start_minimized,
            last_poll_at: Instant::now(),
            running_game_index: None,
            catalog_refreshing: false,
        };

        if self.options.start_minimized && self.tray.is_some() {
            ctx.push_window_command(WindowCommand::HideAfterCleanPresent);
        }

        if !self.options.offline {
            self.settings.hydrate_updater();
            self.spawn_check_all(&mut state, true, ctx);
        }
        self.refresh_tray_ui(&state);
        state
    }

    fn reduce(
        &mut self,
        state: &mut Self::State,
        event: AppEvent,
        ctx: &mut AppContext,
    ) -> EventOutcome {
        let mut dirty = false;

        let nav_selected = ctx
            .state_store()
            .get::<NavigationViewState>(keys::NAV_VIEW)
            .and_then(|s| s.selected_item_id);
        if let Some(selected) = nav_selected
            && selected != state.selected_nav_id
        {
            state.selected_nav_id = selected;
            dirty = true;
        }

        match event {
            AppEvent::Resize { size } => {
                state.window_width = size.x;
                state.window_height = size.y;
                dirty = true;
            }
            AppEvent::CloseRequested => {
                if self.tray.is_some()
                    && self.settings.resolve_close_action() == LauncherCloseAction::MinimizeToTray
                {
                    self.hide_to_tray(state, ctx);
                } else {
                    self.exit_launcher(ctx);
                }
                return EventOutcome::new(DirtyFlags::PAINT);
            }
            AppEvent::Custom { id: EVT_DRAIN, .. } => {
                dirty |= self.drain_worker_messages(state, ctx);
            }
            AppEvent::Custom { id: EVT_TRAY, .. } => {
                dirty |= self.handle_tray_events(state, ctx);
            }
            AppEvent::Custom { id: EVT_TICK, .. } => {
                if let Some(ref tray) = self.tray {
                    tray.report_heartbeat();
                }
                self.settings.sync_updater_state();
                dirty |= self.handle_tray_events(state, ctx);
                dirty |= self.poll_running_child(state);
                if let Some(interval) = self.poll_interval
                    && state.last_poll_at.elapsed() >= interval
                {
                    self.spawn_check_all(state, true, ctx);
                    dirty = true;
                }
            }
            AppEvent::Click { node, .. } => {
                if state.selected_nav_id == NAVIGATION_VIEW_SETTINGS_ID {
                    let outcome = self.settings.handle_click(node, ctx);
                    if outcome.exit_after_handoff {
                        self.exit_launcher(ctx);
                        return EventOutcome::new(DirtyFlags::PAINT);
                    }
                    if outcome.changed {
                        if let Some(ref tray) = self.tray {
                            tray.sync_theme(self.settings.effective_theme());
                        }
                        self.refresh_tray_ui(state);
                        dirty = true;
                    }
                } else {
                    match node {
                        keys::BTN_PRIMARY => {
                            if let Some(idx) = state.selected_game_index() {
                                let (requires_launcher, installed, has_update) =
                                    if let Some(g) = state.games.get(idx) {
                                        (
                                            g.requires_launcher_update().is_some(),
                                            g.is_installed(),
                                            g.has_game_update(),
                                        )
                                    } else {
                                        (false, false, false)
                                    };
                                if requires_launcher {
                                    state.selected_nav_id = NAVIGATION_VIEW_SETTINGS_ID;
                                    self.settings.open_updates_module();
                                    if !self.options.offline {
                                        self.settings.trigger_launcher_update_check();
                                    }
                                } else if !installed || has_update {
                                    self.spawn_install_or_update_game(state, idx, false, ctx);
                                } else {
                                    self.launch_game_at(state, idx);
                                }
                                dirty = true;
                            }
                        }
                        keys::BTN_SECONDARY => {
                            if let Some(idx) = state.selected_game_index() {
                                let launch_current = state.games.get(idx).is_some_and(|g| {
                                    g.is_installed()
                                        && (g.has_game_update()
                                            || g.requires_launcher_update().is_some())
                                });
                                if launch_current {
                                    self.launch_game_at(state, idx);
                                } else {
                                    self.spawn_check_game(state, idx, false, ctx);
                                }
                                dirty = true;
                            }
                        }
                        keys::BTN_VERIFY => {
                            if let Some(idx) = state.selected_game_index() {
                                self.spawn_install_or_update_game(state, idx, true, ctx);
                                dirty = true;
                            }
                        }
                        keys::BTN_OPEN_FOLDER => {
                            if let Some(idx) = state.selected_game_index()
                                && let Some(g) = state.games.get_mut(idx)
                                && let Err(err) = open_folder_in_file_manager(&g.config.game_dir)
                            {
                                g.error_message = Some(err.to_string());
                                dirty = true;
                            }
                        }
                        keys::BTN_UNINSTALL => {
                            if let Some(idx) = state.selected_game_index() {
                                self.uninstall_game_at(state, idx);
                                dirty = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            AppEvent::Drag { node, .. } | AppEvent::DragStart { node, .. } => {
                if state.selected_nav_id == NAVIGATION_VIEW_SETTINGS_ID
                    && self.settings.handle_drag(node, ctx).changed
                {
                    if let Some(ref tray) = self.tray {
                        tray.sync_theme(self.settings.effective_theme());
                    }
                    dirty = true;
                }
            }
            AppEvent::Text { .. } | AppEvent::Key { .. } => {
                if state.selected_nav_id == NAVIGATION_VIEW_SETTINGS_ID
                    && self.settings.sync_text_inputs(ctx)
                {
                    dirty = true;
                }
            }
            _ => {}
        }

        if dirty {
            EventOutcome::new(DirtyFlags::LAYOUT | DirtyFlags::PAINT)
        } else {
            EventOutcome::default()
        }
    }

    fn view(&mut self, state: &Self::State, view: &mut ViewBuilder<'_>) {
        let zh = self.is_zh();

        let root_desc = RawNodeDesc::container()
            .column()
            .width(Dim::percent(100.0))
            .height(Dim::percent(100.0));

        view.container(keys::ROOT_COLUMN, root_desc, |root| {
            let title_bar = TitleBarDesc::new("Unbound Engine Hub")
                .subtitle(format!("v{LAUNCHER_VERSION}"))
                .height(TITLE_BAR_HEIGHT)
                .show_title(true)
                .show_minimize(true)
                .show_maximize(true)
                .show_close(true)
                .show_bottom_divider(false)
                .backdrop_mode(TitleBarBackdropMode::Transparent);
            root.title_bar_with(title_bar);

            let mut body_desc = RawNodeDesc::container().row().width(Dim::percent(100.0));
            body_desc.flex_grow = 1.0;
            body_desc.min_width = Dim::px(0.0);
            body_desc.min_height = Dim::px(0.0);

            root.container(keys::BODY_ROW, body_desc, |body| {
                let nav_desc = self.build_nav_desc(state);
                let mut nav_layout_desc = RawNodeDesc::container()
                    .width(Dim::px(NAV_PANE_WIDTH))
                    .height(Dim::percent(100.0));
                nav_layout_desc.flex_shrink = 0.0;
                body.add_with_layout(keys::NAV_VIEW, nav_layout_desc, nav_desc);

                let mut pane_desc = RawNodeDesc::container()
                    .column()
                    .height(Dim::percent(100.0));
                pane_desc.flex_grow = 1.0;
                pane_desc.min_width = Dim::px(0.0);
                pane_desc.min_height = Dim::px(0.0);

                body.container(keys::CONTENT_PANE, pane_desc, |pane| {
                    if state.selected_nav_id == NAVIGATION_VIEW_SETTINGS_ID {
                        self.settings.render_into(pane);
                    } else if let Some(idx) = state.selected_game_index()
                        && let Some(game) = state.games.get(idx)
                    {
                        render_game_detail_page(
                            pane,
                            game,
                            state.running_game_index == Some(idx),
                            zh,
                        );
                    } else {
                        render_empty_library_page(pane, zh);
                    }
                });
            });
        });
    }
}

pub fn run_launcher_window(
    options: LauncherWindowOptions,
) -> Result<(), crate::runner::LauncherError> {
    let app = StandaloneLauncherApp::new(options);
    let window_config = WindowConfig {
        title: "Unbound Engine Hub".to_owned(),
        width: WINDOW_WIDTH,
        height: WINDOW_HEIGHT,
        min_width: MIN_WINDOW_WIDTH,
        min_height: MIN_WINDOW_HEIGHT,
        resizable: true,
        decorations: false,
        position: WindowPosition::CenterPrimary,
        backdrop: Some(WindowBackdropMaterial::Mica),
        corner_preference: WindowCornerPreference::Round,
        ..WindowConfig::default()
    };

    let control_plane_config = ControlPlaneConfig::default()
        .with_policy(ControlPlanePolicy::Enabled)
        .with_app_name("unbound-engine-hub");
    let run_opts = WindowedRunOptions::new(HostProfile::DesktopApp, window_config, app)
        .with_control_plane_config(control_plane_config);
    run_windowed_with_options(run_opts).map_err(|err| {
        crate::runner::LauncherError::Update(format!("launcher window exited with error: {err}"))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use unbound_app::{AppRuntime, PointerButton};
    use unbound_math::Vec2;
    use unbound_settings::{
        SETTINGS_SEARCH_INPUT_KEY, STANDARD_GENERAL_MODULE_ID, SettingsModuleId, encode_action_key,
    };

    use crate::settings::SETTINGS_VIEW_HOST_KEY;

    fn build_test_runtime() -> (tempfile::TempDir, AppRuntime<StandaloneLauncherApp>) {
        let dir = tempfile::tempdir().expect("create temp dir for launcher UI test");
        let launcher_dir = dir.path().to_path_buf();
        let settings_path = launcher_dir.join("settings.json");
        let options = LauncherWindowOptions {
            config: LauncherConfig::default_standalone(),
            launcher_dir: launcher_dir.clone(),
            current_exe: launcher_dir.join("unbound-engine-hub"),
            offline: true,
            start_minimized: false,
        };
        let settings = LauncherSettingsHost::load_from_path(settings_path, true);
        let cache_path = launcher_dir.join("catalog-cache.json");
        let app = StandaloneLauncherApp::with_settings_and_cache(options, settings, cache_path);
        let mut rt = AppRuntime::with_host_capabilities(
            app,
            Vec2::new(WINDOW_WIDTH as f32, WINDOW_HEIGHT as f32),
            HostProfile::DesktopApp.capabilities(),
        );
        let _ = rt.frame(0.0);
        let _ = rt.drain_window_commands();
        (dir, rt)
    }

    fn click_point(rt: &mut AppRuntime<StandaloneLauncherApp>, pos: Vec2) {
        let _ = rt.pointer_move(pos);
        let _ = rt.pointer_down(pos, PointerButton::Left);
        let _ = rt.pointer_up(pos, PointerButton::Left);
        let _ = rt.frame(0.016);
    }

    #[test]
    fn title_bar_and_nav_view_do_not_overlap_and_title_bar_drags() {
        let (_dir, mut rt) = build_test_runtime();

        let nav_rect = rt
            .widget_rect(keys::NAV_VIEW)
            .expect("NAV_VIEW must be laid out");
        let content_rect = rt
            .widget_rect(keys::CONTENT_PANE)
            .expect("CONTENT_PANE must be laid out");

        assert!(
            nav_rect.origin.y >= TITLE_BAR_HEIGHT - 0.5,
            "NAV_VIEW top ({}) must sit below title bar ({TITLE_BAR_HEIGHT}) without overlapping",
            nav_rect.origin.y
        );
        assert!(
            (nav_rect.size.x - NAV_PANE_WIDTH).abs() <= 1.0,
            "NAV_VIEW width ({}) must be constrained to NAV_PANE_WIDTH ({NAV_PANE_WIDTH})",
            nav_rect.size.x
        );
        assert!(
            content_rect.origin.x >= nav_rect.max().x - 0.5,
            "CONTENT_PANE left ({}) must start to the right of NAV_VIEW ({})",
            content_rect.origin.x,
            nav_rect.max().x
        );
        assert!(
            content_rect.origin.y >= TITLE_BAR_HEIGHT - 0.5,
            "CONTENT_PANE top ({}) must sit below title bar ({TITLE_BAR_HEIGHT})",
            content_rect.origin.y
        );

        let drag_pos = Vec2::new(400.0, TITLE_BAR_HEIGHT * 0.5);
        let _ = rt.pointer_move(drag_pos);
        let _ = rt.pointer_down(drag_pos, PointerButton::Left);
        let cmds = rt.drain_window_commands();
        assert!(
            cmds.contains(&WindowCommand::StartDrag),
            "clicking blank title bar at {drag_pos:?} must emit WindowCommand::StartDrag, got {cmds:?}"
        );
    }

    #[test]
    fn settings_sidebar_and_controls_are_clickable() {
        let (_dir, mut rt) = build_test_runtime();

        let nav_rect = rt
            .widget_rect(keys::NAV_VIEW)
            .expect("NAV_VIEW must be laid out");

        let settings_footer_pos = Vec2::new(nav_rect.origin.x + 80.0, nav_rect.max().y - 24.0);
        click_point(&mut rt, settings_footer_pos);
        assert_eq!(
            rt.state().selected_nav_id,
            NAVIGATION_VIEW_SETTINGS_ID,
            "clicking Settings footer item must switch selected_nav_id to Settings"
        );

        let host_rect = rt
            .widget_rect(SETTINGS_VIEW_HOST_KEY)
            .expect("SETTINGS_VIEW_HOST_KEY must render when Settings is selected");
        assert!(
            host_rect.origin.x >= nav_rect.max().x - 0.5 && host_rect.size.x > 600.0,
            "settings host rect {host_rect:?} must sit beside NAV_VIEW without overlap"
        );

        assert_eq!(
            rt.app().settings.controller.view_state().active_module,
            SettingsModuleId::Custom(STANDARD_GENERAL_MODULE_ID.to_owned())
        );

        let second_module_rect = rt
            .widget_rect(encode_action_key(0x0001, 1))
            .expect("second settings sidebar item must render");
        click_point(&mut rt, second_module_rect.center());
        assert_ne!(
            rt.app().settings.controller.view_state().active_module,
            SettingsModuleId::Custom(STANDARD_GENERAL_MODULE_ID.to_owned()),
            "clicking second Settings sidebar item must switch active module"
        );

        let first_module_rect = rt
            .widget_rect(encode_action_key(0x0001, 0))
            .expect("first settings sidebar item must render");
        click_point(&mut rt, first_module_rect.center());
        assert_eq!(
            rt.app().settings.controller.view_state().active_module,
            SettingsModuleId::Custom(STANDARD_GENERAL_MODULE_ID.to_owned()),
            "clicking first Settings sidebar item must switch back to General"
        );

        let search_rect = rt
            .widget_rect(SETTINGS_SEARCH_INPUT_KEY)
            .expect("SETTINGS_SEARCH_INPUT_KEY must render inside Settings");
        assert!(
            search_rect.origin.x > host_rect.origin.x && search_rect.max().x <= WINDOW_WIDTH as f32,
            "settings search input {search_rect:?} must lie within viewport"
        );
        click_point(&mut rt, search_rect.center());
    }

    #[test]
    fn game_detail_buttons_and_builtin_settings_updates_work() {
        let (_dir, mut rt) = build_test_runtime();

        let nav_rect = rt
            .widget_rect(keys::NAV_VIEW)
            .expect("NAV_VIEW must be laid out");
        let primary_rect = rt
            .widget_rect(keys::BTN_PRIMARY)
            .expect("BTN_PRIMARY must render on Game Detail page");
        let secondary_rect = rt
            .widget_rect(keys::BTN_SECONDARY)
            .expect("BTN_SECONDARY must render on Game Detail page");

        assert!(
            primary_rect.origin.x >= nav_rect.max().x,
            "BTN_PRIMARY {primary_rect:?} must not be overlapped by NAV_VIEW {nav_rect:?}"
        );
        assert!(
            secondary_rect.origin.x >= primary_rect.max().x,
            "BTN_SECONDARY {secondary_rect:?} must sit to the right of BTN_PRIMARY {primary_rect:?}"
        );

        let settings_footer_pos = Vec2::new(nav_rect.origin.x + 80.0, nav_rect.max().y - 24.0);
        click_point(&mut rt, settings_footer_pos);
        assert_eq!(rt.state().selected_nav_id, NAVIGATION_VIEW_SETTINGS_ID);
        assert_eq!(
            rt.app()
                .settings
                .controller
                .view_state()
                .updates_runtime
                .current_version,
            LAUNCHER_VERSION
        );
    }

    #[test]
    fn sidebar_lists_and_switches_all_two_default_demos() {
        let (_dir, mut rt) = build_test_runtime();

        assert_eq!(rt.state().games.len(), 2);
        assert_eq!(rt.state().selected_nav_id, NAV_GAME_BASE);
        assert_eq!(rt.state().selected_game_index(), Some(0));

        assert_eq!(
            rt.state().games[0].config.display_name(false),
            "Vampire Survivor Demo"
        );
        assert_eq!(
            rt.state().games[0].config.display_name(true),
            "吸血鬼幸存者演示"
        );
        assert_eq!(
            rt.state().games[1].config.display_name(false),
            "3D Diorama Puzzle Demo"
        );
        assert_eq!(
            rt.state().games[1].config.display_name(true),
            "3D 立体箱庭解谜演示"
        );

        let unique_dirs: std::collections::HashSet<PathBuf> = rt
            .state()
            .games
            .iter()
            .map(|g| g.config.game_dir.clone())
            .collect();
        assert_eq!(unique_dirs.len(), 2);

        let nav_rect = rt
            .widget_rect(keys::NAV_VIEW)
            .expect("NAV_VIEW must be laid out");

        let nav_item_positions = [
            Vec2::new(nav_rect.origin.x + 80.0, nav_rect.origin.y + 52.0),
            Vec2::new(nav_rect.origin.x + 80.0, nav_rect.origin.y + 92.0),
        ];
        for (expected_idx, pos) in nav_item_positions.into_iter().enumerate() {
            click_point(&mut rt, pos);
            assert_eq!(
                rt.state().selected_game_index(),
                Some(expected_idx),
                "clicking demo sidebar item {expected_idx} at {pos:?} must switch active game"
            );
            assert!(
                rt.widget_rect(keys::BTN_PRIMARY).is_some(),
                "BTN_PRIMARY must render for demo {expected_idx}"
            );
        }
    }

    #[test]
    fn dynamic_remote_catalog_update_renders_new_demo_in_sidebar_with_i18n() {
        let (_dir, mut rt) = build_test_runtime();

        assert_eq!(rt.state().games.len(), 2);
        let nav_rect = rt
            .widget_rect(keys::NAV_VIEW)
            .expect("NAV_VIEW must be laid out");
        click_point(
            &mut rt,
            Vec2::new(nav_rect.origin.x + 80.0, nav_rect.origin.y + 92.0),
        );
        assert_eq!(rt.state().selected_game_index(), Some(1));
        let selected_id_before = rt.state().games[1].config.id.clone();

        let mut updated_catalog = crate::catalog::bundled_catalog();
        updated_catalog
            .games
            .push(crate::catalog::CatalogGameEntry {
                id: "dev.unbound.racing-demo".to_owned(),
                name: "Arcade Racing Demo".to_owned(),
                name_zh: Some("街机竞速演示".to_owned()),
                description: "Dynamically discovered 3rd demo without recompilation.".to_owned(),
                description_zh: Some("无需重新编译动态发现的 3D 竞速演示。".to_owned()),
                executable: "racing-demo.exe".to_owned(),
                working_dir: None,
                github_repo: "unbound-ui/unbound-engine-demo-racing".to_owned(),
                channel: "stable".to_owned(),
                target_platform: "windows-x64".to_owned(),
                auto_launch_when_up_to_date: false,
                enabled: true,
                fallback_version: "0.0.0".to_owned(),
                fast_check_timeout_ms: 3_000,
                args: Vec::new(),
                ed25519_public_key_hex: None,
                category: Some("racing".to_owned()),
                tags: vec!["3d".to_owned()],
            });

        rt.app()
            .queue
            .lock()
            .unwrap()
            .push_back(WorkerMessage::CatalogRefreshed {
                catalog: Some(updated_catalog),
            });
        let _ = rt.dispatch(AppEvent::Custom {
            id: EVT_DRAIN,
            payload: String::new(),
        });
        let _ = rt.frame(0.016);

        assert_eq!(rt.state().games.len(), 3);
        assert_eq!(rt.state().games[2].config.id, "dev.unbound.racing-demo");
        assert_eq!(
            rt.state().games[2].config.display_name(true),
            "街机竞速演示"
        );
        assert_eq!(
            rt.state().games[2].config.display_name(false),
            "Arcade Racing Demo"
        );
        assert!(
            rt.state().games[2]
                .config
                .game_dir
                .ends_with("dev.unbound.racing-demo")
        );
        let selected_idx_after = rt
            .state()
            .selected_game_index()
            .expect("selection must stay on a valid demo");
        assert_eq!(
            rt.state().games[selected_idx_after].config.id,
            selected_id_before
        );

        click_point(
            &mut rt,
            Vec2::new(nav_rect.origin.x + 80.0, nav_rect.origin.y + 132.0),
        );
        assert_eq!(rt.state().selected_game_index(), Some(2));
        assert!(rt.widget_rect(keys::BTN_PRIMARY).is_some());
    }

    #[test]
    fn control_plane_capabilities_version_health_and_graceful_exit_are_wired() {
        let (dir, mut rt) = build_test_runtime();
        let inv_ctx = unbound_app::InvocationContext::new(
            unbound_app::InvocationActor::Cli,
            "ui-control-plane-test",
        );

        let version_info = rt
            .app()
            .app_version_info()
            .expect("app_version_info must be populated");
        assert_eq!(version_info.app_name, "unbound-engine-hub");
        assert_eq!(version_info.app_version, LAUNCHER_VERSION);

        let version_json = rt
            .dispatch_capability("app.version", json!({}), &inv_ctx)
            .expect("app.version must succeed");
        assert_eq!(
            version_json.get("appName").and_then(|v| v.as_str()),
            Some("unbound-engine-hub")
        );
        assert_eq!(
            version_json.get("appVersion").and_then(|v| v.as_str()),
            Some(LAUNCHER_VERSION)
        );

        let health_json = rt
            .dispatch_capability("app.health", json!({}), &inv_ctx)
            .expect("app.health must succeed");
        let custom = health_json
            .get("custom")
            .expect("app.health must include custom payload");
        assert_eq!(
            custom.get("launcherVersion").and_then(|v| v.as_str()),
            Some(LAUNCHER_VERSION)
        );
        assert_eq!(custom.get("gameCount").and_then(|v| v.as_u64()), Some(2));
        assert_eq!(
            custom.get("updaterReady").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert!(
            custom
                .get("runningDemo")
                .is_some_and(serde_json::Value::is_null)
        );

        let registrar = rt.collect_capability_registrar();
        let cp_dir = dir.path().join("cp-runtime");
        let gateway = unbound_app::control_plane::ControlPlaneGateway::start(
            ControlPlaneConfig::default()
                .with_policy(ControlPlanePolicy::Enabled)
                .with_app_name("unbound-engine-hub-test")
                .with_runtime_dir(cp_dir.clone()),
        )
        .expect("start control plane gateway");
        gateway
            .apply_capability_registrar(registrar)
            .expect("apply capability registrar");
        let manifest = crate::demo_lifecycle::find_child_manifest(
            std::process::id(),
            Some(&cp_dir.join("instances")),
        )
        .expect("control plane manifest must be discoverable");
        let status_resp = crate::demo_lifecycle::invoke_instance_capability(
            &manifest,
            unbound_updater_ui::CAPABILITY_UPDATE_STATUS,
            json!({}),
            Duration::from_secs(2),
        )
        .expect("update.status via control plane gateway must succeed");
        assert!(status_resp.is_object());
        drop(gateway);

        let graceful_json = rt
            .dispatch_capability(
                "app.graceful_exit",
                json!({ "reason": "test_shutdown" }),
                &inv_ctx,
            )
            .expect("app.graceful_exit must succeed");
        assert_eq!(
            graceful_json.get("accepted").and_then(|v| v.as_bool()),
            Some(true)
        );
    }
}
