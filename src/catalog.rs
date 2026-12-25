//! Zero-compile dynamic remote demo catalog with conditional HTTP caching,
//! strict security validation, and multi-layer offline fallback.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use unbound_updater::{
    MirrorHttpClient, MirrorRequestOptions, SharedNetworkProfile, shared_mirror_race_cache,
};

use crate::config::{
    CatalogSection, DEFAULT_FAST_CHECK_TIMEOUT_MS, GameEntryConfig, GameUpdateSection,
    LauncherConfig, ResolvedGameConfig, default_launcher_data_dir,
};

/// Supported `catalog/demos.json` schema version.
pub const CATALOG_SCHEMA_VERSION: u32 = 1;

/// Supported `catalog-cache.json` wrapper schema version.
pub const CATALOG_CACHE_SCHEMA_VERSION: u32 = 1;

/// Default remote catalog URL pointing to the static manifest on `main`.
pub const DEFAULT_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/unbound-ui/unbound-engine-hub/main/catalog/demos.json";

/// Default HTTP timeout for remote catalog fetches (milliseconds).
pub const DEFAULT_CATALOG_TIMEOUT_MS: u64 = 4_000;

/// Persistent cache filename stored alongside `settings.json`.
pub const CATALOG_CACHE_FILENAME: &str = "catalog-cache.json";

/// Maximum accepted remote catalog payload size (2 MiB).
pub const MAX_CATALOG_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;

/// Environment variable overriding `[catalog].enabled`.
pub const ENV_CATALOG_ENABLED: &str = "UNBOUND_HUB_CATALOG_ENABLED";

/// Environment variable overriding `[catalog].url`.
pub const ENV_CATALOG_URL: &str = "UNBOUND_HUB_CATALOG_URL";

/// Environment variable overriding `[catalog].timeout_ms`.
pub const ENV_CATALOG_TIMEOUT_MS: &str = "UNBOUND_HUB_CATALOG_TIMEOUT_MS";

/// Environment variable overriding the local `catalog-cache.json` path.
pub const ENV_CATALOG_CACHE_PATH: &str = "UNBOUND_HUB_CATALOG_CACHE_PATH";

/// Compile-time bundled single source of truth (`catalog/demos.json`).
pub const BUNDLED_DEMOS_JSON: &str = include_str!("../catalog/demos.json");

/// Errors produced while validating, caching, or fetching a demo catalog.
#[derive(Debug, Error)]
pub enum CatalogError {
    /// Remote catalog URL violated security policy or failed to parse.
    #[error("invalid catalog URL: {0}")]
    InvalidUrl(String),
    /// Catalog JSON failed deserialization.
    #[error("failed to parse catalog JSON: {0}")]
    Parse(String),
    /// Catalog content failed schema or security validation.
    #[error("invalid catalog content: {0}")]
    Validation(String),
    /// HTTP transport or status error.
    #[error("catalog HTTP request failed: {0}")]
    Http(String),
    /// Filesystem I/O error.
    #[error("catalog cache I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

/// Static JSON manifest schema v1 (`catalog/demos.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoCatalog {
    /// Manifest schema version (must equal [`CATALOG_SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// RFC3339 timestamp of the last catalog update.
    #[serde(default)]
    pub updated_at: String,
    /// Ordered list of published demo entries.
    pub games: Vec<CatalogGameEntry>,
}

/// Single demo entry inside `catalog/demos.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogGameEntry {
    /// Stable application identifier (e.g. `dev.unbound.vampire-survivor`).
    pub id: String,
    /// User-facing display name.
    pub name: String,
    /// Optional Simplified Chinese display name.
    #[serde(default)]
    pub name_zh: Option<String>,
    /// Optional description shown on the detail page.
    #[serde(default)]
    pub description: String,
    /// Optional Simplified Chinese description shown on the detail page.
    #[serde(default)]
    pub description_zh: Option<String>,
    /// Relative executable path inside the isolated demo install directory.
    pub executable: String,
    /// Optional relative working directory inside the isolated demo install directory.
    #[serde(default)]
    pub working_dir: Option<String>,
    /// GitHub repository in strict `owner/repo` format.
    pub github_repo: String,
    /// Release channel (`stable` / `preview`, default `stable`).
    #[serde(default = "default_channel")]
    pub channel: String,
    /// Target platform identifier (default `windows-x64`).
    #[serde(default = "default_target_platform")]
    pub target_platform: String,
    /// Whether to auto-launch when up to date (default `false` for Hub catalog demos).
    #[serde(default)]
    pub auto_launch_when_up_to_date: bool,
    /// Whether update checks are enabled for this demo (default `true`).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Fallback version when receipt is missing (default `0.0.0`).
    #[serde(default = "default_fallback_version")]
    pub fallback_version: String,
    /// Fast update check timeout in milliseconds.
    #[serde(default = "default_fast_check_timeout_ms")]
    pub fast_check_timeout_ms: u64,
    /// Optional fixed command-line arguments forwarded to the demo executable.
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional Ed25519 public key (64 hex chars) for manifest signature verification.
    #[serde(default)]
    pub ed25519_public_key_hex: Option<String>,
    /// Optional category label for forward-compatible grouping.
    #[serde(default)]
    pub category: Option<String>,
    /// Optional tags for forward-compatible filtering.
    #[serde(default)]
    pub tags: Vec<String>,
}

