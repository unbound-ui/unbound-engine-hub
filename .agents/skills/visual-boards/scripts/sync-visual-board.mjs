#!/usr/bin/env node
/**
 * Generic live visual gallery in-place sync script (v2).
 * Supports manifest v1 & v2 (explicit N platforms, 3-tier boards/surfaces/states+flows),
 * adaptive N-platform layout (1 single image, 2-3 side-by-side table, 4+ & videos stacked),
 * hidden-anchor idempotent self-discovery & auto-creation (zero repo writeback),
 * live overwrite (optional --qa-checked), inline anomaly alerting, hub anomaly summary,
 * and single repository visual regression tracker issue sync.
 *
 * Source MUST remain 100% pure ASCII for bilingual i18n_audit compliance.
 */

import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync, statSync } from "node:fs";
import { resolve } from "node:path";

const ASSET_URL_PATTERN = "(?:https:\\/\\/github\\.com\\/user-attachments\\/assets\\/[0-9a-f-]+|https:\\/\\/github\\.com\\/[^\\s/]+\\/[^\\s/]+\\/releases\\/download\\/visual-gallery-media\\/[^\\s)'\">]+)";
const IMAGE_SOFT_LIMIT_BYTES = 300 * 1024;
const IMAGE_HARD_LIMIT_BYTES = 1024 * 1024;
const VIDEO_SOFT_LIMIT_BYTES = 1536 * 1024;
const VIDEO_AUDIO_SOFT_LIMIT_BYTES = 2048 * 1024;
const VIDEO_HARD_LIMIT_BYTES = 4 * 1024 * 1024;
const DEFAULT_MIN_AUDIO_DB = -50;
const MIN_MEDIA_BYTES = 1024;

const FULLWIDTH_COLON = "\uFF1A";
const FULLWIDTH_LPAREN = "\uFF08";
const FULLWIDTH_RPAREN = "\uFF09";
const WARNING_EMOJI = "\u26A0\uFE0F";
const HAN_RE = /[\u4E00-\u9FFF]/;

const BOARD_ANCHOR_PREFIX = "<!-- visual-board-id: ";
const HUB_ANCHOR = "<!-- visual-hub -->";
const REGRESSION_ANCHOR = "<!-- visual-regression-tracker -->";
const ANOMALY_MARKER_RE = /<!--\s*visual-anomaly:\s*([^\s>]+)\s*(?:\|\s*([^>]*?))?\s*-->/gi;

const VALID_MODES = new Set(["single-board", "hub-and-boards"]);
const VALID_STATUSES = new Set(["ok", "anomaly"]);
const VALID_CARRIERS = new Set(["discussion", "issue"]);
const DEFAULT_DISCUSSION_CATEGORY = "Visual Boards";

function printUsage() {
  console.log(
    [
      "Usage: node sync-visual-board.mjs [options]",
      "",
      "Options:",
      "  --check-file <path>                 Preflight local WebP/MP4 media (repeatable)",
      "  --require-audio                     Require non-silent AAC audio track on MP4 --check-file inputs",
      "  --min-audio-db <dB>                 Minimum peak volume dB for --require-audio (default: -50)",
      "  --repo <owner/repo>                 Target GitHub repo (auto-inferred if omitted)",
      "  --manifest <path>                   Visual manifest path (default: .github/visual-manifest.toml)",
      "  --board <id>                        Board ID from [[visual_boards]] (or 'default' in single-board mode)",
      "  --carrier <discussion|issue>        Board carrier (default: manifest [visual_status].carrier or 'discussion')",
      "  --discussion <number>               Explicit GitHub Discussion number override",
      "  --discussion-category <name>        Preferred Discussion category name (default: 'Visual Boards', fallback: 'Show and tell'/'General')",
      "  --issue <number>                    Explicit GitHub issue number override (implies --carrier issue)",
      "  --migrate-issues-to-discussions     Migrate open visual-board issues to Discussions, close old issues, and sync regression tracker",
      "  --platforms <P1,P2,...>             Explicit platform labels (1+; default from manifest or Windows,Linux)",
      "  --lang <zh|en>                      Output punctuation language (auto-detected if omitted)",
      "  --live                              Enable live overwrite mode (default; does not require --qa-checked)",
      "  --qa-checked                        Confirm PR-level visual QA gates passed (backward compatible)",
      "  --status <ok|anomaly>               Status for items in this update (default: ok)",
      "  --anomaly-reason <text>             Human-readable reason when --status anomaly",
      "  --sync-hub                          Refresh hub overview directory table with anomaly counts",
      "  --sync-regression-issue             Update repository single visual regression tracker issue",
      "  --ci-report <json>                  Batch-sync boards, hub, and regression tracker from CI report JSON",
      "  --scene <id>                        Scene/surface block ID for full block upsert",
      "  --title <text>                      Section heading for --scene",
      "  --image <Name|Caption|URL>          Single-platform WebP item",
      "  --image-pair <Name|Caption|L|R>     Dual-platform side-by-side WebP table",
      "  --image-multi <Name|Caption|U1|..>  N-platform adaptive WebP item (1 single, 2-3 table, 4+ stacked)",
      "  --video <Name|Caption|URL>          Single-platform MP4 bare link item",
      "  --video-pair <Name|Caption|L|R>     Dual-platform stacked MP4 bare links",
      "  --video-multi <Name|Caption|U1|..>  N-platform stacked MP4 bare links",
      "  --replace-image <Name|Caption|URL>",
      "  --replace-image-pair <Name|Caption|L|R>",
      "  --replace-image-win <Name|Caption|URL>    Alias for --replace-image-left",
      "  --replace-image-linux <Name|Caption|URL>  Alias for --replace-image-right",
      "  --replace-image-left <Name|Caption|URL>",
      "  --replace-image-right <Name|Caption|URL>",
      "  --replace-video <Name|Caption|URL>",
      "  --replace-video-pair <Name|Caption|L|R>",
      "  --dry-run                           Preview changes without editing GitHub issues",
      "  -h, --help                          Show this help message",
    ].join("\n"),
  );
}

function parsePlatforms(raw) {
  const parts = raw
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (parts.length === 0) {
    throw new Error(`Invalid --platforms value (expected at least one label): ${raw}`);
  }
  const seen = new Set();
  for (const label of parts) {
    validatePureDisplayText(label, "--platforms label");
    const key = label.toLowerCase();
    if (seen.has(key)) {
      throw new Error(`Invalid --platforms value (duplicate label '${label}'): ${raw}`);
    }
    seen.add(key);
  }
  return parts;
}

function parseArgs(argv) {
  const options = {
    repo: "",
    manifest: ".github/visual-manifest.toml",
    board: "",
    carrier: "",
    discussion: null,
    discussionCategory: "",
    issue: null,
    migrateIssuesToDiscussions: false,
    platforms: null,
    lang: "",
    scene: "",
    title: "",
    items: [],
    replaceOps: [],
    checkFiles: [],
    requireAudio: false,
    minAudioDb: DEFAULT_MIN_AUDIO_DB,
    ciReport: "",
    dryRun: false,
    qaChecked: false,
    live: true,
    status: "ok",
    anomalyReason: "",
    syncHub: false,
    syncRegressionIssue: false,
    help: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const key = argv[i];
    if (key === "--help" || key === "-h") {
      options.help = true;
      return options;
    }
    if (key === "--dry-run") {
      options.dryRun = true;
      continue;
    }
    if (key === "--qa-checked") {
      options.qaChecked = true;
      continue;
    }
    if (key === "--live") {
      options.live = true;
      continue;
    }
    if (key === "--sync-hub") {
      options.syncHub = true;
      continue;
    }
    if (key === "--require-audio") {
      options.requireAudio = true;
      continue;
    }
    if (key === "--sync-regression-issue") {
      options.syncRegressionIssue = true;
      continue;
    }
    if (key === "--migrate-issues-to-discussions") {
      options.migrateIssuesToDiscussions = true;
      continue;
    }
    const value = argv[i + 1];
    if (value === undefined || value.startsWith("--")) {
      throw new Error(`Missing value for option ${key}`);
    }
    i += 1;
    switch (key) {
      case "--repo":
        options.repo = value.trim();
        break;
      case "--manifest":
        options.manifest = value;
        break;
      case "--board":
        options.board = value.trim();
        break;
      case "--carrier": {
        const normalized = value.trim().toLowerCase();
        if (!VALID_CARRIERS.has(normalized)) {
          throw new Error(`Invalid --carrier value (expected 'discussion' or 'issue'): ${value}`);
        }
        options.carrier = normalized;
        break;
      }
      case "--discussion": {
        if (!/^\d+$/.test(value.trim()) || Number(value.trim()) <= 0) {
          throw new Error(`Invalid --discussion number: ${value}`);
        }
        options.discussion = Number(value.trim());
        break;
      }
      case "--discussion-category":
        options.discussionCategory = value.trim();
        break;
      case "--issue": {
        if (!/^\d+$/.test(value.trim()) || Number(value.trim()) <= 0) {
          throw new Error(`Invalid --issue number: ${value}`);
        }
        options.issue = Number(value.trim());
        break;
      }
      case "--platforms":
        options.platforms = parsePlatforms(value);
        break;
      case "--lang": {
        const normalized = value.trim().toLowerCase();
        if (normalized !== "zh" && normalized !== "en") {
          throw new Error(`Invalid --lang value (expected 'zh' or 'en'): ${value}`);
        }
        options.lang = normalized;
        break;
      }
      case "--status": {
        const normalized = value.trim().toLowerCase();
        if (!VALID_STATUSES.has(normalized)) {
          throw new Error(`Invalid --status value (expected 'ok' or 'anomaly'): ${value}`);
        }
        options.status = normalized;
        break;
      }
      case "--anomaly-reason":
        options.anomalyReason = value.trim();
        validatePureDisplayText(options.anomalyReason, "--anomaly-reason");
        break;
      case "--scene":
        options.scene = value.trim();
        break;
      case "--title":
        options.title = value.trim();
        break;
      case "--check-file":
        options.checkFiles.push(value);
        break;
      case "--min-audio-db": {
        const parsed = Number(value.trim());
        if (!Number.isFinite(parsed) || parsed > 0) {
          throw new Error(`Invalid --min-audio-db value (expected finite dB <= 0): ${value}`);
        }
        options.minAudioDb = parsed;
        break;
      }
      case "--ci-report":
        options.ciReport = value.trim();
        break;
      case "--image":
        options.items.push({ type: "image", raw: value });
        break;
      case "--image-pair":
        options.items.push({ type: "image-pair", raw: value });
        break;
      case "--image-multi":
        options.items.push({ type: "image-multi", raw: value });
        break;
      case "--video":
        options.items.push({ type: "video", raw: value });
        break;
      case "--video-pair":
        options.items.push({ type: "video-pair", raw: value });
        break;
      case "--video-multi":
        options.items.push({ type: "video-multi", raw: value });
        break;
      case "--replace-image":
        options.replaceOps.push({ type: "image", raw: value });
        break;
      case "--replace-image-pair":
        options.replaceOps.push({ type: "image-pair", raw: value });
        break;
      case "--replace-image-win":
      case "--replace-image-left":
        options.replaceOps.push({ type: "image-left", raw: value, flag: key });
        break;
      case "--replace-image-linux":
      case "--replace-image-right":
        options.replaceOps.push({ type: "image-right", raw: value, flag: key });
        break;
      case "--replace-video":
        options.replaceOps.push({ type: "video", raw: value });
        break;
      case "--replace-video-pair":
        options.replaceOps.push({ type: "video-pair", raw: value });
        break;
      default:
        throw new Error(`Unknown option: ${key}`);
    }
  }

  const hasReplace = options.replaceOps.length > 0;
  const hasScene = Boolean(options.scene);
  const hasSync = options.syncHub || options.syncRegressionIssue;
  const hasCiReport = Boolean(options.ciReport);
  const hasMigrate = options.migrateIssuesToDiscussions;
  const checkOnly =
    options.checkFiles.length > 0 &&
    !options.board &&
    !options.issue &&
    !options.discussion &&
    !hasReplace &&
    !hasScene &&
    !hasSync &&
    !hasCiReport &&
    !hasMigrate;
  if (checkOnly) {
    return options;
  }

  if (!hasReplace && !hasScene && !hasSync && !hasCiReport && !hasMigrate) {
    throw new Error(
      "Specify at least one --replace-*, --scene + --title, --sync-hub, --sync-regression-issue, --ci-report, --migrate-issues-to-discussions, or --check-file",
    );
  }
  if (hasScene && (!options.title || options.items.length === 0)) {
    throw new Error(
      "Scene block mode requires --title and at least one --image / --image-pair / --image-multi / --video / --video-pair / --video-multi",
    );
  }
  return options;
}

