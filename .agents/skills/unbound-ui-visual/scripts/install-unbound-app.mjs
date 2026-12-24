#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const DEFAULT_MODES = new Set([
  "auto",
  "unbound-silent",
  "deb",
  "archive",
  "custom",
]);

function parseArgs(argv) {
  const opts = {
    installer: process.env.VISUAL_INSTALLER_PATH || "",
    appDir: process.env.VISUAL_APP_DIR || "",
    mode: (process.env.INSTALL_MODE || "auto").toLowerCase(),
    binName: process.env.VISUAL_APP_BIN_NAME || "",
    customCmd: process.env.VISUAL_INSTALL_CMD || "",
    outputJson: "",
    dryRun: false,
    help: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--installer") {
      opts.installer = argv[++i] || "";
    } else if (arg === "--app-dir") {
      opts.appDir = argv[++i] || "";
    } else if (arg === "--mode") {
      opts.mode = (argv[++i] || "auto").toLowerCase();
    } else if (arg === "--bin-name") {
      opts.binName = argv[++i] || "";
    } else if (arg === "--custom-cmd") {
      opts.customCmd = argv[++i] || "";
    } else if (arg === "--output-json") {
      opts.outputJson = argv[++i] || "";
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
      "Usage: node install-unbound-app.mjs [options]",
      "",
      "Options:",
      "  --installer <path>     Path to installer/package (env: VISUAL_INSTALLER_PATH)",
      "  --app-dir <dir>        Target extraction directory (env: VISUAL_APP_DIR)",
      "  --mode <mode>          auto | unbound-silent | deb | archive | custom (default: auto)",
      "  --bin-name <name>      Expected executable name to probe",
      "  --custom-cmd <cmd>     Custom install command when mode=custom",
      "  --output-json <path>   Write structured JSON install report to file",
      "  --dry-run              Resolve mode and print plan without installing",
      "  -h, --help             Show this help message",
      "",
    ].join("\n"),
  );
}

function detectPlatform() {
  const p = process.platform;
  if (p === "win32") return "windows";
  if (p === "darwin") return "macos";
  return "linux";
}

function resolveMode(requestedMode, installerPath, customCmd) {
  if (!DEFAULT_MODES.has(requestedMode)) {
    throw new Error(`Unsupported install mode: ${requestedMode}`);
  }
  if (requestedMode !== "auto") return requestedMode;
  if (customCmd) return "custom";

  const lower = installerPath.toLowerCase();
  if (lower.endsWith(".deb")) return "deb";
  if (
    lower.endsWith(".tar.gz") ||
    lower.endsWith(".tgz") ||
    lower.endsWith(".zip") ||
    lower.endsWith(".appimage")
  ) {
    return "archive";
  }
  return "unbound-silent";
}