impl CatalogGameEntry {
    /// Converts a validated catalog entry into a [`GameEntryConfig`].
    ///
    /// Remote catalog entries intentionally cannot override `install_dir`,
    /// `manifest_url_override`, or `asset_base_url` so every demo stays isolated
    /// under `%LOCALAPPDATA%\Unbound\EngineHub\Demos\<sanitized_id>`.
    #[must_use]
    pub fn to_game_entry_config(&self) -> GameEntryConfig {
        GameEntryConfig {
            id: self.id.trim().to_owned(),
            name: self.name.trim().to_owned(),
            name_zh: self
                .name_zh
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            description: self.description.clone(),
            description_zh: self
                .description_zh
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            executable: self.executable.trim().to_owned(),
            working_dir: self
                .working_dir
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            install_dir: None,
            fallback_version: if self.fallback_version.trim().is_empty() {
                default_fallback_version()
            } else {
                self.fallback_version.trim().to_owned()
            },
            args: self.args.clone(),
            update: GameUpdateSection {
                enabled: self.enabled,
                github_repo: Some(self.github_repo.trim().to_owned()),
                channel: if self.channel.trim().is_empty() {
                    default_channel()
                } else {
                    self.channel.trim().to_owned()
                },
                target_platform: if self.target_platform.trim().is_empty() {
                    default_target_platform()
                } else {
                    self.target_platform.trim().to_owned()
                },
                manifest_url_override: None,
                asset_base_url: None,
                ed25519_public_key_hex: self
                    .ed25519_public_key_hex
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                fast_check_timeout_ms: self.fast_check_timeout_ms.max(200),
                auto_launch_when_up_to_date: self.auto_launch_when_up_to_date,
            },
        }
    }
}

/// On-disk atomic cache wrapper persisted at `catalog-cache.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogCacheFile {
    /// Cache file schema version.
    pub schema_version: u32,
    /// Remote URL this cached catalog was fetched from.
    pub source_url: String,
    /// Last HTTP `ETag` header returned by the remote server.
    #[serde(default)]
    pub etag: Option<String>,
    /// Unix timestamp (seconds) when this cache entry was saved.
    pub fetched_at_unix_secs: u64,
    /// Validated demo catalog snapshot.
    pub catalog: DemoCatalog,
}

/// Outcome of a conditional HTTP catalog fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogFetchOutcome {
    /// Remote returned `200 OK` with a new validated catalog.
    Updated {
        catalog: DemoCatalog,
        etag: Option<String>,
    },
    /// Remote returned `304 Not Modified`; existing cached catalog remains current.
    NotModified { catalog: DemoCatalog },
}

/// Which fallback layer produced the active catalog snapshot.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum CatalogLayer {
    /// Freshly fetched from remote HTTP endpoint.
    Remote,
    /// Loaded from local disk `catalog-cache.json`.
    Cache,
    /// Fallback to compile-time bundled `catalog/demos.json`.
    Bundled,
}

/// Catalog snapshot tagged with its originating layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCatalog {
    pub layer: CatalogLayer,
    pub catalog: DemoCatalog,
}

const fn default_true() -> bool {
    true
}

const fn default_fast_check_timeout_ms() -> u64 {
    DEFAULT_FAST_CHECK_TIMEOUT_MS
}

fn default_channel() -> String {
    String::from("stable")
}

fn default_target_platform() -> String {
    String::from("windows-x64")
}

fn default_fallback_version() -> String {
    String::from("0.0.0")
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Parses and returns the compile-time bundled `catalog/demos.json`.
#[must_use]
pub fn bundled_catalog() -> DemoCatalog {
    parse_and_validate_catalog(BUNDLED_DEMOS_JSON)
        .expect("bundled catalog/demos.json must be valid schema v1 JSON")
}

/// Converts the compile-time bundled catalog into [`GameEntryConfig`] items.
#[must_use]
pub fn bundled_game_entries() -> Vec<GameEntryConfig> {
    bundled_catalog()
        .games
        .iter()
        .map(CatalogGameEntry::to_game_entry_config)
        .collect()
}

/// Returns the default on-disk cache path (`catalog-cache.json` beside `settings.json`),
/// honoring `UNBOUND_HUB_CATALOG_CACHE_PATH` when set.
#[must_use]
pub fn default_catalog_cache_path() -> PathBuf {
    if let Some(custom) = std::env::var_os(ENV_CATALOG_CACHE_PATH)
        && !custom.is_empty()
    {
        return PathBuf::from(custom);
    }
    default_launcher_data_dir().join(CATALOG_CACHE_FILENAME)
}

/// Applies optional environment variable overrides on top of `[catalog]` config.
#[must_use]
pub fn effective_catalog_settings(section: &CatalogSection) -> CatalogSection {
    let mut out = section.clone();
    if let Ok(raw) = std::env::var(ENV_CATALOG_ENABLED) {
        match raw.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "no" | "off" => out.enabled = false,
            "1" | "true" | "yes" | "on" => out.enabled = true,
            _ => {}
        }
    }
    if let Ok(url) = std::env::var(ENV_CATALOG_URL) {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            out.url = trimmed.to_owned();
        }
    }
    if let Ok(timeout_raw) = std::env::var(ENV_CATALOG_TIMEOUT_MS)
        && let Ok(parsed) = timeout_raw.trim().parse::<u64>()
        && parsed > 0
    {
        out.timeout_ms = parsed;
    }
    out
}

