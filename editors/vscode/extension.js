// VOS VS Code extension: a thin client over the `vos` CLI.
// Status bar: project, open work session, token ROI (`vos ide status`).
// Hover / command: "why is this file here" (`vos why <file>`).
"use strict";

const vscode = require("vscode");
const { execFile } = require("child_process");
const path = require("path");
const format = require("./lib/format");

const EXEC_TIMEOUT_MS = 15000;
// Session start/stop re-index the project root first, which can take longer.
const SESSION_TIMEOUT_MS = 180000;
const WHY_CACHE_TTL_MS = 60000;

/** @type {vscode.StatusBarItem | undefined} */
let statusItem;
/** @type {NodeJS.Timeout | undefined} */
let timer;
/** @type {any} */
let lastStatus = null;
/** @type {Map<string, {at: number, value: any}>} */
const whyCache = new Map();
/** @type {vscode.OutputChannel | undefined} */
let output;

function config() {
  return vscode.workspace.getConfiguration("vos");
}

/** Runs `vos <args> --json --compact` and resolves with the parsed JSON document. */
function runVosJson(args, cwd, timeoutMs) {
  const cfg = config();
  const exe = cfg.get("path") || "vos";
  const full = [...args, "--json", "--compact"];
  const db = cfg.get("db");
  if (db) full.push("--db", db);
  return new Promise((resolve, reject) => {
    execFile(exe, full, { cwd, timeout: timeoutMs || EXEC_TIMEOUT_MS, windowsHide: true, maxBuffer: 8 * 1024 * 1024 }, (err, stdout, stderr) => {
      // Structured errors are printed as {"error": "..."} on stdout with a non-zero exit code.
      if (stdout && String(stdout).trim()) {
        try {
          resolve(format.parseVosJson(stdout));
        } catch (parseErr) {
          reject(parseErr);
        }
        return;
      }
      if (err) {
        const detail = String(stderr || "").trim() || err.message;
        reject(new Error(detail));
        return;
      }
      reject(new Error("vos printed no output"));
    });
  });
}

function log(message) {
  if (output) output.appendLine(new Date().toISOString() + " " + message);
}

function workspaceRoot() {
  const editor = vscode.window.activeTextEditor;
  if (editor && editor.document.uri.scheme === "file") {
    const folder = vscode.workspace.getWorkspaceFolder(editor.document.uri);
    if (folder) return folder.uri.fsPath;
  }
  const folders = vscode.workspace.workspaceFolders;
  return folders && folders.length ? folders[0].uri.fsPath : undefined;
}

async function refreshStatus() {
  if (!statusItem) return;
  const root = workspaceRoot();
  if (!root) {
    statusItem.hide();
    return;
  }
  try {
    const status = await runVosJson(["ide", "status", root], root);
    lastStatus = status;
    const now = Date.now() / 1000;
    statusItem.text = format.statusText(status, now);
    const tooltip = new vscode.MarkdownString(format.statusTooltip(status, now));
    tooltip.isTrusted = false;
    statusItem.tooltip = tooltip;
    statusItem.command = status.project ? "vos.whyFile" : undefined;
    statusItem.backgroundColor = undefined;
  } catch (err) {
    lastStatus = null;
    statusItem.text = "$(database) VOS: unavailable";
    statusItem.tooltip = "Could not run vos: " + err.message + "\nSet `vos.path` if the binary is not on PATH.";
    statusItem.command = "vos.refresh";
    log("ide status failed: " + err.message);
  }
  statusItem.show();
}

function restartTimer() {
  if (timer) clearInterval(timer);
  const seconds = Number(config().get("refreshIntervalSeconds")) || 0;
  timer = seconds > 0 ? setInterval(() => void refreshStatus(), Math.max(10, seconds) * 1000) : undefined;
}

async function whyFor(fsPath) {
  const cached = whyCache.get(fsPath);
  if (cached && Date.now() - cached.at < WHY_CACHE_TTL_MS) return cached.value;
  const value = await runVosJson(["why", fsPath], path.dirname(fsPath));
  whyCache.set(fsPath, { at: Date.now(), value });
  return value;
}

