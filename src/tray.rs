//! 独立启动器托管系统托盘集成：多 DPI 图标生成、动态右键菜单与按版本去重的更新气泡通知。
// lang-allow: 系统托盘右键菜单与气泡通知支持中英双语本地化

use std::collections::HashMap;
use std::sync::Arc;

use unbound_app::tray::ManagedTrayHost;
use unbound_platform::{
    TrayActivationPolicy, TrayConfig, TrayEvent, TrayIconSource, TrayId, TrayMenuId, TrayMenuModel,
    TrayMenuNode, TrayNotificationSeverity, TrayRgbaFrame, TrayStatus,
};
use unbound_theme::ThemeKind;

use crate::runner::format_bytes;

/// 托盘菜单命令：显示或隐藏主窗口。
pub const TRAY_MENU_SHOW_HIDE: TrayMenuId = TrayMenuId::new(1001);
/// 托盘菜单命令：快速启动或更新当前主游戏。
pub const TRAY_MENU_PLAY_PRIMARY: TrayMenuId = TrayMenuId::new(1002);
/// 托盘菜单命令：立即检查游戏与启动器更新。
pub const TRAY_MENU_CHECK_UPDATES: TrayMenuId = TrayMenuId::new(1003);
/// 托盘菜单命令：打开启动器设置页。
pub const TRAY_MENU_SETTINGS: TrayMenuId = TrayMenuId::new(1004);
/// 托盘菜单命令：彻底退出启动器。
pub const TRAY_MENU_QUIT: TrayMenuId = TrayMenuId::new(1099);

/// 启动器托盘宿主封装。
pub struct LauncherTray {
    host: ManagedTrayHost,
    tray_id: Option<TrayId>,
    /// 已通知过的版本号去重映射（`game_id -> version`）。
    notified_versions: HashMap<String, String>,
    /// 游戏运行期间暂存的延迟通知队列（游戏退出后补发）。
    deferred_notifications: Vec<(String, String, String, u64)>,
}

impl LauncherTray {
    /// 创建并挂载托管系统托盘实例（挂载失败时静默降级为无托盘模式，不阻塞窗口启动）。
    #[must_use]
    pub fn mount_default(
        theme: ThemeKind,
        primary_game_name: &str,
        zh: bool,
        waker: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let mut host = ManagedTrayHost::new();
        if let Some(cb) = waker {
            host.set_waker(Some(cb));
        }

        let icon = TrayIconSource::rgba(build_launcher_tray_icon_frames(TrayStatus::Active));
        let menu = build_launcher_tray_menu(false, primary_game_name, false, zh);
        let config = TrayConfig::new("Unbound Engine Hub")
            .with_icon(icon)
            .with_menu(menu)
            .with_activation_policy(TrayActivationPolicy::LeftActivateRightMenu);

        let tray_id = host.mount(config).ok();
        host.sync_theme(theme);

        Self {
            host,
            tray_id,
            notified_versions: HashMap::new(),
            deferred_notifications: Vec::new(),
        }
    }

    /// 托盘是否已成功挂载。
    #[must_use]
    pub const fn is_mounted(&self) -> bool {
        self.tray_id.is_some()
    }

    /// 同步托盘主题。
    pub fn sync_theme(&self, theme: ThemeKind) {
        self.host.sync_theme(theme);
    }

    /// 上报主线程活跃心跳。
    pub fn report_heartbeat(&self) {
        self.host.report_heartbeats();
    }

    /// 更新托盘图标状态（有新版本可用时显示提醒圆点）。
    pub fn set_attention(&self, has_update: bool, tooltip: &str) {
        if let Some(id) = self.tray_id {
            let status = if has_update {
                TrayStatus::NeedsAttention
            } else {
                TrayStatus::Active
            };
            let _ = self.host.set_status(id, status);
            let _ = self.host.set_icon(
                id,
                TrayIconSource::rgba(build_launcher_tray_icon_frames(status)),
            );
            let _ = self.host.set_tooltip(id, tooltip);
        }
    }

    /// 刷新托盘右键菜单。
    pub fn refresh_menu(
        &self,
        window_hidden: bool,
        primary_game_name: &str,
        has_update: bool,
        zh: bool,
    ) {
        if let Some(id) = self.tray_id {
            let menu = build_launcher_tray_menu(window_hidden, primary_game_name, has_update, zh);
            let _ = self.host.set_menu(id, menu);
        }
    }

    /// 排空托盘事件队列。
    #[must_use]
    pub fn drain_events(&self) -> Vec<TrayEvent> {
        self.host.drain_events()
    }

    /// 发出按版本去重的游戏更新通知；若当前游戏正在运行则推迟至游戏退出后发送。
    pub fn notify_game_update(
        &mut self,
        game_id: &str,
        game_name: &str,
        version: &str,
        download_bytes: u64,
        game_is_running: bool,
        zh: bool,
    ) {
        if self
            .notified_versions
            .get(game_id)
            .is_some_and(|prev| prev == version)
        {
            return;
        }

        if game_is_running {
            self.deferred_notifications
                .retain(|(id, _, _, _)| id != game_id);
            self.deferred_notifications.push((
                game_id.to_owned(),
                game_name.to_owned(),
                version.to_owned(),
                download_bytes,
            ));
            return;
        }

        self.notified_versions
            .insert(game_id.to_owned(), version.to_owned());
        if let Some(id) = self.tray_id {
            let title = if zh {
                format!("{game_name} v{version} 可用")
            } else {
                format!("{game_name} v{version} available")
            };
            let body = if zh {
                format!(
                    "下载大小：{}。打开 Unbound Engine Hub 即可更新。",
                    format_bytes(download_bytes)
                )
            } else {
                format!(
                    "Download size: {}. Open Unbound Engine Hub to update.",
                    format_bytes(download_bytes)
                )
            };
            let _ = self
                .host
                .show_notification(id, &title, &body, TrayNotificationSeverity::Info);
        }
    }