function runCommand(cmd, args, options = {}) {
  const res = spawnSync(cmd, args, {
    stdio: "inherit",
    shell: false,
    ...options,
  });
  if (res.error) {
    throw res.error;
  }
  if (res.status !== 0) {
    throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(" ")}`);
  }
}

function installPackage(mode, platform, installerPath, appDir, customCmd) {
  fs.mkdirSync(appDir, { recursive: true });
  const lower = installerPath.toLowerCase();

  if (mode === "custom") {
    if (!customCmd) {
      throw new Error("--custom-cmd is required when --mode=custom");
    }
    const shellBin = platform === "windows" ? "pwsh" : "bash";
    const shellArgs =
      platform === "windows" ? ["-Command", customCmd] : ["-lc", customCmd];
    runCommand(shellBin, shellArgs, {
      env: {
        ...process.env,
        VISUAL_INSTALLER_PATH: installerPath,
        VISUAL_APP_DIR: appDir,
      },
    });
    return;
  }

  if (mode === "deb") {
    if (platform !== "linux") {
      throw new Error("deb installation is only supported on Linux");
    }
    const dpkg = spawnSync("sudo", ["dpkg", "-i", installerPath], {
      stdio: "inherit",
      env: { ...process.env, DEBIAN_FRONTEND: "noninteractive" },
    });
    if (dpkg.status !== 0) {
      runCommand("sudo", ["apt-get", "install", "-f", "-y", "-qq"], {
        env: { ...process.env, DEBIAN_FRONTEND: "noninteractive" },
      });
    }
    return;
  }

  if (mode === "unbound-silent") {
    if (platform !== "windows") {
      try {
        fs.chmodSync(installerPath, 0o755);
      } catch {
        // Ignore chmod failures on read-only mounts.
      }
    }
    runCommand(installerPath, ["--silent"]);
    return;
  }

  if (mode === "archive") {
    if (lower.endsWith(".tar.gz") || lower.endsWith(".tgz")) {
      runCommand("tar", ["-xzf", installerPath, "-C", appDir]);
      return;
    }
    if (lower.endsWith(".zip")) {
      if (platform === "windows") {
        runCommand("pwsh", [
          "-Command",
          `Expand-Archive -LiteralPath '${installerPath.replace(/'/g, "''")}' -DestinationPath '${appDir.replace(/'/g, "''")}' -Force`,
        ]);
      } else {
        const unzipCheck = spawnSync("unzip", ["-o", installerPath, "-d", appDir], {
          stdio: "inherit",
        });
        if (unzipCheck.status !== 0) {
          runCommand("python3", [
            "-c",
            "import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])",
            installerPath,
            appDir,
          ]);
        }
      }
      return;
    }
    if (lower.endsWith(".appimage")) {
      const dst = path.join(appDir, path.basename(installerPath));
      fs.copyFileSync(installerPath, dst);
      fs.chmodSync(dst, 0o755);
      return;
    }
    const dst = path.join(appDir, path.basename(installerPath));
    fs.copyFileSync(installerPath, dst);
  }
}

const NON_APP_EXTS = new Set([
  ".sh",
  ".bash",
  ".zsh",
  ".py",
  ".js",
  ".mjs",
  ".cjs",
  ".ps1",
  ".bat",
  ".cmd",
  ".so",
  ".dylib",
  ".dll",
  ".desktop",
  ".txt",
  ".md",
  ".json",
  ".toml",
  ".yaml",
  ".yml",
]);

function hasNativeBinaryHeader(filePath, platform) {
  let fd = -1;
  try {
    fd = fs.openSync(filePath, "r");
    const buf = Buffer.alloc(4);
    const n = fs.readSync(fd, buf, 0, 4, 0);
    if (n < 4) return false;
    if (platform === "linux") {
      return buf[0] === 0x7f && buf[1] === 0x45 && buf[2] === 0x4c && buf[3] === 0x46;
    }
    if (platform === "macos") {
      const magic = buf.readUInt32BE(0);
      return (
        magic === 0xfeedface ||
        magic === 0xfeedfacf ||
        magic === 0xcefaedfe ||
        magic === 0xcffaedfe ||
        magic === 0xcafebabe
      );
    }
    return true;
  } catch {
    return false;
  } finally {
    if (fd >= 0) {
      try {
        fs.closeSync(fd);
      } catch {
        // ignore
      }
    }
  }
}

function isExecutableFile(filePath, platform) {
  try {
    const stat = fs.statSync(filePath);
    if (!stat.isFile()) return false;
    const base = path.basename(filePath).toLowerCase();
    const ext = path.extname(base);
    if (platform === "windows") {
      return ext === ".exe" && !base.includes("unins");
    }
    if ((stat.mode & 0o111) === 0) return false;
    if (NON_APP_EXTS.has(ext) || base.includes(".so.")) return false;
    return hasNativeBinaryHeader(filePath, platform);
  } catch {
    return false;
  }
}

function walkExecutables(rootDir, platform, maxDepth, out, depth = 0) {
  if (depth > maxDepth || out.length >= 200) return;
  let entries = [];
  try {
    entries = fs.readdirSync(rootDir, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    const full = path.join(rootDir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name.startsWith(".") && depth > 0) continue;
      walkExecutables(full, platform, maxDepth, out, depth + 1);
    } else if (entry.isFile() && isExecutableFile(full, platform)) {
      out.push(full);
    }
  }
}

function probeBinaryCandidates(platform, appDir, binName) {
  const candidates = [];
  const wanted = binName ? binName.toLowerCase() : "";
  const wantedExe =
    platform === "windows" && wanted && !wanted.endsWith(".exe")
      ? `${wanted}.exe`
      : wanted;

  if (appDir && fs.existsSync(appDir)) {
    const found = [];
    walkExecutables(appDir, platform, 3, found);
    for (const f of found) candidates.push(f);
  }

  const searchDirs = [];
  if (platform === "windows") {
    for (const envKey of ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"]) {
      const base = process.env[envKey];
      if (base) {
        searchDirs.push(path.join(base, "Programs"));
        if (binName) searchDirs.push(path.join(base, binName));
      }
    }
  } else if (platform === "macos") {
    searchDirs.push("/Applications", "/usr/local/bin", "/opt/homebrew/bin");
  } else {
    searchDirs.push("/usr/bin", "/usr/local/bin", "/opt");
  }

  if (wantedExe) {
    for (const dir of searchDirs) {
      const direct = path.join(dir, wantedExe);
      if (isExecutableFile(direct, platform)) {
        candidates.push(direct);
      }
      if (dir === "/opt" || dir.endsWith("Programs")) {
        const nested = [];
        walkExecutables(dir, platform, 2, nested);
        for (const f of nested) {
          if (path.basename(f).toLowerCase() === wantedExe) {
            candidates.push(f);
          }
        }
      }
    }
  }

  const unique = [];
  const seen = new Set();
  for (const c of candidates) {
    const norm = path.resolve(c);
    if (!seen.has(norm)) {
      seen.add(norm);
      unique.push(norm);
    }
  }

  let selected = "";
  if (wantedExe) {
    selected =
      unique.find((c) => path.basename(c).toLowerCase() === wantedExe) || "";
  }
  if (!selected && unique.length > 0) {
    const scoreCandidate = (candidatePath) => {
      const b = path.basename(candidatePath).toLowerCase();
      let penalty = 0;
      if (b.includes("unins") || b.includes("uninstall")) penalty += 1000;
      if (b.includes("updater")) penalty += 500;
      if (b.includes("crash") || b.includes("helper") || b.includes("daemon") || b.includes("attacher") || b.includes("injector")) penalty += 400;
      if (/(?:-gui|-ui|-desktop|-showcase)(?:\.exe)?$/.test(b)) penalty -= 100;
      if (b.includes("setup")) penalty += 300;
      if (b.endsWith("-cli") || b.endsWith("-cli.exe")) penalty += 200;
      if (b.includes("installer")) penalty += 50;
      return penalty * 1000 + b.length;
    };
    const ranked = [...unique].sort((a, b) => scoreCandidate(a) - scoreCandidate(b));
    selected = ranked[0] || "";
  }

  return { selected, candidates: unique.slice(0, 20) };
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    printHelp();
    return;
  }

  const platform = detectPlatform();
  const appDir =
    opts.appDir || path.join(os.tmpdir(), "unbound-visual-app");

  if (!opts.installer && !opts.dryRun) {
    throw new Error("Missing --installer (or VISUAL_INSTALLER_PATH)");
  }

  const effectiveMode = resolveMode(
    opts.mode,
    opts.installer || "",
    opts.customCmd,
  );

  if (!opts.dryRun) {
    if (!fs.existsSync(opts.installer)) {
      throw new Error(`Installer file not found: ${opts.installer}`);
    }
    installPackage(effectiveMode, platform, opts.installer, appDir, opts.customCmd);
  }

  const probe = probeBinaryCandidates(platform, appDir, opts.binName);
  const report = {
    status: opts.dryRun ? "dry-run" : probe.selected ? "ok" : "warning",
    platform,
    mode: effectiveMode,
    installer_path: opts.installer,
    app_dir: appDir,
    bin_name: opts.binName,
    binary_path: probe.selected,
    candidates: probe.candidates,
  };

  const jsonText = `${JSON.stringify(report, null, 2)}\n`;
  if (opts.outputJson) {
    fs.mkdirSync(path.dirname(path.resolve(opts.outputJson)), {
      recursive: true,
    });
    fs.writeFileSync(opts.outputJson, jsonText, "utf8");
  }
  process.stdout.write(jsonText);

  if (!opts.dryRun && !probe.selected) {
    process.stderr.write(
      `Warning: installed package processed (${effectiveMode}), but no matching binary was probed.\n`,
    );
  }
}

try {
  main();
} catch (err) {
  process.stderr.write(`${err instanceof Error ? err.message : String(err)}\n`);
  process.exit(1);
}