function verifyMp4AudioHealth(absPath, rawPath, minAudioDb) {
  const probe = spawnSync(
    "ffprobe",
    [
      "-v",
      "error",
      "-select_streams",
      "a",
      "-show_entries",
      "stream=codec_name",
      "-of",
      "default=noprint_wrappers=1:nokey=1",
      absPath,
    ],
    { encoding: "utf8" },
  );
  if (probe.error) {
    throw new Error(`--require-audio needs ffprobe on PATH (${probe.error.message}): ${rawPath}`);
  }
  const codecs = (probe.stdout || "")
    .split(/\r?\n/)
    .map((line) => line.trim().toLowerCase())
    .filter(Boolean);
  if (codecs.length === 0) {
    throw new Error(`MP4 is missing required audio stream (--require-audio): ${rawPath}`);
  }
  if (!codecs.includes("aac")) {
    throw new Error(`MP4 audio codec must be AAC for GitHub inline playback (found: ${codecs.join(",")}): ${rawPath}`);
  }
  const vol = spawnSync(
    "ffmpeg",
    ["-hide_banner", "-nostats", "-i", absPath, "-af", "volumedetect", "-f", "null", "-"],
    { encoding: "utf8" },
  );
  if (vol.error) {
    throw new Error(`--require-audio needs ffmpeg on PATH (${vol.error.message}): ${rawPath}`);
  }
  const match = (vol.stderr || "").match(/max_volume:\s*(-?\d+(?:\.\d+)?|-inf)\s*dB/i);
  if (!match) {
    throw new Error(`Unable to measure MP4 audio peak volume via volumedetect: ${rawPath}`);
  }
  const rawDb = match[1].toLowerCase();
  const maxDb = rawDb === "-inf" ? -Infinity : Number(rawDb);
  if (!Number.isFinite(maxDb) || maxDb < minAudioDb) {
    throw new Error(
      `MP4 audio track is silent or below threshold (max_volume=${rawDb} dB < ${minAudioDb} dB): ${rawPath}`,
    );
  }
  return maxDb;
}

function validateLocalMediaFiles(filePaths, mediaOpts = {}) {
  const requireAudio = Boolean(mediaOpts.requireAudio);
  const minAudioDb = Number.isFinite(mediaOpts.minAudioDb) ? mediaOpts.minAudioDb : DEFAULT_MIN_AUDIO_DB;
  for (const rawPath of filePaths) {
    const absPath = resolve(rawPath);
    const stat = statSync(absPath);
    const bytes = stat.size;
    if (bytes < MIN_MEDIA_BYTES) {
      throw new Error(`Media file is empty or too small (${bytes} B): ${rawPath}`);
    }
    const header = readFileSync(absPath).subarray(0, 16);
    const isPng =
      header.length >= 8 &&
      header[0] === 0x89 &&
      header[1] === 0x50 &&
      header[2] === 0x4e &&
      header[3] === 0x47;
    if (isPng) {
      throw new Error(`PNG is not allowed for visual boards; convert to WebP (q=82-85): ${rawPath}`);
    }
    const isWebm =
      header.length >= 4 &&
      header[0] === 0x1a &&
      header[1] === 0x45 &&
      header[2] === 0xdf &&
      header[3] === 0xa3;
    if (isWebm) {
      throw new Error(`WebM is not allowed for visual boards; convert to H.264 MP4: ${rawPath}`);
    }
    const gifMagic = header.length >= 6 ? header.subarray(0, 6).toString("ascii") : "";
    if (gifMagic === "GIF87a" || gifMagic === "GIF89a") {
      throw new Error(`GIF is not allowed for visual boards; convert to H.264 MP4: ${rawPath}`);
    }
    const isWebp =
      header.length >= 12 &&
      header.subarray(0, 4).toString("ascii") === "RIFF" &&
      header.subarray(8, 12).toString("ascii") === "WEBP";
    const isMp4 = header.length >= 8 && header.subarray(4, 8).toString("ascii") === "ftyp";

    if (isWebp) {
      if (bytes > IMAGE_HARD_LIMIT_BYTES) {
        throw new Error(`WebP exceeds 1 MiB hard limit (${(bytes / 1024).toFixed(1)} KB): ${rawPath}`);
      }
      if (bytes > IMAGE_SOFT_LIMIT_BYTES) {
        console.warn(`[warn] WebP exceeds 300 KB soft target (${(bytes / 1024).toFixed(1)} KB): ${rawPath}`);
      }
      console.log(`[ok] WebP ${(bytes / 1024).toFixed(1)} KB: ${rawPath}`);
      continue;
    }

    if (isMp4) {
      if (bytes > VIDEO_HARD_LIMIT_BYTES) {
        throw new Error(`MP4 exceeds 4 MiB hard limit (${(bytes / 1024 / 1024).toFixed(2)} MiB): ${rawPath}`);
      }
      const softLimit = requireAudio ? VIDEO_AUDIO_SOFT_LIMIT_BYTES : VIDEO_SOFT_LIMIT_BYTES;
      if (bytes > softLimit) {
        const softLabel = requireAudio ? "2 MiB" : "1.5 MiB";
        console.warn(`[warn] MP4 exceeds ${softLabel} soft target (${(bytes / 1024 / 1024).toFixed(2)} MiB): ${rawPath}`);
      }
      if (requireAudio) {
        const peakDb = verifyMp4AudioHealth(absPath, rawPath, minAudioDb);
        console.log(`[ok] MP4+AAC ${(bytes / 1024).toFixed(1)} KB (peak ${peakDb.toFixed(1)} dB): ${rawPath}`);
      } else {
        console.log(`[ok] MP4 ${(bytes / 1024).toFixed(1)} KB: ${rawPath}`);
      }
      continue;
    }

    throw new Error(
      `Unsupported media format (only WebP images and H.264 MP4 videos are allowed; PNG/WebM/GIF are blocked): ${rawPath}`,
    );
  }
}

function stripTomlComment(line) {
  let inDouble = false;
  let inSingle = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (ch === '"' && !inSingle && (i === 0 || line[i - 1] !== "\\")) {
      inDouble = !inDouble;
    } else if (ch === "'" && !inDouble) {
      inSingle = !inSingle;
    } else if (ch === "#" && !inDouble && !inSingle) {
      return line.slice(0, i);
    }
  }
  return line;
}

function parseTomlString(raw) {
  if (raw.length < 2) {
    return null;
  }
  if (raw.startsWith('"') && raw.endsWith('"')) {
    try {
      return JSON.parse(raw);
    } catch {
      return null;
    }
  }
  if (raw.startsWith("'") && raw.endsWith("'")) {
    const inner = raw.slice(1, -1);
    return inner.includes("'") ? null : inner;
  }
  return null;
}

function parseTomlStringArray(raw) {
  const trimmed = raw.trim();
  if (!trimmed.startsWith("[") || !trimmed.endsWith("]")) {
    return null;
  }
  const inner = trimmed.slice(1, -1).trim();
  if (!inner) {
    return [];
  }
  const items = [];
  let token = "";
  let inDouble = false;
  let inSingle = false;
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (ch === '"' && !inSingle && (i === 0 || inner[i - 1] !== "\\")) {
      inDouble = !inDouble;
      token += ch;
    } else if (ch === "'" && !inDouble) {
      inSingle = !inSingle;
      token += ch;
    } else if (ch === "," && !inDouble && !inSingle) {
      const part = token.trim();
      if (part) {
        const parsed = parseTomlString(part);
        if (parsed !== null) items.push(parsed);
      }
      token = "";
    } else {
      token += ch;
    }
  }
  const tail = token.trim();
  if (tail) {
    const parsed = parseTomlString(tail);
    if (parsed !== null) items.push(parsed);
  }
  return items;
}

function parseManifest(manifestPath) {
  const rawText = readFileSync(resolve(manifestPath), "utf8").replace(/\r\n/g, "\n");
  const lines = rawText.split("\n");
  let schemaVersion = 1;
  let platforms = [];
  const capture = {
    artifactSource: "release",
    artifactPattern: "",
    driver: "",
    coverageCheckCmd: "",
    settleTimeoutMs: 8000,
  };
  const visualStatus = {
    carrier: "discussion",
    discussionCategory: DEFAULT_DISCUSSION_CATEGORY,
    discussionNumber: null,
    issueTitle: "[Visual Status]",
    issueNumber: null,
    mode: "",
    label: "visual-board",
    regressionIssueTitle: "[Visual Regression]",
    regressionIssueNumber: null,
    regressionLabel: "visual-regression",
  };
  const boards = new Map();
  const surfaces = [];

  let currentSection = "";
  let currentBoard = null;
  let currentSurface = null;

  function flushBoard() {
    if (currentBoard && currentBoard.id) {
      boards.set(currentBoard.id, {
        id: currentBoard.id,
        name: currentBoard.name || currentBoard.id,
        discussionNumber: currentBoard.discussionNumber || null,
        issueNumber: currentBoard.issueNumber || null,
        watchPaths: currentBoard.watchPaths || [],
      });
    }
    currentBoard = null;
  }

  function flushSurface() {
    if (currentSurface && currentSurface.id) {
      surfaces.push(currentSurface);
    }
    currentSurface = null;
  }

  for (const rawLine of lines) {
    const line = stripTomlComment(rawLine).trim();
    if (!line) {
      continue;
    }
    if (line.startsWith("[[") && line.endsWith("]]")) {
      flushBoard();
      flushSurface();
      currentSection = line.slice(2, -2).trim();
      if (currentSection === "visual_boards") {
        currentBoard = {};
      } else if (currentSection === "surfaces") {
        currentSurface = { states: [], flows: [] };
      }
      continue;
    }
    if (line.startsWith("[") && line.endsWith("]")) {
      flushBoard();
      flushSurface();
      currentSection = line.slice(1, -1).trim();
      continue;
    }

    const eqIdx = line.indexOf("=");
    if (eqIdx === -1) {
      continue;
    }
    const key = line.slice(0, eqIdx).trim();
    const val = line.slice(eqIdx + 1).trim();

    if (currentSection === "") {
      if (key === "schema_version") {
        const m = val.match(/^(\d+)$/);
        if (m) schemaVersion = Number(m[1]);
      } else if (key === "platforms") {
        const arr = parseTomlStringArray(val);
        if (arr && arr.length > 0) {
          platforms = arr;
        }
      }
    } else if (currentSection === "capture") {
      if (key === "artifact_source") {
        const parsed = parseTomlString(val);
        if (parsed !== null) capture.artifactSource = parsed;
      } else if (key === "artifact_pattern") {
        const parsed = parseTomlString(val);
        if (parsed !== null) capture.artifactPattern = parsed;
      } else if (key === "driver") {
        const parsed = parseTomlString(val);
        if (parsed !== null) capture.driver = parsed;
      } else if (key === "coverage_check_cmd") {
        const parsed = parseTomlString(val);
        if (parsed !== null) capture.coverageCheckCmd = parsed;
      } else if (key === "settle_timeout_ms") {
        const m = val.match(/^(\d+)$/);
        if (m) capture.settleTimeoutMs = Number(m[1]);
      }
    } else if (currentSection === "visual_status") {
      if (key === "carrier") {
        const parsed = parseTomlString(val);
        if (parsed === null || !VALID_CARRIERS.has(parsed.toLowerCase())) {
          throw new Error(
            `Invalid [visual_status].carrier in ${manifestPath} (expected 'discussion' or 'issue'): ${val}`,
          );
        }
        visualStatus.carrier = parsed.toLowerCase();
      } else if (key === "discussion_category") {
        const parsed = parseTomlString(val);
        if (parsed) visualStatus.discussionCategory = parsed;
      } else if (key === "discussion_number") {
        const m = val.match(/^(\d+)$/);
        if (m && Number(m[1]) > 0) visualStatus.discussionNumber = Number(m[1]);
      } else if (key === "issue_title") {
        const parsed = parseTomlString(val);
        if (parsed !== null) visualStatus.issueTitle = parsed;
      } else if (key === "mode") {
        const parsed = parseTomlString(val);
        if (parsed === null || !VALID_MODES.has(parsed)) {
          throw new Error(
            `Invalid [visual_status].mode in ${manifestPath} (expected 'single-board' or 'hub-and-boards'): ${val}`,
          );
        }
        visualStatus.mode = parsed;
      } else if (key === "issue_number") {
        const m = val.match(/^(\d+)$/);
        if (m && Number(m[1]) > 0) visualStatus.issueNumber = Number(m[1]);
      } else if (key === "label") {
        const parsed = parseTomlString(val);
        if (parsed) visualStatus.label = parsed;
      } else if (key === "regression_issue_title") {
        const parsed = parseTomlString(val);
        if (parsed !== null) visualStatus.regressionIssueTitle = parsed;
      } else if (key === "regression_issue_number") {
        const m = val.match(/^(\d+)$/);
        if (m && Number(m[1]) > 0) visualStatus.regressionIssueNumber = Number(m[1]);
      } else if (key === "regression_label") {
        const parsed = parseTomlString(val);
        if (parsed) visualStatus.regressionLabel = parsed;
      }
    } else if (currentSection === "visual_boards" && currentBoard) {
      if (key === "id") {
        const parsed = parseTomlString(val);
        if (parsed) currentBoard.id = parsed;
      } else if (key === "name") {
        const parsed = parseTomlString(val);
        if (parsed) currentBoard.name = parsed;
      } else if (key === "discussion_number") {
        const m = val.match(/^(\d+)$/);
        if (m && Number(m[1]) > 0) currentBoard.discussionNumber = Number(m[1]);
      } else if (key === "issue_number") {
        const m = val.match(/^(\d+)$/);
        if (m && Number(m[1]) > 0) currentBoard.issueNumber = Number(m[1]);
      } else if (key === "watch_paths") {
        const arr = parseTomlStringArray(val);
        if (arr) currentBoard.watchPaths = arr;
      }
    } else if (currentSection === "surfaces" && currentSurface) {
      if (key === "id") {
        const parsed = parseTomlString(val);
        if (parsed) currentSurface.id = parsed;
      } else if (key === "board") {
        const parsed = parseTomlString(val);
        if (parsed) currentSurface.board = parsed;
      } else if (key === "name") {
        const parsed = parseTomlString(val);
        if (parsed) currentSurface.name = parsed;
      } else if (key === "description") {
        const parsed = parseTomlString(val);
        if (parsed) currentSurface.description = parsed;
      }
    }
  }
  flushBoard();
  flushSurface();

  const mode = visualStatus.mode || (boards.size > 0 ? "hub-and-boards" : "single-board");
  return { schemaVersion, platforms, capture, mode, visualStatus, boards, surfaces };
}