const hoverProvider = {
  async provideHover(document, position) {
    const cfg = config();
    if (!cfg.get("hover.enabled")) return undefined;
    if (document.uri.scheme !== "file") return undefined;
    if (cfg.get("hover.scope") !== "anywhere" && position.line !== 0) return undefined;
    if (lastStatus && !lastStatus.project) return undefined;
    try {
      const md = format.whyMarkdown(await whyFor(document.uri.fsPath), 5);
      if (!md) return undefined;
      const content = new vscode.MarkdownString(md);
      content.isTrusted = false;
      return new vscode.Hover(content);
    } catch (err) {
      log("why failed for " + document.uri.fsPath + ": " + err.message);
      return undefined;
    }
  },
};

async function whyFileCommand() {
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.uri.scheme !== "file") {
    vscode.window.showInformationMessage("VOS: open a file to ask why it is here.");
    return;
  }
  const fsPath = editor.document.uri.fsPath;
  let why;
  try {
    why = await whyFor(fsPath);
  } catch (err) {
    vscode.window.showWarningMessage("VOS: " + err.message);
    return;
  }
  const items = format.relatedItems(why);
  if (!items.length) {
    vscode.window.showInformationMessage("VOS: no related objects recorded for " + path.basename(fsPath) + ".");
    return;
  }
  const pick = await vscode.window.showQuickPick(items, {
    title: "VOS: related to " + path.basename(fsPath),
    matchOnDetail: true,
  });
  if (!pick) return;
  const base = lastStatus && lastStatus.root ? lastStatus.root : workspaceRoot();
  const target = path.isAbsolute(pick.path) || !base ? pick.path : path.join(base, pick.path);
  try {
    await vscode.window.showTextDocument(vscode.Uri.file(target));
  } catch (err) {
    vscode.window.showWarningMessage("VOS: cannot open " + target + ": " + err.message);
  }
}

async function sessionStartCommand() {
  if (!lastStatus || !lastStatus.project) {
    vscode.window.showWarningMessage("VOS: this workspace is not a registered VOS project.");
    return;
  }
  const note = await vscode.window.showInputBox({ prompt: "Session goal (optional)", placeHolder: "What are you working on?" });
  if (note === undefined) return;
  const args = ["session", "start", lastStatus.project];
  if (note.trim()) args.push("--note", note.trim());
  await runSessionCommand(args, "Session started.");
}

async function sessionStopCommand() {
  if (!lastStatus || !lastStatus.project) {
    vscode.window.showWarningMessage("VOS: this workspace is not a registered VOS project.");
    return;
  }
  await runSessionCommand(["session", "stop", lastStatus.project], "Session stopped.");
}

async function runSessionCommand(args, message) {
  try {
    await runVosJson(args, workspaceRoot(), SESSION_TIMEOUT_MS);
    vscode.window.showInformationMessage("VOS: " + message);
  } catch (err) {
    vscode.window.showWarningMessage("VOS: " + err.message);
  }
  await refreshStatus();
}

function openHudCommand() {
  const exe = config().get("path") || "vos";
  const terminal = vscode.window.createTerminal({ name: "VOS HUD", cwd: workspaceRoot() });
  terminal.show();
  terminal.sendText(quoteArg(exe) + " ui");
}

function quoteArg(value) {
  return /[\s"']/.test(value) ? '"' + value.replace(/"/g, '\\"') + '"' : value;
}

/** @param {vscode.ExtensionContext} context */
function activate(context) {
  output = vscode.window.createOutputChannel("VOS");
  statusItem = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
  statusItem.name = "VOS";
  context.subscriptions.push(
    output,
    statusItem,
    vscode.commands.registerCommand("vos.refresh", () => {
      whyCache.clear();
      return refreshStatus();
    }),
    vscode.commands.registerCommand("vos.whyFile", whyFileCommand),
    vscode.commands.registerCommand("vos.sessionStart", sessionStartCommand),
    vscode.commands.registerCommand("vos.sessionStop", sessionStopCommand),
    vscode.commands.registerCommand("vos.openHud", openHudCommand),
    vscode.languages.registerHoverProvider({ scheme: "file" }, hoverProvider),
    vscode.workspace.onDidSaveTextDocument((doc) => whyCache.delete(doc.uri.fsPath)),
    vscode.workspace.onDidChangeWorkspaceFolders(() => void refreshStatus()),
    vscode.window.onDidChangeActiveTextEditor(() => void refreshStatus()),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration("vos")) {
        whyCache.clear();
        restartTimer();
        void refreshStatus();
      }
    }),
    { dispose: () => timer && clearInterval(timer) },
  );
  restartTimer();
  void refreshStatus();
}

function deactivate() {
  if (timer) clearInterval(timer);
}

module.exports = { activate, deactivate };
