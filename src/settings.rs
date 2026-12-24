//! 集成 `unbound-ui` 框架内置声明式设置系统（默认生效模块 + 原子 JSON 持久化）。

use std::path::PathBuf;
use std::sync::Arc;

use unbound_abi::{Dim, Edges, Position, RawNodeDesc};
use unbound_app::i18n::Locale;
use unbound_app::{AppContext, ViewBuilder};
use unbound_math::{Color, Rect};
use unbound_platform::WindowBackdropMaterial;
use unbound_settings::{
    BackdropPreference, NoopSettingsHooks, PROMPT_ACTION_WINDOW_CLOSE_EXIT,
    PROMPT_ACTION_WINDOW_CLOSE_MINIMIZE_TO_TRAY, STANDARD_GENERAL_MODULE_ID, SettingsActionDecoder,
    SettingsEvent, SettingsModuleId, SettingsRegistry, SettingsSidebarSurface,
    SettingsSystemBuilder, SettingsViewBuilderExt, SettingsViewConfig, StandardDesktopCapabilities,
    store_backdrop_preference, store_background_settings, store_clamped_ui_scale,
    store_effective_backdrop_strength, store_effective_theme_kind, store_frame_pacing_config,
    store_window_close_policy,
};
use unbound_settings_core::{MigrationPipeline, SettingsStore};
use unbound_theme::ThemeKind;
use unbound_ui::settings::{
    FileSettingsPersistence, SettingsController, SettingsPersistenceBackend,
};

use crate::config::default_launcher_data_dir;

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

/// 启动器设置运行时状态容器。
pub struct LauncherSettingsHost {
    /// 统一设置控制器（持有 `SettingsStore`、`SettingsRegistry`、`SettingsViewState` 与原子持久化后端）。
    pub controller: SettingsController,
    /// 当前解析生效的界面语言。
    pub locale: Locale,
    /// 系统深色模式快照。
    pub system_dark: bool,
    /// 系统强调色快照。
    pub system_accent: Option<Color>,
    /// 系统透明效果开关快照。
    pub system_transparency_enabled: bool,
}

impl LauncherSettingsHost {
    /// 从 `%LOCALAPPDATA%\Unbound\Launcher\settings.json` 加载并构建完整框架设置控制器。
    #[must_use]
    pub fn load_default(system_dark: bool) -> Self {
        let path = default_launcher_data_dir().join("settings.json");
        Self::load_from_path(path, system_dark)
    }

    /// 从指定路径加载并构建框架设置控制器（文件不存在或损坏时安全回退默认值）。
    #[must_use]
    pub fn load_from_path(path: PathBuf, system_dark: bool) -> Self {
        let persistence = Arc::new(FileSettingsPersistence::new(path));
        let pipeline = MigrationPipeline::default();
        let loaded_store = match persistence.load(&pipeline) {
            Ok(res) => res.store,
            Err(_) => SettingsStore::new(),
        };

        // 启用全部无需额外业务沙箱即可默认生效的标准桌面框架模块：
        // - `general`（外观主题/强调色/后景材质/背景/显示缩放/字体/动效/帧节流）
        // - `language`（多语言与日期时间格式）
        // - `storage`（数据存储与统一重置）
        // - `network`（代理与镜像规则）
        // - `prompts_and_behavior`（窗口关闭行为：最小化到托盘 / 退出）
        // - `updates`（更新通道与行为偏好）
        // - `installation`（安装产物条件模块：仅在安装包安装态存在回执时自动展示）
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

        Self {
            controller,
            locale,
            system_dark,
            system_accent: None,
            system_transparency_enabled: true,
        }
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

    /// 在指定内容矩形内声明式渲染完整框架设置页面。
    pub fn render_into(&mut self, view: &mut ViewBuilder<'_>, content_rect: Rect) {
        let config = Self::build_view_config(
            self.locale,
            self.system_dark,
            self.system_accent,
            self.system_transparency_enabled,
        );
        let mut hooks = NoopSettingsHooks;

        let mut host_desc = RawNodeDesc::container()
            .row()
            .width(Dim::px(content_rect.size.x.max(0.0)))
            .height(Dim::px(content_rect.size.y.max(0.0)));
        host_desc.position = Position::Absolute as u8;
        host_desc.inset = Edges {
            left: content_rect.origin.x,
            top: content_rect.origin.y,
            right: 0.0,
            bottom: 0.0,
        };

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

    /// 处理设置页内节点点击事件并实时同步至 [`AppContext`] 与持久化落盘。
    pub fn handle_click(&mut self, node: u64, ctx: &mut AppContext) -> bool {
        let prev_vs = self.controller.view_state().clone();
        let event = self.controller.decode_and_handle_action(
            node,
            ctx,
            self.system_dark,
            self.system_accent,
        );
        if let Some(ev) = event {
            if matches!(ev, SettingsEvent::FramePacingChanged(_)) {
                ctx.set_frame_pacing_config(store_frame_pacing_config(self.controller.store()));
            }
            self.sync_to_context(ctx);
            return true;
        }
        *self.controller.view_state() != prev_vs
    }

    /// 处理设置页内滑块与取色器拖拽事件。
    pub fn handle_drag(&mut self, node: u64, ctx: &mut AppContext) -> bool {
        if !SettingsActionDecoder::is_draggable_control_key(node) {
            return false;
        }
        self.handle_click(node, ctx)
    }

    /// 立即刷新防抖保存队列至磁盘（退出进程前调用）。
    pub fn flush(&mut self) {
        let _ = self.controller.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unbound_theme::ThemePreference;
    use unbound_ui::settings::WriteUrgency;

    #[test]
    fn settings_host_loads_persists_and_exposes_standard_modules() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        let mut host = LauncherSettingsHost::load_from_path(path.clone(), true);
        assert!(host.controller.registry().is_standard_desktop_preset());
        assert_eq!(
            host.resolve_close_action(),
            LauncherCloseAction::MinimizeToTray
        );

        host.controller.handle_settings_event(
            &SettingsEvent::ThemeChanged(ThemePreference::Light),
            WriteUrgency::Discrete,
        );
        host.flush();
        assert!(path.is_file());

        let reloaded = LauncherSettingsHost::load_from_path(path, true);
        assert_eq!(reloaded.effective_theme(), ThemeKind::Light);
    }
}
