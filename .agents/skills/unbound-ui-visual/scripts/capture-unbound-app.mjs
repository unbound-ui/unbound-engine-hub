#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

function parseArgs(argv) {
  const opts = {
    appBin: process.env.VISUAL_APP_BIN || "",
    outputDir: process.env.VISUAL_OUTPUT_DIR || ".visual-capture-out",
    boardId: process.env.VISUAL_BOARD_ID || "default",
    boardName: process.env.VISUAL_BOARD_NAME || "",
    platform: (process.env.VISUAL_PLATFORM || detectPlatform()).toLowerCase(),
    manifest: process.env.VISUAL_MANIFEST || ".github/visual-manifest.toml",
    controlMode: (process.env.UNBOUND_CONTROL_MODE || "auto").toLowerCase(),
    agentBin: process.env.UNBOUND_AGENT_BIN || "unbound-agent",
    mcpBin: process.env.UNBOUND_MCP_BIN || "unbound-mcp",
    ffmpegBin: process.env.VISUAL_FFMPEG_BIN || process.env.LIVE_DESKTOP_FFMPEG || "ffmpeg",
    scenarioPath: "",
    settleMs: Number(process.env.VISUAL_SETTLE_MS || "1500"),
    recordSeconds: Number(process.env.VISUAL_RECORD_SECONDS || "5"),
    launchArgs: [],
    noLaunch: false,
    dryRun: false,
    help: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--app-bin") {
      opts.appBin = argv[++i] || "";
    } else if (arg === "--output-dir") {
      opts.outputDir = argv[++i] || opts.outputDir;
    } else if (arg === "--board-id") {
      opts.boardId = argv[++i] || opts.boardId;
    } else if (arg === "--board-name") {
      opts.boardName = argv[++i] || opts.boardName;
    } else if (arg === "--platform") {
      opts.platform = (argv[++i] || opts.platform).toLowerCase();
    } else if (arg === "--manifest") {
      opts.manifest = argv[++i] || opts.manifest;
    } else if (arg === "--control-mode") {
      opts.controlMode = (argv[++i] || "auto").toLowerCase();
    } else if (arg === "--agent-bin") {
      opts.agentBin = argv[++i] || opts.agentBin;
    } else if (arg === "--mcp-bin") {
      opts.mcpBin = argv[++i] || opts.mcpBin;
    } else if (arg === "--ffmpeg-bin") {
      opts.ffmpegBin = argv[++i] || opts.ffmpegBin;
    } else if (arg === "--scenario") {
      opts.scenarioPath = argv[++i] || "";
    } else if (arg === "--settle-ms") {
      opts.settleMs = Number(argv[++i] || "1500");
    } else if (arg === "--record-seconds") {
      opts.recordSeconds = Number(argv[++i] || "5");
    } else if (arg === "--launch-arg") {
      opts.launchArgs.push(argv[++i] || "");
    } else if (arg === "--no-launch") {
      opts.noLaunch = true;
    } else if (arg === "--dry-run") {
      opts.dryRun = true;
    } else if (arg === "--help" || arg === "-h") {
      opts.help = true;
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return opts;
}

function printHelp() {
  process.stdout.write(
    [
      "Usage: node capture-unbound-app.mjs [options]",
      "",
      "Options:",
      "  --app-bin <path>        Installed unbound-ui binary path (env: VISUAL_APP_BIN)",
      "  --output-dir <dir>      Output directory for captures (env: VISUAL_OUTPUT_DIR)",
      "  --board-id <id>         Visual board ID (env: VISUAL_BOARD_ID)",
      "  --platform <name>       Target platform: windows | linux | macos",
      "  --manifest <path>       Path to .github/visual-manifest.toml",
      "  --control-mode <mode>   auto | unbound-agent | unbound-mcp | none",
      "  --agent-bin <cmd>       unbound-agent binary (env: UNBOUND_AGENT_BIN)",
      "  --mcp-bin <cmd>         unbound-mcp binary (env: UNBOUND_MCP_BIN)",
      "  --ffmpeg-bin <cmd>      ffmpeg binary (env: VISUAL_FFMPEG_BIN)",
      "  --scenario <path>       Declarative scenario JSON file",
      "  --settle-ms <ms>        Post-action frame settle wait in ms (default: 1500)",
      "  --record-seconds <sec>  Default flow recording duration in seconds (default: 5)",
      "  --launch-arg <arg>      Extra argument passed to app binary (repeatable)",
      "  --no-launch             Attach to an already running app instance",
      "  --dry-run               Print capture plan and write report without launching app",
      "  -h, --help              Show this help message",
      "",
    ].join("\n"),
  );
}

function detectPlatform() {
  if (process.platform === "win32") return "windows";
  if (process.platform === "darwin") return "macos";
  return "linux";
}

function commandExists(bin) {
  const probe = process.platform === "win32" ? "where" : "which";
  const res = spawnSync(probe, [bin], { stdio: "ignore" });
  return res.status === 0;
}

function resolveControlBackend(requestedMode, agentBin, mcpBin) {
  if (requestedMode === "none") return "none";
  if (requestedMode === "unbound-agent") {
    return commandExists(agentBin) ? "unbound-agent" : "missing:unbound-agent";
  }
  if (requestedMode === "unbound-mcp") {
    return commandExists(mcpBin) ? "unbound-mcp" : "missing:unbound-mcp";
  }
  if (commandExists(agentBin)) return "unbound-agent";
  if (commandExists(mcpBin)) return "unbound-mcp";
  return "none";
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, Math.max(0, ms)));
}