function makeBoardAnchor(boardId) {
  return `${BOARD_ANCHOR_PREFIX}${boardId} -->`;
}

function ensureBoardAnchor(body, boardId) {
  if (!boardId || boardId === "default" || boardId.startsWith("issue-")) {
    return body;
  }
  const anchor = makeBoardAnchor(boardId);
  if (body.includes(anchor)) {
    return body;
  }
  return `${anchor}\n\n${body.trimStart()}`;
}

function slugifyKey(text) {
  return text
    .toLowerCase()
    .replace(/[^a-z0-9\u4e00-\u9fff]+/gi, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48) || "item";
}

function makeAnomalyMarker(itemKey, reason) {
  const safeReason = (reason || "").replace(/-->/g, "").replace(/\|/g, "/").trim();
  return safeReason
    ? `<!-- visual-anomaly: ${itemKey} | ${safeReason} -->`
    : `<!-- visual-anomaly: ${itemKey} -->`;
}

function formatAnomalyBadge(reason, lang) {
  const fallback =
    lang === "zh"
      ? "\u68C0\u6D4B\u5230\u753B\u9762\u6216\u8FD0\u884C\u6001\u5F02\u5E38"
      : "Visual or runtime anomaly detected";
  const text = reason || fallback;
  return lang === "zh"
    ? `${WARNING_EMOJI} **\u5F02\u5E38\u544A\u8B66**${FULLWIDTH_COLON}${text}`
    : `${WARNING_EMOJI} **Anomaly**: ${text}`;
}

function parseAnomaliesFromBody(body) {
  const anomalies = [];
  const seen = new Set();
  for (const match of body.matchAll(ANOMALY_MARKER_RE)) {
    const key = match[1].trim();
    const reason = (match[2] || "").trim();
    if (!seen.has(key)) {
      seen.add(key);
      anomalies.push({ key, reason });
    }
  }
  return anomalies;
}

function stripAnomalyPrefix(body, itemKey) {
  const escaped = escapeRegExp(itemKey);
  const re = new RegExp(
    `<!--\\s*visual-anomaly:\\s*${escaped}(?:\\s*\\|[^>]*)?\\s*-->\\n(?:${WARNING_EMOJI}\\s*\\*\\*[^*]+\\*\\*(?:${FULLWIDTH_COLON}|:\\s*)[^\\n]*\\n)?`,
    "gi",
  );
  return body.replace(re, "");
}

