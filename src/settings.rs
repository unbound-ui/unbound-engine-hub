//! 集成 `unbound-ui` 框架内置声明式设置系统与统一更新/网络桥接（默认生效模块 + 原子 JSON 持久化）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use unbound_abi::{Dim, RawNodeDesc};
use unbound_app::i18n::Locale;
use unbound_app::{AppContext, ViewBuilder};
use unbound_math::Color;
use unbound_platform::WindowBackdropMaterial;
use unbound_settings::{
    BackdropPreference, BuiltinSettingsModule, NoopSettingsHooks, PROMPT_ACTION_WINDOW_CLOSE_EXIT,
    PROMPT_ACTION_WINDOW_CLOSE_MINIMIZE_TO_TRAY, STANDARD_GENERAL_MODULE_ID, SettingsActionDecoder,
    SettingsEvent, SettingsModuleId, SettingsRegistry, SettingsSidebarSurface,
    SettingsSystemBuilder, SettingsViewBuilderExt, SettingsViewConfig, StandardDesktopCapabilities,
    UpdateChannel, store_backdrop_preference, store_background_settings, store_clamped_ui_scale,
    store_effective_backdrop_strength, store_effective_theme_kind, store_frame_pacing_config,
    store_window_close_policy,
};
use unbound_settings_core::{MigrationPipeline, SettingsStore};
use unbound_theme::ThemeKind;
use unbound_ui::settings::{
    FileSettingsPersistence, SettingsController, SettingsPersistenceBackend,
};
use unbound_ui::updater::{
    AppUpdaterConfig, BridgeEventOutcome, BridgeHostAction, UnifiedDownloadClient,
    UpdateSettingsBridge, UpdateStatusBadgeSnapshot, network_profile_from_settings_store,
};
use unbound_updater::SharedNetworkProfile;

use crate::config::{DEFAULT_LAUNCHER_GITHUB_REPO, LauncherConfig, default_launcher_data_dir};
use crate::runner::{LAUNCHER_VERSION, resolve_updates_dir_for_id};

/// 设置视图外框容器节点键。
pub const SETTINGS_VIEW_HOST_KEY: u64 = 0x4C4E_5345_5454_0001;
/// 设置视图根节点键。
pub const SETTINGS_VIEW_ROOT_KEY: u64 = 0x4C4E_5345_5454_0002;

/// 启动器窗口关闭策略。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LauncherCloseAction {
    /// 最小化到系统托盘保持后台轮询。
    MinimizeToTray,
    /// 直接退出整个启动器进程。
    ExitApp,
}

/// 设置页点击事件的处理结果。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsClickOutcome {
    /// 设置状态或视图是否发生变化。
    pub changed: bool,
    /// 是否已完成外部更新交接并需要主进程立即退出。
    pub exit_after_handoff: bool,
}

/// 启动器设置运行时状态容器（集成框架内置「更新」与「网络与代理」统一桥接）。
pub struct LauncherSettingsHost {
    /// 统一设置控制器（持有 `SettingsStore`、`SettingsRegistry`、`SettingsViewState` 与原子持久化后端）。
    pub controller: SettingsController,
    /// 框架内置更新运行时与设置页桥接器（驱动「设置 -> 更新」及统一网络档案）。
    updater_bridge: Option<UpdateSettingsBridge>,
    /// 当前解析生效的界面语言。
    pub locale: Locale,
    /// 系统深色模式快照。
    pub system_dark: bool,
    /// 系统强调色快照。
    pub system_accent: Option<Color>,
    /// 系统透明效果开关快照。
    pub system_transparency_enabled: bool,
}