function safeName(raw) {
  return String(raw || "capture")
    .trim()
    .replace(/[^a-zA-Z0-9._-]+/g, "_")
    .replace(/^_+|_+$/g, "") || "capture";
}

function loadScenario(opts) {
  if (opts.scenarioPath && fs.existsSync(opts.scenarioPath)) {
    const raw = fs.readFileSync(opts.scenarioPath, "utf8");
    return JSON.parse(raw);
  }
  return {
    board_id: opts.boardId,
    settle_ms: opts.settleMs,
    launch_args: opts.launchArgs,
    steps: [
      {
        kind: "state",
        name: `${safeName(opts.boardId)}_default`,
        actions: [{ op: "wait_ready", timeout_ms: 10000 }],
      },
    ],
  };
}

function runControlAction(backend, opts, action) {
  const op = String(action.op || "").trim();
  if (!op || backend === "none" || backend.startsWith("missing:")) {
    return { skipped: true, reason: `backend=${backend}`, op };
  }

  const bin = backend === "unbound-agent" ? opts.agentBin : opts.mcpBin;
  const payload = JSON.stringify(action);
  const args =
    backend === "unbound-agent"
      ? ["action", "--json", payload]
      : ["call", "ui_action", "--json", payload];

  const res = spawnSync(bin, args, {
    encoding: "utf8",
    timeout: Number(action.timeout_ms || 15000),
  });
  if (res.error) {
    throw res.error;
  }
  if (res.status !== 0) {
    const detail = (res.stderr || res.stdout || "").trim();
    throw new Error(`Control action failed (${op}): exit=${res.status} ${detail}`);
  }
  return {
    skipped: false,
    op,
    stdout: (res.stdout || "").trim().slice(0, 500),
  };
}

function buildFfmpegInputArgs(platform) {
  if (platform === "windows") {
    return ["-f", "gdigrab", "-i", "desktop"];
  }
  if (platform === "macos") {
    return ["-f", "avfoundation", "-i", "1:none"];
  }
  const display = process.env.DISPLAY || ":99";
  return ["-f", "x11grab", "-i", display];
}

function captureScreenshot(ffmpegBin, platform, outputPath) {
  const inputArgs = buildFfmpegInputArgs(platform);
  const args = [
    "-y",
    "-loglevel",
    "error",
    ...inputArgs,
    "-frames:v",
    "1",
    outputPath,
  ];
  const res = spawnSync(ffmpegBin, args, { encoding: "utf8", timeout: 20000 });
  if (res.error) throw res.error;
  if (res.status !== 0) {
    throw new Error(
      `Screenshot failed (${platform}): ${(res.stderr || "").trim() || `exit=${res.status}`}`,
    );
  }
}

async function recordFlow(ffmpegBin, platform, outputPath, durationSec, triggerFn) {
  const inputArgs = buildFfmpegInputArgs(platform);
  const secs = Math.max(1, Math.min(20, Math.round(durationSec)));
  const args = [
    "-y",
    "-loglevel",
    "error",
    ...inputArgs,
    "-t",
    String(secs),
    "-c:v",
    "libx264",
    "-pix_fmt",
    "yuv420p",
    "-crf",
    "28",
    "-r",
    "18",
    "-movflags",
    "+faststart",
    "-an",
    outputPath,
  ];

  const proc = spawn(ffmpegBin, args, { stdio: ["ignore", "pipe", "pipe"] });
  let stderr = "";
  proc.stderr.on("data", (chunk) => {
    stderr += chunk.toString("utf8");
  });

  await sleep(300);
  if (triggerFn) {
    await triggerFn();
  }

  const exitCode = await new Promise((resolve, reject) => {
    proc.on("error", reject);
    proc.on("close", resolve);
  });

  if (exitCode !== 0) {
    throw new Error(`Flow recording failed (${exitCode}): ${stderr.trim()}`);
  }
}