function listLabeledIssues(repo, label) {
  try {
    const out = execFileSync(
      "gh",
      [
        "issue",
        "list",
        "-R",
        repo,
        "--label",
        label,
        "--state",
        "all",
        "--limit",
        "100",
        "--json",
        "number,title,body,url,state",
      ],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    ).trim();
    if (!out) {
      return [];
    }
    const parsed = JSON.parse(out);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function ensureLabel(repo, label, color, description) {
  try {
    execFileSync(
      "gh",
      ["label", "create", label, "-R", repo, "--color", color, "--description", description, "--force"],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    );
  } catch {
    // Non-fatal: label may already exist or token may lack label-create scope.
  }
}

function createIssueWithAnchor(repo, title, label, body) {
  ensureLabel(repo, label, "0e8a16", "Persistent visual delivery issue");
  const out = execFileSync(
    "gh",
    ["issue", "create", "-R", repo, "--title", title, "--label", label, "--body", body],
    { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
  ).trim();
  const m = out.match(/\/issues\/(\d+)/);
  if (!m) {
    throw new Error(`Unable to parse created issue number from gh output: ${out}`);
  }
  return { number: Number(m[1]), url: out, body };
}

function findIssueByAnchor(issues, anchor) {
  for (const issue of issues) {
    if (issue && typeof issue.body === "string" && issue.body.includes(anchor)) {
      return issue;
    }
  }
  return null;
}

function closeIssue(repo, issueNumber, reason = "completed") {
  execFileSync(
    "gh",
    ["issue", "close", String(issueNumber), "-R", repo, "--reason", reason],
    { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
  );
}

function reopenIssue(repo, issueNumber) {
  execFileSync(
    "gh",
    ["issue", "reopen", String(issueNumber), "-R", repo],
    { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
  );
}

function commentOnIssue(repo, issueNumber, body) {
  execFileSync(
    "gh",
    ["issue", "comment", String(issueNumber), "-R", repo, "--body", body],
    { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
  );
}

function parseRepoOwnerName(repo) {
  const parts = String(repo || "").split("/");
  if (parts.length !== 2 || !parts[0] || !parts[1]) {
    throw new Error(`Invalid GitHub repository slug (expected owner/repo): ${repo}`);
  }
  return { owner: parts[0], name: parts[1] };
}

function runGraphql(query, variables = {}) {
  const args = ["api", "graphql", "-f", `query=${query}`];
  for (const [key, val] of Object.entries(variables)) {
    if (val === undefined || val === null) continue;
    args.push("-f", `${key}=${String(val)}`);
  }
  const out = execFileSync("gh", args, {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
  const parsed = JSON.parse(out || "{}");
  if (Array.isArray(parsed.errors) && parsed.errors.length > 0) {
    throw new Error(`GitHub GraphQL error: ${parsed.errors.map((e) => e.message).join("; ")}`);
  }
  return parsed.data || {};
}

function fetchDiscussionsState(repo) {
  const { owner, name } = parseRepoOwnerName(repo);
  const query = `query($owner: String!, $name: String!, $cursor: String) {
    repository(owner: $owner, name: $name) {
      id
      hasDiscussionsEnabled
      discussionCategories(first: 25) {
        nodes { id name slug }
      }
      discussions(first: 100, after: $cursor, orderBy: { field: UPDATED_AT, direction: DESC }) {
        pageInfo { hasNextPage endCursor }
        nodes { id number title body url closed category { id name } }
      }
    }
  }`;

  let repoId = "";
  let hasDiscussionsEnabled = false;
  let categories = [];
  const discussions = [];
  let cursor = null;

  for (let page = 0; page < 5; page += 1) {
    const vars = { owner, name };
    if (cursor) vars.cursor = cursor;
    const data = runGraphql(query, vars);
    const r = data.repository;
    if (!r) {
      throw new Error(`Repository not found via GraphQL: ${repo}`);
    }
    repoId = r.id;
    hasDiscussionsEnabled = Boolean(r.hasDiscussionsEnabled);
    if (page === 0) {
      categories = (r.discussionCategories && Array.isArray(r.discussionCategories.nodes))
        ? r.discussionCategories.nodes
        : [];
    }
    const conn = r.discussions;
    if (conn && Array.isArray(conn.nodes)) {
      for (const node of conn.nodes) {
        if (node) discussions.push(node);
      }
    }
    if (!conn || !conn.pageInfo || !conn.pageInfo.hasNextPage || !conn.pageInfo.endCursor) {
      break;
    }
    cursor = conn.pageInfo.endCursor;
  }

  return { repoId, hasDiscussionsEnabled, categories, discussions };
}

function ensureDiscussionsEnabled(repo) {
  let state = fetchDiscussionsState(repo);
  if (state.hasDiscussionsEnabled) {
    return state;
  }
  try {
    execFileSync(
      "gh",
      ["api", "-X", "PATCH", `repos/${repo}`, "-F", "has_discussions=true"],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    );
  } catch (err) {
    throw new Error(
      `GitHub Discussions is disabled on ${repo} and could not be auto-enabled (enable it in Settings -> Features -> Discussions): ${err.message}`,
    );
  }
  state = fetchDiscussionsState(repo);
  if (!state.hasDiscussionsEnabled) {
    throw new Error(`GitHub Discussions is still disabled on ${repo} after PATCH; enable it in repository Settings`);
  }
  return state;
}

function pickDiscussionCategory(categories, preferredName) {
  if (!Array.isArray(categories) || categories.length === 0) {
    throw new Error("No GitHub Discussion categories found on target repository");
  }
  const wanted = [preferredName, DEFAULT_DISCUSSION_CATEGORY, "Show and tell", "General"]
    .map((s) => String(s || "").trim().toLowerCase())
    .filter(Boolean);
  for (const w of wanted) {
    const found = categories.find(
      (c) => c && (String(c.name || "").toLowerCase() === w || String(c.slug || "").toLowerCase() === w),
    );
    if (found) return found;
  }
  const nonPoll = categories.find((c) => c && String(c.name || "").toLowerCase() !== "polls");
  return nonPoll || categories[0];
}

function createDiscussionWithAnchor(repoId, categoryId, title, body) {
  const mutation = `mutation($repositoryId: ID!, $categoryId: ID!, $title: String!, $body: String!) {
    createDiscussion(input: { repositoryId: $repositoryId, categoryId: $categoryId, title: $title, body: $body }) {
      discussion { id number url title body }
    }
  }`;
  const data = runGraphql(mutation, { repositoryId: repoId, categoryId, title, body });
  const created = data.createDiscussion && data.createDiscussion.discussion;
  if (!created || !created.id) {
    throw new Error("Failed to create GitHub Discussion via GraphQL");
  }
  return created;
}

function updateDiscussionBody(discussionId, body, title) {
  const mutation = title
    ? `mutation($discussionId: ID!, $body: String!, $title: String!) {
        updateDiscussion(input: { discussionId: $discussionId, body: $body, title: $title }) {
          discussion { id number url }
        }
      }`
    : `mutation($discussionId: ID!, $body: String!) {
        updateDiscussion(input: { discussionId: $discussionId, body: $body }) {
          discussion { id number url }
        }
      }`;
  const vars = title ? { discussionId, body, title } : { discussionId, body };
  const data = runGraphql(mutation, vars);
  return (data.updateDiscussion && data.updateDiscussion.discussion) || null;
}

function findDiscussionByAnchor(discussions, anchor) {
  for (const d of discussions) {
    if (d && typeof d.body === "string" && d.body.includes(anchor)) {
      return d;
    }
  }
  return null;
}

function resolveCarrier(options, manifest) {
  if (options.carrier) return options.carrier;
  if (options.issue) return "issue";
  if (options.discussion) return "discussion";
  return (manifest && manifest.visualStatus && manifest.visualStatus.carrier) || "discussion";
}

function resolveTargetBoard(options, manifest, repo, discussionState = null) {
  const carrier = resolveCarrier(options, manifest);
  const prefix = (manifest && manifest.visualStatus.issueTitle) || "[Visual Status]";
  const preferredCategory =
    options.discussionCategory ||
    (manifest && manifest.visualStatus.discussionCategory) ||
    DEFAULT_DISCUSSION_CATEGORY;

  if (options.discussion) {
    const found =
      discussionState && Array.isArray(discussionState.discussions)
        ? discussionState.discussions.find((d) => d.number === options.discussion)
        : null;
    return {
      carrier: "discussion",
      id: options.board || `discussion-${options.discussion}`,
      name: (found && found.title) || options.board || `Discussion #${options.discussion}`,
      discussionNumber: options.discussion,
      discussionId: (found && found.id) || null,
      issueNumber: null,
      url: (found && found.url) || (repo ? `https://github.com/${repo}/discussions/${options.discussion}` : ""),
      autoCreated: false,
      existingBody: found && typeof found.body === "string" ? found.body.replace(/\r\n/g, "\n") : null,
    };
  }

  if (options.issue) {
    return {
      carrier: "issue",
      id: options.board || `issue-${options.issue}`,
      name: options.board || `Issue #${options.issue}`,
      discussionNumber: null,
      discussionId: null,
      issueNumber: options.issue,
      url: repo ? `https://github.com/${repo}/issues/${options.issue}` : "",
      autoCreated: false,
      existingBody: null,
    };
  }

  const label = (manifest && manifest.visualStatus.label) || "visual-board";

  if (options.board && options.board !== "default") {
    const board = manifest.boards.get(options.board);
    if (!board) {
      const available = Array.from(manifest.boards.keys());
      const hint = available.length > 0 ? `available: ${available.join(", ")}` : "no [[visual_boards]] entries found";
      throw new Error(`Board '${options.board}' not found in ${options.manifest} (${hint})`);
    }
    const anchor = makeBoardAnchor(board.id);

    if (carrier === "discussion") {
      if (repo) {
        const state = discussionState || (options.dryRun ? fetchDiscussionsState(repo) : ensureDiscussionsEnabled(repo));
        const byNum = board.discussionNumber
          ? state.discussions.find((d) => d.number === board.discussionNumber)
          : null;
        const found = byNum || findDiscussionByAnchor(state.discussions, anchor);
        if (found) {
          return {
            carrier: "discussion",
            id: board.id,
            name: board.name,
            discussionNumber: found.number,
            discussionId: found.id,
            issueNumber: null,
            url: found.url || `https://github.com/${repo}/discussions/${found.number}`,
            autoCreated: false,
            existingBody: (found.body || "").replace(/\r\n/g, "\n"),
          };
        }
        if (!options.dryRun) {
          const cat = pickDiscussionCategory(state.categories, preferredCategory);
          const title = `${prefix} ${board.name}`;
          const initBody = `${anchor}\n\n# ${board.name}\n`;
          const created = createDiscussionWithAnchor(state.repoId, cat.id, title, initBody);
          state.discussions.unshift(created);
          return {
            carrier: "discussion",
            id: board.id,
            name: board.name,
            discussionNumber: created.number,
            discussionId: created.id,
            issueNumber: null,
            url: created.url || `https://github.com/${repo}/discussions/${created.number}`,
            autoCreated: true,
            existingBody: initBody,
          };
        }
      }
      return {
        carrier: "discussion",
        id: board.id,
        name: board.name,
        discussionNumber: board.discussionNumber || null,
        discussionId: null,
        issueNumber: null,
        url: "",
        autoCreated: !board.discussionNumber,
        existingBody: `${anchor}\n\n# ${board.name}\n`,
      };
    }

    if (board.issueNumber) {
      return {
        carrier: "issue",
        ...board,
        discussionNumber: null,
        discussionId: null,
        url: repo ? `https://github.com/${repo}/issues/${board.issueNumber}` : "",
        autoCreated: false,
        existingBody: null,
      };
    }
    if (repo) {
      const issues = listLabeledIssues(repo, label);
      const found = findIssueByAnchor(issues, anchor);
      if (found) {
        return {
          carrier: "issue",
          id: board.id,
          name: board.name,
          discussionNumber: null,
          discussionId: null,
          issueNumber: found.number,
          url: `https://github.com/${repo}/issues/${found.number}`,
          autoCreated: false,
          existingBody: found.body.replace(/\r\n/g, "\n"),
        };
      }
      if (!options.dryRun) {
        const title = `${prefix} ${board.name}`;
        const initBody = `${anchor}\n\n# ${board.name}\n`;
        const created = createIssueWithAnchor(repo, title, label, initBody);
        return {
          carrier: "issue",
          id: board.id,
          name: board.name,
          discussionNumber: null,
          discussionId: null,
          issueNumber: created.number,
          url: created.url,
          autoCreated: true,
          existingBody: initBody,
        };
      }
    }
    return {
      carrier: "issue",
      id: board.id,
      name: board.name,
      discussionNumber: null,
      discussionId: null,
      issueNumber: null,
      url: "",
      autoCreated: true,
      existingBody: `${anchor}\n\n# ${board.name}\n`,
    };
  }

  if (manifest.mode === "hub-and-boards") {
    const available = Array.from(manifest.boards.keys()).join(", ");
    throw new Error(
      `hub-and-boards mode requires --board <id> (available: ${available || "none"}), --discussion <num>, or --issue <num>; do not post media to the hub overview`,
    );
  }

  const anchor = makeBoardAnchor("default");

  if (carrier === "discussion") {
    if (repo) {
      const state = discussionState || (options.dryRun ? fetchDiscussionsState(repo) : ensureDiscussionsEnabled(repo));
      const byNum = manifest.visualStatus.discussionNumber
        ? state.discussions.find((d) => d.number === manifest.visualStatus.discussionNumber)
        : null;
      const found = byNum || findDiscussionByAnchor(state.discussions, anchor);
      if (found) {
        return {
          carrier: "discussion",
          id: "default",
          name: prefix,
          discussionNumber: found.number,
          discussionId: found.id,
          issueNumber: null,
          url: found.url || `https://github.com/${repo}/discussions/${found.number}`,
          autoCreated: false,
          existingBody: (found.body || "").replace(/\r\n/g, "\n"),
        };
      }
      if (!options.dryRun) {
        const cat = pickDiscussionCategory(state.categories, preferredCategory);
        const initBody = `${anchor}\n\n# ${prefix}\n`;
        const created = createDiscussionWithAnchor(state.repoId, cat.id, prefix, initBody);
        state.discussions.unshift(created);
        return {
          carrier: "discussion",
          id: "default",
          name: prefix,
          discussionNumber: created.number,
          discussionId: created.id,
          issueNumber: null,
          url: created.url || `https://github.com/${repo}/discussions/${created.number}`,
          autoCreated: true,
          existingBody: initBody,
        };
      }
    }
    return {
      carrier: "discussion",
      id: "default",
      name: prefix,
      discussionNumber: manifest.visualStatus.discussionNumber || null,
      discussionId: null,
      issueNumber: null,
      url: "",
      autoCreated: !manifest.visualStatus.discussionNumber,
      existingBody: `${anchor}\n\n# ${prefix}\n`,
    };
  }

  if (manifest.visualStatus.issueNumber) {
    return {
      carrier: "issue",
      id: "default",
      name: prefix,
      discussionNumber: null,
      discussionId: null,
      issueNumber: manifest.visualStatus.issueNumber,
      url: repo ? `https://github.com/${repo}/issues/${manifest.visualStatus.issueNumber}` : "",
      autoCreated: false,
      existingBody: null,
    };
  }

  if (repo) {
    const issues = listLabeledIssues(repo, label);
    const found = findIssueByAnchor(issues, anchor);
    if (found) {
      return {
        carrier: "issue",
        id: "default",
        name: prefix,
        discussionNumber: null,
        discussionId: null,
        issueNumber: found.number,
        url: `https://github.com/${repo}/issues/${found.number}`,
        autoCreated: false,
        existingBody: found.body.replace(/\r\n/g, "\n"),
      };
    }
    if (!options.dryRun) {
      const initBody = `${anchor}\n\n# ${prefix}\n`;
      const created = createIssueWithAnchor(repo, prefix, label, initBody);
      return {
        carrier: "issue",
        id: "default",
        name: prefix,
        discussionNumber: null,
        discussionId: null,
        issueNumber: created.number,
        url: created.url,
        autoCreated: true,
        existingBody: initBody,
      };
    }
  }

  throw new Error(
    `single-board issue mode requires [visual_status].issue_number in ${options.manifest}, an existing issue with '${anchor}', or explicit --issue <num>`,
  );
}

function parseGitHubRemote(remoteUrl) {
  const trimmed = remoteUrl.trim();
  const patterns = [
    /^https?:\/\/github\.com\/([^/\s]+\/[^/\s]+?)(?:\.git)?\/?$/i,
    /^git@github\.com:([^/\s]+\/[^/\s]+?)(?:\.git)?$/i,
    /^ssh:\/\/git@github\.com\/([^/\s]+\/[^/\s]+?)(?:\.git)?\/?$/i,
  ];
  for (const re of patterns) {
    const m = trimmed.match(re);
    if (m) {
      return m[1];
    }
  }
  return "";
}

function resolveRepo(explicitRepo) {
  if (explicitRepo) {
    return explicitRepo;
  }
  try {
    const out = execFileSync("gh", ["repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
    if (/^[^/\s]+\/[^/\s]+$/.test(out)) {
      return out;
    }
  } catch {
    // Fall back to git remote origin below.
  }

  try {
    const origin = execFileSync("git", ["remote", "get-url", "origin"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
    const parsed = parseGitHubRemote(origin);
    if (parsed) {
      return parsed;
    }
  } catch {
    // Fall through to explicit error.
  }

  throw new Error(
    "Unable to infer GitHub repository via 'gh repo view' or 'git remote get-url origin'; pass --repo <owner/repo>",
  );
}

function validateAssetUrl(url) {
  if (!new RegExp(`^${ASSET_URL_PATTERN}$`, "i").test(url)) {
    throw new Error(`Invalid media URL (must be a GitHub native user-attachments URL): ${url}`);
  }
}

function validatePureDisplayText(text, fieldName) {
  if (!text) {
    return;
  }
  const rules = [
    { name: "<details> collapsible tag", re: /<\/?details\b/i },
    { name: "environment noise (Lavapipe/Xvfb/Win2025)", re: /\b(Lavapipe|Xvfb|Win2025|Windows\s*2025)\b/i },
    { name: "PR or Spec reference", re: /\b(?:PR|Spec)\s*#\d+/i },
    { name: "ISO date stamp", re: /\b20\d{2}-\d{2}-\d{2}\b/ },
  ];
  for (const rule of rules) {
    if (rule.re.test(text)) {
      throw new Error(`${fieldName} violates pure-display rule (matched ${rule.name}): ${text}`);
    }
  }
}

function validateNoDuplicateAssetUrls(body) {
  const matcher = new RegExp(ASSET_URL_PATTERN, "gi");
  const counts = new Map();
  for (const match of body.matchAll(matcher)) {
    const url = match[0].toLowerCase();
    counts.set(url, (counts.get(url) || 0) + 1);
  }
  const duplicates = [];
  for (const [url, count] of counts.entries()) {
    if (count > 1) {
      duplicates.push(`${url} (${count} times)`);
    }
  }
  if (duplicates.length > 0) {
    throw new Error(`Duplicate media URLs detected in board body: ${duplicates.join("; ")}`);
  }
}

function parseTriple(raw, flagName, allowEmptyCaption = false) {
  const parts = raw.split("|").map((s) => s.trim());
  if (parts.length !== 3 || !parts[0] || !parts[2] || (!allowEmptyCaption && !parts[1])) {
    throw new Error(`Invalid ${flagName} format (expected 'Name|Caption|URL'): ${raw}`);
  }
  validatePureDisplayText(parts[0], `${flagName} name`);
  validatePureDisplayText(parts[1], `${flagName} caption`);
  validateAssetUrl(parts[2]);
  return { name: parts[0], caption: parts[1], url: parts[2] };
}

function parseQuadPair(raw, flagName, platforms, allowEmptyCaption = false) {
  const parts = raw.split("|").map((s) => s.trim());
  const leftLabel = platforms[0] || "Windows";
  const rightLabel = platforms[1] || "Linux";
  if (parts.length !== 4 || !parts[0] || !parts[2] || !parts[3] || (!allowEmptyCaption && !parts[1])) {
    throw new Error(
      `Invalid ${flagName} format (expected 'Name|Caption|${leftLabel}_URL|${rightLabel}_URL'): ${raw}`,
    );
  }
  validatePureDisplayText(parts[0], `${flagName} name`);
  validatePureDisplayText(parts[1], `${flagName} caption`);
  validateAssetUrl(parts[2]);
  validateAssetUrl(parts[3]);
  if (parts[2].toLowerCase() === parts[3].toLowerCase()) {
    throw new Error(`${flagName} ${leftLabel} and ${rightLabel} URLs are identical: ${parts[2]}`);
  }
  return { name: parts[0], caption: parts[1], leftUrl: parts[2], rightUrl: parts[3] };
}

function parseMulti(raw, flagName, platforms, allowEmptyCaption = false) {
  const parts = raw.split("|").map((s) => s.trim());
  if (parts.length < 3 || !parts[0] || (!allowEmptyCaption && !parts[1])) {
    throw new Error(`Invalid ${flagName} format (expected 'Name|Caption|URL1[|URL2...]'): ${raw}`);
  }
  validatePureDisplayText(parts[0], `${flagName} name`);
  validatePureDisplayText(parts[1], `${flagName} caption`);
  const urls = parts.slice(2);
  const seen = new Set();
  for (const u of urls) {
    validateAssetUrl(u);
    const key = u.toLowerCase();
    if (seen.has(key)) {
      throw new Error(`${flagName} contains identical URLs across platforms: ${u}`);
    }
    seen.add(key);
  }
  const labels = urls.map((_, idx) => platforms[idx] || `Platform ${idx + 1}`);
  return { name: parts[0], caption: parts[1], urls, labels };
}

function escapeRegExp(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function detectLanguage(options, existingBody = "") {
  if (options.lang) {
    return options.lang;
  }
  if (existingBody && HAN_RE.test(existingBody)) {
    return "zh";
  }
  if (options.title && HAN_RE.test(options.title)) {
    return "zh";
  }
  for (const item of options.items) {
    if (HAN_RE.test(item.raw)) {
      return "zh";
    }
  }
  return "en";
}

function formatCaptionLine(name, caption, lang) {
  return lang === "zh" ? `**${name}**${FULLWIDTH_COLON}${caption}` : `**${name}**: ${caption}`;
}

function formatPlatformSuffix(name, platform, lang) {
  return lang === "zh"
    ? `${name}${FULLWIDTH_LPAREN}${platform}${FULLWIDTH_RPAREN}`
    : `${name} (${platform})`;
}

function renderPlatformTable(name, urls, labels) {
  const header = `| ${labels.join(" | ")} |`;
  const align = `| ${labels.map(() => ":---:").join(" | ")} |`;
  const cells = `| ${labels.map((label, i) => `![${name} - ${label}](${urls[i]})`).join(" | ")} |`;
  return [header, align, cells].join("\n");
}

function renderDualPlatformTable(name, leftUrl, rightUrl, platforms) {
  return renderPlatformTable(name, [leftUrl, rightUrl], [platforms[0] || "Windows", platforms[1] || "Linux"]);
}

function renderMultiImage(name, caption, urls, labels, lang) {
  if (urls.length === 1) {
    const label = labels.length === 1 && labels[0] ? formatPlatformSuffix(name, labels[0], lang) : name;
    return [formatCaptionLine(label, caption, lang), "", `![${label}](${urls[0]})`].join("\n");
  }
  if (urls.length <= 3) {
    return [formatCaptionLine(name, caption, lang), "", renderPlatformTable(name, urls, labels)].join("\n");
  }
  const chunks = [formatCaptionLine(name, caption, lang)];
  for (let i = 0; i < urls.length; i += 1) {
    const label = labels[i];
    chunks.push("", `**${label}**`, "", `![${name} - ${label}](${urls[i]})`);
  }
  return chunks.join("\n");
}

function renderMultiVideo(name, caption, urls, labels, lang) {
  const chunks = [];
  for (let i = 0; i < urls.length; i += 1) {
    if (i > 0) chunks.push("");
    const labelName = formatPlatformSuffix(name, labels[i], lang);
    chunks.push(formatCaptionLine(labelName, caption, lang), "", urls[i]);
  }
  return chunks.join("\n");
}

function applyStatusAnnotation(itemText, itemName, options, lang) {
  if (options.status !== "anomaly") {
    return itemText;
  }
  const key = slugifyKey(itemName);
  return `${makeAnomalyMarker(key, options.anomalyReason)}\n${formatAnomalyBadge(options.anomalyReason, lang)}\n${itemText}`;
}

function buildItemMatcher(labelPattern, bodyPattern) {
  return new RegExp(
    `(\\*\\*${labelPattern}\\*\\*(?:${FULLWIDTH_COLON}|:\\s*))([^\\n]+)(\\n\\n)${bodyPattern}`,
    "i",
  );
}

function replaceSingleItem(body, raw, isVideo, options, lang) {
  const { name, caption, url } = parseTriple(raw, isVideo ? "--replace-video" : "--replace-image", true);
  const key = slugifyKey(name);
  let next = stripAnomalyPrefix(body, key);
  const mediaPattern = isVideo ? ASSET_URL_PATTERN : `!\\[[^\\]]*\\]\\(${ASSET_URL_PATTERN}\\)`;
  const matcher = buildItemMatcher(escapeRegExp(name), `(${mediaPattern})`);

  if (!matcher.test(next)) {
    throw new Error(`Could not find ${isVideo ? "video" : "image"} item '**${name}**' in board body`);
  }

  return next.replace(matcher, (_full, prefix, oldCaption, sep) => {
    const finalCaption = caption || oldCaption;
    const finalMedia = isVideo ? url : `![${name}](${url})`;
    const rendered = `${prefix}${finalCaption}${sep}${finalMedia}`;
    return applyStatusAnnotation(rendered, name, options, lang);
  });
}

function replaceDualPlatformImage(body, raw, mode, platforms, flagName, options, lang) {
  const left = platforms[0] || "Windows";
  const right = platforms[1] || "Linux";
  const escapedLeft = escapeRegExp(left);
  const escapedRight = escapeRegExp(right);
  const cellPattern = `(?:!\\[[^\\]]*\\]\\(${ASSET_URL_PATTERN}\\)|_[^|\\n]+_)`;
  const tableHeaderPattern =
    `\\|\\s*${escapedLeft}\\s*\\|\\s*${escapedRight}\\s*\\|\\n` +
    `\\|[^\\n]+\\|\\n` +
    `\\|\\s*`;

  if (mode === "image-pair") {
    const { name, caption, leftUrl, rightUrl } = parseQuadPair(raw, "--replace-image-pair", [left, right], true);
    let next = stripAnomalyPrefix(body, slugifyKey(name));
    const tablePattern = `${tableHeaderPattern}${cellPattern}\\s*\\|\\s*${cellPattern}\\s*\\|`;
    const matcher = buildItemMatcher(escapeRegExp(name), `(${tablePattern})`);
    if (!matcher.test(next)) {
      throw new Error(`Could not find dual-platform (${left}/${right}) image table for '**${name}**'`);
    }
    return next.replace(matcher, (_full, prefix, oldCaption, sep) => {
      const finalCaption = caption || oldCaption;
      const rendered = `${prefix}${finalCaption}${sep}${renderDualPlatformTable(name, leftUrl, rightUrl, [left, right])}`;
      return applyStatusAnnotation(rendered, name, options, lang);
    });
  }

  const isLeft = mode === "image-left";
  const { name, caption, url } = parseTriple(raw, flagName || (isLeft ? "--replace-image-left" : "--replace-image-right"), true);
  let next = stripAnomalyPrefix(body, slugifyKey(name));
  const matcher = buildItemMatcher(
    escapeRegExp(name),
    `(${tableHeaderPattern})(${cellPattern})(\\s*\\|\\s*)(${cellPattern})(\\s*\\|)`,
  );
  if (!matcher.test(next)) {
    throw new Error(`Could not find dual-platform (${left}/${right}) image table for '**${name}**'`);
  }
  return next.replace(matcher, (_full, prefix, oldCaption, sep, tableHeader, oldLeft, mid, oldRight, suffix) => {
    const finalCaption = caption || oldCaption;
    const newLeft = isLeft ? `![${name} - ${left}](${url})` : oldLeft;
    const newRight = isLeft ? oldRight : `![${name} - ${right}](${url})`;
    const rendered = `${prefix}${finalCaption}${sep}${tableHeader}${newLeft}${mid}${newRight}${suffix}`;
    return applyStatusAnnotation(rendered, name, options, lang);
  });
}

function replaceSingleVideoForPlatform(body, name, platform, caption, url) {
  const escapedName = escapeRegExp(name);
  const escapedPlatform = escapeRegExp(platform);
  const suffixPattern = `(?:${FULLWIDTH_LPAREN}${escapedPlatform}${FULLWIDTH_RPAREN}|\\s*\\(${escapedPlatform}\\))`;
  const matcher = buildItemMatcher(`${escapedName}${suffixPattern}`, `(${ASSET_URL_PATTERN})`);
  if (!matcher.test(body)) {
    throw new Error(`Could not find video item for '**${name}**' (${platform}) in board body`);
  }
  return body.replace(matcher, (_full, prefix, oldCaption, sep) => {
    const finalCaption = caption || oldCaption;
    return `${prefix}${finalCaption}${sep}${url}`;
  });
}

function replaceDualPlatformVideo(body, raw, platforms, options, lang) {
  const left = platforms[0] || "Windows";
  const right = platforms[1] || "Linux";
  const { name, caption, leftUrl, rightUrl } = parseQuadPair(raw, "--replace-video-pair", [left, right], true);
  let next = stripAnomalyPrefix(body, slugifyKey(name));
  next = replaceSingleVideoForPlatform(next, name, left, caption, leftUrl);
  next = replaceSingleVideoForPlatform(next, name, right, caption, rightUrl);
  if (options.status === "anomaly") {
    const escapedName = escapeRegExp(name);
    const suffixPattern = `(?:${FULLWIDTH_LPAREN}${escapeRegExp(left)}${FULLWIDTH_RPAREN}|\\s*\\(${escapeRegExp(left)}\\))`;
    const firstHeader = new RegExp(`(\\*\\*${escapedName}${suffixPattern}\\*\\*)`, "i");
    const marker = `${makeAnomalyMarker(slugifyKey(name), options.anomalyReason)}\n${formatAnomalyBadge(options.anomalyReason, lang)}\n`;
    next = next.replace(firstHeader, `${marker}$1`);
  }
  return next;
}

function buildSceneBlock(options, platforms, lang) {
  validatePureDisplayText(options.title, "--title");
  const lines = [`<!-- SCENE_START:${options.scene} -->`, `## ${options.title}`];

  for (const item of options.items) {
    let rendered = "";
    let itemName = "";
    switch (item.type) {
      case "image": {
        const { name, caption, url } = parseTriple(item.raw, "--image", false);
        itemName = name;
        rendered = `${formatCaptionLine(name, caption, lang)}\n\n![${name}](${url})`;
        break;
      }
      case "image-pair": {
        const { name, caption, leftUrl, rightUrl } = parseQuadPair(
          item.raw,
          "--image-pair",
          platforms,
          false,
        );
        itemName = name;
        rendered = `${formatCaptionLine(name, caption, lang)}\n\n${renderDualPlatformTable(name, leftUrl, rightUrl, platforms)}`;
        break;
      }
      case "image-multi": {
        const { name, caption, urls, labels } = parseMulti(item.raw, "--image-multi", platforms, false);
        itemName = name;
        rendered = renderMultiImage(name, caption, urls, labels, lang);
        break;
      }
      case "video": {
        const { name, caption, url } = parseTriple(item.raw, "--video", false);
        itemName = name;
        rendered = `${formatCaptionLine(name, caption, lang)}\n\n${url}`;
        break;
      }
      case "video-pair": {
        const left = platforms[0] || "Windows";
        const right = platforms[1] || "Linux";
        const { name, caption, leftUrl, rightUrl } = parseQuadPair(
          item.raw,
          "--video-pair",
          [left, right],
          false,
        );
        itemName = name;
        rendered = renderMultiVideo(name, caption, [leftUrl, rightUrl], [left, right], lang);
        break;
      }
      case "video-multi": {
        const { name, caption, urls, labels } = parseMulti(item.raw, "--video-multi", platforms, false);
        itemName = name;
        rendered = renderMultiVideo(name, caption, urls, labels, lang);
        break;
      }
      default:
        throw new Error(`Unknown media item type: ${item.type}`);
    }
    lines.push("", applyStatusAnnotation(rendered, itemName, options, lang));
  }

  lines.push(`<!-- SCENE_END:${options.scene} -->`);
  return lines.join("\n");
}

function upsertSceneBlock(body, sceneId, block) {
  const startMarker = `<!-- SCENE_START:${sceneId} -->`;
  const endMarker = `<!-- SCENE_END:${sceneId} -->`;
  const startIdx = body.indexOf(startMarker);
  const endIdx = body.indexOf(endMarker);

  if (startIdx !== -1 && endIdx !== -1 && endIdx > startIdx) {
    return body.slice(0, startIdx) + block + body.slice(endIdx + endMarker.length);
  }
  return body.trimEnd() + "\n\n" + block + "\n";
}

function formatBoardUrl(repo, item, carrier) {
  if (item && typeof item.url === "string" && item.url.trim()) {
    return item.url.trim();
  }
  const num = item && (item.discussionNumber || item.number);
  if (!num) return "_pending_";
  const seg = carrier === "issue" ? "issues" : "discussions";
  return `https://github.com/${repo}/${seg}/${num}`;
}

function buildHubBody(manifest, repo, boardItems, lang, carrier = "discussion") {
  const title = manifest.visualStatus.issueTitle || "[Visual Status]";
  const lines = [HUB_ANCHOR, "", `# ${title}`, ""];
  if (lang === "zh") {
    lines.push("| \u6A21\u5757 | \u753B\u5ECA | \u5F02\u5E38\u6570 |", "| :--- | :--- | :---: |");
  } else {
    lines.push("| Module | Board | Anomalies |", "| :--- | :--- | :---: |");
  }

  let totalAnomalies = 0;
  for (const board of manifest.boards.values()) {
    const matched = boardItems.find(
      (i) =>
        (carrier === "discussion" && board.discussionNumber && i.number === board.discussionNumber) ||
        (carrier === "issue" && board.issueNumber && i.number === board.issueNumber) ||
        (typeof i.body === "string" && i.body.includes(makeBoardAnchor(board.id))),
    );
    const url = matched ? formatBoardUrl(repo, matched, carrier) : "_pending_";
    const anomalyCount = matched && typeof matched.body === "string" ? parseAnomaliesFromBody(matched.body).length : 0;
    totalAnomalies += anomalyCount;
    const badge = anomalyCount > 0 ? `${WARNING_EMOJI} ${anomalyCount}` : "0";
    lines.push(`| ${board.name} | ${url} | ${badge} |`);
  }

  lines.push("");
  if (lang === "zh") {
    lines.push(`\u603B\u8BA1\u5F02\u5E38\u6570${FULLWIDTH_COLON}${totalAnomalies}`);
  } else {
    lines.push(`Total anomalies: ${totalAnomalies}`);
  }
  return lines.join("\n") + "\n";
}

function buildRegressionReport(manifest, repo, boardItems, lang, carrier = "discussion") {
  const title = manifest.visualStatus.regressionIssueTitle || "[Visual Regression]";
  const rows = [];
  for (const item of boardItems) {
    if (!item || typeof item.body !== "string") continue;
    if (item.body.includes(HUB_ANCHOR)) continue;
    const anomalies = parseAnomaliesFromBody(item.body);
    if (anomalies.length === 0) continue;
    const url = formatBoardUrl(repo, item, carrier);
    for (const a of anomalies) {
      rows.push(`| ${item.title || `#${item.number}`} | ${url} | \`${a.key}\` | ${a.reason || "-"} |`);
    }
  }

  const lines = [REGRESSION_ANCHOR, "", `# ${title}`, ""];
  if (rows.length === 0) {
    lines.push(
      lang === "zh"
        ? "\u5F53\u524D\u65E0\u6D3B\u8DC3\u89C6\u89C9\u5F02\u5E38\u3002"
        : "No active visual anomalies detected.",
    );
    return { body: lines.join("\n") + "\n", anomalyCount: 0 };
  }

  if (lang === "zh") {
    lines.push("| \u6A21\u5757\u753B\u5ECA | \u94FE\u63A5 | \u6761\u76EE | \u5F02\u5E38\u539F\u56E0 |", "| :--- | :--- | :--- | :--- |");
  } else {
    lines.push("| Board | Link | Item | Reason |", "| :--- | :--- | :--- | :--- |");
  }
  lines.push(...rows, "");
  return { body: lines.join("\n"), anomalyCount: rows.length };
}

function syncHubBoard(options, manifest, repo, boardItems, lang, carrier, discussionState) {
  const hubBody = buildHubBody(manifest, repo, boardItems, lang, carrier);
  const preferredCategory =
    options.discussionCategory ||
    (manifest && manifest.visualStatus.discussionCategory) ||
    DEFAULT_DISCUSSION_CATEGORY;

  if (carrier === "discussion") {
    let hubDisc = null;
    if (discussionState && Array.isArray(discussionState.discussions)) {
      if (manifest.visualStatus.discussionNumber) {
        hubDisc = discussionState.discussions.find((d) => d.number === manifest.visualStatus.discussionNumber) || null;
      }
      if (!hubDisc) {
        hubDisc = findDiscussionByAnchor(discussionState.discussions, HUB_ANCHOR);
      }
    }
    if (options.dryRun) {
      console.log(`[dry-run] Hub discussion (${hubDisc ? `#${hubDisc.number}` : "new"}):`);
      console.log(hubBody);
      return hubDisc;
    }
    if (hubDisc) {
      updateDiscussionBody(hubDisc.id, hubBody);
      console.log(`Updated visual hub discussion #${hubDisc.number} in ${repo}`);
      return { ...hubDisc, body: hubBody };
    }
    const cat = pickDiscussionCategory(discussionState.categories, preferredCategory);
    const created = createDiscussionWithAnchor(
      discussionState.repoId,
      cat.id,
      manifest.visualStatus.issueTitle || "[Visual Status]",
      hubBody,
    );
    discussionState.discussions.unshift(created);
    console.log(`Created visual hub discussion #${created.number} in ${repo}`);
    return created;
  }

  let hubIssueNum = manifest.visualStatus.issueNumber;
  if (!hubIssueNum && !options.dryRun) {
    const foundHub = findIssueByAnchor(boardItems, HUB_ANCHOR);
    if (foundHub) hubIssueNum = foundHub.number;
  }
  if (options.dryRun) {
    console.log(`[dry-run] Hub overview (${hubIssueNum ? `#${hubIssueNum}` : "new"}):`);
    console.log(hubBody);
    return null;
  }
  if (hubIssueNum) {
    execFileSync("gh", ["issue", "edit", String(hubIssueNum), "-R", repo, "--body", hubBody], {
      encoding: "utf8",
    });
    console.log(`Updated visual hub #${hubIssueNum} in ${repo}`);
    return { number: hubIssueNum, body: hubBody };
  }
  const created = createIssueWithAnchor(
    repo,
    manifest.visualStatus.issueTitle || "[Visual Status]",
    manifest.visualStatus.label || "visual-board",
    hubBody,
  );
  console.log(`Created visual hub #${created.number} in ${repo}`);
  return created;
}

function syncRegressionTracker(options, manifest, repo, boardItems, lang, carrier) {
  const regLabel = manifest.visualStatus.regressionLabel || "visual-regression";
  const { body: regBody, anomalyCount } = buildRegressionReport(manifest, repo, boardItems, lang, carrier);
  let regIssueNum = manifest.visualStatus.regressionIssueNumber;
  let existingReg = null;
  if (!options.dryRun) {
    const regIssues = listLabeledIssues(repo, regLabel);
    if (regIssueNum) {
      existingReg = regIssues.find((i) => i.number === regIssueNum) || null;
    }
    if (!existingReg) {
      existingReg = findIssueByAnchor(regIssues, REGRESSION_ANCHOR);
      if (existingReg) regIssueNum = existingReg.number;
    }
  }

  if (options.dryRun) {
    const action =
      anomalyCount === 0
        ? regIssueNum
          ? `close #${regIssueNum}`
          : "skip (0 anomalies)"
        : regIssueNum
          ? `update/reopen #${regIssueNum}`
          : "create";
    console.log(`[dry-run] Regression tracker (${action}, anomalies=${anomalyCount}):`);
    console.log(regBody);
    return;
  }

  if (anomalyCount === 0) {
    if (!regIssueNum) {
      console.log(`No active visual anomalies in ${repo}; skipping regression tracker issue creation.`);
      return;
    }
    const isClosed = existingReg && String(existingReg.state || "").toUpperCase() === "CLOSED";
    execFileSync("gh", ["issue", "edit", String(regIssueNum), "-R", repo, "--body", regBody], {
      encoding: "utf8",
    });
    if (!isClosed) {
      closeIssue(repo, regIssueNum, "completed");
      console.log(`Closed visual regression tracker #${regIssueNum} in ${repo} (0 active anomalies)`);
    } else {
      console.log(`Kept visual regression tracker #${regIssueNum} closed in ${repo} (0 active anomalies)`);
    }
    return;
  }

  if (regIssueNum) {
    const isClosed = existingReg && String(existingReg.state || "").toUpperCase() === "CLOSED";
    if (isClosed) {
      reopenIssue(repo, regIssueNum);
    }
    execFileSync("gh", ["issue", "edit", String(regIssueNum), "-R", repo, "--body", regBody], {
      encoding: "utf8",
    });
    console.log(
      `${isClosed ? "Reopened and updated" : "Updated"} visual regression tracker #${regIssueNum} in ${repo} [anomalies=${anomalyCount}]`,
    );
  } else {
    const created = createIssueWithAnchor(
      repo,
      manifest.visualStatus.regressionIssueTitle || "[Visual Regression]",
      regLabel,
      regBody,
    );
    console.log(`Created visual regression tracker #${created.number} in ${repo} [anomalies=${anomalyCount}]`);
  }
}

function listOpenIssuesAll(repo) {
  try {
    const out = execFileSync(
      "gh",
      [
        "issue",
        "list",
        "-R",
        repo,
        "--state",
        "open",
        "--limit",
        "100",
        "--json",
        "number,title,body,url,state,labels",
      ],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    ).trim();
    if (!out) return [];
    const parsed = JSON.parse(out);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function isLegacyVisualBoardIssue(issue, boardLabel) {
  if (!issue || typeof issue !== "object") return false;
  const body = typeof issue.body === "string" ? issue.body : "";
  const title = typeof issue.title === "string" ? issue.title : "";
  const labels = Array.isArray(issue.labels)
    ? issue.labels.map((l) => (typeof l === "string" ? l : String((l && l.name) || ""))).filter(Boolean)
    : [];
  if (body.includes(REGRESSION_ANCHOR) || labels.includes("visual-regression")) {
    return false;
  }
  if (labels.includes(boardLabel) || labels.includes("visual-board")) {
    return true;
  }
  if (body.includes(BOARD_ANCHOR_PREFIX) || body.includes(HUB_ANCHOR)) {
    return true;
  }
  return /^\[Visual (?:Status|Board)\]/i.test(title);
}

function isLegacyHubIssue(issue, manifest) {
  const body = typeof issue.body === "string" ? issue.body : "";
  const title = typeof issue.title === "string" ? issue.title : "";
  if (body.includes(HUB_ANCHOR)) return true;
  if (manifest && manifest.visualStatus && manifest.visualStatus.issueNumber === issue.number && manifest.mode === "hub-and-boards") {
    return true;
  }
  return !body.includes(BOARD_ANCHOR_PREFIX) && /^\[Visual Status\]\s*$/i.test(title.trim());
}

function extractAnchorFromBody(body) {
  const m = String(body || "").match(/<!--\s*visual-board-id:\s*([^\s>]+)\s*-->/i);
  return m ? m[1].trim() : "";
}

function rewriteMigratedIssueLinks(body, repo, urlMap) {
  let next = String(body || "");
  for (const [oldNum, newUrl] of urlMap.entries()) {
    const fullUrlRe = new RegExp(`https://github\\.com/${escapeRegExp(repo)}/issues/${oldNum}(?![0-9])`, "gi");
    next = next.replace(fullUrlRe, newUrl);
  }
  return next;
}

function runMigrateIssuesToDiscussions(options, manifest) {
  const repo = resolveRepo(options.repo);
  const boardLabel = (manifest && manifest.visualStatus.label) || "visual-board";
  const preferredCategory =
    options.discussionCategory ||
    (manifest && manifest.visualStatus.discussionCategory) ||
    DEFAULT_DISCUSSION_CATEGORY;

  const openIssues = listOpenIssuesAll(repo);
  const visualBoardIssues = openIssues.filter((i) => isLegacyVisualBoardIssue(i, boardLabel));

  if (options.dryRun) {
    console.log(`[dry-run] Found ${visualBoardIssues.length} open visual-board issue(s) in ${repo} to migrate to Discussions.`);
    for (const iss of visualBoardIssues) {
      const kind = isLegacyHubIssue(iss, manifest) ? "HUB" : "BOARD";
      console.log(`  - #${iss.number} [${kind}] ${iss.title}`);
    }
    return;
  }

  const discussionState = ensureDiscussionsEnabled(repo);
  const cat = pickDiscussionCategory(discussionState.categories, preferredCategory);

  const hubIssues = [];
  const leafBoardIssues = [];
  for (const iss of visualBoardIssues) {
    if (isLegacyHubIssue(iss, manifest)) {
      hubIssues.push(iss);
    } else {
      leafBoardIssues.push(iss);
    }
  }

  const migratedUrlByOldIssue = new Map();
  const migrateOne = (iss, isHub) => {
    let body = (iss.body || "").replace(/\r\n/g, "\n");
    body = rewriteMigratedIssueLinks(body, repo, migratedUrlByOldIssue);

    let anchor = "";
    if (isHub) {
      anchor = HUB_ANCHOR;
      if (!body.includes(HUB_ANCHOR)) {
        body = `${HUB_ANCHOR}\n\n${body.trimStart()}`;
      }
    } else {
      const existingId = extractAnchorFromBody(body);
      const inferredId = existingId || `legacy-issue-${iss.number}`;
      anchor = makeBoardAnchor(inferredId);
      if (!existingId) {
        body = `${anchor}\n\n${body.trimStart()}`;
      }
    }

    let target = findDiscussionByAnchor(discussionState.discussions, anchor);
    if (!target) {
      target = discussionState.discussions.find((d) => d && d.title === iss.title) || null;
    }

    if (target) {
      updateDiscussionBody(target.id, body, iss.title);
      target.body = body;
      target.title = iss.title;
      console.log(`Migrated issue #${iss.number} -> existing discussion #${target.number} (${target.url})`);
    } else {
      target = createDiscussionWithAnchor(discussionState.repoId, cat.id, iss.title, body);
      discussionState.discussions.unshift(target);
      console.log(`Migrated issue #${iss.number} -> new discussion #${target.number} (${target.url})`);
    }

    migratedUrlByOldIssue.set(iss.number, target.url || `https://github.com/${repo}/discussions/${target.number}`);
    commentOnIssue(
      repo,
      iss.number,
      `Migrated persistent visual board to GitHub Discussions: ${target.url}\n\nClosing this legacy visual-board issue to keep the Issues tab focused on actionable work.`,
    );
    closeIssue(repo, iss.number, "not planned");
    return target;
  };

  for (const iss of leafBoardIssues) {
    migrateOne(iss, false);
  }
  for (const iss of hubIssues) {
    migrateOne(iss, true);
  }

  const lang = options.lang || (discussionState.discussions.some((d) => HAN_RE.test(d.body || "")) ? "zh" : "en");
  syncRegressionTracker(options, manifest, repo, discussionState.discussions, lang, "discussion");
}

function safeLoadManifest(manifestPath) {
  try {
    return parseManifest(manifestPath);
  } catch (err) {
    if (err && err.code === "ENOENT") {
      return {
        schemaVersion: 2,
        platforms: [],
        capture: {},
        mode: "single-board",
        visualStatus: {
          carrier: "discussion",
          discussionCategory: DEFAULT_DISCUSSION_CATEGORY,
          discussionNumber: null,
          issueTitle: "[Visual Status]",
          issueNumber: null,
          mode: "single-board",
          label: "visual-board",
          regressionIssueTitle: "[Visual Regression]",
          regressionIssueNumber: null,
          regressionLabel: "visual-regression",
        },
        boards: new Map(),
        surfaces: [],
      };
    }
    throw err;
  }
}

function isValidAssetUrl(url) {
  return typeof url === "string" && new RegExp(`^${ASSET_URL_PATTERN}$`, "i").test(url.trim());
}

function deriveMediaKey(fileRel) {
  const normalized = String(fileRel || "").replace(/\\/g, "/");
  const base = normalized.split("/").pop() || normalized;
  return base.replace(/\.[^.]+$/, "") || "capture";
}

function formatMediaDisplayName(stem) {
  return stem
    .replace(/[-_]+/g, " ")
    .replace(/\s+/g, " ")
    .trim() || "Capture";
}

function parseThemeVariantStem(stem) {
  const raw = String(stem || "").trim();
  const match = raw.match(/^(.*?)(?:[_-])(light|dark)$/i);
  if (!match || !match[1]) {
    return { baseStem: raw, theme: "" };
  }
  const baseRaw = match[1].replace(/(?:[_-])default$/i, "") || match[1];
  return { baseStem: baseRaw, theme: match[2].toLowerCase() };
}

function formatThemeLabel(theme, lang) {
  if (theme === "light") {
    return lang === "zh" ? "\u6D45\u8272\uFF08Light\uFF09" : "Light";
  }
  if (theme === "dark") {
    return lang === "zh" ? "\u6DF1\u8272\uFF08Dark\uFF09" : "Dark";
  }
  return theme;
}

function formatThemeItemName(baseName, theme, lang) {
  if (theme === "light") {
    return lang === "zh" ? `${baseName}\uFF08\u6D45\u8272\uFF09` : `${baseName} (Light)`;
  }
  if (theme === "dark") {
    return lang === "zh" ? `${baseName}\uFF08\u6DF1\u8272\uFF09` : `${baseName} (Dark)`;
  }
  return baseName;
}

function buildCiBoardSceneBlock(boardId, boardName, boardReports, attachments, platformOrder, lang) {
  const mediaGroups = new Map();
  const boardIssues = [];
  const platformSeen = new Set();

  for (const r of boardReports) {
    const plat = String(r.platform || "").trim();
    if (plat) platformSeen.add(plat);
    const repIssues = Array.isArray(r.issues) ? r.issues.map((x) => String(x)).filter(Boolean) : [];
    const repStatus = String(r.status || "ok").toLowerCase();
    if (repStatus !== "ok" || repIssues.length > 0) {
      const reason = repIssues.length > 0 ? repIssues.join(", ") : `status=${repStatus}`;
      boardIssues.push(`${plat || "unknown"}: ${reason}`);
    }

    const mediaList = Array.isArray(r.media) ? r.media : [];
    for (const m of mediaList) {
      const file = String((m && m.file) || "").trim();
      if (!file) continue;
      const kind = String((m && m.kind) || "image").toLowerCase() === "video" ? "video" : "image";
      const lookupKey = `${plat}/${r.board_id || boardId}/${file}`;
      const rawUrl = attachments && typeof attachments === "object" ? attachments[lookupKey] : "";
      const url = typeof rawUrl === "string" ? rawUrl.trim() : "";
      if (!isValidAssetUrl(url)) {
        continue;
      }
      const stem = deriveMediaKey(file);
      const groupKey = `${kind}:${stem}`;
      if (!mediaGroups.has(groupKey)) {
        mediaGroups.set(groupKey, {
          kind,
          stem,
          name: formatMediaDisplayName(stem),
          entries: new Map(),
          issues: [],
        });
      }
      const g = mediaGroups.get(groupKey);
      const platLabel = plat || `Platform ${g.entries.size + 1}`;
      g.entries.set(platLabel, url);
      if (repStatus !== "ok" || repIssues.length > 0) {
        const reason = repIssues.length > 0 ? repIssues.join(", ") : `status=${repStatus}`;
        g.issues.push(`${platLabel}: ${reason}`);
      }
    }
  }

  const orderedPlatforms = [];
  const lowerOrder = platformOrder.map((p) => p.toLowerCase());
  for (const p of platformOrder) {
    orderedPlatforms.push(p);
  }
  for (const p of platformSeen) {
    if (!lowerOrder.includes(p.toLowerCase())) {
      orderedPlatforms.push(p);
      lowerOrder.push(p.toLowerCase());
    }
  }

  const sceneId = `ci-live-${slugifyKey(boardId)}`;
  const heading = boardName || boardId || "Visual Capture";
  const lines = [`<!-- SCENE_START:${sceneId} -->`, `## ${heading}`];

  if (mediaGroups.size === 0) {
    const statusText =
      boardIssues.length > 0
        ? boardIssues.join("; ")
        : lang === "zh"
          ? "\u672C\u6B21\u91C7\u96C6\u672A\u4E0A\u4F20\u65B0\u5A92\u4F53\u9644\u4EF6\u3002"
          : "No uploaded media attachments in this capture run.";
    const summaryLine =
      lang === "zh"
        ? `**\u91C7\u96C6\u72B6\u6001**${FULLWIDTH_COLON}${statusText}`
        : `**Capture status**: ${statusText}`;
    if (boardIssues.length > 0) {
      const key = slugifyKey(`${boardId}-capture`);
      lines.push(
        "",
        makeAnomalyMarker(key, statusText),
        formatAnomalyBadge(statusText, lang),
        summaryLine,
      );
    } else {
      lines.push("", summaryLine);
    }
  } else {
    // Pair matching `<base>_light` and `<base>_dark` static image captures so
    // single-platform boards render a 2-column Light | Dark table and multi-platform
    // boards render Light immediately followed by Dark.
    const themePairs = new Map();
    for (const [gKey, g] of mediaGroups.entries()) {
      if (g.kind !== "image") continue;
      const parsed = parseThemeVariantStem(g.stem);
      if (!parsed.theme) continue;
      const pairKey = parsed.baseStem.toLowerCase();
      if (!themePairs.has(pairKey)) {
        themePairs.set(pairKey, { baseStem: parsed.baseStem, lightKey: null, darkKey: null });
      }
      const pair = themePairs.get(pairKey);
      if (parsed.theme === "light") pair.lightKey = gKey;
      if (parsed.theme === "dark") pair.darkKey = gKey;
    }

    const collectPlatformUrls = (g) => {
      const labels = [];
      const urls = [];
      const usedUrls = new Set();
      for (const p of orderedPlatforms) {
        for (const [entryPlat, entryUrl] of g.entries.entries()) {
          if (entryPlat.toLowerCase() === p.toLowerCase() && !usedUrls.has(entryUrl.toLowerCase())) {
            labels.push(entryPlat);
            urls.push(entryUrl);
            usedUrls.add(entryUrl.toLowerCase());
            break;
          }
        }
      }
      return { labels, urls };
    };

    const caption =
      lang === "zh"
        ? "\u6700\u65B0\u5B9E\u51B5\u91C7\u96C6"
        : "Latest live capture";

    const consumedKeys = new Set();
    for (const [gKey, g] of mediaGroups.entries()) {
      if (consumedKeys.has(gKey)) continue;

      if (g.kind === "image") {
        const parsed = parseThemeVariantStem(g.stem);
        const pair = parsed.theme ? themePairs.get(parsed.baseStem.toLowerCase()) : null;
        if (pair && pair.lightKey && pair.darkKey) {
          consumedKeys.add(pair.lightKey);
          consumedKeys.add(pair.darkKey);
          const lightGroup = mediaGroups.get(pair.lightKey);
          const darkGroup = mediaGroups.get(pair.darkKey);
          const lightRes = collectPlatformUrls(lightGroup);
          const darkRes = collectPlatformUrls(darkGroup);
          const baseName = formatMediaDisplayName(pair.baseStem);

          if (orderedPlatforms.length === 1 && lightRes.urls.length === 1 && darkRes.urls.length === 1) {
            const pairLabels = [formatThemeLabel("light", lang), formatThemeLabel("dark", lang)];
            const pairUrls = [lightRes.urls[0], darkRes.urls[0]];
            const combinedIssues = [...lightGroup.issues, ...darkGroup.issues];
            const rendered = renderMultiImage(baseName, caption, pairUrls, pairLabels, lang);
            const itemStatus =
              combinedIssues.length > 0
                ? { status: "anomaly", anomalyReason: combinedIssues.join("; ") }
                : { status: "ok", anomalyReason: "" };
            lines.push("", applyStatusAnnotation(rendered, baseName, itemStatus, lang));
            continue;
          }

          for (const [themeName, grp, res] of [
            ["light", lightGroup, lightRes],
            ["dark", darkGroup, darkRes],
          ]) {
            if (res.urls.length === 0) continue;
            const themedName = formatThemeItemName(baseName, themeName, lang);
            const rendered = renderMultiImage(themedName, caption, res.urls, res.labels, lang);
            const itemStatus =
              grp.issues.length > 0
                ? { status: "anomaly", anomalyReason: grp.issues.join("; ") }
                : { status: "ok", anomalyReason: "" };
            lines.push("", applyStatusAnnotation(rendered, themedName, itemStatus, lang));
          }
          continue;
        }
      }

      consumedKeys.add(gKey);
      const { labels, urls } = collectPlatformUrls(g);
      if (urls.length === 0) continue;

      const rendered =
        g.kind === "video"
          ? renderMultiVideo(g.name, caption, urls, labels, lang)
          : renderMultiImage(g.name, caption, urls, labels, lang);
      const itemStatus =
        g.issues.length > 0
          ? { status: "anomaly", anomalyReason: g.issues.join("; ") }
          : { status: "ok", anomalyReason: "" };
      lines.push("", applyStatusAnnotation(rendered, g.name, itemStatus, lang));
    }

    if (boardIssues.length > 0 && lines.every((l) => !l.includes("visual-anomaly:"))) {
      const key = slugifyKey(`${boardId}-capture`);
      const reason = boardIssues.join("; ");
      lines.push(
        "",
        makeAnomalyMarker(key, reason),
        formatAnomalyBadge(reason, lang),
        lang === "zh"
          ? `**\u91C7\u96C6\u544A\u8B66**${FULLWIDTH_COLON}${reason}`
          : `**Capture alert**: ${reason}`,
      );
    }
  }

  lines.push(`<!-- SCENE_END:${sceneId} -->`);
  return { sceneId, block: lines.join("\n"), anomalyCount: boardIssues.length };
}

function runCiReportSync(options, initialManifest) {
  const rawPayload = readFileSync(resolve(options.ciReport), "utf8");
  const payload = JSON.parse(rawPayload);
  const manifestPath = options.manifest || payload.manifest || ".github/visual-manifest.toml";
  const manifest = initialManifest || safeLoadManifest(manifestPath);

  if (payload.regression_issue_title && !manifest.visualStatus.regressionIssueTitle) {
    manifest.visualStatus.regressionIssueTitle = String(payload.regression_issue_title);
  } else if (payload.regression_issue_title && manifest.visualStatus.regressionIssueTitle === "[Visual Regression]") {
    manifest.visualStatus.regressionIssueTitle = String(payload.regression_issue_title);
  }

  const reports = Array.isArray(payload.reports) ? payload.reports : [];
  const attachments = payload.attachments && typeof payload.attachments === "object" ? payload.attachments : {};
  const payloadPlatforms = Array.isArray(payload.platforms)
    ? payload.platforms.map((p) => String(p).trim()).filter(Boolean)
    : [];
  const platformOrder =
    options.platforms ||
    (payloadPlatforms.length > 0
      ? payloadPlatforms
      : manifest.platforms.length > 0
        ? manifest.platforms
        : ["Windows", "Linux"]);

  const repo = options.dryRun && !options.repo && !payload.repo
    ? "dry-run/repo"
    : resolveRepo(options.repo || payload.repo || "");

  const carrier = resolveCarrier(options, manifest);
  const preferredCategory =
    options.discussionCategory ||
    (manifest && manifest.visualStatus.discussionCategory) ||
    DEFAULT_DISCUSSION_CATEGORY;
  const discussionState =
    carrier === "discussion" && !options.dryRun ? ensureDiscussionsEnabled(repo) : null;

  const grouped = new Map();
  for (const r of reports) {
    if (!r || typeof r !== "object") continue;
    const rawBoardId = String(r.board_id || "default").trim() || "default";
    const boardId = manifest.mode === "single-board" ? "default" : rawBoardId;
    if (!grouped.has(boardId)) {
      grouped.set(boardId, {
        boardId,
        boardName: String(r.board_name || boardId),
        reports: [],
      });
    }
    grouped.get(boardId).reports.push(r);
  }

  const updatedBoards = [];
  for (const group of grouped.values()) {
    const boardOptions = {
      ...options,
      board: manifest.mode === "single-board" ? "" : group.boardId,
      issue: null,
      discussion: null,
    };
    const manifestBoard = manifest.boards.get(group.boardId);
    const target =
      !manifestBoard && manifest.mode === "hub-and-boards"
        ? {
            carrier,
            id: group.boardId,
            name: group.boardName,
            discussionNumber: null,
            discussionId: null,
            issueNumber: null,
            url: "",
            autoCreated: true,
            existingBody: `${makeBoardAnchor(group.boardId)}\n\n# ${group.boardName}\n`,
          }
        : resolveTargetBoard(boardOptions, manifest, options.dryRun ? "" : repo, discussionState);

    let resolvedTarget = target;
    if (!manifestBoard && manifest.mode === "hub-and-boards" && !options.dryRun) {
      const prefix = manifest.visualStatus.issueTitle || "[Visual Status]";
      const anchor = makeBoardAnchor(group.boardId);
      if (carrier === "discussion") {
        const found = findDiscussionByAnchor(discussionState.discussions, anchor);
        if (found) {
          resolvedTarget = {
            carrier: "discussion",
            id: group.boardId,
            name: group.boardName,
            discussionNumber: found.number,
            discussionId: found.id,
            issueNumber: null,
            url: found.url || `https://github.com/${repo}/discussions/${found.number}`,
            autoCreated: false,
            existingBody: (found.body || "").replace(/\r\n/g, "\n"),
          };
        } else {
          const cat = pickDiscussionCategory(discussionState.categories, preferredCategory);
          const initBody = `${anchor}\n\n# ${group.boardName}\n`;
          const created = createDiscussionWithAnchor(
            discussionState.repoId,
            cat.id,
            `${prefix} ${group.boardName}`,
            initBody,
          );
          discussionState.discussions.unshift(created);
          resolvedTarget = {
            carrier: "discussion",
            id: group.boardId,
            name: group.boardName,
            discussionNumber: created.number,
            discussionId: created.id,
            issueNumber: null,
            url: created.url || `https://github.com/${repo}/discussions/${created.number}`,
            autoCreated: true,
            existingBody: initBody,
          };
        }
      } else {
        const label = manifest.visualStatus.label || "visual-board";
        const issues = listLabeledIssues(repo, label);
        const found = findIssueByAnchor(issues, anchor);
        if (found) {
          resolvedTarget = {
            carrier: "issue",
            id: group.boardId,
            name: group.boardName,
            discussionNumber: null,
            discussionId: null,
            issueNumber: found.number,
            url: `https://github.com/${repo}/issues/${found.number}`,
            autoCreated: false,
            existingBody: found.body.replace(/\r\n/g, "\n"),
          };
        } else {
          const initBody = `${anchor}\n\n# ${group.boardName}\n`;
          const created = createIssueWithAnchor(repo, `${prefix} ${group.boardName}`, label, initBody);
          resolvedTarget = {
            carrier: "issue",
            id: group.boardId,
            name: group.boardName,
            discussionNumber: null,
            discussionId: null,
            issueNumber: created.number,
            url: created.url,
            autoCreated: true,
            existingBody: initBody,
          };
        }
      }
    }

    let body = resolvedTarget.existingBody;
    if (body === null && resolvedTarget.carrier === "issue") {
      body = execFileSync(
        "gh",
        ["issue", "view", String(resolvedTarget.issueNumber), "-R", repo, "--json", "body", "-q", ".body"],
        { encoding: "utf8" },
      ).replace(/\r\n/g, "\n");
    }
    if (body === null) {
      body = "";
    }

    const lang = detectLanguage(options, body || group.boardName);
    const { sceneId, block } = buildCiBoardSceneBlock(
      resolvedTarget.id,
      resolvedTarget.name,
      group.reports,
      attachments,
      platformOrder,
      lang,
    );
    body = upsertSceneBlock(body, sceneId, block);
    body = ensureBoardAnchor(body, resolvedTarget.id);
    validateNoDuplicateAssetUrls(body);

    const anomalyCount = parseAnomaliesFromBody(body).length;
    const targetNum = resolvedTarget.carrier === "discussion" ? resolvedTarget.discussionNumber : resolvedTarget.issueNumber;
    if (options.dryRun) {
      const idDisplay = targetNum ? `#${targetNum}` : `new (${makeBoardAnchor(resolvedTarget.id)})`;
      console.log(`[dry-run] CI board (${resolvedTarget.carrier}) ${idDisplay} (${resolvedTarget.id}) [anomalies=${anomalyCount}]:`);
      console.log(body);
    } else if (resolvedTarget.carrier === "discussion") {
      updateDiscussionBody(resolvedTarget.discussionId, body);
      console.log(
        `Updated visual board discussion #${resolvedTarget.discussionNumber} (${resolvedTarget.id}) in ${repo} [anomalies=${anomalyCount}]`,
      );
    } else {
      execFileSync(
        "gh",
        ["issue", "edit", String(resolvedTarget.issueNumber), "-R", repo, "--body", body],
        { encoding: "utf8" },
      );
      console.log(
        `Updated visual board #${resolvedTarget.issueNumber} (${resolvedTarget.id}) in ${repo} [anomalies=${anomalyCount}]`,
      );
    }

    updatedBoards.push({
      id: resolvedTarget.id,
      number: targetNum || 0,
      discussionNumber: resolvedTarget.discussionNumber || 0,
      url: resolvedTarget.url || "",
      title: resolvedTarget.name,
      body,
    });
  }

  const boardLabel = manifest.visualStatus.label || "visual-board";
  const boardItems = options.dryRun
    ? []
    : carrier === "discussion"
      ? [...discussionState.discussions]
      : listLabeledIssues(repo, boardLabel);
  for (const upd of updatedBoards) {
    const idx = boardItems.findIndex(
      (i) => (upd.number && i.number === upd.number) || (i.body && i.body.includes(makeBoardAnchor(upd.id))),
    );
    if (idx !== -1) {
      boardItems[idx] = { ...boardItems[idx], body: upd.body, url: upd.url || boardItems[idx].url };
    } else {
      boardItems.push(upd);
    }
  }

  const lang = options.lang || (boardItems.some((i) => HAN_RE.test(i.body || "")) ? "zh" : "en");
  const shouldSyncHub = options.syncHub || manifest.mode === "hub-and-boards" || manifest.boards.size > 0;
  if (shouldSyncHub) {
    syncHubBoard(options, manifest, repo, boardItems, lang, carrier, discussionState);
  }
  syncRegressionTracker(options, manifest, repo, boardItems, lang, carrier);
}

function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options.help) {
    printUsage();
    return;
  }

  if (options.checkFiles.length > 0) {
    validateLocalMediaFiles(options.checkFiles, {
      requireAudio: options.requireAudio,
      minAudioDb: options.minAudioDb,
    });
    if (
      !options.board &&
      !options.issue &&
      !options.discussion &&
      options.replaceOps.length === 0 &&
      !options.scene &&
      !options.syncHub &&
      !options.syncRegressionIssue &&
      !options.ciReport &&
      !options.migrateIssuesToDiscussions
    ) {
      return;
    }
  }

  if (options.migrateIssuesToDiscussions) {
    const manifest = safeLoadManifest(options.manifest);
    runMigrateIssuesToDiscussions(options, manifest);
    return;
  }

  if (options.ciReport) {
    const manifest = safeLoadManifest(options.manifest);
    runCiReportSync(options, manifest);
    return;
  }

  const manifest =
    options.issue || options.discussion
      ? safeLoadManifest(options.manifest)
      : parseManifest(options.manifest);
  const carrier = resolveCarrier(options, manifest);
  const platforms =
    options.platforms ||
    (manifest.platforms.length > 0 ? manifest.platforms : ["Windows", "Linux"]);

  const hasBoardWrite = options.replaceOps.length > 0 || Boolean(options.scene);

  if (options.dryRun && hasBoardWrite && options.scene && options.replaceOps.length === 0) {
    const target = resolveTargetBoard(options, manifest, "");
    const lang = detectLanguage(options, target.existingBody || "");
    const previewBlock = buildSceneBlock(options, platforms, lang);
    validateNoDuplicateAssetUrls(previewBlock);
    const num = target.carrier === "discussion" ? target.discussionNumber : target.issueNumber;
    const idDisplay = num ? `#${num}` : `new (${makeBoardAnchor(target.id)})`;
    console.log(`[dry-run] Target board (${target.carrier}): ${idDisplay} (${target.name})`);
    console.log(previewBlock);
    return;
  }

  const repo = resolveRepo(options.repo);
  const discussionState =
    carrier === "discussion"
      ? options.dryRun
        ? fetchDiscussionsState(repo)
        : ensureDiscussionsEnabled(repo)
      : null;
  let lastUpdatedBoard = null;

  if (hasBoardWrite) {
    const target = resolveTargetBoard(options, manifest, repo, discussionState);
    let body = target.existingBody;
    if (body === null && target.carrier === "issue") {
      body = execFileSync(
        "gh",
        ["issue", "view", String(target.issueNumber), "-R", repo, "--json", "body", "-q", ".body"],
        { encoding: "utf8" },
      ).replace(/\r\n/g, "\n");
    }
    if (body === null) {
      throw new Error(`Could not load body for ${target.carrier} #${target.discussionNumber || target.issueNumber}`);
    }

    const lang = detectLanguage(options, body);

    for (const op of options.replaceOps) {
      switch (op.type) {
        case "image":
          body = replaceSingleItem(body, op.raw, false, options, lang);
          break;
        case "video":
          body = replaceSingleItem(body, op.raw, true, options, lang);
          break;
        case "image-pair":
        case "image-left":
        case "image-right":
          body = replaceDualPlatformImage(body, op.raw, op.type, platforms, op.flag, options, lang);
          break;
        case "video-pair":
          body = replaceDualPlatformVideo(body, op.raw, platforms, options, lang);
          break;
        default:
          throw new Error(`Unknown replacement operation: ${op.type}`);
      }
    }

    if (options.scene) {
      body = upsertSceneBlock(body, options.scene, buildSceneBlock(options, platforms, lang));
    }

    body = ensureBoardAnchor(body, target.id);
    validateNoDuplicateAssetUrls(body);

    const targetNum = target.carrier === "discussion" ? target.discussionNumber : target.issueNumber;
    if (options.dryRun) {
      const idDisplay = targetNum ? `#${targetNum}` : `new (${makeBoardAnchor(target.id)})`;
      console.log(`[dry-run] Target board (${target.carrier}): ${idDisplay} (${target.name})`);
      console.log(body);
    } else if (target.carrier === "discussion") {
      updateDiscussionBody(target.discussionId, body);
      const anomalyCount = parseAnomaliesFromBody(body).length;
      console.log(
        `Updated visual board discussion #${target.discussionNumber} (${target.id}) in ${repo} [anomalies=${anomalyCount}]`,
      );
    } else {
      execFileSync("gh", ["issue", "edit", String(target.issueNumber), "-R", repo, "--body", body], {
        encoding: "utf8",
      });
      const anomalyCount = parseAnomaliesFromBody(body).length;
      console.log(
        `Updated visual board #${target.issueNumber} (${target.id}) in ${repo} [anomalies=${anomalyCount}]`,
      );
    }
    lastUpdatedBoard = {
      number: targetNum,
      discussionNumber: target.discussionNumber,
      url: target.url,
      title: target.name,
      body,
    };
  }

  if (options.syncHub || options.syncRegressionIssue) {
    const boardLabel = manifest.visualStatus.label || "visual-board";
    const boardItems =
      carrier === "discussion"
        ? [...discussionState.discussions]
        : listLabeledIssues(repo, boardLabel);
    if (lastUpdatedBoard && lastUpdatedBoard.number) {
      const existingIdx = boardItems.findIndex((i) => i.number === lastUpdatedBoard.number);
      if (existingIdx !== -1) {
        boardItems[existingIdx] = { ...boardItems[existingIdx], body: lastUpdatedBoard.body };
      } else {
        boardItems.push(lastUpdatedBoard);
      }
    }

    const lang = options.lang || (boardItems.some((i) => HAN_RE.test(i.body || "")) ? "zh" : "en");

    if (options.syncHub) {
      syncHubBoard(options, manifest, repo, boardItems, lang, carrier, discussionState);
    }

    if (options.syncRegressionIssue) {
      syncRegressionTracker(options, manifest, repo, boardItems, lang, carrier);
    }
  }
}

try {
  main();
} catch (err) {
  console.error(`[sync-visual-board] Error: ${err.message}`);
  process.exit(1);
}