/// Extracts `(scheme, host)` from a validated HTTP(S) URL without pulling in `reqwest::Url`.
fn split_url_scheme_and_host(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    if rest.is_empty() || rest.chars().any(char::is_whitespace) || rest.contains('\0') {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    if host_port.is_empty() {
        return None;
    }
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        let end = bracketed.find(']')?;
        &host_port[..=end + 1]
    } else {
        host_port.split(':').next()?
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme, host))
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

fn is_loopback_catalog_url(url: &str) -> bool {
    split_url_scheme_and_host(url).is_some_and(|(_, host)| is_loopback_host(host))
}

/// Validates a remote catalog URL.
///
/// Only `https://` URLs are allowed by default. Plaintext `http://` is strictly
/// permitted only for loopback hosts (`127.0.0.1`, `localhost`, `[::1]`) used in
/// local testing.
pub fn validate_catalog_url(raw: &str) -> Result<String, CatalogError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CatalogError::InvalidUrl(
            "catalog URL cannot be empty".to_owned(),
        ));
    }
    let (scheme, host) = split_url_scheme_and_host(trimmed).ok_or_else(|| {
        CatalogError::InvalidUrl(format!(
            "malformed URL `{trimmed}` (missing scheme or host)"
        ))
    })?;
    match scheme {
        "https" => Ok(trimmed.to_owned()),
        "http" if is_loopback_host(host) => Ok(trimmed.to_owned()),
        other => Err(CatalogError::InvalidUrl(format!(
            "unsupported or insecure catalog URL scheme `{other}` for host `{host}` (HTTPS required)"
        ))),
    }
}

/// Validates that `github_repo` strictly matches `owner/repo` safe GitHub characters.
pub fn validate_github_repo(raw: &str) -> Result<(), CatalogError> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split('/');
    let Some(owner) = parts.next() else {
        return Err(CatalogError::Validation(
            "`github_repo` cannot be empty".to_owned(),
        ));
    };
    let Some(repo) = parts.next() else {
        return Err(CatalogError::Validation(format!(
            "`github_repo` must be in `owner/repo` format: `{trimmed}`"
        )));
    };
    if parts.next().is_some() {
        return Err(CatalogError::Validation(format!(
            "`github_repo` must contain exactly one `/`: `{trimmed}`"
        )));
    }
    if owner.is_empty()
        || owner.len() > 39
        || owner.starts_with('-')
        || owner.ends_with('-')
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(CatalogError::Validation(format!(
            "`github_repo` has invalid owner segment: `{trimmed}`"
        )));
    }
    if repo.is_empty()
        || repo.len() > 100
        || repo == "."
        || repo == ".."
        || !repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(CatalogError::Validation(format!(
            "`github_repo` has invalid repository segment: `{trimmed}`"
        )));
    }
    Ok(())
}

/// Cross-platform strict relative path validator for `executable` and `working_dir`.
///
/// Rejects empty paths, NUL bytes, leading slashes/backslashes, Windows drive
/// prefixes (`C:` even when running on Linux), and any `..` traversal component.
pub fn validate_safe_relative_path(field: &str, raw: &str) -> Result<(), CatalogError> {
    if raw.contains('\0') {
        return Err(CatalogError::Validation(format!(
            "`{field}` contains NUL byte"
        )));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CatalogError::Validation(format!(
            "`{field}` cannot be empty"
        )));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(CatalogError::Validation(format!(
            "`{field}` must be a relative path, not absolute: `{trimmed}`"
        )));
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(CatalogError::Validation(format!(
            "`{field}` must not contain a drive prefix: `{trimmed}`"
        )));
    }
    if trimmed.contains(':') {
        return Err(CatalogError::Validation(format!(
            "`{field}` contains illegal `:` character: `{trimmed}`"
        )));
    }
    for segment in trimmed.split(['/', '\\']) {
        if segment.is_empty() || segment == ".." {
            return Err(CatalogError::Validation(format!(
                "`{field}` contains illegal path segment: `{trimmed}`"
            )));
        }
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err(CatalogError::Validation(format!(
            "`{field}` must be a relative path, not absolute: `{trimmed}`"
        )));
    }
    for comp in path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(CatalogError::Validation(format!(
                "`{field}` contains illegal path component: `{trimmed}`"
            )));
        }
    }
    Ok(())
}

