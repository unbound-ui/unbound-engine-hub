//! 独立完整游戏启动器 GUI（基于 `unbound-ui`：Mica 无边框窗口 + 侧边栏导航 + 框架内置设置 + 系统托盘与后台轮询）。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use unbound_abi::{Dim, Edges, Position, RawNodeDesc};
use unbound_app::window_runner::WindowedRunner;
use unbound_app::{
    AppContext, AppEvent, Application, DirtyFlags, EventOutcome, ViewBuilder, WindowCommand,
};
use unbound_icons::FluentIcon;
use unbound_math::Rect;
use unbound_platform::backend::PlatformWindow;
use unbound_platform::{
    TaskbarProgressState, TrayEvent, WindowBackdropMaterial, WindowConfig, WindowCornerPreference,
    WindowPosition, system_prefers_dark_mode,
};
use unbound_theme::ThemeKind;
use unbound_updater::UpdateCheckSummary;
use unbound_widgets::{
    AlertDesc, BadgeDesc, ButtonDesc, ButtonSize, ButtonVariant, NAVIGATION_VIEW_SETTINGS_ID,
    NavigationViewBackButtonVisible, NavigationViewDesc, NavigationViewItem,
    NavigationViewItemHeader, NavigationViewMenuItem, NavigationViewPaneDisplayMode,
    NavigationViewState, ProgressDesc, RichTextLineDesc, Severity, TitleBarBackdropMode,
    TitleBarDesc,
};

use crate::config::{LauncherConfig, ResolvedGameConfig};
use crate::runner::{
    FastCheckOutcome, GameInstallState, LAUNCHER_VERSION, check_game_update_with_timeout,
    check_launcher_self_update, detect_game_install_state, download_and_handoff_launcher_update,
    format_bytes, install_or_update_game, launch_game_process, open_folder_in_file_manager,
    uninstall_game,
};
use crate::settings::{LauncherCloseAction, LauncherSettingsHost};
use crate::tray::{
    LauncherTray, TRAY_MENU_CHECK_UPDATES, TRAY_MENU_PLAY_PRIMARY, TRAY_MENU_QUIT,
    TRAY_MENU_SETTINGS, TRAY_MENU_SHOW_HIDE,
};

const WINDOW_WIDTH: u32 = 960;
const WINDOW_HEIGHT: u32 = 640;
const MIN_WINDOW_WIDTH: u32 = 760;
const MIN_WINDOW_HEIGHT: u32 = 520;
const TITLE_BAR_HEIGHT: f32 = 36.0;

const EVT_DRAIN: u64 = 1;
const EVT_TRAY: u64 = 2;
const EVT_TICK: u64 = 3;

const NAV_GAME_BASE: u64 = 1_000;
const NAV_UPDATES_ID: u64 = 9_000;

mod keys {
    pub const TITLE_BAR_HOST: u64 = 10;
    pub const NAV_VIEW: u64 = 20;
    pub const CONTENT_HOST: u64 = 30;
    pub const HEADER_ROW: u64 = 31;
    pub const TITLE_TEXT: u64 = 32;
    pub const STATUS_BADGE: u64 = 33;
    pub const SUBTITLE_TEXT: u64 = 34;
    pub const PATH_TEXT: u64 = 35;
    pub const ACTION_ROW: u64 = 40;
    pub const BTN_PRIMARY: u64 = 41;
    pub const BTN_SECONDARY: u64 = 42;
    pub const TOOL_ROW: u64 = 50;
    pub const BTN_VERIFY: u64 = 51;
    pub const BTN_OPEN_FOLDER: u64 = 52;
    pub const BTN_UNINSTALL: u64 = 53;
    pub const PROGRESS_PANEL: u64 = 60;
    pub const PROGRESS_STATUS: u64 = 61;
    pub const PROGRESS_DETAIL: u64 = 62;
    pub const PROGRESS_BAR: u64 = 63;
    pub const ALERT_BOX: u64 = 70;
    pub const NOTES_CARD: u64 = 80;
    pub const NOTES_HEADER: u64 = 81;
    pub const NOTES_LINE_BASE: u64 = 8_000;
    pub const LAUNCHER_VERSION_TEXT: u64 = 90;
    pub const LAUNCHER_POLL_TEXT: u64 = 91;
    pub const LAUNCHER_STATUS_TEXT: u64 = 92;
    pub const BTN_CHECK_ALL: u64 = 93;
    pub const BTN_UPDATE_LAUNCHER: u64 = 94;
}

/// 独立启动器主窗口运行选项。
#[derive(Debug, Clone)]
pub struct LauncherWindowOptions {
    /// 启动器所在目录（用于定位 `unbound-updater-helper.exe` 与配置）。
    pub launcher_dir: PathBuf,
    /// 当前启动器可执行文件路径（用于自更新重拉起）。
    pub current_exe: PathBuf,
    /// 解析后的启动器配置。
    pub config: LauncherConfig,
    /// 是否离线模式（跳过远端更新检查）。
    pub offline: bool,
    /// 是否启动后直接最小化驻留托盘。
    pub start_minimized: bool,
}