    /// 游戏退出后补发暂存的更新通知。
    pub fn flush_deferred_notifications(&mut self, zh: bool) {
        let pending = std::mem::take(&mut self.deferred_notifications);
        for (game_id, game_name, version, bytes) in pending {
            self.notify_game_update(&game_id, &game_name, &version, bytes, false, zh);
        }
    }
}

/// 构建启动器托盘右键菜单模型。
#[must_use]
pub fn build_launcher_tray_menu(
    window_hidden: bool,
    primary_game_name: &str,
    has_update: bool,
    zh: bool,
) -> TrayMenuModel {
    let toggle_label = if window_hidden {
        if zh {
            "显示 Unbound Engine Hub"
        } else {
            "Show Unbound Engine Hub"
        }
    } else if zh {
        "最小化到托盘"
    } else {
        "Hide to Tray"
    };
    let play_label = if has_update {
        if zh {
            format!("更新并启动 {primary_game_name}")
        } else {
            format!("Update & Play {primary_game_name}")
        }
    } else if zh {
        format!("启动 {primary_game_name}")
    } else {
        format!("Play {primary_game_name}")
    };

    TrayMenuModel::new(vec![
        TrayMenuNode::action(TRAY_MENU_SHOW_HIDE, toggle_label),
        TrayMenuNode::action(TRAY_MENU_PLAY_PRIMARY, play_label),
        TrayMenuNode::separator(),
        TrayMenuNode::action(
            TRAY_MENU_CHECK_UPDATES,
            if zh {
                "检查更新"
            } else {
                "Check for Updates"
            },
        ),
        TrayMenuNode::action(TRAY_MENU_SETTINGS, if zh { "设置" } else { "Settings" }),
        TrayMenuNode::separator(),
        TrayMenuNode::action(
            TRAY_MENU_QUIT,
            if zh {
                "退出 Unbound Engine Hub"
            } else {
                "Quit Unbound Engine Hub"
            },
        ),
    ])
}

/// 纯代码生成 16x16 与 32x32 多 DPI 圆角徽章 RGBA8 图标帧。
#[must_use]
pub fn build_launcher_tray_icon_frames(status: TrayStatus) -> Vec<TrayRgbaFrame> {
    vec![
        render_badge_frame(16, status),
        render_badge_frame(32, status),
    ]
}

fn render_badge_frame(size: u32, status: TrayStatus) -> TrayRgbaFrame {
    let pixel_count = (size as usize).saturating_mul(size as usize);
    let mut rgba = vec![0u8; pixel_count.saturating_mul(4)];
    let (bg_r, bg_g, bg_b) = match status {
        TrayStatus::Active => (0x00u8, 0x78u8, 0xD4u8),
        TrayStatus::Passive => (0x5Cu8, 0x66u8, 0x70u8),
        TrayStatus::NeedsAttention => (0x00u8, 0x78u8, 0xD4u8),
    };

    let fsize = size as f32;
    let half = fsize * 0.5;
    let margin = (fsize * 0.06).max(1.0);
    let half_extent = half - margin;
    let radius = (fsize * 0.22).max(2.0);
    let inner_extent = (half_extent - radius).max(0.0);

    let u_left = fsize * 0.28;
    let u_right = fsize * 0.72;
    let u_top = fsize * 0.24;
    let u_bottom = fsize * 0.76;
    let stroke = (fsize * 0.13).max(2.0);

    let dot_cx = fsize * 0.78;
    let dot_cy = fsize * 0.22;
    let dot_r = (fsize * 0.17).max(2.0);

    for y in 0..size {
        let py = y as f32 + 0.5;
        for x in 0..size {
            let px = x as f32 + 0.5;
            let dx = (px - half).abs() - inner_extent;
            let dy = (py - half).abs() - inner_extent;
            let outside = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
            let coverage = (0.5 - outside).clamp(0.0, 1.0);
            if coverage <= 0.0 {
                continue;
            }

            let mut r = bg_r;
            let mut g = bg_g;
            let mut b = bg_b;
            let a = (coverage * 255.0).round() as u8;

            let in_left = px >= u_left && px <= u_left + stroke && py >= u_top && py <= u_bottom;
            let in_right = px >= u_right - stroke && px <= u_right && py >= u_top && py <= u_bottom;
            let in_bottom =
                px >= u_left && px <= u_right && py >= u_bottom - stroke && py <= u_bottom;
            if in_left || in_right || in_bottom {
                r = 0xFF;
                g = 0xFF;
                b = 0xFF;
            }

            if status == TrayStatus::NeedsAttention {
                let dist = (px - dot_cx).hypot(py - dot_cy);
                if dist <= dot_r {
                    r = 0x16;
                    g = 0xA3;
                    b = 0x4A;
                }
            }

            let offset = ((y as usize) * (size as usize) + (x as usize)) * 4;
            if offset + 3 < rgba.len() {
                rgba[offset] = r;
                rgba[offset + 1] = g;
                rgba[offset + 2] = b;
                rgba[offset + 3] = a;
            }
        }
    }

    TrayRgbaFrame::new(size, size, rgba)
}