function terminateProcess(child) {
  if (!child || child.exitCode !== null) return;
  try {
    child.kill("SIGTERM");
  } catch {
    // Ignore termination errors.
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    printHelp();
    return;
  }

  fs.mkdirSync(opts.outputDir, { recursive: true });
  const backend = resolveControlBackend(
    opts.controlMode,
    opts.agentBin,
    opts.mcpBin,
  );
  const scenario = loadScenario(opts);
  const settleMs = Number(scenario.settle_ms || opts.settleMs || 1500);
  const launchArgs = [
    ...(Array.isArray(scenario.launch_args) ? scenario.launch_args : []),
    ...opts.launchArgs,
  ];
  const steps = Array.isArray(scenario.steps) ? scenario.steps : [];

  const issues = [];
  const media = [];
  const stepResults = [];

  if (backend.startsWith("missing:")) {
    issues.push(`control-backend-unavailable:${backend.slice("missing:".length)}`);
  }

  let appProc = null;
  if (!opts.dryRun && !opts.noLaunch) {
    if (!opts.appBin) {
      issues.push("missing-app-bin");
    } else {
      appProc = spawn(opts.appBin, launchArgs, {
        stdio: ["ignore", "pipe", "pipe"],
      });
      appProc.on("exit", (code) => {
        if (code !== null && code !== 0) {
          issues.push(`app-exited-nonzero:${code}`);
        }
      });
      await sleep(settleMs);
    }
  }

  try {
    for (const step of steps) {
      const kind = step.kind === "flow" ? "flow" : "state";
      const name = safeName(step.name || `${opts.boardId}_${kind}`);
      const actions = Array.isArray(step.actions) ? step.actions : [];
      const startedAt = Date.now();
      const actionLogs = [];

      if (opts.dryRun) {
        const fileName = kind === "flow" ? `${name}.mp4` : `${name}.png`;
        stepResults.push({
          kind,
          name,
          status: "dry-run",
          output_file: fileName,
          duration_ms: 0,
          actions: actions.map((a) => ({ op: a.op, skipped: true })),
        });
        continue;
      }

      if (kind === "state") {
        let stepStatus = "ok";
        let stepError = "";
        try {
          for (const act of actions) {
            actionLogs.push(runControlAction(backend, opts, act));
          }
          await sleep(Number(step.settle_ms || settleMs));
          const outFile = path.join(opts.outputDir, `${name}.png`);
          captureScreenshot(opts.ffmpegBin, opts.platform, outFile);
          const stat = fs.statSync(outFile);
          media.push({
            kind: "image",
            name,
            file: path.basename(outFile),
            size_bytes: stat.size,
          });
        } catch (err) {
          stepStatus = "error";
          stepError = err instanceof Error ? err.message : String(err);
          issues.push(`step-failed:${name}:${stepError}`);
        }
        stepResults.push({
          kind,
          name,
          status: stepStatus,
          error: stepError || undefined,
          duration_ms: Date.now() - startedAt,
          actions: actionLogs,
        });
      } else {
        let stepStatus = "ok";
        let stepError = "";
        const durationSec = Number(step.duration_sec || opts.recordSeconds || 5);
        try {
          const outFile = path.join(opts.outputDir, `${name}.mp4`);
          await recordFlow(
            opts.ffmpegBin,
            opts.platform,
            outFile,
            durationSec,
            async () => {
              for (const act of actions) {
                actionLogs.push(runControlAction(backend, opts, act));
              }
            },
          );
          const stat = fs.statSync(outFile);
          media.push({
            kind: "video",
            name,
            file: path.basename(outFile),
            size_bytes: stat.size,
            duration_sec: durationSec,
          });
        } catch (err) {
          stepStatus = "error";
          stepError = err instanceof Error ? err.message : String(err);
          issues.push(`step-failed:${name}:${stepError}`);
        }
        stepResults.push({
          kind,
          name,
          status: stepStatus,
          error: stepError || undefined,
          duration_ms: Date.now() - startedAt,
          actions: actionLogs,
        });
      }
    }
  } finally {
    terminateProcess(appProc);
  }

  const report = {
    schema_version: 1,
    platform: opts.platform,
    board_id: opts.boardId,
    board_name: opts.boardName || opts.boardId,
    app_bin: opts.appBin,
    control_backend: backend,
    ffmpeg_bin: opts.ffmpegBin,
    dry_run: opts.dryRun,
    status: opts.dryRun ? "dry-run" : issues.length > 0 ? "warning" : "ok",
    issues,
    media,
    steps: stepResults,
    generated_at: new Date().toISOString(),
  };

  const reportPath = path.join(opts.outputDir, "capture-report.json");
  fs.writeFileSync(reportPath, `${JSON.stringify(report, null, 2)}\n`, "utf8");

  if (!opts.dryRun && issues.length > 0) {
    const healthPath = path.join(opts.outputDir, "driver-health.json");
    fs.writeFileSync(
      healthPath,
      `${JSON.stringify({ issues, source: "capture-unbound-app" }, null, 2)}\n`,
      "utf8",
    );
  }

  process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
  if (!opts.dryRun && media.length === 0 && issues.length > 0) {
    process.exit(1);
  }
}

main().catch((err) => {
  process.stderr.write(`${err instanceof Error ? err.message : String(err)}\n`);
  process.exit(1);
});