#[derive(Debug, Clone)]
enum WorkerMessage {
    GameChecked {
        game_index: usize,
        install_state: GameInstallState,
        outcome: FastCheckOutcome,
        background: bool,
    },
    LauncherChecked {
        summary: Option<UpdateCheckSummary>,
        error: Option<String>,
    },
    GameProgress {
        game_index: usize,
        ratio: f32,
        detail: String,
    },
    GameTaskDone {
        game_index: usize,
        install_state: GameInstallState,
        message: String,
    },
    GameTaskFailed {
        game_index: usize,
        error: String,
    },
    LauncherProgress {
        ratio: f32,
        detail: String,
    },
    LauncherHandoffReady,
    LauncherUpdateFailed(String),
}

#[derive(Debug, Clone)]
struct GameRuntimeState {
    config: ResolvedGameConfig,
    install_state: GameInstallState,
    check_outcome: Option<FastCheckOutcome>,
    checking: bool,
    busy: bool,
    progress: f32,
    status_line: String,
    detail_line: String,
    error_message: Option<String>,
    release_notes: Option<String>,
}

impl GameRuntimeState {
    fn new(launcher_dir: &std::path::Path, config: ResolvedGameConfig) -> Self {
        let install_state = detect_game_install_state(launcher_dir, &config);
        let status_line = match &install_state {
            GameInstallState::NotInstalled => "Ready to download and install online.".to_owned(),
            GameInstallState::Installed { version } => {
                format!("Installed v{version}. Ready to play.")
            }
        };
        Self {
            config,
            install_state,
            check_outcome: None,
            checking: false,
            busy: false,
            progress: 0.0,
            status_line,
            detail_line: String::new(),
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
}

struct LauncherAppState {
    games: Vec<GameRuntimeState>,
    selected_nav_id: u64,
    window_width: f32,
    window_height: f32,
    window_hidden: bool,
    launcher_checking: bool,
    launcher_updating: bool,
    launcher_progress: f32,
    launcher_status: String,
    launcher_detail: String,
    launcher_error: Option<String>,
    launcher_update: Option<UpdateCheckSummary>,
    last_poll_at: Instant,
    running_game_index: Option<usize>,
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

    fn any_update_available(&self) -> bool {
        self.launcher_update.is_some()
            || self
                .games
                .iter()
                .any(|g| g.has_game_update() || g.requires_launcher_update().is_some())
    }
}

struct StandaloneLauncherApp {
    options: LauncherWindowOptions,
    settings: LauncherSettingsHost,
    tray: Option<LauncherTray>,
    queue: Arc<Mutex<VecDeque<WorkerMessage>>>,
    running_child: Arc<Mutex<Option<(usize, Child)>>>,
    shutdown_flag: Arc<AtomicBool>,
    poll_interval: Option<Duration>,
    last_content_rect: Rect,
}

impl StandaloneLauncherApp {
    fn new(options: LauncherWindowOptions) -> Self {
        let system_dark = system_prefers_dark_mode().unwrap_or(false);
        let settings = LauncherSettingsHost::load_default(system_dark);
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
            tray: None,
            queue: Arc::new(Mutex::new(VecDeque::new())),
            running_child: Arc::new(Mutex::new(None)),
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            poll_interval,
            last_content_rect: Rect::new(228.0, TITLE_BAR_HEIGHT, 732.0, 604.0),
        }
    }

    fn is_game_running(&self) -> bool {
        self.running_child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    fn build_nav_desc(&self, state: &LauncherAppState) -> NavigationViewDesc {
        let mut menu_items = vec![NavigationViewMenuItem::Header(
            NavigationViewItemHeader::new("Library"),
        )];

        for (idx, game) in state.games.iter().enumerate() {
            let mut item = NavigationViewItem::new(NAV_GAME_BASE + idx as u64, &game.config.name)
                .with_icon(FluentIcon::Play);
            if state.running_game_index == Some(idx) {
                item.info_badge = Some("Playing".to_owned());
            } else if game.has_game_update() {
                item.info_badge = Some(if game.is_installed() {
                    "Update".to_owned()
                } else {
                    "Install".to_owned()
                });
            }
            menu_items.push(NavigationViewMenuItem::item(item));
        }

        let mut updates_item =
            NavigationViewItem::new(NAV_UPDATES_ID, "Updates").with_icon(FluentIcon::Sync);
        if state.launcher_update.is_some() {
            updates_item.info_badge = Some("New".to_owned());
        }

        let nav_rect = Rect::new(
            0.0,
            TITLE_BAR_HEIGHT,
            state.window_width.max(320.0),
            (state.window_height - TITLE_BAR_HEIGHT).max(200.0),
        );
        let mut desc = NavigationViewDesc::new(nav_rect, menu_items).with_allow_reorder(false);
        desc.pane_display_mode = NavigationViewPaneDisplayMode::Left;
        desc.open_pane_length = 228.0;
        desc.is_pane_open = true;
        desc.is_pane_toggle_button_visible = true;
        desc.is_back_button_visible = NavigationViewBackButtonVisible::Collapsed;
        desc.is_settings_visible = true;
        desc.is_title_bar_auto_padding_enabled = false;
        desc.transparent_content = true;
        desc.selected_item_id = Some(state.selected_nav_id);
        desc.footer_menu_items = vec![NavigationViewMenuItem::item(updates_item)];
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
            game.status_line = "Checking for updates...".to_owned();
        }

        let launcher_dir = self.options.launcher_dir.clone();
        let game_cfg = game.config.clone();
        let helper = self.options.config.launcher_update.updater_helper.clone();
        let offline = self.options.offline;
        let timeout = Duration::from_secs(15);
        let queue = Arc::clone(&self.queue);
        let sender = ctx.event_sender();

        std::thread::spawn(move || {
            let install_state = detect_game_install_state(&launcher_dir, &game_cfg);
            let outcome =
                check_game_update_with_timeout(&launcher_dir, &game_cfg, &helper, offline, timeout);
            queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push_back(WorkerMessage::GameChecked {
                    game_index,
                    install_state,
                    outcome,
                    background,
                });
            if let Some(ref tx) = sender {
                let _ = tx.send_custom(EVT_DRAIN, String::new());
            }
        });
    }

    fn spawn_check_launcher(&self, state: &mut LauncherAppState, ctx: &AppContext) {
        if self.options.offline || state.launcher_checking || state.launcher_updating {
            return;
        }
        state.launcher_checking = true;
        state.launcher_error = None;
        state.launcher_status = "Checking launcher updates...".to_owned();

        let launcher_dir = self.options.launcher_dir.clone();
        let config = self.options.config.clone();
        let current_exe = self.options.current_exe.clone();
        let queue = Arc::clone(&self.queue);
        let sender = ctx.event_sender();

        std::thread::spawn(move || {
            let msg = match check_launcher_self_update(&launcher_dir, &config, &current_exe) {
                Ok(summary) => WorkerMessage::LauncherChecked {
                    summary,
                    error: None,
                },
                Err(err) => WorkerMessage::LauncherChecked {
                    summary: None,
                    error: Some(err.to_string()),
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

    fn spawn_check_all(&self, state: &mut LauncherAppState, background: bool, ctx: &AppContext) {
        state.last_poll_at = Instant::now();
        for idx in 0..state.games.len() {
            self.spawn_check_game(state, idx, background, ctx);
        }
        self.spawn_check_launcher(state, ctx);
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
        game.status_line = if force_verify_repair {
            "Verifying and repairing game files...".to_owned()
        } else if game.is_installed() {
            "Downloading and applying game update...".to_owned()
        } else {
            "Downloading and installing game...".to_owned()
        };
        game.detail_line = "Connecting to release server...".to_owned();

        ctx.push_window_command(WindowCommand::SetTaskbarProgress {
            completed: 0,
            total: 100,
            state: TaskbarProgressState::Indeterminate,
        });

        let launcher_dir = self.options.launcher_dir.clone();
        let game_cfg = game.config.clone();
        let helper = self.options.config.launcher_update.updater_helper.clone();
        let queue = Arc::clone(&self.queue);
        let sender = ctx.event_sender();

        std::thread::spawn(move || {
            let q_prog = Arc::clone(&queue);
            let s_prog = sender.clone();
            let sink = Arc::new(move |snap: unbound_updater::UpdateProgressSnapshot| {
                let detail = if let Some(total) = snap.total_bytes {
                    format!(
                        "Downloaded {} / {}",
                        format_bytes(snap.downloaded_bytes),
                        format_bytes(total)
                    )
                } else {
                    format!("Downloaded {}", format_bytes(snap.downloaded_bytes))
                };
                q_prog
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push_back(WorkerMessage::GameProgress {
                        game_index,
                        ratio: snap.progress.unwrap_or(0.0),
                        detail,
                    });
                if let Some(ref tx) = s_prog {
                    let _ = tx.send_custom(EVT_DRAIN, String::new());
                }
            });

            let msg = match install_or_update_game(
                &launcher_dir,
                &game_cfg,
                &helper,
                force_verify_repair,
                sink,
            ) {
                Ok(report) => {
                    let install_state = detect_game_install_state(&launcher_dir, &game_cfg);
                    WorkerMessage::GameTaskDone {
                        game_index,
                        install_state,
                        message: format!("Ready (v{}).", report.target_version),
                    }
                }
                Err(err) => WorkerMessage::GameTaskFailed {
                    game_index,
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

    fn spawn_launcher_self_update(&self, state: &mut LauncherAppState, ctx: &mut AppContext) {
        if state.launcher_updating {
            return;
        }
        state.launcher_updating = true;
        state.launcher_progress = 0.0;
        state.launcher_error = None;
        state.launcher_status = "Downloading launcher update...".to_owned();
        state.launcher_detail = "The launcher will restart automatically once staged.".to_owned();

        let launcher_dir = self.options.launcher_dir.clone();
        let config = self.options.config.clone();
        let current_exe = self.options.current_exe.clone();
        let queue = Arc::clone(&self.queue);
        let sender = ctx.event_sender();

        std::thread::spawn(move || {
            let q_prog = Arc::clone(&queue);
            let s_prog = sender.clone();
            let sink = Arc::new(move |snap: unbound_updater::UpdateProgressSnapshot| {
                let detail = if let Some(total) = snap.total_bytes {
                    format!(
                        "Downloaded {} / {}",
                        format_bytes(snap.downloaded_bytes),
                        format_bytes(total)
                    )
                } else {
                    format!("Downloaded {}", format_bytes(snap.downloaded_bytes))
                };
                q_prog
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push_back(WorkerMessage::LauncherProgress {
                        ratio: snap.progress.unwrap_or(0.0),
                        detail,
                    });
                if let Some(ref tx) = s_prog {
                    let _ = tx.send_custom(EVT_DRAIN, String::new());
                }
            });

            let msg = match download_and_handoff_launcher_update(
                &launcher_dir,
                &config,
                &current_exe,
                sink,
            ) {
                Ok(()) => WorkerMessage::LauncherHandoffReady,
                Err(err) => WorkerMessage::LauncherUpdateFailed(err.to_string()),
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
                game.status_line = "Game is running...".to_owned();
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
                game.status_line = "Uninstalled. Ready to install online.".to_owned();
                game.detail_line.clear();
            }
            Err(err) => {
                game.error_message = Some(err.to_string());
            }
        }
    }

    fn poll_running_child(&mut self, state: &mut LauncherAppState) -> bool {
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
                    Ok(None) => None,
                }
            } else {
                None
            }
        };

        if let Some(idx) = exited {
            state.running_game_index = None;
            if let Some(game) = state.games.get_mut(idx) {
                game.install_state =
                    detect_game_install_state(&self.options.launcher_dir, &game.config);
                game.status_line = match &game.install_state {
                    GameInstallState::Installed { version } => {
                        format!("Installed v{version}. Ready to play.")
                    }
                    GameInstallState::NotInstalled => "Not installed.".to_owned(),
                };
            }
            if let Some(ref mut tray) = self.tray {
                tray.flush_deferred_notifications();
            }
            return true;
        }
        false
    }

    fn refresh_tray_ui(&self, state: &LauncherAppState) {
        if let Some(ref tray) = self.tray {
            let primary_name = state
                .games
                .first()
                .map_or("Game", |g| g.config.name.as_str());
            let has_update = state.any_update_available();
            let tooltip = if has_update {
                "Unbound Engine Hub - Update available"
            } else {
                "Unbound Engine Hub"
            };
            tray.set_attention(has_update, tooltip);
            tray.refresh_menu(state.window_hidden, primary_name, has_update);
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
        self.shutdown_flag.store(true, Ordering::Relaxed);
        self.settings.flush();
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
                WorkerMessage::GameChecked {
                    game_index,
                    install_state,
                    outcome,
                    background,
                } => {
                    let mut notify_info: Option<(String, String, String, u64)> = None;
                    if let Some(game) = state.games.get_mut(game_index) {
                        game.checking = false;
                        game.install_state = install_state;
                        match &outcome {
                            FastCheckOutcome::Skipped => {
                                game.status_line = match &game.install_state {
                                    GameInstallState::Installed { version } => {
                                        format!("Installed v{version} (offline mode).")
                                    }
                                    GameInstallState::NotInstalled => {
                                        "Offline mode. Connect to download.".to_owned()
                                    }
                                };
                            }
                            FastCheckOutcome::UpToDate { current_version } => {
                                game.error_message = None;
                                game.status_line =
                                    format!("Up to date (v{current_version}). Ready to play.");
                            }
                            FastCheckOutcome::TimedOutOrOffline { reason } => {
                                if !background {
                                    game.error_message = Some(reason.clone());
                                }
                                game.status_line = match &game.install_state {
                                    GameInstallState::Installed { version } => {
                                        format!("Installed v{version} (check skipped).")
                                    }
                                    GameInstallState::NotInstalled => {
                                        "Unable to reach update server.".to_owned()
                                    }
                                };
                            }
                            FastCheckOutcome::LauncherUpdateRequired {
                                required_launcher_version,
                                game_summary,
                                ..
                            } => {
                                game.release_notes = game_summary.release_notes.clone();
                                game.status_line = format!(
                                    "Game v{} requires launcher v{} or newer.",
                                    game_summary.target_version, required_launcher_version
                                );
                                game.detail_line = format!(
                                    "Download size: {}",
                                    format_bytes(game_summary.delta.download_bytes)
                                );
                            }
                            FastCheckOutcome::GameUpdateAvailable { summary, .. } => {
                                game.error_message = None;
                                game.release_notes = summary.release_notes.clone();
                                if game.is_installed() {
                                    game.status_line = format!(
                                        "Update v{} available ({}).",
                                        summary.target_version,
                                        format_bytes(summary.delta.download_bytes)
                                    );
                                    notify_info = Some((
                                        game.config.id.clone(),
                                        game.config.name.clone(),
                                        summary.target_version.clone(),
                                        summary.delta.download_bytes,
                                    ));
                                } else {
                                    game.status_line = format!(
                                        "Latest v{} ready to install ({}).",
                                        summary.target_version,
                                        format_bytes(summary.delta.download_bytes)
                                    );
                                }
                            }
                        }
                        game.check_outcome = Some(outcome);
                    }
                    if let (Some((id, name, ver, bytes)), Some(tray)) =
                        (notify_info, self.tray.as_mut())
                    {
                        tray.notify_game_update(&id, &name, &ver, bytes, game_running);
                    }
                    self.refresh_tray_ui(state);
                }
                WorkerMessage::LauncherChecked { summary, error } => {
                    state.launcher_checking = false;
                    state.launcher_error = error;
                    if let Some(ref s) = summary {
                        state.launcher_status = format!(
                            "Launcher v{} available ({}).",
                            s.target_version,
                            format_bytes(s.delta.download_bytes)
                        );
                    } else if state.launcher_error.is_none() {
                        state.launcher_status =
                            format!("Unbound Engine Hub v{LAUNCHER_VERSION} is up to date.");
                    }
                    state.launcher_update = summary;
                    self.refresh_tray_ui(state);
                }
                WorkerMessage::GameProgress {
                    game_index,
                    ratio,
                    detail,
                } => {
                    if let Some(game) = state.games.get_mut(game_index) {
                        game.progress = ratio.clamp(0.0, 1.0);
                        game.detail_line = detail;
                    }
                    ctx.push_window_command(WindowCommand::SetTaskbarProgress {
                        completed: (ratio.clamp(0.0, 1.0) * 100.0).round() as u64,
                        total: 100,
                        state: TaskbarProgressState::Normal,
                    });
                }
                WorkerMessage::GameTaskDone {
                    game_index,
                    install_state,
                    message,
                } => {
                    if let Some(game) = state.games.get_mut(game_index) {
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
                        game.status_line = message;
                        game.detail_line.clear();
                        game.error_message = None;
                    }
                    ctx.push_window_command(WindowCommand::SetTaskbarProgress {
                        completed: 0,
                        total: 0,
                        state: TaskbarProgressState::NoProgress,
                    });
                    self.refresh_tray_ui(state);
                }
                WorkerMessage::GameTaskFailed { game_index, error } => {
                    if let Some(game) = state.games.get_mut(game_index) {
                        game.busy = false;
                        game.error_message = Some(error);
                        game.status_line =
                            "Operation failed (previous files kept intact).".to_owned();
                    }
                    ctx.push_window_command(WindowCommand::SetTaskbarProgress {
                        completed: 0,
                        total: 0,
                        state: TaskbarProgressState::Error,
                    });
                }
                WorkerMessage::LauncherProgress { ratio, detail } => {
                    state.launcher_progress = ratio.clamp(0.0, 1.0);
                    state.launcher_detail = detail;
                }
                WorkerMessage::LauncherHandoffReady => {
                    state.launcher_updating = false;
                    state.launcher_progress = 1.0;
                    state.launcher_status =
                        "Handed off to external updater. Restarting...".to_owned();
                    self.exit_launcher(ctx);
                }
                WorkerMessage::LauncherUpdateFailed(err) => {
                    state.launcher_updating = false;
                    state.launcher_error = Some(err);
                    state.launcher_status = "Launcher update failed.".to_owned();
                }
            }
        }
        true
    }
}

fn draw_text(
    ui: &mut ViewBuilder<'_>,
    key: u64,
    text: &str,
    size: f32,
    weight: u16,
    color: [u8; 4],
) {
    let mut desc = RichTextLineDesc::new(Rect::ZERO, text, Vec::new()).with_default_color(color);
    desc.base_style.font_size = size;
    desc.base_style.weight = weight;
    ui.rich_text_line(key, desc);
}

fn render_game_detail_page(
    view: &mut ViewBuilder<'_>,
    content_rect: Rect,
    game: &GameRuntimeState,
    is_running: bool,
    is_dark: bool,
) {
    let text_primary = if is_dark {
        [244, 244, 245, 255]
    } else {
        [24, 24, 27, 255]
    };
    let text_secondary = if is_dark {
        [161, 161, 170, 255]
    } else {
        [82, 82, 91, 255]
    };
    let card_bg = if is_dark {
        [32, 32, 38, 220]
    } else {
        [255, 255, 255, 220]
    };

    let mut host_desc = RawNodeDesc::container()
        .column()
        .gap(16.0)
        .padding(Edges::all(28.0))
        .width(Dim::px(content_rect.size.x.max(0.0)))
        .height(Dim::px(content_rect.size.y.max(0.0)));
    host_desc.position = Position::Absolute as u8;
    host_desc.inset = Edges {
        left: content_rect.origin.x,
        top: content_rect.origin.y,
        right: 0.0,
        bottom: 0.0,
    };

    let badge_label = if is_running {
        "Running".to_owned()
    } else if game.busy {
        "Updating...".to_owned()
    } else if let Some(req_ver) = game.requires_launcher_update() {
        format!("Needs Launcher v{req_ver}")
    } else if let Some(FastCheckOutcome::GameUpdateAvailable { summary, .. }) = &game.check_outcome
    {
        if game.is_installed() {
            format!("Update v{}", summary.target_version)
        } else {
            format!("v{} Online", summary.target_version)
        }
    } else {
        match &game.install_state {
            GameInstallState::NotInstalled => "Not Installed".to_owned(),
            GameInstallState::Installed { version } => format!("v{version}"),
        }
    };

    view.container(keys::CONTENT_HOST, host_desc, |v| {
        v.row_between(keys::HEADER_ROW, |hv| {
            draw_text(
                hv,
                keys::TITLE_TEXT,
                &game.config.name,
                26.0,
                700,
                text_primary,
            );
            hv.badge(keys::STATUS_BADGE, BadgeDesc::tag(badge_label));
        });

        if !game.config.description.is_empty() {
            draw_text(
                v,
                keys::SUBTITLE_TEXT,
                &game.config.description,
                14.0,
                400,
                text_secondary,
            );
        }

        draw_text(
            v,
            keys::PATH_TEXT,
            &format!("Install folder: {}", game.config.game_dir.display()),
            12.0,
            400,
            text_secondary,
        );

        v.row_center(keys::ACTION_ROW, 10.0, |av| {
            let primary_label = if is_running {
                "Running...".to_owned()
            } else if game.busy {
                "Working...".to_owned()
            } else if game.requires_launcher_update().is_some() {
                "Update Launcher".to_owned()
            } else if !game.is_installed() {
                "Install Game".to_owned()
            } else if game.has_game_update() {
                "Update & Play".to_owned()
            } else {
                "Play".to_owned()
            };

            let mut primary_btn = ButtonDesc::new(Rect::ZERO, primary_label)
                .with_variant(ButtonVariant::Primary)
                .with_size(ButtonSize::Lg);
            if is_running || game.busy {
                primary_btn.loading = true;
            }
            av.button(keys::BTN_PRIMARY, primary_btn);

            if game.is_installed()
                && !is_running
                && !game.busy
                && (game.has_game_update() || game.requires_launcher_update().is_some())
            {
                av.button(
                    keys::BTN_SECONDARY,
                    ButtonDesc::new(Rect::ZERO, "Launch Current")
                        .with_variant(ButtonVariant::Secondary)
                        .with_size(ButtonSize::Lg),
                );
            } else if !game.busy {
                av.button(
                    keys::BTN_SECONDARY,
                    ButtonDesc::new(Rect::ZERO, "Check for Updates")
                        .with_variant(ButtonVariant::Secondary)
                        .with_size(ButtonSize::Lg),
                );
            }
        });

        if game.is_installed() && !is_running && !game.busy {
            v.row_center(keys::TOOL_ROW, 8.0, |tv| {
                tv.button(
                    keys::BTN_VERIFY,
                    ButtonDesc::new(Rect::ZERO, "Verify & Repair")
                        .with_variant(ButtonVariant::Subtle)
                        .with_size(ButtonSize::Sm),
                );
                tv.button(
                    keys::BTN_OPEN_FOLDER,
                    ButtonDesc::new(Rect::ZERO, "Open Folder")
                        .with_variant(ButtonVariant::Subtle)
                        .with_size(ButtonSize::Sm),
                );
                tv.button(
                    keys::BTN_UNINSTALL,
                    ButtonDesc::new(Rect::ZERO, "Uninstall")
                        .with_variant(ButtonVariant::Subtle)
                        .with_size(ButtonSize::Sm),
                );
            });
        }

        let mut progress_panel = RawNodeDesc::container()
            .column()
            .gap(8.0)
            .padding(Edges::all(16.0))
            .radius(8.0)
            .fill_rgba(card_bg);
        progress_panel.width = Dim::percent(100.0);

        v.container(keys::PROGRESS_PANEL, progress_panel, |pv| {
            draw_text(
                pv,
                keys::PROGRESS_STATUS,
                &game.status_line,
                14.0,
                500,
                text_primary,
            );
            if !game.detail_line.is_empty() {
                draw_text(
                    pv,
                    keys::PROGRESS_DETAIL,
                    &game.detail_line,
                    12.0,
                    400,
                    text_secondary,
                );
            }
            if game.busy {
                pv.progress(
                    keys::PROGRESS_BAR,
                    ProgressDesc::new(Rect::ZERO).value(game.progress),
                );
            }
        });

        if let Some(ref err) = game.error_message {
            v.alert(
                keys::ALERT_BOX,
                AlertDesc::new(Rect::ZERO, Severity::Warning, err),
            );
        }

        if let Some(ref notes) = game.release_notes {
            let trimmed = notes.trim();
            if !trimmed.is_empty() {
                let mut notes_card = RawNodeDesc::container()
                    .column()
                    .gap(6.0)
                    .padding(Edges::all(16.0))
                    .radius(8.0)
                    .fill_rgba(card_bg);
                notes_card.width = Dim::percent(100.0);
                v.container(keys::NOTES_CARD, notes_card, |nv| {
                    draw_text(
                        nv,
                        keys::NOTES_HEADER,
                        "Release Notes",
                        14.0,
                        600,
                        text_primary,
                    );
                    for (idx, line) in trimmed.lines().take(12).enumerate() {
                        draw_text(
                            nv,
                            keys::NOTES_LINE_BASE + idx as u64,
                            line,
                            12.5,
                            400,
                            text_secondary,
                        );
                    }
                });
            }
        }
    });
}

fn render_launcher_updates_page(
    view: &mut ViewBuilder<'_>,
    content_rect: Rect,
    state: &LauncherAppState,
    poll_interval_minutes: u64,
    is_dark: bool,
) {
    let text_primary = if is_dark {
        [244, 244, 245, 255]
    } else {
        [24, 24, 27, 255]
    };
    let text_secondary = if is_dark {
        [161, 161, 170, 255]
    } else {
        [82, 82, 91, 255]
    };
    let card_bg = if is_dark {
        [32, 32, 38, 220]
    } else {
        [255, 255, 255, 220]
    };

    let mut host_desc = RawNodeDesc::container()
        .column()
        .gap(16.0)
        .padding(Edges::all(28.0))
        .width(Dim::px(content_rect.size.x.max(0.0)))
        .height(Dim::px(content_rect.size.y.max(0.0)));
    host_desc.position = Position::Absolute as u8;
    host_desc.inset = Edges {
        left: content_rect.origin.x,
        top: content_rect.origin.y,
        right: 0.0,
        bottom: 0.0,
    };

    let poll_label = if poll_interval_minutes == 0 {
        "Background update polling: Disabled".to_owned()
    } else {
        format!("Background update polling: Every {poll_interval_minutes} minutes (tray active)")
    };

    view.container(keys::CONTENT_HOST, host_desc, |v| {
        draw_text(
            v,
            keys::TITLE_TEXT,
            "Launcher & Game Updates",
            24.0,
            700,
            text_primary,
        );
        draw_text(
            v,
            keys::LAUNCHER_VERSION_TEXT,
            &format!("Unbound Engine Hub version: v{LAUNCHER_VERSION}"),
            14.0,
            500,
            text_primary,
        );
        draw_text(
            v,
            keys::LAUNCHER_POLL_TEXT,
            &poll_label,
            13.0,
            400,
            text_secondary,
        );

        let mut panel = RawNodeDesc::container()
            .column()
            .gap(10.0)
            .padding(Edges::all(16.0))
            .radius(8.0)
            .fill_rgba(card_bg);
        panel.width = Dim::percent(100.0);

        v.container(keys::PROGRESS_PANEL, panel, |pv| {
            draw_text(
                pv,
                keys::LAUNCHER_STATUS_TEXT,
                &state.launcher_status,
                14.0,
                500,
                text_primary,
            );
            if !state.launcher_detail.is_empty() {
                draw_text(
                    pv,
                    keys::PROGRESS_DETAIL,
                    &state.launcher_detail,
                    12.0,
                    400,
                    text_secondary,
                );
            }
            if state.launcher_updating {
                pv.progress(
                    keys::PROGRESS_BAR,
                    ProgressDesc::new(Rect::ZERO).value(state.launcher_progress),
                );
            }
        });

        v.row_center(keys::ACTION_ROW, 10.0, |av| {
            let mut check_btn = ButtonDesc::new(Rect::ZERO, "Check All Updates")
                .with_variant(ButtonVariant::Secondary)
                .with_size(ButtonSize::Md);
            if state.launcher_checking || state.launcher_updating {
                check_btn.loading = true;
            }
            av.button(keys::BTN_CHECK_ALL, check_btn);

            if state.launcher_update.is_some() && !state.launcher_updating {
                av.button(
                    keys::BTN_UPDATE_LAUNCHER,
                    ButtonDesc::new(Rect::ZERO, "Update Launcher Now")
                        .with_variant(ButtonVariant::Primary)
                        .with_size(ButtonSize::Md),
                );
            }
        });

        if let Some(ref err) = state.launcher_error {
            v.alert(
                keys::ALERT_BOX,
                AlertDesc::new(Rect::ZERO, Severity::Warning, err),
            );
        }
    });
}

impl Application for StandaloneLauncherApp {
    type State = LauncherAppState;

    fn init(&mut self, ctx: &mut AppContext) -> Self::State {
        self.settings.sync_to_context(ctx);
        let theme = self.settings.effective_theme();

        let resolved_games = self
            .options
            .config
            .resolve_games(&self.options.launcher_dir);
        let games: Vec<GameRuntimeState> = resolved_games
            .into_iter()
            .map(|g| GameRuntimeState::new(&self.options.launcher_dir, g))
            .collect();
        let primary_name = games
            .first()
            .map_or("Unbound Game", |g| g.config.name.as_str())
            .to_owned();

        // 挂载托管系统托盘并绑定事件唤醒器。
        let tray_sender = ctx.event_sender();
        let tray_waker: Option<Arc<dyn Fn() + Send + Sync>> = tray_sender.map(|tx| {
            Arc::new(move || {
                let _ = tx.send_custom(EVT_TRAY, String::new());
            }) as Arc<dyn Fn() + Send + Sync>
        });
        let tray = LauncherTray::mount_default(theme, &primary_name, tray_waker);
        if tray.is_mounted() {
            self.tray = Some(tray);
        }

        // 启动轻量 1s 心跳与后台定时轮询触发线程。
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
            launcher_checking: false,
            launcher_updating: false,
            launcher_progress: 0.0,
            launcher_status: format!("Unbound Engine Hub v{LAUNCHER_VERSION}."),
            launcher_detail: String::new(),
            launcher_error: None,
            launcher_update: None,
            last_poll_at: Instant::now(),
            running_game_index: None,
        };

        if self.options.start_minimized && self.tray.is_some() {
            ctx.push_window_command(WindowCommand::HideAfterCleanPresent);
        }

        if !self.options.offline {
            self.spawn_check_all(&mut state, false, ctx);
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

        // 同步侧边栏 NavigationView 的选中项变化（含内置底部 Settings 按钮）。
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
                if state.selected_nav_id == NAVIGATION_VIEW_SETTINGS_ID
                    && self.settings.handle_click(node, ctx)
                {
                    if let Some(ref tray) = self.tray {
                        tray.sync_theme(self.settings.effective_theme());
                    }
                    dirty = true;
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
                                    state.selected_nav_id = NAV_UPDATES_ID;
                                    self.spawn_launcher_self_update(state, ctx);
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
                        keys::BTN_CHECK_ALL => {
                            self.spawn_check_all(state, false, ctx);
                            dirty = true;
                        }
                        keys::BTN_UPDATE_LAUNCHER => {
                            self.spawn_launcher_self_update(state, ctx);
                            dirty = true;
                        }
                        _ => {}
                    }
                }
            }
            AppEvent::Drag { node, .. } | AppEvent::DragStart { node, .. } => {
                if state.selected_nav_id == NAVIGATION_VIEW_SETTINGS_ID
                    && self.settings.handle_drag(node, ctx)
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
            EventOutcome::new(DirtyFlags::PAINT)
        } else {
            EventOutcome::default()
        }
    }

    fn view(&mut self, state: &Self::State, view: &mut ViewBuilder<'_>) {
        let is_dark = matches!(self.settings.effective_theme(), ThemeKind::Dark);

        // 1. 顶部无边框自定义标题栏。
        let title_bar = TitleBarDesc::new("Unbound Engine Hub")
            .height(TITLE_BAR_HEIGHT)
            .show_title(true)
            .show_minimize(true)
            .show_maximize(true)
            .show_close(true)
            .show_bottom_divider(true)
            .backdrop_mode(TitleBarBackdropMode::Transparent);
        let title_host = RawNodeDesc::container()
            .absolute()
            .inset(Edges::ltrb(0.0, 0.0, 0.0, 0.0))
            .width(Dim::percent(100.0))
            .height(Dim::px(TITLE_BAR_HEIGHT));
        view.container(keys::TITLE_BAR_HOST, title_host, |bar| {
            bar.title_bar_with(title_bar);
        });

        // 2. 框架标准侧边栏 NavigationView（左侧游戏库 + 底部 Updates + 内置 Settings）。
        let nav_desc = self.build_nav_desc(state);
        let nav_state = NavigationViewState {
            selected_item_id: Some(state.selected_nav_id),
            is_pane_open: true,
            ..NavigationViewState::default()
        };
        let nav_layout = nav_desc.compute_layout(&nav_state);
        self.last_content_rect = nav_layout.content_rect;
        view.add(keys::NAV_VIEW, nav_desc);

        // 3. 右侧主内容区：游戏详情 / 更新中心 / 框架内置设置页。
        let content_rect = self.last_content_rect;
        if state.selected_nav_id == NAVIGATION_VIEW_SETTINGS_ID {
            self.settings.render_into(view, content_rect);
        } else if state.selected_nav_id == NAV_UPDATES_ID {
            render_launcher_updates_page(
                view,
                content_rect,
                state,
                self.options.config.ui.poll_interval_minutes,
                is_dark,
            );
        } else if let Some(idx) = state.selected_game_index()
            && let Some(game) = state.games.get(idx)
        {
            render_game_detail_page(
                view,
                content_rect,
                game,
                state.running_game_index == Some(idx),
                is_dark,
            );
        }
    }
}

/// 启动独立完整游戏启动器 GUI 主窗口。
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

    let runner = WindowedRunner::new(app, &window_config);
    let win = PlatformWindow::new(&window_config).map_err(|err| {
        crate::runner::LauncherError::Update(format!("failed to create launcher window: {err}"))
    })?;
    win.run(runner).map_err(|err| {
        crate::runner::LauncherError::Update(format!("launcher window exited with error: {err}"))
    })?;
    Ok(())
}
