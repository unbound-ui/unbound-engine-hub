// lang-allow: 内置演示游戏缺省中文本地化名称与描述回退表

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use unbound_updater_core::ReleaseChannel;

pub const LAUNCHER_CONFIG_SCHEMA_VERSION: u32 = 1;

pub const DEFAULT_FAST_CHECK_TIMEOUT_MS: u64 = 3_000;

pub const DEFAULT_UPDATER_HELPER: &str = "unbound-updater-helper.exe";

pub const DEFAULT_POLL_INTERVAL_MINUTES: u64 = 15;

pub const DEFAULT_GAME_ID: &str = "dev.unbound.vampire-survivor";

pub const DEFAULT_GAME_NAME: &str = "Vampire Survivor Demo";

pub const DEFAULT_GAME_GITHUB_REPO: &str = "unbound-ui/unbound-engine-demo-vampire-survivor";

pub const DEFAULT_DIORAMA_GAME_ID: &str = "dev.unbound.diorama-demo";

pub const DEFAULT_DIORAMA_GAME_NAME: &str = "3D Diorama Puzzle Demo";

pub const DEFAULT_DIORAMA_GAME_GITHUB_REPO: &str = "unbound-ui/unbound-engine-demo-diorama";

pub const DEFAULT_LAUNCHER_GITHUB_REPO: &str = "unbound-ui/unbound-engine-hub";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read launcher config `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse launcher config `{path}`: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: Box<toml::de::Error>,
    },
    #[error("invalid launcher config: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub app: AppSection,
    #[serde(default)]
    pub game_update: GameUpdateSection,
    #[serde(default)]
    pub games: Vec<GameEntryConfig>,
    #[serde(default)]
    pub launcher_update: LauncherUpdateSection,
    #[serde(default)]
    pub ui: UiSection,
    #[serde(default)]
    pub catalog: CatalogSection,
    #[serde(skip)]
    pub(crate) explicit_local_games: bool,
    #[serde(skip)]
    pub(crate) loaded_from_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameEntryConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub name_zh: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub description_zh: Option<String>,
    pub executable: String,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub install_dir: Option<String>,
    #[serde(default = "default_fallback_version")]
    pub fallback_version: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub update: GameUpdateSection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSection {
    #[serde(default = "default_game_id")]
    pub id: String,
    #[serde(default = "default_game_name")]
    pub name: String,
    #[serde(default = "default_legacy_executable")]
    pub executable: String,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default = "default_game_dir")]
    pub game_dir: String,
    #[serde(default = "default_fallback_version")]
    pub fallback_version: String,
    #[serde(default)]
    pub args: Vec<String>,
}

impl Default for AppSection {
    fn default() -> Self {
        Self {
            id: default_game_id(),
            name: default_game_name(),
            executable: default_legacy_executable(),
            working_dir: Some(default_game_dir()),
            game_dir: default_game_dir(),
            fallback_version: default_fallback_version(),
            args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameUpdateSection {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub github_repo: Option<String>,
    #[serde(default = "default_channel")]
    pub channel: String,
    #[serde(default = "default_game_platform")]
    pub target_platform: String,
    #[serde(default)]
    pub manifest_url_override: Option<String>,
    #[serde(default)]
    pub asset_base_url: Option<String>,
    #[serde(default)]
    pub ed25519_public_key_hex: Option<String>,
    #[serde(default = "default_fast_check_timeout_ms")]
    pub fast_check_timeout_ms: u64,
    #[serde(default = "default_true")]
    pub auto_launch_when_up_to_date: bool,
}

impl Default for GameUpdateSection {
    fn default() -> Self {
        Self {
            enabled: true,
            github_repo: Some(DEFAULT_GAME_GITHUB_REPO.to_owned()),
            channel: default_channel(),
            target_platform: default_game_platform(),
            manifest_url_override: None,
            asset_base_url: None,
            ed25519_public_key_hex: None,
            fast_check_timeout_ms: DEFAULT_FAST_CHECK_TIMEOUT_MS,
            auto_launch_when_up_to_date: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherUpdateSection {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub github_repo: Option<String>,
    #[serde(default = "default_channel")]
    pub channel: String,
    #[serde(default = "default_launcher_platform")]
    pub target_platform: String,
    #[serde(default)]
    pub manifest_url_override: Option<String>,
    #[serde(default)]
    pub asset_base_url: Option<String>,
    #[serde(default)]
    pub ed25519_public_key_hex: Option<String>,
    #[serde(default = "default_updater_helper")]
    pub updater_helper: String,
}

impl Default for LauncherUpdateSection {
    fn default() -> Self {
        Self {
            enabled: false,
            github_repo: None,
            channel: default_channel(),
            target_platform: default_launcher_platform(),
            manifest_url_override: None,
            asset_base_url: None,
            ed25519_public_key_hex: None,
            updater_helper: default_updater_helper(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiSection {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub accent_color: Option<String>,
    #[serde(default = "default_poll_interval_minutes")]
    pub poll_interval_minutes: u64,
}

impl Default for UiSection {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            accent_color: None,
            poll_interval_minutes: DEFAULT_POLL_INTERVAL_MINUTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSection {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_catalog_url")]
    pub url: String,
    #[serde(default = "default_catalog_timeout_ms")]
    pub timeout_ms: u64,
}

impl Default for CatalogSection {
    fn default() -> Self {
        Self {
            enabled: true,
            url: default_catalog_url(),
            timeout_ms: default_catalog_timeout_ms(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGameConfig {
    pub id: String,
    pub name: String,
    pub name_zh: Option<String>,
    pub description: String,
    pub description_zh: Option<String>,
    pub game_dir: PathBuf,
    pub executable: PathBuf,
    pub working_dir: PathBuf,
    pub fallback_version: String,
    pub args: Vec<String>,
    pub update: GameUpdateSection,
    pub legacy_layout: bool,
}

impl ResolvedGameConfig {
    #[must_use]
    pub fn display_name(&self, zh: bool) -> &str {
        if zh {
            if let Some(ref localized) = self.name_zh {
                let trimmed = localized.trim();
                if !trimmed.is_empty() {
                    return trimmed;
                }
            }
            if let Some((fallback_name, _)) = builtin_zh_copy_for_id(&self.id) {
                return fallback_name;
            }
        }
        &self.name
    }

    #[must_use]
    pub fn display_description(&self, zh: bool) -> &str {
        if zh {
            if let Some(ref localized) = self.description_zh {
                let trimmed = localized.trim();
                if !trimmed.is_empty() {
                    return trimmed;
                }
            }
            if let Some((_, fallback_desc)) = builtin_zh_copy_for_id(&self.id) {
                return fallback_desc;
            }
        }
        &self.description
    }

    #[must_use]
    pub fn has_update_source(&self) -> bool {
        self.update.enabled
            && (self
                .update
                .github_repo
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                || self
                    .update
                    .manifest_url_override
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty()))
    }
}

fn builtin_zh_copy_for_id(id: &str) -> Option<(&'static str, &'static str)> {
    match id.trim() {
        DEFAULT_GAME_ID => Some((
            "吸血鬼幸存者演示",
            "基于 Unbound Engine 打造的快节奏幸存者动作演示，支持在线自动下载与更新。",
        )),
        DEFAULT_DIORAMA_GAME_ID => Some((
            "3D 立体箱庭解谜演示",
            "基于 Unbound Engine 打造的 3D 立体箱庭解谜与平台跳跃演示，支持在线自动下载与更新。",
        )),
        "dev.unbound.swarm-arena" => Some((
            "千人群战竞技场演示",
            "基于 Unbound Engine 打造的 1024 单位流场群战动作演示，支持在线自动下载与更新。",
        )),
        _ => None,
    }
}

const fn default_schema_version() -> u32 {
    LAUNCHER_CONFIG_SCHEMA_VERSION
}

const fn default_true() -> bool {
    true
}

const fn default_fast_check_timeout_ms() -> u64 {
    DEFAULT_FAST_CHECK_TIMEOUT_MS
}

const fn default_poll_interval_minutes() -> u64 {
    DEFAULT_POLL_INTERVAL_MINUTES
}

fn default_game_id() -> String {
    String::from(DEFAULT_GAME_ID)
}

fn default_game_name() -> String {
    String::from(DEFAULT_GAME_NAME)
}

fn default_legacy_executable() -> String {
    String::from("game/survivor-demo.exe")
}

fn default_game_dir() -> String {
    String::from("game")
}

fn default_fallback_version() -> String {
    String::from("0.0.0")
}

fn default_channel() -> String {
    String::from("stable")
}

fn default_game_platform() -> String {
    String::from("windows-x64")
}

fn default_launcher_platform() -> String {
    String::from("windows-x64")
}

fn default_updater_helper() -> String {
    String::from(DEFAULT_UPDATER_HELPER)
}

fn default_theme() -> String {
    String::from("system")
}

fn default_catalog_url() -> String {
    String::from(crate::catalog::DEFAULT_CATALOG_URL)
}

const fn default_catalog_timeout_ms() -> u64 {
    crate::catalog::DEFAULT_CATALOG_TIMEOUT_MS
}

#[must_use]
pub fn sanitize_app_id(raw: &str) -> String {
    raw.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

#[must_use]
pub fn default_launcher_data_dir() -> PathBuf {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
        && !local_app_data.is_empty()
    {
        return PathBuf::from(local_app_data)
            .join("Unbound")
            .join("EngineHub");
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("unbound-engine-hub");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("unbound-engine-hub");
    }
    std::env::temp_dir().join("unbound-engine-hub")
}

#[must_use]
pub fn default_games_root_dir() -> PathBuf {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
        && !local_app_data.is_empty()
    {
        return PathBuf::from(local_app_data)
            .join("Unbound")
            .join("EngineHub")
            .join("Demos");
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg)
            .join("unbound")
            .join("engine-hub")
            .join("demos");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("unbound")
            .join("engine-hub")
            .join("demos");
    }
    std::env::temp_dir().join("unbound-engine-hub-demos")
}

fn validate_safe_relative(field: &str, value: &str) -> Result<(), ConfigError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(ConfigError::Invalid(format!("`{field}` cannot be empty")));
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err(ConfigError::Invalid(format!(
            "`{field}` must be a relative path, not absolute: `{trimmed}`"
        )));
    }
    for comp in path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(ConfigError::Invalid(format!(
                "`{field}` contains illegal path component: `{trimmed}`"
            )));
        }
    }
    Ok(())
}

#[must_use]
pub fn parse_release_channel(raw: &str) -> ReleaseChannel {
    match raw.trim().to_ascii_lowercase().as_str() {
        "preview" | "prerelease" | "beta" => ReleaseChannel::Preview,
        _ => ReleaseChannel::Stable,
    }
}

impl LauncherConfig {
    #[must_use]
    pub const fn has_explicit_local_games(&self) -> bool {
        self.explicit_local_games
    }

    #[must_use]
    pub fn is_legacy_single_app(&self) -> bool {
        self.loaded_from_file && self.games.is_empty()
    }

    #[must_use]
    pub fn default_standalone() -> Self {
        Self {
            schema_version: LAUNCHER_CONFIG_SCHEMA_VERSION,
            app: AppSection::default(),
            game_update: GameUpdateSection::default(),
            games: crate::catalog::bundled_game_entries(),
            launcher_update: LauncherUpdateSection {
                enabled: true,
                github_repo: Some(DEFAULT_LAUNCHER_GITHUB_REPO.to_owned()),
                channel: default_channel(),
                target_platform: default_launcher_platform(),
                manifest_url_override: None,
                asset_base_url: None,
                ed25519_public_key_hex: None,
                updater_helper: default_updater_helper(),
            },
            ui: UiSection::default(),
            catalog: CatalogSection::default(),
            explicit_local_games: false,
            loaded_from_file: false,
        }
    }

    pub fn from_file(path: &Path) -> Result<Self, ConfigError> {
        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut cfg: Self = toml::from_str(&raw).map_err(|source| ConfigError::Parse {
            path: path.to_path_buf(),
            source: Box::new(source),
        })?;
        cfg.loaded_from_file = true;
        cfg.explicit_local_games = !cfg.games.is_empty();
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn from_file_or_default(path: &Path) -> Result<Self, ConfigError> {
        if path.exists() {
            Self::from_file(path)
        } else {
            Ok(Self::default_standalone())
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.schema_version != LAUNCHER_CONFIG_SCHEMA_VERSION {
            return Err(ConfigError::Invalid(format!(
                "unsupported schema_version: {} (expected {})",
                self.schema_version, LAUNCHER_CONFIG_SCHEMA_VERSION
            )));
        }

        if !self.games.is_empty() {
            for (idx, game) in self.games.iter().enumerate() {
                if game.id.trim().is_empty() {
                    return Err(ConfigError::Invalid(format!(
                        "`games[{idx}].id` cannot be empty"
                    )));
                }
                if game.name.trim().is_empty() {
                    return Err(ConfigError::Invalid(format!(
                        "`games[{idx}].name` cannot be empty"
                    )));
                }
                validate_safe_relative(&format!("games[{idx}].executable"), &game.executable)?;
                if let Some(ref wd) = game.working_dir
                    && !wd.trim().is_empty()
                {
                    validate_safe_relative(&format!("games[{idx}].working_dir"), wd)?;
                }
            }
        } else {
            if self.app.id.trim().is_empty() {
                return Err(ConfigError::Invalid("`app.id` cannot be empty".to_owned()));
            }
            if self.app.name.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    "`app.name` cannot be empty".to_owned(),
                ));
            }
            validate_safe_relative("app.executable", &self.app.executable)?;
            validate_safe_relative("app.game_dir", &self.app.game_dir)?;
            if let Some(ref wd) = self.app.working_dir
                && !wd.trim().is_empty()
            {
                validate_safe_relative("app.working_dir", wd)?;
            }
        }

        if self.launcher_update.enabled {
            validate_safe_relative(
                "launcher_update.updater_helper",
                &self.launcher_update.updater_helper,
            )?;
        }
        Ok(())
    }

    #[must_use]
    pub fn resolve_game_entry(
        &self,
        launcher_dir: &Path,
        entry: &GameEntryConfig,
    ) -> ResolvedGameConfig {
        let game_dir = match entry
            .install_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(custom) => {
                let p = PathBuf::from(custom);
                if p.is_absolute() {
                    p
                } else {
                    launcher_dir.join(p)
                }
            }
            None => default_games_root_dir().join(sanitize_app_id(&entry.id)),
        };
        let executable = game_dir.join(&entry.executable);
        let working_dir = entry
            .working_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|wd| game_dir.join(wd))
            .unwrap_or_else(|| {
                executable
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| game_dir.clone())
            });
        ResolvedGameConfig {
            id: entry.id.clone(),
            name: entry.name.clone(),
            name_zh: entry
                .name_zh
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            description: entry.description.clone(),
            description_zh: entry
                .description_zh
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            game_dir,
            executable,
            working_dir,
            fallback_version: entry.fallback_version.clone(),
            args: entry.args.clone(),
            update: entry.update.clone(),
            legacy_layout: false,
        }
    }

    #[must_use]
    pub fn resolve_games(&self, launcher_dir: &Path) -> Vec<ResolvedGameConfig> {
        if !self.games.is_empty() {
            return self
                .games
                .iter()
                .map(|entry| self.resolve_game_entry(launcher_dir, entry))
                .collect();
        }

        vec![ResolvedGameConfig {
            id: self.app.id.clone(),
            name: self.app.name.clone(),
            name_zh: None,
            description: String::new(),
            description_zh: None,
            game_dir: self.resolve_game_dir(launcher_dir),
            executable: self.resolve_executable(launcher_dir),
            working_dir: self.resolve_working_dir(launcher_dir),
            fallback_version: self.app.fallback_version.clone(),
            args: self.app.args.clone(),
            update: self.game_update.clone(),
            legacy_layout: true,
        }]
    }

    #[must_use]
    pub fn primary_game(&self, launcher_dir: &Path) -> ResolvedGameConfig {
        self.resolve_games(launcher_dir)
            .into_iter()
            .next()
            .unwrap_or_else(|| {
                Self::default_standalone()
                    .resolve_games(launcher_dir)
                    .remove(0)
            })
    }

    #[must_use]
    pub fn resolve_executable(&self, install_dir: &Path) -> PathBuf {
        install_dir.join(&self.app.executable)
    }

    #[must_use]
    pub fn resolve_working_dir(&self, install_dir: &Path) -> PathBuf {
        if let Some(ref wd) = self.app.working_dir
            && !wd.trim().is_empty()
        {
            return install_dir.join(wd);
        }
        self.resolve_executable(install_dir)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| install_dir.to_path_buf())
    }

    #[must_use]
    pub fn resolve_game_dir(&self, install_dir: &Path) -> PathBuf {
        install_dir.join(&self.app.game_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_launcher_toml_and_resolves_paths() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("launcher.toml");
        fs::write(
            &cfg_path,
            r#"
schema_version = 1

[app]
id = "dev.unbound.survivor-demo"
name = "Survivor Demo"
executable = "game/survivor-demo.exe"
working_dir = "game"
game_dir = "game"
fallback_version = "0.1.0"

[game_update]
github_repo = "unbound-ui/unbound-engine"
channel = "stable"
target_platform = "windows-x64"
fast_check_timeout_ms = 2500
auto_launch_when_up_to_date = true

[launcher_update]
enabled = true
github_repo = "unbound-ui/unbound-installer"
target_platform = "launcher-windows-x64"
"#,
        )
        .unwrap();

        let cfg = LauncherConfig::from_file(&cfg_path).unwrap();
        assert_eq!(cfg.app.id, "dev.unbound.survivor-demo");
        assert_eq!(cfg.game_update.fast_check_timeout_ms, 2500);
        assert_eq!(
            cfg.resolve_executable(dir.path()),
            dir.path().join("game/survivor-demo.exe")
        );
        assert_eq!(cfg.resolve_working_dir(dir.path()), dir.path().join("game"));
        let games = cfg.resolve_games(dir.path());
        assert_eq!(games.len(), 1);
        assert!(games[0].legacy_layout);
    }

    #[test]
    fn parses_multi_game_standalone_toml_and_defaults_to_isolated_dir() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("launcher.toml");
        fs::write(
            &cfg_path,
            r#"
schema_version = 1

[[games]]
id = "dev.unbound.survivor-demo"
name = "Unbound Survivor"
description = "Demo game"
executable = "survivor-demo.exe"

[games.update]
github_repo = "unbound-ui/unbound-engine"
target_platform = "windows-x64"
"#,
        )
        .unwrap();

        let cfg = LauncherConfig::from_file(&cfg_path).unwrap();
        let games = cfg.resolve_games(dir.path());
        assert_eq!(games.len(), 1);
        assert!(!games[0].legacy_layout);
        assert_eq!(games[0].id, "dev.unbound.survivor-demo");
        assert!(games[0].executable.ends_with("survivor-demo.exe"));
        assert_ne!(games[0].game_dir, dir.path());
    }

    #[test]
    fn default_standalone_config_is_valid_and_preconfigured() {
        let cfg = LauncherConfig::default_standalone();
        cfg.validate().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let games = cfg.resolve_games(dir.path());
        assert_eq!(games.len(), 2);

        let expected = [
            (
                DEFAULT_GAME_ID,
                DEFAULT_GAME_NAME,
                "survivor-demo.exe",
                DEFAULT_GAME_GITHUB_REPO,
            ),
            (
                DEFAULT_DIORAMA_GAME_ID,
                DEFAULT_DIORAMA_GAME_NAME,
                "diorama-demo.exe",
                DEFAULT_DIORAMA_GAME_GITHUB_REPO,
            ),
        ];

        let mut seen_ids = std::collections::HashSet::new();
        let mut seen_dirs = std::collections::HashSet::new();
        let mut seen_exes = std::collections::HashSet::new();
        let mut seen_repos = std::collections::HashSet::new();

        for (game, (exp_id, exp_name, exp_exe, exp_repo)) in games.iter().zip(expected) {
            assert_eq!(game.id, exp_id);
            assert_eq!(game.name, exp_name);
            assert!(!game.description.trim().is_empty());
            assert!(!game.legacy_layout);
            assert!(game.executable.ends_with(exp_exe));
            assert!(game.game_dir.ends_with(sanitize_app_id(exp_id)));
            assert_ne!(game.game_dir, dir.path());
            assert!(game.has_update_source());
            assert!(game.update.enabled);
            assert_eq!(game.update.github_repo.as_deref(), Some(exp_repo));
            assert_eq!(game.update.channel, "stable");
            assert_eq!(game.update.target_platform, "windows-x64");
            assert!(!game.update.auto_launch_when_up_to_date);

            assert!(seen_ids.insert(game.id.as_str()));
            assert!(seen_dirs.insert(game.game_dir.clone()));
            assert!(seen_exes.insert(game.executable.clone()));
            assert!(seen_repos.insert(exp_repo));
        }

        assert!(cfg.launcher_update.enabled);
        assert_eq!(
            cfg.launcher_update.github_repo.as_deref(),
            Some(DEFAULT_LAUNCHER_GITHUB_REPO)
        );
    }

    #[test]
    fn from_file_or_default_without_launcher_toml_exposes_all_two_demos() {
        let dir = tempfile::tempdir().unwrap();
        let missing_cfg = dir.path().join("launcher.toml");
        assert!(!missing_cfg.exists());

        let cfg = LauncherConfig::from_file_or_default(&missing_cfg).unwrap();
        assert_eq!(cfg.games.len(), 2);
        assert_eq!(cfg.games[0].id, DEFAULT_GAME_ID);
        assert_eq!(cfg.games[1].id, DEFAULT_DIORAMA_GAME_ID);
    }

    #[test]
    fn rejects_parent_traversal_in_executable() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("launcher.toml");
        fs::write(
            &cfg_path,
            r#"
schema_version = 1
[app]
id = "dev.test"
name = "Test"
executable = "../evil.exe"
[game_update]
github_repo = "a/b"
"#,
        )
        .unwrap();

        assert!(LauncherConfig::from_file(&cfg_path).is_err());
    }
}
