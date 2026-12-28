/* The dashboard in its own window. Uses the monitor that is running already,
   or starts one and stops it when the window closes. */
"use strict";

const { spawn } = require("node:child_process");
const path = require("node:path");
const { createInterface } = require("node:readline");
const { app, BrowserWindow, dialog, session, shell } = require("electron");

const USUAL = "http://127.0.0.1:8642";
const program = process.env.SYSTEM_MONITOR_PROGRAM || "system-monitor";
let window = null;
let monitor = null;
let ended = null;
let quitting = false;

function fail(error) {
  if (quitting) return;
  console.error(error.message);
  dialog.showErrorBox("System Monitor", error.message);
  app.quit();
}

/** "monitor", "other" program, or "free": what is at the usual address. */
async function atUsualAddress() {
  try {
    const r = await fetch(`${USUAL}/api/snapshot`, { signal: AbortSignal.timeout(3000), redirect: "error" });
    const v = await r.json();
    const known = r.ok ? Array.isArray(v.sensors) && v.version : r.status === 401 && v.error === "wrong or missing token";
    return known ? "monitor" : "other";
  } catch (e) {
    return e.cause?.code === "ECONNREFUSED" ? "free" : "other";
  }
}

/** Start a monitor and return its address. */
function start(port) {
  const env = { ...process.env };
  // This monitor is only for this PC and this window; a token would just be asked for.
  delete env.SYSTEM_MONITOR_TOKEN;
  monitor = spawn(program, ["serve", "--no-open", "--stop-with-input", "--port", String(port)], { env, windowsHide: true });
  monitor.stdin.on("error", () => { /* it ended first */ });
  let said = "";
  monitor.stderr.setEncoding("utf8").on("data", (text) => {
    process.stderr.write(text);
    said = (said + text).slice(-1500);
  });
  return new Promise((done, failed) => {
    const timer = setTimeout(() => failed(new Error("The monitor did not start within 60 seconds.")), 60_000);
    ended = new Promise((over) => {
      monitor.once("error", (e) => {
        monitor = null;
        failed(new Error(`Could not start ${program}: ${e.message}`));
        over();
      });
      monitor.once("close", (code, signal) => {
        monitor = null;
        const error = new Error(`The monitor ended (${signal ?? code}).\n${said}`.trim());
        failed(error);
        if (window) fail(error);
        over();
      });
    });
    createInterface({ input: monitor.stdout }).on("line", (line) => {
      const address = /^System Monitor is running at (http:\/\/127\.0\.0\.1:\d+)$/.exec(line)?.[1];
      if (!address) return;
      clearTimeout(timer);
      done(address);
    });
    ended.then(() => clearTimeout(timer));
  });
}

async function open() {
  const found = await atUsualAddress();
  const origin = found === "monitor" ? USUAL : await start(found === "free" ? 8642 : 0);
  if (quitting) return;

  // Copying text is all the dashboard needs.
  const allowed = (permission, from) => permission === "clipboard-sanitized-write" && from?.startsWith(origin);
  session.defaultSession.setPermissionRequestHandler((_c, permission, answer, details) => answer(allowed(permission, details.requestingUrl)));
  session.defaultSession.setPermissionCheckHandler((_c, permission, from) => allowed(permission, from));
  await session.defaultSession.setProxy({ mode: "direct" });

  window = new BrowserWindow({
    title: "System Monitor", width: 1440, height: 900, backgroundColor: "#131518", autoHideMenuBar: true,
    icon: path.join(__dirname, "../../web/icon-512.png"),
    webPreferences: { nodeIntegration: false, contextIsolation: true, sandbox: true },
  });
  window.on("closed", () => { window = null; });
  // Other pages belong in the browser, not in here.
  const outside = (url) => { if (/^https?:/.test(url)) shell.openExternal(url).catch(console.error); };
  window.webContents.setWindowOpenHandler(({ url }) => {
    // The small window with the plotted sensors is a blank page that the dashboard fills.
    if (url === "" || url === "about:blank") return { action: "allow", overrideBrowserWindowOptions: { alwaysOnTop: true, autoHideMenuBar: true } };
    outside(url);
    return { action: "deny" };
  });
  window.webContents.on("will-navigate", (event) => {
    if (new URL(event.url).origin === origin) return;
    event.preventDefault();
    outside(event.url);
  });
  await window.loadURL(origin);
}

// Electron has this but opens no window for it; without it, the dashboard opens a normal small one.
app.commandLine.appendSwitch("disable-blink-features", "DocumentPictureInPictureAPI");

if (app.requestSingleInstanceLock()) {
  app.on("second-instance", () => {
    if (window?.isMinimized()) window.restore();
    window?.focus();
  });
  app.on("window-all-closed", () => app.quit());
  app.on("before-quit", (event) => {
    if (!monitor) return;
    event.preventDefault();
    if (quitting) return;
    quitting = true;
    // The monitor saves its history and stops a running test when its input closes.
    monitor.stdin.end();
    const timer = setTimeout(() => monitor?.kill("SIGKILL"), 15_000);
    ended.then(() => { clearTimeout(timer); app.quit(); });
  });
  for (const signal of ["SIGTERM", "SIGINT", "SIGHUP"]) process.on(signal, () => app.quit());
  app.whenReady().then(open).catch(fail);
} else {
  app.quit();
}