fn build_updater_bridge(
    launcher_dir: &Path,
    current_exe: &Path,
    config: &LauncherConfig,
    waker: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Option<UpdateSettingsBridge> {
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

    UpdateSettingsBridge::from_config_deferred(updater_cfg).ok()
}

impl LauncherSettingsHost {
    /// 从 `%LOCALAPPDATA%\Unbound\EngineHub\settings.json` 加载并构建完整框架设置控制器与内置更新桥接。
    #[must_use]
    pub fn load_default_with_updater(
        system_dark: bool,
        launcher_dir: &Path,
        current_exe: &Path,
        config: &LauncherConfig,
        waker: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let path = default_launcher_data_dir().join("settings.json");
        Self::load_from_path_with_updater(
            path,
            system_dark,
            launcher_dir,
            current_exe,
            config,
            waker,
        )
    }

    /// 从默认路径加载并构建框架设置控制器（使用默认独立配置初始化内置更新桥接）。
    #[must_use]
    pub fn load_default(system_dark: bool) -> Self {
        let path = default_launcher_data_dir().join("settings.json");
        Self::load_from_path(path, system_dark)
    }

    /// 从指定路径加载并构建框架设置控制器（使用默认独立配置初始化内置更新桥接）。
    #[must_use]
    pub fn load_from_path(path: PathBuf, system_dark: bool) -> Self {
        let launcher_dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(default_launcher_data_dir);
        let current_exe = launcher_dir.join("unbound-engine-hub");
        let cfg = LauncherConfig::default_standalone();
        Self::load_from_path_with_updater(
            path,
            system_dark,
            &launcher_dir,
            &current_exe,
            &cfg,
            None,
        )
    }

    /// 从指定路径加载并构建完整框架设置控制器与 [`UpdateSettingsBridge`]。
    #[must_use]
    pub fn load_from_path_with_updater(
        path: PathBuf,
        system_dark: bool,
        launcher_dir: &Path,
        current_exe: &Path,
        config: &LauncherConfig,
        waker: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let persistence = Arc::new(FileSettingsPersistence::new(path));
        let pipeline = MigrationPipeline::default();
        let loaded_store = match persistence.load(&pipeline) {
            Ok(res) => res.store,
            Err(_) => SettingsStore::new(),
        };

        let capabilities = StandardDesktopCapabilities {
            workspace: false,
            input_and_search: false,
            shortcuts: false,
            storage: true,
            mcp: false,
            system_and_permissions: false,
            diagnostics: false,
            installation: true,
        };

        let registry = SettingsRegistry::with_standard_desktop_preset(&capabilities);
        let (store, registry, view_state) = SettingsSystemBuilder::new()
            .with_store(loaded_store)
            .with_registry(registry)
            .with_initial_module(SettingsModuleId::Custom(
                STANDARD_GENERAL_MODULE_ID.to_owned(),
            ))
            .build()
            .into_parts();

        let locale = Locale::resolve_tag_or_system(&store.builtin().language.locale);
        let mut controller = SettingsController::new(store, persistence);
        *controller.registry_mut() = registry;
        *controller.view_state_mut() = view_state;

        let updater_bridge = build_updater_bridge(launcher_dir, current_exe, config, waker);
        if let Some(ref bridge) = updater_bridge {
            bridge.sync(controller.view_state_mut());
        }

        Self {
            controller,
            updater_bridge,
            locale,
            system_dark,
            system_accent: None,
            system_transparency_enabled: true,
        }
    }

    /// 在后台水合更新运行时并在允许时触发启动自动检查。
    pub fn hydrate_updater(&self) {
        if let Some(ref bridge) = self.updater_bridge {
            let _ = bridge.hydrate_in_background();
            let _ = bridge.maybe_trigger_startup_auto_check();
        }
    }

    /// 将当前更新桥接状态同步到 `SettingsViewState`。
    pub fn sync_updater_state(&mut self) {
        if let Some(ref bridge) = self.updater_bridge {
            bridge.sync(self.controller.view_state_mut());
        }
    }

    /// 切换内置设置页至「更新」模块。
    pub fn open_updates_module(&mut self) {
        self.controller.view_state_mut().active_module =
            SettingsModuleId::Builtin(BuiltinSettingsModule::Updates);
        self.sync_updater_state();
    }

    /// 触发一次框架内置的启动器更新检查（例如来自托盘菜单的「检查更新」）。
    pub fn trigger_launcher_update_check(&mut self) {
        if let Some(ref bridge) = self.updater_bridge {
            let (store, view_state, _) = self.controller.parts_mut();
            let _ = bridge.handle_event(&SettingsEvent::UpdateCheckRequested, store, view_state);
        }
    }

    /// 返回启动器自身是否存在待处理更新或就绪更新包。
    #[must_use]
    pub fn has_launcher_update(&self) -> bool {
        self.updater_bridge.as_ref().is_some_and(|bridge| {
            !matches!(bridge.badge_snapshot(), UpdateStatusBadgeSnapshot::None)
        })
    }

    /// 构造与「设置 -> 网络与代理」及更新桥接共享同一网络档案的 [`UnifiedDownloadClient`]。
    pub fn build_download_client(&self) -> Result<UnifiedDownloadClient, String> {
        if let Some(ref bridge) = self.updater_bridge {
            return bridge
                .build_download_client()
                .map_err(|err| err.to_string());
        }
        let ua = format!("unbound-engine-hub/{LAUNCHER_VERSION}");
        UnifiedDownloadClient::from_settings_store(self.controller.store(), ua)
            .map_err(|err| err.to_string())
    }

    /// 返回当前生效的 [`SharedNetworkProfile`]（将框架设置中心的代理/镜像/并发配置桥接至游戏更新引擎）。
    #[must_use]
    pub fn active_network_profile(&self) -> SharedNetworkProfile {
        let ui_profile = match self.updater_bridge {
            Some(ref bridge) => bridge.active_profile(),
            None => network_profile_from_settings_store(self.controller.store()),
        };
        serde_json::to_string(&ui_profile)
            .ok()
            .and_then(|json| serde_json::from_str::<SharedNetworkProfile>(&json).ok())
            .unwrap_or_default()
    }

    /// 返回当前实际生效的主题种类（`Light` / `Dark` / `HighContrast`）。
    #[must_use]
    pub fn effective_theme(&self) -> ThemeKind {
        store_effective_theme_kind(self.controller.store(), self.system_dark)
    }

    /// 解析当前「关闭主窗口」动作（默认最小化到托盘，用户可在框架设置中切换为直接退出）。
    #[must_use]
    pub fn resolve_close_action(&self) -> LauncherCloseAction {
        let policy = store_window_close_policy(self.controller.store());
        match policy.unwrap_or_default() {
            PROMPT_ACTION_WINDOW_CLOSE_EXIT => LauncherCloseAction::ExitApp,
            PROMPT_ACTION_WINDOW_CLOSE_MINIMIZE_TO_TRAY => LauncherCloseAction::MinimizeToTray,
            // 未显式选择（如 `ask`）时，独立托盘启动器默认最小化到托盘。
            _ => LauncherCloseAction::MinimizeToTray,
        }
    }

    /// 将当前全部框架设置（主题、强调色、材质、背景、缩放、字体、动效、语言、帧节流等）同步至 [`AppContext`]。
    pub fn sync_to_context(&mut self, ctx: &mut AppContext) {
        self.controller
            .apply_to_context(ctx, self.system_dark, self.system_accent);

        let store = self.controller.store();
        let effective_theme = store_effective_theme_kind(store, self.system_dark);
        ctx.theme = effective_theme;

        let ui_scale = store_clamped_ui_scale(store);
        let _ = ctx.set_ui_scale(ui_scale);

        let locale_tag = store.builtin().language.locale.clone();
        let resolved_locale = Locale::resolve_tag_or_system(&locale_tag);
        self.locale = resolved_locale;
        ctx.set_locale_enum(resolved_locale);

        ctx.set_frame_pacing_config(store_frame_pacing_config(store));

        let preferred = store_backdrop_preference(store);
        let bg = store_background_settings(store);
        let effective_backdrop = unbound_theme::resolve_effective_backdrop_preference_layered(
            bg.mode,
            bg.clamped_opacity(),
            preferred,
            effective_theme,
            self.system_transparency_enabled,
        );
        let win_backdrop = match effective_backdrop {
            BackdropPreference::None => WindowBackdropMaterial::None,
            BackdropPreference::Mica => WindowBackdropMaterial::Mica,
            BackdropPreference::Tabbed => WindowBackdropMaterial::Tabbed,
            BackdropPreference::Acrylic => WindowBackdropMaterial::Acrylic,
            BackdropPreference::System => WindowBackdropMaterial::System,
            BackdropPreference::Transparent => WindowBackdropMaterial::Transparent,
        };
        ctx.set_backdrop(Some(win_backdrop));
        ctx.set_backdrop_strength(store_effective_backdrop_strength(store));
        ctx.set_background_settings(bg);
        ctx.set_transparency_enabled(self.system_transparency_enabled);
    }

    /// 构造设置视图渲染配置。
    #[must_use]
    pub fn build_view_config(
        locale: Locale,
        system_dark: bool,
        system_accent: Option<Color>,
        system_transparency_enabled: bool,
    ) -> SettingsViewConfig<'static> {
        SettingsViewConfig::new(locale)
            .with_sidebar(true)
            .with_sidebar_surface(SettingsSidebarSurface::NavBg)
            .with_system_dark(system_dark)
            .with_system_accent(system_accent)
            .with_system_transparency(system_transparency_enabled)
    }

    /// 在当前弹性内容容器内声明式渲染完整框架设置页面（每帧渲染前同步更新桥接状态）。
    pub fn render_into(&mut self, view: &mut ViewBuilder<'_>) {
        self.sync_updater_state();

        let config = Self::build_view_config(
            self.locale,
            self.system_dark,
            self.system_accent,
            self.system_transparency_enabled,
        );
        let mut hooks = NoopSettingsHooks;

        let mut host_desc = RawNodeDesc::container()
            .row()
            .width(Dim::percent(100.0))
            .height(Dim::percent(100.0));
        host_desc.flex_grow = 1.0;
        host_desc.min_width = Dim::px(0.0);
        host_desc.min_height = Dim::px(0.0);

        let (store, view_state, registry) = self.controller.parts_mut();
        view.container(SETTINGS_VIEW_HOST_KEY, host_desc, |host| {
            let _ = host.settings_system(
                SETTINGS_VIEW_ROOT_KEY,
                &config,
                store,
                view_state,
                registry,
                &mut hooks,
            );
        });
    }

    /// 同步设置页内文本输入框（搜索框、Hex、代理等）到 `SettingsViewState`。
    pub fn sync_text_inputs(&mut self, ctx: &AppContext) -> bool {
        let prev_query = self.controller.view_state().search_query.clone();
        let prev_hex = self.controller.view_state().hex_input.clone();
        let prev_proxy_host = self.controller.view_state().proxy_host_input.clone();
        let prev_proxy_port = self.controller.view_state().proxy_port_input.clone();
        let config = Self::build_view_config(
            self.locale,
            self.system_dark,
            self.system_accent,
            self.system_transparency_enabled,
        );
        let (_, view_state, registry) = self.controller.parts_mut();
        SettingsActionDecoder::sync_text_inputs(ctx, view_state, registry, &config);
        let vs = self.controller.view_state();
        vs.search_query != prev_query
            || vs.hex_input != prev_hex
            || vs.proxy_host_input != prev_proxy_host
            || vs.proxy_port_input != prev_proxy_port
    }

    /// 处理设置页内节点点击事件，转发至更新桥接并实时同步至 [`AppContext`] 与持久化落盘。
    pub fn handle_click(&mut self, node: u64, ctx: &mut AppContext) -> SettingsClickOutcome {
        let prev_vs = self.controller.view_state().clone();
        let event = self.controller.decode_and_handle_action(
            node,
            ctx,
            self.system_dark,
            self.system_accent,
        );
        if let Some(ev) = event {
            let mut exit_after_handoff = false;
            if let Some(ref bridge) = self.updater_bridge {
                let (store, view_state, _) = self.controller.parts_mut();
                match bridge.handle_event(&ev, store, view_state) {
                    BridgeEventOutcome::HostAction(
                        BridgeHostAction::RequestAppExitAfterHandoff(_),
                    ) => {
                        exit_after_handoff = true;
                    }
                    BridgeEventOutcome::HostAction(BridgeHostAction::OpenExternalUrl(url)) => {
                        let _ = open_external_url(&url);
                    }
                    _ => {}
                }
            }
            if matches!(ev, SettingsEvent::FramePacingChanged(_)) {
                ctx.set_frame_pacing_config(store_frame_pacing_config(self.controller.store()));
            }
            self.sync_to_context(ctx);
            return SettingsClickOutcome {
                changed: true,
                exit_after_handoff,
            };
        }
        SettingsClickOutcome {
            changed: *self.controller.view_state() != prev_vs,
            exit_after_handoff: false,
        }
    }

    /// 处理设置页内滑块与取色器拖拽事件。
    pub fn handle_drag(&mut self, node: u64, ctx: &mut AppContext) -> SettingsClickOutcome {
        if !SettingsActionDecoder::is_draggable_control_key(node) {
            return SettingsClickOutcome::default();
        }
        self.handle_click(node, ctx)
    }

    /// 退出前刷新防抖保存队列并通知更新桥接完成待交接任务。
    pub fn on_exit(&mut self) {
        let _ = self.controller.flush();
        if let Some(ref bridge) = self.updater_bridge {
            let _ = bridge.on_exit();
        }
    }

    /// 立即刷新防抖保存队列至磁盘。
    pub fn flush(&mut self) {
        let _ = self.controller.flush();
    }
}

fn open_external_url(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    let _ = cmd.spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use unbound_theme::ThemePreference;
    use unbound_ui::settings::WriteUrgency;

    #[test]
    fn settings_host_loads_persists_and_wires_updater_bridge_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        let mut host = LauncherSettingsHost::load_from_path(path.clone(), true);
        assert!(host.controller.registry().is_standard_desktop_preset());
        assert_eq!(
            host.resolve_close_action(),
            LauncherCloseAction::MinimizeToTray
        );
        // 验证内置更新桥接已同步真实 Hub 版本号（不再显示空值或 "-"）。
        assert_eq!(
            host.controller.view_state().updates_runtime.current_version,
            LAUNCHER_VERSION
        );
        assert!(host.build_download_client().is_ok());

        host.controller.handle_settings_event(
            &SettingsEvent::ThemeChanged(ThemePreference::Light),
            WriteUrgency::Discrete,
        );
        host.flush();
        assert!(path.is_file());

        let reloaded = LauncherSettingsHost::load_from_path(path, true);
        assert_eq!(reloaded.effective_theme(), ThemeKind::Light);
        assert_eq!(
            reloaded
                .controller
                .view_state()
                .updates_runtime
                .current_version,
            LAUNCHER_VERSION
        );
    }
}