/// Validates a parsed [`DemoCatalog`] against schema and security invariants.
pub fn validate_catalog(catalog: &DemoCatalog) -> Result<(), CatalogError> {
    if catalog.schema_version != CATALOG_SCHEMA_VERSION {
        return Err(CatalogError::Validation(format!(
            "unsupported catalog schema_version: {} (expected {})",
            catalog.schema_version, CATALOG_SCHEMA_VERSION
        )));
    }
    if catalog.games.is_empty() {
        return Err(CatalogError::Validation(
            "catalog `games` array cannot be empty".to_owned(),
        ));
    }
    let mut seen_ids = HashSet::with_capacity(catalog.games.len());
    for (idx, game) in catalog.games.iter().enumerate() {
        let id = game.id.trim();
        if id.is_empty() || id.contains('\0') || id.contains('/') || id.contains('\\') {
            return Err(CatalogError::Validation(format!(
                "`games[{idx}].id` is empty or contains illegal characters"
            )));
        }
        if !seen_ids.insert(id.to_owned()) {
            return Err(CatalogError::Validation(format!(
                "duplicate game id in catalog: `{id}`"
            )));
        }
        if game.name.trim().is_empty() {
            return Err(CatalogError::Validation(format!(
                "`games[{idx}].name` cannot be empty"
            )));
        }
        validate_github_repo(&game.github_repo)?;
        validate_safe_relative_path(&format!("games[{idx}].executable"), &game.executable)?;
        if let Some(ref wd) = game.working_dir
            && !wd.trim().is_empty()
        {
            validate_safe_relative_path(&format!("games[{idx}].working_dir"), wd)?;
        }
    }
    Ok(())
}

/// Parses raw JSON text and validates it as a [`DemoCatalog`].
pub fn parse_and_validate_catalog(raw_json: &str) -> Result<DemoCatalog, CatalogError> {
    let catalog: DemoCatalog =
        serde_json::from_str(raw_json).map_err(|err| CatalogError::Parse(err.to_string()))?;
    validate_catalog(&catalog)?;
    Ok(catalog)
}

/// Reads and validates the on-disk `catalog-cache.json`, returning `None` if missing or invalid.
#[must_use]
pub fn read_catalog_cache(path: &Path) -> Option<CatalogCacheFile> {
    let raw = fs::read_to_string(path).ok()?;
    let cache: CatalogCacheFile = serde_json::from_str(&raw).ok()?;
    if cache.schema_version != CATALOG_CACHE_SCHEMA_VERSION {
        return None;
    }
    validate_catalog(&cache.catalog).ok()?;
    Some(cache)
}

/// Writes `catalog-cache.json` atomically via sibling temporary file + rename.
pub fn write_catalog_cache_atomic(
    path: &Path,
    cache: &CatalogCacheFile,
) -> Result<(), CatalogError> {
    validate_catalog(&cache.catalog)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let payload =
        serde_json::to_string_pretty(cache).map_err(|err| CatalogError::Parse(err.to_string()))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(CATALOG_CACHE_FILENAME);
    let tmp_path = path.with_file_name(format!("{file_name}.tmp.{}.{nonce}", std::process::id()));
    fs::write(&tmp_path, payload)?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CatalogError::Io(err));
    }
    Ok(())
}

/// Loads the instant-startup catalog from disk cache, falling back to the bundled manifest.
#[must_use]
pub fn load_initial_catalog(cache_path: &Path) -> ResolvedCatalog {
    if let Some(cached) = read_catalog_cache(cache_path) {
        return ResolvedCatalog {
            layer: CatalogLayer::Cache,
            catalog: cached.catalog,
        };
    }
    ResolvedCatalog {
        layer: CatalogLayer::Bundled,
        catalog: bundled_catalog(),
    }
}

/// Persists a freshly fetched catalog payload and compares it against the existing cache.
fn finish_catalog_fetch(
    source_url: String,
    body: &str,
    cache_path: &Path,
) -> Result<CatalogFetchOutcome, CatalogError> {
    if body.len() as u64 > MAX_CATALOG_RESPONSE_BYTES {
        return Err(CatalogError::Validation(format!(
            "catalog response exceeded maximum allowed size ({MAX_CATALOG_RESPONSE_BYTES} bytes)"
        )));
    }
    let catalog = parse_and_validate_catalog(body)?;
    if let Some(existing) = read_catalog_cache(cache_path)
        && existing.source_url == source_url
        && existing.catalog == catalog
    {
        return Ok(CatalogFetchOutcome::NotModified { catalog });
    }
    let cache_file = CatalogCacheFile {
        schema_version: CATALOG_CACHE_SCHEMA_VERSION,
        source_url,
        etag: None,
        fetched_at_unix_secs: current_unix_secs(),
        catalog: catalog.clone(),
    };
    let _ = write_catalog_cache_atomic(cache_path, &cache_file);
    Ok(CatalogFetchOutcome::Updated {
        catalog,
        etag: None,
    })
}

