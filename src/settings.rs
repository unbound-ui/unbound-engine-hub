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

pub const SETTINGS_VIEW_HOST_KEY: u64 = 0x4C4E_5345_5454_0001;
pub const SETTINGS_VIEW_ROOT_KEY: u64 = 0x4C4E_5345_5454_0002;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LauncherCloseAction {
    MinimizeToTray,
    ExitApp,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsClickOutcome {
    pub changed: bool,
    pub exit_after_handoff: bool,
}

pub struct LauncherSettingsHost {
    pub controller: SettingsController,
    updater_bridge: Option<UpdateSettingsBridge>,
    pub locale: Locale,
    pub system_dark: bool,
    pub system_accent: Option<Color>,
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

    #[must_use]
    pub fn load_default(system_dark: bool) -> Self {
        let path = default_launcher_data_dir().join("settings.json");
        Self::load_from_path(path, system_dark)
    }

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

    pub fn hydrate_updater(&self) {
        if let Some(ref bridge) = self.updater_bridge {
            let _ = bridge.hydrate_in_background();
            let _ = bridge.maybe_trigger_startup_auto_check();
        }
    }

    pub fn sync_updater_state(&mut self) {
        if let Some(ref bridge) = self.updater_bridge {
            bridge.sync(self.controller.view_state_mut());
        }
    }

    pub fn open_updates_module(&mut self) {
        self.controller.view_state_mut().active_module =
            SettingsModuleId::Builtin(BuiltinSettingsModule::Updates);
        self.sync_updater_state();
    }

    pub fn trigger_launcher_update_check(&mut self) {
        if let Some(ref bridge) = self.updater_bridge {
            let (store, view_state, _) = self.controller.parts_mut();
            let _ = bridge.handle_event(&SettingsEvent::UpdateCheckRequested, store, view_state);
        }
    }

    #[must_use]
    pub fn has_launcher_update(&self) -> bool {
        self.updater_bridge.as_ref().is_some_and(|bridge| {
            !matches!(bridge.badge_snapshot(), UpdateStatusBadgeSnapshot::None)
        })
    }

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

    #[must_use]
    pub fn effective_theme(&self) -> ThemeKind {
        store_effective_theme_kind(self.controller.store(), self.system_dark)
    }

    #[must_use]
    pub fn resolve_close_action(&self) -> LauncherCloseAction {
        let policy = store_window_close_policy(self.controller.store());
        match policy.unwrap_or_default() {
            PROMPT_ACTION_WINDOW_CLOSE_EXIT => LauncherCloseAction::ExitApp,
            PROMPT_ACTION_WINDOW_CLOSE_MINIMIZE_TO_TRAY => LauncherCloseAction::MinimizeToTray,
            _ => LauncherCloseAction::MinimizeToTray,
        }
    }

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

    pub fn handle_drag(&mut self, node: u64, ctx: &mut AppContext) -> SettingsClickOutcome {
        if !SettingsActionDecoder::is_draggable_control_key(node) {
            return SettingsClickOutcome::default();
        }
        self.handle_click(node, ctx)
    }

    pub fn on_exit(&mut self) {
        let _ = self.controller.flush();
        if let Some(ref bridge) = self.updater_bridge {
            let _ = bridge.on_exit();
        }
    }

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
