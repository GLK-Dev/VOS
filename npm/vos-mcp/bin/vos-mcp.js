#!/usr/bin/env node
"use strict";

/**
 * Zero-dependency MCP launcher for VOS (`npx -y @glk-dev/vos-mcp`).
 * Resolves `vos` from VOS_BIN, PATH, ~/.vos/bin, or ~/.cargo/bin and forwards
 * all CLI flags (`--profile core`, `--http 127.0.0.1:4174`, `--db ...`) directly
 * to `vos mcp` with zero stdout pollution.
 */

const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawn } = require("node:child_process");

function resolveVosBinary() {
  if (process.env.VOS_BIN && fs.existsSync(process.env.VOS_BIN)) {
    return process.env.VOS_BIN;
  }

  const exe = process.platform === "win32" ? "vos.exe" : "vos";
  const home = os.homedir();
  const candidates = [];

  const pathDirs = (process.env.PATH || "").split(path.delimiter).filter(Boolean);
  for (const dir of pathDirs) {
    candidates.push(path.join(dir, exe));
  }
  candidates.push(path.join(home, ".vos", "bin", exe));
  candidates.push(path.join(home, ".cargo", "bin", exe));

  for (const full of candidates) {
    try {
      if (fs.existsSync(full) && fs.statSync(full).isFile()) {
        return full;
      }
    } catch (_) {
      // Ignore unreadable directories on PATH.
    }
  }
  return null;
}

function buildArgs(rawArgs) {
  // Allow users to pass global `--db <path>` before `mcp` while keeping `mcp` flags intact.
  const globalArgs = [];
  const mcpArgs = [];
  for (let i = 0; i < rawArgs.length; i += 1) {
    const arg = rawArgs[i];
    if (arg === "mcp" && i === 0) {
      continue;
    }
    if (arg === "--db" && i + 1 < rawArgs.length) {
      globalArgs.push("--db", rawArgs[i + 1]);
      i += 1;
    } else if (arg.startsWith("--db=")) {
      globalArgs.push(arg);
    } else {
      mcpArgs.push(arg);
    }
  }
  return [...globalArgs, "mcp", ...mcpArgs];
}

const bin = resolveVosBinary();
if (!bin) {
  const hint =
    process.platform === "win32"
      ? "irm https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.ps1 | iex"
      : "curl -fsSL https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.sh | sh";
  process.stderr.write(
    `[vos-mcp] Could not locate the 'vos' binary on PATH, ~/.vos/bin, or ~/.cargo/bin.\n` +
      `[vos-mcp] Install VOS in one line:\n  ${hint}\n`
  );
  process.exit(127);
}

const childArgs = buildArgs(process.argv.slice(2));
const child = spawn(bin, childArgs, {
  stdio: "inherit",
  env: process.env,
});

child.on("error", (err) => {
  process.stderr.write(`[vos-mcp] Failed to spawn '${bin}': ${err.message}\n`);
  process.exit(1);
});

child.on("exit", (code, signal) => {
  if (signal) {
    process.kill(process.pid, signal);
    return;
  }
  process.exit(code === null ? 0 : code);
});