/// Fetches the remote catalog through `unbound-ui`'s unified network & download client
/// (`UnifiedDownloadClient`), automatically inheriting proxy, bypass list, timeout, and
/// mirror pool settings from Settings -> Network & Proxy.
#[cfg(feature = "gui")]
pub fn fetch_remote_catalog_with_client(
    client: &unbound_ui::updater::UnifiedDownloadClient,
    url: &str,
    cache_path: &Path,
) -> Result<CatalogFetchOutcome, CatalogError> {
    let validated_url = validate_catalog_url(url)?;
    let allow_mirror = !is_loopback_catalog_url(&validated_url);
    let body = client
        .fetch_text(&validated_url, allow_mirror)
        .map_err(|err| CatalogError::Http(err.to_string()))?;
    finish_catalog_fetch(validated_url, &body, cache_path)
}

/// Attempts a remote catalog refresh via `UnifiedDownloadClient` and silently degrades to
/// `cache -> bundled` on any error.
#[cfg(feature = "gui")]
#[must_use]
pub fn refresh_catalog_with_client(
    client: &unbound_ui::updater::UnifiedDownloadClient,
    settings: &CatalogSection,
    cache_path: &Path,
) -> ResolvedCatalog {
    let effective = effective_catalog_settings(settings);
    if effective.enabled {
        match fetch_remote_catalog_with_client(client, &effective.url, cache_path) {
            Ok(CatalogFetchOutcome::Updated { catalog, .. }) => {
                return ResolvedCatalog {
                    layer: CatalogLayer::Remote,
                    catalog,
                };
            }
            Ok(CatalogFetchOutcome::NotModified { catalog }) => {
                return ResolvedCatalog {
                    layer: CatalogLayer::Cache,
                    catalog,
                };
            }
            Err(_) => {}
        }
    }
    load_initial_catalog(cache_path)
}

/// Fetches the remote catalog via `unbound-updater`'s unified [`MirrorHttpClient`] and
/// updates the local atomic cache.
pub fn fetch_remote_catalog(
    url: &str,
    timeout: Duration,
    cache_path: &Path,
) -> Result<CatalogFetchOutcome, CatalogError> {
    let validated_url = validate_catalog_url(url)?;
    let allow_mirror = !is_loopback_catalog_url(&validated_url);
    let mut profile = SharedNetworkProfile::default();
    profile.proxy.timeout_secs = timeout.as_secs().clamp(1, 300);
    let user_agent = format!("unbound-engine-hub/{}", env!("CARGO_PKG_VERSION"));
    let client = MirrorHttpClient::new(profile, user_agent)
        .map_err(|err| CatalogError::Http(format!("failed to build HTTP client: {err}")))?
        .with_race_cache(shared_mirror_race_cache());
    let options = if allow_mirror {
        MirrorRequestOptions::public_read_only()
    } else {
        MirrorRequestOptions::default()
    };
    let resp = client
        .get_bytes(&validated_url, &options, None)
        .map_err(|err| CatalogError::Http(err.to_string()))?;
    if resp.bytes.len() as u64 > MAX_CATALOG_RESPONSE_BYTES {
        return Err(CatalogError::Validation(format!(
            "catalog response exceeded maximum allowed size ({MAX_CATALOG_RESPONSE_BYTES} bytes)"
        )));
    }
    let body = String::from_utf8(resp.bytes)
        .map_err(|err| CatalogError::Http(format!("catalog response is not valid UTF-8: {err}")))?;
    finish_catalog_fetch(validated_url, &body, cache_path)
}

/// Attempts a remote catalog refresh and silently degrades to `cache -> bundled` on any error.
#[must_use]
pub fn refresh_catalog_with_fallback(
    settings: &CatalogSection,
    cache_path: &Path,
) -> ResolvedCatalog {
    let effective = effective_catalog_settings(settings);
    if effective.enabled {
        let timeout = Duration::from_millis(effective.timeout_ms.max(200));
        match fetch_remote_catalog(&effective.url, timeout, cache_path) {
            Ok(CatalogFetchOutcome::Updated { catalog, .. }) => {
                return ResolvedCatalog {
                    layer: CatalogLayer::Remote,
                    catalog,
                };
            }
            Ok(CatalogFetchOutcome::NotModified { catalog }) => {
                return ResolvedCatalog {
                    layer: CatalogLayer::Cache,
                    catalog,
                };
            }
            Err(_) => {}
        }
    }
    load_initial_catalog(cache_path)
}

/// Merges demo entries according to the 4-layer priority:
/// 1. Explicit local `launcher.toml` `[[games]]` entries (same `id` overrides catalog; extra local entries preserved)
/// 2. Fresh remote `catalog/demos.json`
/// 3. Local disk `catalog-cache.json`
/// 4. Compile-time bundled `catalog/demos.json`
#[must_use]
pub fn merge_catalog_games(
    local_overrides: &[GameEntryConfig],
    remote: Option<&DemoCatalog>,
    cache: Option<&DemoCatalog>,
    bundled: &DemoCatalog,
) -> Vec<GameEntryConfig> {
    let base_catalog = remote.or(cache).unwrap_or(bundled);
    let local_by_id: HashMap<&str, &GameEntryConfig> = local_overrides
        .iter()
        .map(|entry| (entry.id.trim(), entry))
        .collect();

    let mut merged = Vec::with_capacity(base_catalog.games.len() + local_overrides.len());
    let mut seen_ids = HashSet::with_capacity(base_catalog.games.len() + local_overrides.len());

    for entry in &base_catalog.games {
        let id = entry.id.trim();
        if !seen_ids.insert(id.to_owned()) {
            continue;
        }
        if let Some(local) = local_by_id.get(id) {
            merged.push((*local).clone());
        } else {
            merged.push(entry.to_game_entry_config());
        }
    }

    for local in local_overrides {
        let id = local.id.trim();
        if seen_ids.insert(id.to_owned()) {
            merged.push(local.clone());
        }
    }

    merged
}

/// Resolves the active [`ResolvedGameConfig`] list by combining a [`LauncherConfig`]
/// with a [`DemoCatalog`] snapshot.
///
/// Legacy single-game `[app]` configurations loaded from `launcher.toml` remain
/// untouched so portable single-game packages preserve 100% backward compatibility.
#[must_use]
pub fn resolve_merged_games(
    config: &LauncherConfig,
    launcher_dir: &Path,
    catalog: &DemoCatalog,
) -> Vec<ResolvedGameConfig> {
    if config.is_legacy_single_app() {
        return config.resolve_games(launcher_dir);
    }
    let local_overrides: &[GameEntryConfig] = if config.has_explicit_local_games() {
        &config.games
    } else {
        &[]
    };
    let bundled = bundled_catalog();
    let merged = merge_catalog_games(local_overrides, Some(catalog), None, &bundled);
    merged
        .iter()
        .map(|entry| config.resolve_game_entry(launcher_dir, entry))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    use crate::config::{DEFAULT_DIORAMA_GAME_ID, DEFAULT_GAME_ID, sanitize_app_id};

    struct MockResponse {
        status_line: String,
        headers: Vec<(String, String)>,
        body: String,
    }

    fn spawn_mock_http_server<F>(
        handler: F,
        max_requests: usize,
    ) -> (String, std::thread::JoinHandle<()>)
    where
        F: Fn(&HashMap<String, String>, usize) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local mock HTTP listener");
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/catalog/demos.json");
        let handler = Arc::new(handler);

        let handle = std::thread::spawn(move || {
            for seq in 0..max_requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut headers = HashMap::new();
                let mut first_line = String::new();
                let _ = reader.read_line(&mut first_line);
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = trimmed.split_once(':') {
                                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                            }
                        }
                    }
                }
                let resp = handler(&headers, seq);
                let mut raw = format!("{}\r\n", resp.status_line);
                for (k, v) in &resp.headers {
                    raw.push_str(&format!("{k}: {v}\r\n"));
                }
                raw.push_str(&format!(
                    "Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp.body.len(),
                    resp.body
                ));
                let _ = stream.write_all(raw.as_bytes());
                let _ = stream.flush();
            }
        });

        (url, handle)
    }

    fn sample_three_demo_catalog_json() -> String {
        serde_json::json!({
            "schema_version": 1,
            "updated_at": "2026-12-25T12:00:00Z",
            "games": [
                {
                    "id": DEFAULT_GAME_ID,
                    "name": "Vampire Survivor Demo",
                    "description": "Updated survivor description from remote catalog.",
                    "executable": "survivor-demo.exe",
                    "github_repo": "unbound-ui/unbound-engine-demo-vampire-survivor",
                    "channel": "stable",
                    "target_platform": "windows-x64",
                    "auto_launch_when_up_to_date": false
                },
                {
                    "id": DEFAULT_DIORAMA_GAME_ID,
                    "name": "3D Diorama Puzzle Demo",
                    "description": "3D puzzle showcase.",
                    "executable": "diorama-demo.exe",
                    "github_repo": "unbound-ui/unbound-engine-demo-diorama",
                    "channel": "stable",
                    "target_platform": "windows-x64",
                    "auto_launch_when_up_to_date": false
                },
                {
                    "id": "dev.unbound.racing-demo",
                    "name": "Arcade Racing Demo",
                    "description": "Brand new remote-discovered 3D racing demo.",
                    "executable": "racing-demo.exe",
                    "github_repo": "unbound-ui/unbound-engine-demo-racing",
                    "channel": "stable",
                    "target_platform": "windows-x64",
                    "auto_launch_when_up_to_date": false,
                    "category": "racing",
                    "tags": ["3d", "arcade"]
                }
            ]
        })
        .to_string()
    }

    #[test]
    fn bundled_catalog_is_single_source_of_truth_with_default_standalone() {
        let bundled = bundled_catalog();
        assert_eq!(bundled.schema_version, CATALOG_SCHEMA_VERSION);
        assert_eq!(bundled.games.len(), 2);

        let standalone = LauncherConfig::default_standalone();
        assert_eq!(standalone.games.len(), bundled.games.len());
        for (cfg_game, cat_game) in standalone.games.iter().zip(&bundled.games) {
            assert_eq!(cfg_game.id, cat_game.id);
            assert_eq!(cfg_game.name, cat_game.name);
            assert_eq!(cfg_game.description, cat_game.description);
            assert_eq!(cfg_game.executable, cat_game.executable);
            assert_eq!(
                cfg_game.update.github_repo.as_deref(),
                Some(cat_game.github_repo.as_str())
            );
            assert_eq!(cfg_game.update.channel, cat_game.channel);
            assert_eq!(cfg_game.update.target_platform, cat_game.target_platform);
            assert_eq!(
                cfg_game.update.auto_launch_when_up_to_date,
                cat_game.auto_launch_when_up_to_date
            );
        }
    }

    #[test]
    fn remote_fetch_discovers_third_demo_caches_atomically_and_deduplicates_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join(CATALOG_CACHE_FILENAME);
        let body = sample_three_demo_catalog_json();

        let (url, handle) = spawn_mock_http_server(
            move |_headers, _seq| MockResponse {
                status_line: "HTTP/1.1 200 OK".to_owned(),
                headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
                body: body.clone(),
            },
            2,
        );

        let first = fetch_remote_catalog(&url, Duration::from_secs(4), &cache_path).unwrap();
        match first {
            CatalogFetchOutcome::Updated { catalog, .. } => {
                assert_eq!(catalog.games.len(), 3);
                assert_eq!(catalog.games[2].id, "dev.unbound.racing-demo");
            }
            other => panic!("expected Updated outcome, got {other:?}"),
        }

        assert!(cache_path.is_file());
        let cached = read_catalog_cache(&cache_path).expect("cache file must be readable");
        assert_eq!(cached.catalog.games.len(), 3);

        // Second identical fetch detects unchanged catalog and returns NotModified.
        let second = fetch_remote_catalog(&url, Duration::from_secs(4), &cache_path).unwrap();
        match second {
            CatalogFetchOutcome::NotModified { catalog } => {
                assert_eq!(catalog.games.len(), 3);
                assert_eq!(catalog.games[2].id, "dev.unbound.racing-demo");
            }
            other => panic!("expected NotModified outcome, got {other:?}"),
        }
        handle.join().unwrap();

        // Newly discovered 3rd demo resolves to its own isolated install directory.
        let cfg = LauncherConfig::default_standalone();
        let resolved = resolve_merged_games(&cfg, dir.path(), &cached.catalog);
        assert_eq!(resolved.len(), 3);
        assert!(
            resolved[2]
                .game_dir
                .ends_with(sanitize_app_id("dev.unbound.racing-demo"))
        );
        assert!(resolved[2].executable.ends_with("racing-demo.exe"));
    }

    #[test]
    fn degrades_gracefully_from_network_error_500_and_invalid_json_to_cache_then_bundled() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join(CATALOG_CACHE_FILENAME);

        // 1. No cache + HTTP 500 -> falls back to bundled 2 demos.
        let (url_500, h1) = spawn_mock_http_server(
            |_headers, _| MockResponse {
                status_line: "HTTP/1.1 500 Internal Server Error".to_owned(),
                headers: vec![],
                body: "internal error".to_owned(),
            },
            1,
        );
        let settings_500 = CatalogSection {
            enabled: true,
            url: url_500,
            timeout_ms: 2_000,
        };
        let res1 = refresh_catalog_with_fallback(&settings_500, &cache_path);
        h1.join().unwrap();
        assert_eq!(res1.layer, CatalogLayer::Bundled);
        assert_eq!(res1.catalog.games.len(), 2);

        // 2. Seed valid 3-demo cache on disk.
        let three_demo = parse_and_validate_catalog(&sample_three_demo_catalog_json()).unwrap();
        write_catalog_cache_atomic(
            &cache_path,
            &CatalogCacheFile {
                schema_version: CATALOG_CACHE_SCHEMA_VERSION,
                source_url: "https://example.com/demos.json".to_owned(),
                etag: Some("\"seed\"".to_owned()),
                fetched_at_unix_secs: 1,
                catalog: three_demo,
            },
        )
        .unwrap();

        // 3. Invalid JSON from remote -> degrades to cached 3 demos without corrupting cache.
        let (url_bad_json, h2) = spawn_mock_http_server(
            |_headers, _| MockResponse {
                status_line: "HTTP/1.1 200 OK".to_owned(),
                headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
                body: "{ not valid json !!!".to_owned(),
            },
            1,
        );
        let settings_bad_json = CatalogSection {
            enabled: true,
            url: url_bad_json,
            timeout_ms: 2_000,
        };
        let res2 = refresh_catalog_with_fallback(&settings_bad_json, &cache_path);
        h2.join().unwrap();
        assert_eq!(res2.layer, CatalogLayer::Cache);
        assert_eq!(res2.catalog.games.len(), 3);

        // 4. Connection refused (unbound local port) -> degrades to cached 3 demos.
        let closed_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);
        let settings_offline = CatalogSection {
            enabled: true,
            url: format!("http://127.0.0.1:{closed_port}/demos.json"),
            timeout_ms: 1_000,
        };
        let res3 = refresh_catalog_with_fallback(&settings_offline, &cache_path);
        assert_eq!(res3.layer, CatalogLayer::Cache);
        assert_eq!(res3.catalog.games.len(), 3);
    }

    #[test]
    fn security_validation_rejects_malicious_paths_repos_duplicates_schema_and_urls() {
        // Path traversal, absolute paths, drive prefixes, and NUL bytes.
        for bad_exe in [
            "../evil.exe",
            "bin/../../evil.exe",
            "/usr/bin/evil",
            "\\Windows\\System32\\cmd.exe",
            "C:\\evil.exe",
            "C:evil.exe",
            "evil\0.exe",
            "",
        ] {
            let json = serde_json::json!({
                "schema_version": 1,
                "games": [{
                    "id": "dev.test.bad",
                    "name": "Bad",
                    "executable": bad_exe,
                    "github_repo": "unbound-ui/demo"
                }]
            })
            .to_string();
            assert!(
                parse_and_validate_catalog(&json).is_err(),
                "executable `{bad_exe}` must be rejected"
            );
        }

        // Invalid github_repo formats.
        for bad_repo in [
            "",
            "onlyowner",
            "owner/repo/extra",
            "-leading-dash/repo",
            "owner/repo?token=1",
            "../evil",
            "owner/..",
            "owner/repo with spaces",
        ] {
            assert!(
                validate_github_repo(bad_repo).is_err(),
                "github_repo `{bad_repo}` must be rejected"
            );
        }
        assert!(validate_github_repo("unbound-ui/unbound-engine-demo-diorama").is_ok());

        // Duplicate game IDs.
        let dup_json = serde_json::json!({
            "schema_version": 1,
            "games": [
                {
                    "id": "dev.unbound.dup",
                    "name": "One",
                    "executable": "one.exe",
                    "github_repo": "unbound-ui/one"
                },
                {
                    "id": "dev.unbound.dup",
                    "name": "Two",
                    "executable": "two.exe",
                    "github_repo": "unbound-ui/two"
                }
            ]
        })
        .to_string();
        assert!(parse_and_validate_catalog(&dup_json).is_err());

        // Unsupported schema_version.
        let bad_schema = serde_json::json!({
            "schema_version": 99,
            "games": [{
                "id": "dev.unbound.one",
                "name": "One",
                "executable": "one.exe",
                "github_repo": "unbound-ui/one"
            }]
        })
        .to_string();
        assert!(parse_and_validate_catalog(&bad_schema).is_err());

        // URL scheme policy: HTTPS allowed, localhost HTTP allowed, external HTTP / file rejected.
        assert!(validate_catalog_url(DEFAULT_CATALOG_URL).is_ok());
        assert!(validate_catalog_url("http://127.0.0.1:8080/demos.json").is_ok());
        assert!(validate_catalog_url("http://localhost:8080/demos.json").is_ok());
        assert!(validate_catalog_url("http://example.com/demos.json").is_err());
        assert!(validate_catalog_url("http://localhost.evil.com/demos.json").is_err());
        assert!(validate_catalog_url("file:///etc/passwd").is_err());
        assert!(validate_catalog_url("ftp://example.com/demos.json").is_err());
    }

    #[test]
    fn local_launcher_toml_overrides_remote_same_id_and_preserves_custom_entries() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("launcher.toml");
        fs::write(
            &cfg_path,
            r#"
schema_version = 1

[[games]]
id = "dev.unbound.vampire-survivor"
name = "My Local Survivor Override"
description = "Local override wins over remote catalog."
executable = "local-survivor.exe"

[games.update]
github_repo = "my-fork/survivor"

[[games]]
id = "dev.custom.sandbox"
name = "Custom Local Sandbox"
description = "User-added local demo."
executable = "sandbox.exe"

[games.update]
github_repo = "my-fork/sandbox"
"#,
        )
        .unwrap();

        let cfg = LauncherConfig::from_file(&cfg_path).unwrap();
        assert!(cfg.has_explicit_local_games());
        assert!(!cfg.is_legacy_single_app());

        let remote = parse_and_validate_catalog(&sample_three_demo_catalog_json()).unwrap();
        let resolved = resolve_merged_games(&cfg, dir.path(), &remote);

        // 3 remote demos (1 overridden by local) + 1 extra custom local demo = 4 total.
        assert_eq!(resolved.len(), 4);
        assert_eq!(resolved[0].id, DEFAULT_GAME_ID);
        assert_eq!(resolved[0].name, "My Local Survivor Override");
        assert!(resolved[0].executable.ends_with("local-survivor.exe"));
        assert_eq!(
            resolved[0].update.github_repo.as_deref(),
            Some("my-fork/survivor")
        );

        // Remote-only 3rd demo is included.
        assert!(resolved.iter().any(|g| g.id == "dev.unbound.racing-demo"));
        // Custom local demo is preserved.
        let custom = resolved
            .iter()
            .find(|g| g.id == "dev.custom.sandbox")
            .expect("custom local entry must be preserved");
        assert_eq!(custom.name, "Custom Local Sandbox");
    }
}
