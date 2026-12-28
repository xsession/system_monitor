"use strict";

const $ = (id) => document.getElementById(id);

/** Build an element. Text always goes in as text, never as markup. */
function el(name, props = {}, ...children) {
  const e = document.createElement(name);
  for (const [k, v] of Object.entries(props)) {
    if (k === "class") e.className = v;
    else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (k in e && typeof v !== "string") e[k] = v;
    else if (v !== null && v !== undefined) e.setAttribute(k, v);
  }
  e.append(...children.filter((c) => c !== null && c !== undefined));
  return e;
}

const store = {
  get(key, fallback) { try { return JSON.parse(localStorage.getItem("sm." + key)) ?? fallback; } catch { return fallback; } },
  set(key, value) { try { localStorage.setItem("sm." + key, JSON.stringify(value)); } catch { /* private window */ } },
};

// ---------------------------------------------------------------- server

let token = new URLSearchParams(location.hash.slice(1)).get("token");
if (token) {
  sessionStorage.setItem("sm.token", token);
  history.replaceState(null, "", location.pathname);
} else {
  token = sessionStorage.getItem("sm.token");
}

let asking = null;
function askToken() {
  asking ??= new Promise((done) => {
    const dialog = $("token-dialog");
    dialog.addEventListener("close", () => {
      token = $("token").value;
      sessionStorage.setItem("sm.token", token);
      asking = null;
      done();
    }, { once: true });
    dialog.showModal();
  });
  return asking;
}

async function request(path, method = "GET", body) {
  const headers = { "X-System-Monitor": "1" };
  if (token) headers.Authorization = "Bearer " + token;
  const raw = typeof body === "string";
  if (body !== undefined) headers["Content-Type"] = raw ? "text/plain" : "application/json";
  const r = await fetch(path, { method, headers, body: body === undefined || raw ? body : JSON.stringify(body) });
  if (r.status === 401) {
    await askToken();
    return request(path, method, body);
  }
  if (!r.ok) {
    const text = await r.text();
    let message = text;
    try { message = JSON.parse(text).error ?? text; } catch { /* plain text */ }
    throw new Error(message || `The monitor answered ${r.status}`);
  }
  return r;
}
const api = async (...args) => (await request(...args)).json();

function save(blob, name) {
  // The Android app has no download manager for blobs; it saves files itself.
  if (window.AndroidFiles) {
    const reader = new FileReader();
    reader.onload = () => window.AndroidFiles.save(name, blob.type, reader.result.split(",")[1]);
    reader.readAsDataURL(blob);
    return;
  }
  const url = URL.createObjectURL(blob);
  const a = el("a", { href: url, download: name });
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10000);
}

async function download(path, body, method = "POST") {
  const r = await request(path, method, body);
  const name = /filename="([^"]+)"/.exec(r.headers.get("content-disposition") ?? "")?.[1] ?? "export";
  save(await r.blob(), name);
}

let problem = null;
function fail(e) { problem = e.message; showBanner(); }
/** Run an action from a button and show what went wrong, if anything. */
const act = (f) => async (event) => {
  event?.preventDefault?.();
  problem = null;
  showBanner();
  try { await f(event); } catch (e) { fail(e); }
};

/** What an alert says about its sensor. */
function said(a, raised) {
  const value = format(a.kind, a.value);
  switch (a.op) {
    case "missing": return raised ? "stopped reporting" : "reports again";
    case "stalls": return raised ? "stands still although it is hot" : `is fine again (${value})`;
    case "rises": return a.threshold > 0 ? `grew from ${format(a.kind, a.threshold)} to ${value}` : `is at ${value}`;
    default: return `is ${raised ? "" : "back "}at ${value}`;
  }
}

// ---------------------------------------------------------------- text

function format(kind, v) {
  if (v === null || v === undefined) return "–";
  if (kind === "data" || kind === "throughput") {
    let unit = 0;
    while (Math.abs(v) >= 1024 && unit < 4) { v /= 1024; unit++; }
    return `${v.toFixed(unit && Math.abs(v) < 100 ? 1 : 0)} ${["B", "KiB", "MiB", "GiB", "TiB"][unit]}${kind === "throughput" ? "/s" : ""}`;
  }
  if (kind === "duration") {
    if (v < 60) return `${Math.round(v)} s`;
    if (v < 3600) return `${Math.floor(v / 60)} min`;
    if (v < 172800) return `${Math.floor(v / 3600)} h ${Math.floor((v % 3600) / 60)} min`;
    return `${Math.floor(v / 86400).toLocaleString()} d ${Math.floor((v % 86400) / 3600)} h`;
  }
  const [digits, unit] = {
    temperature: [1, "°C"], voltage: [3, "V"], current: [3, "A"], power: [1, "W"], energy: [1, "Wh"],
    fan: [0, "RPM"], clock: [0, "MHz"], load: [1, "%"], level: [1, "%"], count: [Number.isInteger(v) ? 0 : 2, ""],
  }[kind] ?? [1, ""];
  return `${v.toFixed(digits)}${unit ? " " + unit : ""}`;
}

const KINDS = {
  temperature: "Temperature", voltage: "Voltage", current: "Current", power: "Power", energy: "Energy", fan: "Fan speed",
  clock: "Clock", load: "Load", level: "Fill level", data: "Data", throughput: "Throughput", duration: "Time", count: "Count",
};
const CATEGORIES = { cpu: "CPU", gpu: "GPU", memory: "Memory", storage: "Storage", network: "Network", battery: "Battery", board: "Motherboard" };
const FORMATS = { csv: "CSV", xlsx: "Excel (XLSX)", json: "JSON", jsonl: "JSON Lines", tsv: "TSV", md: "Markdown", html: "Web page (HTML)" };
const OUTCOMES = {
  passed: ["good", "✓", "Passed"], errors: ["critical", "✕", "Errors found"], overheated: ["warning", "!", "Too hot"],
  cancelled: ["", "–", "Stopped"], unavailable: ["", "?", "Could not run"],
};
const DRIVER = {
  ok: ["good", "✓", "OK"], info: ["", "i", "Note"], warning: ["warning", "!", "Attention"],
  missing: ["critical", "✕", "No driver"], failed: ["critical", "✕", "Failed"],
};
const badge = ([tone, icon, text]) => el("span", { class: "status " + tone, "data-icon": icon }, text);
const score = (v) => (v >= 100 ? v.toFixed(0) : v >= 10 ? v.toFixed(1) : v.toFixed(2));
const title = (s) => `${s.device} · ${s.name}`;

// ---------------------------------------------------------------- pages

const PAGES = { overview: "Overview", sensors: "Sensors", graphs: "Graphs", memory: "Memory", benchmarks: "Tests", drivers: "Drivers", network: "Network", disks: "Disks", health: "Health", alerts: "Alerts", hardware: "Hardware" };
const ICONS = {
  overview: "M2 2h6v6H2zM10 2h6v3h-6zM10 7h6v9h-6zM2 10h6v6H2z",
  sensors: "M7 10.5V3.5a2 2 0 0 1 4 0v7a3.5 3.5 0 1 1-4 0zM9 6v7",
  graphs: "M2 2v14h14M4.5 12l3-4 3 2 4.5-6",
  memory: "M2 5h14v8H2zM5 5v3M9 5v3M13 5v3M4 13v2M8 13v2M12 13v2",
  benchmarks: "M3.5 13.5a7 7 0 1 1 11 0M9 10l3.5-4M9 10.5v.01M5 16h8",
  drivers: "M5 5h8v8H5zM7 5V2M11 5V2M7 16v-3M11 16v-3M5 7H2M5 11H2M16 7h-3M16 11h-3",
  network: "M9 2v4M6.5 6h5v4h-5zM9 10v2M3.5 12h11M3.5 12v2M14.5 12v2M2 14h3v2H2zM13 14h3v2h-3z",
  disks: "M2 4.5a7 2.5 0 0 1 14 0a7 2.5 0 0 1-14 0M2 4.5v9a7 2.5 0 0 0 14 0v-9M2 9a7 2.5 0 0 0 14 0",
  health: "M2 9h3.5l2-5 3 10 2-5H16",
  alerts: "M4 13V8a5 5 0 0 1 10 0v5l1.5 1.5h-13zM7.5 16.5h3",
  hardware: "M2 3h14v9H2zM6 15.5h6M9 12v3.5",
};
let page = "overview";
let snap = null;
let holding = false;
const sensor = (id) => snap?.sensors.find((s) => s.id === id);
const local = (s) => !s.id.startsWith("remote/");

function showPage(name) {
  page = name;
  store.set("page", name);
  for (const p of Object.keys(PAGES)) $(p).hidden = p !== name;
  for (const b of $("rail").children) {
    if (b.dataset.page === name) b.setAttribute("aria-current", "page");
    else b.removeAttribute("aria-current");
  }
  $("page-name").textContent = PAGES[name];
  tooltip.hide();
  ({ benchmarks: loadBenchmarks, drivers: () => loadDrivers(false), disks: () => loadDisks(), memory: () => loadMemory(), health: () => loadHealth(false), network: loadNetwork, alerts: loadAlerts, hardware: loadHardware, sensors: loadTuning })[name]?.()?.catch(fail);
  render();
}

function render() {
  if (!snap) return;
  showBanner();
  renderShell();
  if (page === "overview") renderOverview();
  if (page === "sensors") renderSensors();
  if (page === "graphs") renderGraphs().catch(() => {});
  if (page === "benchmarks") { renderRunning(); renderQuick(); }
  renderFloating();
}

/** Toolbar and status bar. */
function renderShell() {
  const t = snap.test, shown = snap.sensors.filter((s) => s.value !== null).length;
  $("test-pill").textContent = t ? (t.cooling_down ? "Cooling" : "Testing") : "Idle";
  $("test-pill").classList.toggle("running", Boolean(t));
  $("test-text").textContent = t ? `${t.position}/${t.total} ${Math.floor(t.elapsed)}/${t.config.seconds} s${t.errors ? ` · ${t.errors} errors` : ""}` : "";
  $("stop-test").hidden = !t;
  $("log").textContent = snap.logging ? "Stop logging" : "Start logging";
  $("log").setAttribute("aria-pressed", String(Boolean(snap.logging)));
  $("status-log").textContent = snap.logging ? `logging ${snap.logging.rows} rows to ${snap.logging.path}` : "";
  $("status-poll").textContent = `${holding ? "held at" : "poll"} ${snap.ticks} · every ${snap.interval_ms} ms`;
  const n = snap.alerts.length;
  $("status-alerts").replaceChildren(el("i", { class: `dot ${n ? "critical" : "good"}` }), n ? `${n} alert${n === 1 ? "" : "s"}` : "no alerts");
  $("status-sensors").textContent = `${shown} sensors`;
  $("status-version").textContent = `v${snap.version}`;
  $("status-host").textContent = `${location.host}`;
}

let bannerText = "";
function showBanner() {
  const alerts = (snap?.alerts ?? []).map((a) => `${a.rule}: ${a.label} ${said(a, true)}`);
  const lines = [problem, snap?.log_error, ...alerts].filter(Boolean);
  const text = lines.join("\n");
  if (text === bannerText) return; // Do not make screen readers repeat it.
  bannerText = text;
  $("banner").hidden = !lines.length;
  $("banner").replaceChildren(...lines.map((l) => el("div", {}, l)));
}

const announced = new Set();
/** Desktop notifications for alerts that are new since the last look. */
function announce(first) {
  const now = new Map(snap.alerts.map((a) => [`${a.rule}|${a.sensor}`, a]));
  for (const k of announced) if (!now.has(k)) announced.delete(k);
  for (const [k, a] of now) {
    if (announced.has(k)) continue;
    announced.add(k);
    if (!first && store.get("notify", false) && window.Notification?.permission === "granted") {
      new Notification(a.rule, { body: `${a.label} ${said(a, true)}${a.busiest ? `\n${a.busiest.join(", ")}` : ""}`, tag: k });
    }
  }
}

async function poll() {
  try {
    const next = await api("api/snapshot");
    const wasTesting = snap?.test;
    if (!holding || Boolean(wasTesting) !== Boolean(next.test)) snap = next;
    else snap = { ...snap, test: next.test, alerts: next.alerts, logging: next.logging };
    announce(false);
    $("connection").replaceChildren(el("i", { class: "dot good" }), "connected");
    if (wasTesting && !next.test) await loadReports();
    if (page === "network") await loadNetwork();
    if (page === "disks") await followDisks();
    if (page === "memory") await followMemory();
    if (page === "alerts") renderEvents((await api("api/alerts")).events);
    render();
  } catch {
    $("connection").replaceChildren(el("i", { class: "dot critical" }), "not connected, trying again");
  }
  setTimeout(poll, document.hidden && !floating ? 5000 : Math.max(500, snap?.interval_ms ?? 1000));
}

const head = (...names) => el("thead", {}, el("tr", {}, ...names.map((h) => (h.startsWith(">") ? el("th", { class: "n" }, h.slice(1)) : el("th", {}, h)))));

// ---------------------------------------------------------------- overview

/** The figures worth a tile, given what this machine has. */
function highlights() {
  const live = snap.sensors.filter((s) => s.value !== null && local(s) && !s.hidden);
  const get = (id) => live.find((s) => s.id === id);
  const hottest = (list) => list.filter((s) => s.kind === "temperature").sort((a, b) => b.value - a.value)[0];
  const tiles = [];
  const add = (label, s, detail = "") => s && tiles.push({ label, s, detail });
  add("CPU load", get("cpu/load"), get("cpu/clock") && format("clock", get("cpu/clock").value) + " average");
  add("CPU temperature", hottest(live.filter((s) => s.category === "cpu")));
  add("CPU power", live.find((s) => s.name === "CPU package power"));
  const memory = get("memory/used-percent");
  add("Memory in use", memory, memory && `${format("data", get("memory/used").value)} of ${format("data", get("memory/total").value)}`);
  for (const device of new Set(live.filter((s) => s.category === "gpu").map((s) => s.device))) {
    const own = live.filter((s) => s.device === device);
    const by = (kind, name = "") => own.find((s) => s.kind === kind && s.name.includes(name));
    const main = by("temperature") ?? by("load") ?? by("clock");
    const extra = [by("load", "Core"), by("power"), by("level", "Memory")].filter((s) => s && s !== main);
    add(device, main, extra.map((s) => (s.kind === "level" ? "memory " : "") + format(s.kind, s.value)).join(" · "));
  }
  add("Hottest drive", hottest(live.filter((s) => s.category === "storage")));
  const busiest = live.filter((s) => s.id.endsWith("/busy")).sort((a, b) => b.value - a.value)[0];
  add("Busiest drive", busiest, busiest?.device);
  const down = live.filter((s) => s.id.startsWith("net/") && s.id.endsWith("/down")).sort((a, b) => b.value - a.value)[0];
  add("Download", down, down?.device);
  add("Battery", live.find((s) => s.id.startsWith("battery/") && s.name === "Charge"));
  return tiles;
}


const tileNodes = new Map();
let sparks = { tick: 0 };
const tooHot = (s) => s.kind === "temperature" && s.value >= (s.limit ?? 95) - 5;

let order = "cpu";
/** Groups the user opened or closed; the others follow `open`. */
const unfolded = store.get("unfolded", {});
/** The busiest programs, by the column the user picked, with a look inside containers and interpreters. */
function renderPrograms() {
  const columns = [["cpu", "CPU", "load"], ["memory", "Memory", "data"], ["disk", "Disk", "throughput"], ["gpu", "GPU", "load"], ["gpu_memory", "GPU mem", "data"]]
    .filter(([key]) => key === "cpu" || snap.processes.some((p) => p[key] !== undefined));
  if (!columns.some(([key]) => key === order)) order = "cpu";
  const sorted = (l) => [...l].sort((a, b) => (b[order] ?? -1) - (a[order] ?? -1));
  const keyOf = (name, container) => `${container ? "container" : "program"}:${name}`;
  const inside = new Map();
  for (const p of snap.processes) {
    const key = keyOf(p.container ?? p.runtime ?? p.name, p.container);
    inside.set(key, [...(inside.get(key) ?? []), p]);
  }
  const cells = (p) => columns.map(([key, , kind]) => el("td", { class: `n${key === order ? " now" : ""}` }, format(kind, p[key])));
  const about = (p) => `${p.name}, process ${p.pid}`;
  const rows = sorted(snap.groups).slice(0, 20).flatMap((g) => {
    const key = keyOf(g.name, g.container), all = sorted(inside.get(key) ?? []);
    // One process on its own needs no group around it.
    if (g.count === 1 && all.length && !g.container) {
      const p = all[0];
      return [el("tr", { class: "data", "data-pid": p.pid }, el("td", { class: "name", title: about(p) }, p.script ?? p.name, p.script ? el("span", { class: "of" }, p.runtime) : null), ...cells(p))];
    }
    const open = unfolded[key] ?? Boolean(g.open);
    const toggle = () => { unfolded[key] = !open; store.set("unfolded", unfolded); renderPrograms(); };
    const shown = open ? all.slice(0, 5) : [], more = g.count - shown.length;
    return [
      el("tr", { class: "data" }, el("td", { class: "name" }, el("button", { class: "fold", "aria-expanded": String(open), "data-fold": key, onclick: toggle }, `${open ? "▾" : "▸"} ${g.name}`),
        el("span", { class: "of" }, g.container ? `container${g.count > 1 ? ` ×${g.count}` : ""}` : `×${g.count}`)), ...cells(g)),
      ...shown.map((p) => el("tr", { class: "data inside", "data-pid": p.pid }, el("td", { class: "name", title: about(p) }, p.script ?? p.name, el("span", { class: "of" }, g.container && p.script ? p.runtime : p.pid)), ...cells(p))),
      open && more > 0 ? el("tr", { class: "inside" }, el("td", { class: "muted", colspan: columns.length + 1 }, `and ${more} more`)) : null,
    ].filter(Boolean);
  });
  const focused = document.activeElement?.dataset?.fold;
  $("processes").replaceChildren(el("thead", {}, el("tr", {}, el("th", {}, "Program"), ...columns.map(([key, name]) =>
    el("th", { class: "n", "aria-sort": key === order ? "descending" : "none" }, el("button", { class: "x", title: `Sort by ${name}`, onclick: () => { order = key; renderPrograms(); } }, name))))),
  el("tbody", {}, ...rows));
  if (focused) [...$("processes").querySelectorAll("[data-fold]")].find((b) => b.dataset.fold === focused)?.focus();
}

/** A small table of sensors: name, now and highest. */
function mini(id, list, empty) {
  $(id).replaceChildren(head("Sensor", ">Now", ">Highest"), el("tbody", {}, ...(list.length ? list.map((s) => el("tr", { class: "data", "data-sensor": s.id },
    el("td", { class: "name", title: title(s) }, title(s)), el("td", { class: `n now${tooHot(s) ? " hot" : ""}` }, format(s.kind, s.value)),
    el("td", { class: "n" }, format(s.kind, s.max)))) : [el("tr", {}, el("td", { colSpan: 3, class: "muted" }, empty))])));
}

function renderOverview() {
  const tiles = highlights();
  const used = tiles.map(({ label, s, detail }) => {
    let t = tileNodes.get(label);
    if (!t) {
      t = { value: el("div", { class: "value" }), detail: el("div", { class: "detail" }), spark: svg("svg", { "aria-hidden": "true" }) };
      t.root = el("div", { class: "tile" }, el("div", { class: "label", title: label }, label), t.value, t.detail, t.spark);
      tileNodes.set(label, t);
    }
    t.root.dataset.sensor = s.id;
    t.value.textContent = format(s.kind, s.value);
    t.detail.textContent = detail || s.name;
    return t;
  });
  const roots = used.map((t) => t.root);
  const host = $("tiles");
  if (roots.length !== host.children.length || roots.some((r, i) => host.children[i] !== r)) host.replaceChildren(...roots);
  if (snap.ticks !== sparks.tick) {
    sparks.tick = snap.ticks;
    const ids = tiles.map((t) => t.s.id);
    api("api/history", "POST", { ids, seconds: 120 }).then((h) => used.forEach((t, i) => sparkline(t.spark, h.series[ids[i]] ?? []))).catch(() => {});
  }

  const live = snap.sensors.filter((s) => s.value !== null && !s.hidden);
  const own = live.filter(local);
  const threads = own.filter((s) => /^cpu\/\d+\/load$/.test(s.id));
  $("threads").replaceChildren(...threads.map((s) => {
    const n = s.id.split("/")[1], clock = sensor(`cpu/${n}/clock`);
    return el("div", { "data-sensor": s.id }, el("span", { class: "muted" }, n), el("div", { class: "meter" }, el("i", { class: s.value > 85 ? "high" : "", style: `width:${Math.min(100, s.value)}%` })),
      el("span", {}, format("load", s.value)), el("span", { class: "muted" }, clock?.value ? String(Math.round(clock.value)) : ""));
  }));
  $("cpu-summary").textContent = threads.length ? `${threads.length} threads · ${format("load", sensor("cpu/load")?.value)}` : "";
  renderPrograms();
  mini("hot", live.filter((s) => s.kind === "temperature").sort((a, b) => b.value - a.value), "No temperature sensor can be read.");
  const kinds = ["power", "fan", "voltage", "current"];
  mini("supply", live.filter((s) => kinds.includes(s.kind)).sort((a, b) => kinds.indexOf(a.kind) - kinds.indexOf(b.kind)), "No such sensor can be read.");
  const get = (list, key) => list.find((s) => s.id.endsWith(key))?.value;
  const cells = (list, keys) => keys.map(([key, kind]) => el("td", { class: "n" }, format(kind, get(list, key))));
  const groups = (prefix) => [...new Set(own.filter((s) => s.id.startsWith(prefix)).map((s) => s.device))].map((d) => [d, own.filter((s) => s.device === d && s.id.startsWith(prefix))]);
  const io = groups("io/").map(([d, l]) => el("tr", { class: "data" }, el("td", { class: "name", title: d }, d), ...cells(l, [["/busy", "load"], ["/read", "throughput"], ["/write", "throughput"]])));
  const space = own.filter((s) => s.id.startsWith("disk") && s.kind === "level");
  $("drives").replaceChildren(head("Drive", ">Busy", ">Read", ">Write"), el("tbody", {}, ...io),
    el("tbody", {}, ...space.map((s) => el("tr", { class: "data", "data-sensor": s.id }, el("td", { class: "name", title: title(s) }, s.device),
      el("td", { colSpan: 3 }, el("div", { class: "meter", title: `${format("level", s.value)} full` }, el("i", { class: s.value > 90 ? "high" : "", style: `width:${s.value}%` })))))));
  $("networks").replaceChildren(head("Adapter", ">Down", ">Up"), el("tbody", {}, ...groups("net/").map(([d, l]) => [d, l, (get(l, "/down") ?? 0) + (get(l, "/up") ?? 0)])
    .sort((a, b) => b[2] - a[2]).map(([d, l]) => el("tr", { class: "data" }, el("td", { class: "name", title: d }, d), ...cells(l, [["/down", "throughput"], ["/up", "throughput"]])))));
  $("notes").replaceChildren(...snap.notes.map((n) => el("p", { class: "note" }, n)));
}

// ---------------------------------------------------------------- sensors

let plotted = store.get("plotted", null);
function setPlotted(ids) {
  plotted = ids;
  store.set("plotted", ids);
  render();
}
const togglePlot = (id, on) => setPlotted(on ? [...plotted.filter((p) => p !== id), id] : plotted.filter((p) => p !== id));

let tuning = { adjust: {}, custom: [] };
let picked = null;
let shut = new Set(store.get("shut", []));
async function loadTuning() {
  tuning = await api("api/tuning");
  renderCustoms();
  inspect(picked);
}
async function saveTuning(next) {
  await api("api/tuning", "PUT", next);
  await loadTuning();
}

function renderCustoms() {
  $("customs").replaceChildren(...tuning.custom.map((c, i) => el("div", { class: "bar", style: "padding:1px 0" },
    el("span", { style: "flex:1", title: c.sensors.join("\n") }, c.name, el("small", {}, `${c.op} of ${c.sensors.length} sensor${c.sensors.length === 1 ? "" : "s"}`)),
    el("button", { type: "button", class: "x", "aria-label": `Delete ${c.name}`, onclick: act(() => saveTuning({ ...tuning, custom: tuning.custom.filter((_, j) => j !== i) })) }, "×"))));
}

/** The panel on the right: one sensor in detail, with the user's corrections. */
function inspect(id) {
  picked = id;
  for (const [k, row] of sensorRows.rows) row.root.classList.toggle("selected", k === id);
  const s = sensor(id);
  if (!s) {
    $("inspected").replaceChildren(el("p", { class: "muted" }, "Click a sensor to see its recent course and to rename, correct or hide it. Ticked sensors are plotted on the Graphs page."));
    return;
  }
  const a = tuning.adjust[id] ?? {};
  const field = (label, name, props) => el("label", { class: "field" }, el("span", {}, label), el("input", { name, ...props }));
  const adjust = act(async (e) => {
    const f = e.target.elements, n = (v) => (v === "" ? null : Number(v)), next = { ...tuning.adjust };
    delete next[id];
    const mine = { name: f.name.value.trim() || null, hidden: f.hide.checked, scale: n(f.scale.value), offset: n(f.offset.value) };
    if (mine.name || mine.hidden || mine.scale !== null || mine.offset !== null) next[id] = mine;
    await saveTuning({ ...tuning, adjust: next });
  });
  $("inspected").replaceChildren(
    el("b", {}, s.name), el("small", {}, s.device), el("div", { id: "inspected-chart" }),
    el("form", { onsubmit: adjust },
      field("Shown name", "name", { value: a.name ?? "", placeholder: s.name, maxlength: "200" }),
      field("Multiply by", "scale", { type: "number", step: "any", value: a.scale ?? "", placeholder: "1" }),
      field("Then add", "offset", { type: "number", step: "any", value: a.offset ?? "", placeholder: "0" }),
      el("label", { class: "field" }, el("span", {}, "Hide"), el("input", { name: "hide", type: "checkbox", checked: Boolean(a.hidden) })),
      el("div", { class: "bar", style: "padding:4px 0" }, el("button", {}, "Apply"))),
    el("small", { style: "overflow-wrap:anywhere" }, `id ${s.id}`));
  drawInspected();
}

let inspectedTick = 0;
async function drawInspected() {
  const s = sensor(picked), host = $("inspected-chart");
  if (!s || !host || host.firstChild?.isBusy?.()) return;
  inspectedTick = snap.ticks;
  const h = await api("api/history", "POST", { ids: [s.id], seconds: 300 });
  if (!host.isConnected) return;
  lineChart(host, { times: h.times, series: [{ name: s.name, color: css("--s1"), values: h.series[s.id] ?? [] }], format: (v) => format(s.kind, v),
    limit: s.limit === null ? null : { name: "Limit", value: s.limit }, binary: ["data", "throughput"].includes(s.kind), label: `${s.name}, last 5 minutes`, height: 130 });
}

let sensorRows = { key: "", rows: new Map() };
function renderSensors() {
  const words = $("filter").value.toLowerCase().split(/\s+/).filter(Boolean);
  const category = $("category").value, all = $("show-hidden").checked;
  const list = snap.sensors.filter((s) => (all || !s.hidden) && (!category || s.category === category) && words.every((w) => `${title(s)} ${KINDS[s.kind]}`.toLowerCase().includes(w)));
  const key = list.map((s) => `${s.id}|${s.name}|${s.hidden}`).join("\n") + [...shut].join("\n");
  if (key !== sensorRows.key) {
    // Rebuild only when the set changes, so ticking and scrolling stay undisturbed.
    sensorRows = { key, rows: new Map() };
    const body = el("tbody");
    for (const device of new Set(list.map((s) => s.device))) {
      const closed = shut.has(device) && !words.length;
      const toggle = () => { shut.has(device) ? shut.delete(device) : shut.add(device); store.set("shut", [...shut]); renderSensors(); };
      body.append(el("tr", { class: `group${closed ? " shut" : ""}`, onclick: toggle }, el("td", { colSpan: 6 }, device)));
      if (closed) continue;
      for (const s of list.filter((s) => s.device === device)) {
        const cells = Array.from({ length: 5 }, (_, i) => el("td", { class: i ? "n" : "n now" }));
        const box = el("input", { type: "checkbox", "aria-label": `Plot ${title(s)}`, onclick: (e) => e.stopPropagation(), onchange: () => togglePlot(s.id, box.checked) });
        const name = el("button", { class: "x", style: "color:inherit;padding:0 2px", onclick: () => inspect(s.id) }, s.name);
        const root = el("tr", { class: `data${s.hidden ? " is-hidden" : ""}`, "data-sensor": s.id, title: s.id, onclick: () => inspect(s.id) }, el("td", {}, box, " ", name), ...cells);
        root.classList.toggle("selected", s.id === picked);
        body.append(root);
        sensorRows.rows.set(s.id, { cells, box, root });
      }
    }
    $("sensor-table").replaceChildren(head("Sensor", ">Now", ">Lowest", ">Highest", ">Average", ">Limit"), body);
  }
  for (const s of list) {
    const row = sensorRows.rows.get(s.id);
    if (!row) continue;
    [s.value, s.min, s.max, s.avg, s.limit].forEach((v, i) => { row.cells[i].textContent = format(s.kind, v); });
    row.cells[0].classList.toggle("hot", s.value !== null && tooHot(s));
    row.box.checked = plotted.includes(s.id);
  }
  $("sensor-count").textContent = `${list.length} of ${snap.sensors.length}`;
  if (!$("inspected").children.length) inspect(picked);
  if (picked && snap.ticks >= inspectedTick + 2) drawInspected().catch(() => {});
}

// ---------------------------------------------------------------- graphs
/** Colours stay with a sensor for as long as it is plotted. */
const colours = new Map();
function colour(id, group) {
  for (const k of colours.keys()) if (!plotted.includes(k)) colours.delete(k);
  if (!colours.has(id)) {
    const taken = group.map((g) => colours.get(g)).filter((c) => c !== undefined);
    colours.set(id, [1, 2, 3, 4, 5, 6, 7, 8].find((n) => !taken.includes(n)) ?? 8);
  }
  return css(`--s${colours.get(id)}`);
}


/** Times on a long axis need their date. */
const moment = (t, seconds) => (seconds <= 86400 ? new Date(t).toLocaleTimeString()
  : new Date(t).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }));

/** The programs that were busy at the time clicked in a chart. */
async function showThen(time) {
  const p = await api(`api/programs?time=${Math.round(time)}`);
  $("then").dataset.used = "1";
  if (!p) {
    $("then-time").textContent = new Date(time).toLocaleString();
    $("then-table").replaceChildren(el("tbody", {}, el("tr", {}, el("td", { class: "muted" }, "Nothing was recorded then."))));
    return;
  }
  const minutes = p.step / 60000;
  $("then-time").textContent = `${new Date(p.time).toLocaleString()}, average over ${minutes === 1 ? "a minute" : `${minutes} minutes`}`;
  const gpu = p.programs.some((x) => x.gpu !== undefined);
  $("then-table").replaceChildren(head("Program", ">CPU", ">Memory", ...(gpu ? [">GPU"] : [])), el("tbody", {}, ...p.programs.map((x) => el("tr", { class: "data" },
    el("td", { class: "name" }, x.name), el("td", { class: "n now" }, format("load", x.cpu)), el("td", { class: "n" }, format("data", x.memory)), ...(gpu ? [el("td", { class: "n" }, format("load", x.gpu))] : [])))));
}

let graphKey = "";
let fetched = { key: "", at: 0, data: null };
const graphs = new Map();
async function renderGraphs() {
  await Promise.all([renderSensorGraphs(), renderCores(), renderUsage()]);
}
async function renderSensorGraphs() {
  const chosen = plotted.map(sensor).filter(Boolean);
  const lanes = $("lanes").checked;
  const all = snap.sensors.map((s) => `${s.id}|${s.name}`).join("\n") + "|" + plotted.join("\n") + document.documentElement.dataset.theme;
  // One axis per chart: every kind of quantity gets its own, eight lines at most.
  const charts = [];
  for (const kind of Object.keys(KINDS)) {
    const own = chosen.filter((s) => s.kind === kind), size = lanes ? 1 : 8;
    for (let i = 0; i < own.length; i += size) charts.push({ key: `${kind}${i}/${size}`, kind, sensors: own.slice(i, i + size) });
  }
  for (const c of charts) for (const s of c.sensors) colour(s.id, c.sensors.map((x) => x.id));
  if (all !== graphKey) {
    graphKey = all;
    const groups = Object.entries(CATEGORIES).map(([c, name]) => el("optgroup", { label: name },
      ...snap.sensors.filter((s) => s.category === c && !s.hidden && !plotted.includes(s.id)).map((s) => el("option", { value: s.id }, title(s)))));
    $("add-sensor").replaceChildren(el("option", { value: "" }, "Add a sensor…"), ...groups.filter((g) => g.children.length));
    $("channel-list").replaceChildren(...chosen.map((s) => el("label", { title: title(s), "data-sensor": s.id },
      el("input", { type: "checkbox", checked: true, onchange: () => togglePlot(s.id, false) }),
      el("i", { class: "key", style: `background:var(--s${colours.get(s.id)});margin:0` }), el("span", {}, title(s)), el("b", { "data-id": s.id }))));
  }
  for (const b of $("channel-list").querySelectorAll("b")) { const s = sensor(b.dataset.id); b.textContent = format(s?.kind, s?.value); }
  if (!charts.length) {
    graphs.clear();
    $("charts").replaceChildren(el("p", { class: "empty" }, "Add a sensor on the left, or tick some on the Sensors page."));
    $("channel-stats").replaceChildren();
    return;
  }
  if (holding && graphs.size === charts.length && [...graphs.keys()].every((k) => charts.some((c) => c.key === k)) && graphs.heldRange === $("range").value) return;
  graphs.heldRange = $("range").value;
  if (!$("then").dataset.used) $("then-table").replaceChildren(el("tbody", {}, el("tr", {}, el("td", { class: "muted" }, "Click in a chart to see which programs were busy at that time."))));
  const seconds = Number($("range").value), ids = chosen.map((s) => s.id), key = seconds + ids.join("\n");
  // Long ranges gain a point a minute, so asking every second would be a waste.
  if (seconds <= 3600 || fetched.key !== key || Date.now() - fetched.at > 60000) {
    const answer = await api("api/history", "POST", { ids, seconds });
    fetched = { key, at: Date.now(), data: answer };
  }
  const data = fetched.data;
  if (page !== "graphs") return;
  for (const [k, g] of graphs) if (!charts.some((c) => c.key === k)) { g.root.remove(); graphs.delete(k); }
  if (!graphs.size) $("charts").replaceChildren();
  const height = Math.max(lanes ? 90 : 150, Math.floor(($("graphs").clientHeight - 210 - 24 * chosen.length) / charts.length / ($("show-cores").checked || $("show-usage").checked ? 1.8 : 1)) - 60);
  for (const c of charts) {
    let g = graphs.get(c.key);
    if (!g) {
      g = { host: el("div", { class: "plot" }), legend: el("div", { class: "legend" }) };
      const button = (type) => el("button", { onclick: act(() => saveChart(g, type)) }, type.toUpperCase());
      g.root = el("div", { class: "panel sized" }, el("div", { class: "chart-head" }, el("h2", {}, KINDS[c.kind]), button("png"), button("svg")), g.host, g.legend);
      stretch(g.root, "--chart", "the charts", 100);
      graphs.set(c.key, g);
      $("charts").append(g.root);
    }
    if (g.chart?.isBusy()) continue; // Hold still while someone reads the values.
    g.series = c.sensors.map((s) => ({ name: title(s), color: css(`--s${colours.get(s.id)}`), values: data.series[s.id] ?? [], low: data.low?.[s.id], high: data.high?.[s.id] }));
    g.title = c.sensors.length === 1 ? title(c.sensors[0]) : KINDS[c.kind];
    g.root.querySelector("h2").textContent = g.title;
    const limits = new Set(c.sensors.map((s) => s.limit));
    const limit = limits.size === 1 && c.sensors[0].limit !== null ? { name: "Limit", value: c.sensors[0].limit } : null;
    g.chart = lineChart(g.host, {
      times: data.times, series: g.series, limit, label: `${g.title} over time`, time: (t) => moment(t, seconds), onpick: (t) => showThen(t).catch(fail), format: (v) => format(c.kind, v), height: sizes["--chart"] ? Math.max(70, sizes["--chart"] - g.root.offsetHeight + g.host.offsetHeight) : Math.min(height, 420),
      zero: ["load", "level", "throughput", "fan", "power", "count"].includes(c.kind), binary: ["data", "throughput"].includes(c.kind),
    });
    g.legend.replaceChildren(...(g.series.length > 1 ? g.series.map((s) => el("span", {}, el("i", { class: "key", style: `background:${s.color}` }), s.name)) : []));
    g.legend.hidden = g.series.length < 2;
  }
  $("channel-stats").replaceChildren(head("In the window shown", ">Smallest", ">Largest", ">Swing", ">Mean", ">Points"), el("tbody", {}, ...chosen.map((s) => {
    const known = (list) => (list?.[s.id] ?? []).filter((x) => x !== null), v = known(data.series), f = (x) => format(s.kind, x);
    const [low, high] = [Math.min(...v, ...known(data.low)), Math.max(...v, ...known(data.high))];
    return el("tr", { class: "data", "data-sensor": s.id }, el("td", {}, el("i", { class: "key", style: `background:var(--s${colours.get(s.id)})` }), title(s)),
      ...(v.length ? [f(low), f(high), f(high - low), f(v.reduce((a, b) => a + b, 0) / v.length), String(v.length)] : ["–", "–", "–", "–", "0"]).map((t) => el("td", { class: "n" }, t)));
  })));
}

async function saveChart(g, type) {
  const file = chartFile(g.chart, g.title, g.series);
  const stamp = new Date().toISOString().slice(0, 19).replace(/[-:]/g, "").replace("T", "-");
  const blob = type === "svg" ? new Blob([file.text], { type: "image/svg+xml" }) : await chartPng(file);
  save(blob, `chart-${stamp}.${type}`);
}

// ---------------------------------------------------------------- tests and benchmarks

let abilities = null;
let reports = [];
let selected = new Set(store.get("reports", []));
let plans = [];
let queue = store.get("queue", []);
const form = $("test-form");
const ABOUT = {
  cpu: "Matrix arithmetic and hashing that fits the caches. The hottest load for most processors.",
  linpack: "Solves large systems of equations and checks the answer. Loads the processor and its memory controller.",
  memory: "Moving inversions over six patterns. Finds unstable or failing memory modules.",
  gpu: "Shader arithmetic, checked against the processor and against itself.",
  vram: "Writes patterns to the graphics memory and checks them.",
  storage: "Writes a temporary file past the system's cache, reads it back, compares every byte, and removes it.",
  "cpu-ram": "The processor and memory tests together.",
  power: "Processor and GPU at full load: the hardest test for the power supply and the cooling.",
  combined: "Processor, memory, GPU and graphics memory together.",
  latency: "How long one access takes and how fast one core reads, for each cache level and for RAM.",
  monitor: "Records the sensors without any load, for example to learn the idle temperatures.",
};

async function loadBenchmarks() {
  loadReports().catch(fail);
  if (!abilities) {
    abilities = await api("api/tests");
    const values = { SSE2: "base", NEON: "base", AVX2: "avx2", "AVX-512": "avx512" };
    const add = (id, list, empty) => $(id).querySelector("div").append(...(list.length ? list.map(([value, name, checked]) =>
      el("label", {}, el("input", { type: "checkbox", value, checked }), name)) : [el("small", {}, empty)]));
    add("simd", abilities.simd.map((n, i) => [values[n], n, i === abilities.simd.length - 1]), "");
    add("gpus", abilities.gpus.map((g) => [String(g.index), g.name, g.index === 0]), "No GPU that can be tested was found.");
    add("folders", abilities.drives.map((d, i) => [d.folder, `${d.folder} (${format("data", d.free)} free)`, i === 0]), "No drive with a writable folder was found.");
  }
  updatePlan();
  plans = await api("api/schedules");
  renderQueue();
}

const numbers = (text) => [...new Set(text.split(/[\s,]+/).filter(Boolean).map(Number))];

/** One run for every combination of the chosen settings. */
function plannedRuns() {
  const f = form.elements, test = f.test.value;
  const applies = (name) => form.querySelector(name).closest("[data-for]").dataset.for.split(" ").includes(test);
  const several = (name) => { const v = applies(`[name=${name}]`) ? numbers(f[name].value) : []; return v.length ? v : [null]; };
  const ticked = (id, none) => (applies(`#${id}`) ? [...$(id).querySelectorAll("input:checked")].map((i) => i.value) : [none]);
  let gpus = ticked("gpus", null).map((g) => (g === null ? [] : [Number(g)]));
  if (applies("#gpus") && f.together.checked && gpus.length) gpus = [gpus.flat()];
  const cores = applies("[name=cores]") ? numbers(f.cores.value) : [];
  const cycle = applies("[name=cycle]") && f.cycle.value ? Number(f.cycle.value) : null;
  const runs = [];
  for (const t of several("threads")) for (const s of ticked("simd", "auto")) for (const l of ticked("load", "steady"))
    for (const m of several("memory")) for (const v of several("vram")) for (const g of gpus) for (const d of ticked("folders", null)) {
      runs.push({
        test, seconds: Number(f.seconds.value), threads: t, simd: s, load: l, memory_mb: m, vram_mb: v, gpus: g, folder: d, cores, cycle_seconds: cycle,
        cpu_limit: Number(f.cpu_limit.value), gpu_limit: Number(f.gpu_limit.value), stop_on_error: !f.keep_going.checked,
      });
    }
  return runs;
}

const TESTS = Object.fromEntries([...form.elements.test.options].map((o) => [o.value, o.textContent]));
/** What sets a planned run apart, in a few words. */
function describe(r) {
  const parts = [TESTS[r.test]];
  if (r.cycle_seconds) parts.push(`core by core ${r.cycle_seconds} s`);
  if (r.threads) parts.push(`${r.threads} threads`);
  if (r.cores?.length) parts.push(`CPU ${r.cores.join("+")}`);
  if (r.simd && r.simd !== "auto") parts.push(r.simd);
  if (r.load && r.load !== "steady") parts.push(r.load);
  if (r.memory_mb) parts.push(`${r.memory_mb} MiB`);
  if (r.vram_mb) parts.push(`${r.vram_mb} MiB on the GPU`);
  if (r.gpus?.length) parts.push(`GPU ${r.gpus.join("+")}`);
  if (r.folder) parts.push(r.folder);
  return parts.join(", ");
}

function updatePlan() {
  const test = form.elements.test.value;
  for (const e of form.querySelectorAll("[data-for]")) {
    e.hidden = !e.dataset.for.split(" ").includes(test);
    for (const i of e.querySelectorAll("input")) i.disabled = e.hidden;
  }
  $("memory-name").textContent = test === "storage" ? "File size, MiB" : "Memory, MiB";
  $("about-test").textContent = ABOUT[test];
  const n = plannedRuns().length, f = form.elements;
  const seconds = n * Number(f.seconds.value) + Math.max(0, n - 1) * Number(f.pause.value);
  $("plan").textContent = n ? `${n} run${n === 1 ? "" : "s"}, about ${format("duration", seconds)}.` : "Choose at least one option in every group.";
  updateButtons();
}

function updateButtons() {
  const n = abilities ? plannedRuns().length : 0;
  form.querySelector("button.primary").disabled = !n || n > 50 || Boolean(snap?.test);
  $("enqueue").disabled = !n;
  $("run-queue").disabled = !queue.length || Boolean(snap?.test);
  $("save-plan").disabled = !queue.length;
}

function setQueue(next) {
  queue = next;
  store.set("queue", queue);
  renderQueue();
}

function renderQueue() {
  const chosen = $("saved-plans").value;
  $("saved-plans").replaceChildren(el("option", { value: "" }, plans.length ? "Open a saved one…" : "None saved yet"), ...plans.map((p) => el("option", { value: p.name }, p.name)));
  $("saved-plans").value = plans.some((p) => p.name === chosen) ? chosen : "";
  $("delete-plan").disabled = !$("saved-plans").value;
  const move = (i, by) => { const next = [...queue]; next.splice(i + by, 0, ...next.splice(i, 1)); setQueue(next); };
  $("queue").replaceChildren(...queue.map((r, i) => el("li", {}, el("div", {}, el("span", {}, `${describe(r)}, ${format("duration", r.seconds)}`),
    el("button", { type: "button", class: "x", "aria-label": "Earlier", disabled: i === 0, onclick: () => move(i, -1) }, "↑"),
    el("button", { type: "button", class: "x", "aria-label": "Remove", onclick: () => setQueue(queue.filter((_, j) => j !== i)) }, "×")))));
  if (!queue.length) $("queue").replaceChildren(el("p", { class: "muted", style: "margin-left:-20px" }, "Empty. Add runs above to do different tests one after another."));
  updateButtons();
}

async function startRuns(runs) {
  await api("api/tests/start", "POST", { runs, pause: Number(form.elements.pause.value) });
  snap = await api("api/snapshot");
  render();
}

function renderRunning() {
  const t = snap.test;
  updateButtons();
  $("running-panel").hidden = !t;
  if (!t) return;
  const hot = (c) => snap.sensors.filter((s) => s.category === c && s.kind === "temperature" && s.value !== null && local(s)).sort((a, b) => b.value - a.value)[0];
  const figures = [["Run", `${t.position} of ${t.total}`], ["Time", `${Math.floor(t.elapsed)} / ${t.config.seconds} s`],
    ...(t.cooling_down ? [["State", "Cooling down"]] : t.scores.map((s) => [s.unit, score(s.value)])), ["Wrong results", String(t.errors)]];
  for (const [c, name] of [["cpu", "Hottest CPU"], ["gpu", "Hottest GPU"]]) if (hot(c)) figures.push([name, format("temperature", hot(c).value)]);
  $("running").replaceChildren(el("div", {}, t.name),
    el("div", { class: "run-now" }, ...figures.map(([k, v]) => el("div", { class: "muted" }, el("b", { style: "color:var(--ink)" }, v), k))),
    el("div", { class: "meter" }, el("i", { style: `width:${Math.min(100, (t.elapsed / t.config.seconds) * 100)}%` })));
}

async function loadReports() {
  const known = new Set(reports.map((r) => r.id));
  const first = !reports.length;
  reports = await api("api/reports");
  if (!first) for (const r of reports) if (!known.has(r.id)) selected.add(r.id);
  if (first && !reports.some((r) => selected.has(r.id))) selected = new Set(reports.slice(0, 5).map((r) => r.id));
  selected = new Set([...selected].filter((id) => reports.some((r) => r.id === id)));
  renderReports();
}

function peakSensor(r, category, kind) {
  return r.sensors.filter((s) => s.category === category && s.kind === kind).sort((a, b) => b.max - a.max)[0] ?? null;
}
const peak = (r, category, kind) => peakSensor(r, category, kind)?.max ?? null;
const lowerIsBetter = (unit) => unit.startsWith("ns");

function renderReports() {
  store.set("reports", [...selected]);
  renderQuick();
  const chosen = reports.filter((r) => selected.has(r.id));
  for (const id of ["export-reports", "delete-reports"]) $(id).disabled = !chosen.length;
  $("compare-count").textContent = chosen.length ? `${chosen.length} chosen` : "";
  // Scores with different units cannot share an axis.
  // A score of 0 means that the run ended before it measured anything.
  const measured = (r) => r.scores.filter((s) => s.value > 0);
  const units = [...new Set(chosen.flatMap((r) => measured(r).map((s) => s.unit)))];
  const draw = [];
  $("comparison").replaceChildren();
  for (const unit of units) {
    const rows = chosen.filter((r) => measured(r).some((s) => s.unit === unit)).map((r) => ({ r, value: r.scores.find((s) => s.unit === unit).value }));
    const low = lowerIsBetter(unit), best = (low ? Math.min : Math.max)(...rows.map((x) => x.value));
    const share = (v) => `${((v / best) * 100).toFixed(0)}%`;
    const host = el("div");
    $("comparison").append(el("div", { class: "run-bars" }, el("h3", {}, `${unit} · ${low ? "lower" : "higher"} is better`), host));
    draw.push(() => barChart(host, {
      label: `Scores in ${unit}`, format: (v) => (rows.length > 1 ? `${score(v)}  ${share(v)}` : score(v)),
      rows: rows.map(({ r, value }) => ({
        name: r.name, value,
        detail: [
          { value: `${score(value)} ${unit}`, name: "score" }, { value: share(value), name: "of the best" },
          { value: format("temperature", peak(r, "cpu", "temperature")), name: "CPU peak" },
          { value: format("temperature", peak(r, "gpu", "temperature")), name: "GPU peak" },
          { value: new Date(r.started).toLocaleString(), name: "" },
        ],
      })),
    }));
  }
  // The charts measure their width, which is final only once every one has its place.
  for (const chart of draw) chart();
  $("reports").replaceChildren(head("Run", "Started", "Result", ">Score", ">CPU peak", ">GPU peak", ">Power peak", "Slowed down"),
    el("tbody", {}, ...reports.map((r) => {
      const box = el("input", { type: "checkbox", checked: selected.has(r.id), onchange: () => { box.checked ? selected.add(r.id) : selected.delete(r.id); renderReports(); } });
      const watts = [peak(r, "cpu", "power"), peak(r, "gpu", "power")].filter((w) => w !== null);
      const plain = r.outcome === "passed" && r.message === "Every result was correct.";
      return el("tr", { class: "data", "data-run": r.id },
        el("td", {}, el("label", {}, box, r.name)),
        el("td", { class: "mono", style: "white-space:nowrap" }, new Date(r.started).toLocaleString()),
        el("td", { title: r.message }, badge(OUTCOMES[r.outcome]), plain ? null : el("small", {}, r.message)),
        el("td", { class: "n" }, ...r.scores.map((s) => el("div", {}, `${score(s.value)} ${s.unit}`))),
        el("td", { class: "n" }, format("temperature", peak(r, "cpu", "temperature"))),
        el("td", { class: "n" }, format("temperature", peak(r, "gpu", "temperature"))),
        el("td", { class: "n" }, watts.length ? format("power", Math.max(...watts)) : "–"),
        el("td", {}, r.throttling.map((t) => t.split(" · ").at(-1)).join("; ") || "no"));
    })));
  if (!reports.length) $("comparison").replaceChildren(el("p", { class: "empty" }, "Finished runs appear here, ready to compare."));
  renderOverlay().catch(fail);
}

const OVERLAYS = {
  "cpu temperature": "CPU temperature", "cpu power": "CPU power", "cpu clock": "CPU clock",
  "gpu temperature": "GPU temperature", "gpu power": "GPU power", "gpu clock": "GPU clock",
};
const timelines = new Map();
/** The same sensor of several runs, laid over each other from their starts. */
async function renderOverlay() {
  const [category, kind] = $("overlay").value.split(" ");
  const chosen = reports.filter((r) => selected.has(r.id) && peakSensor(r, category, kind)).slice(0, 8);
  for (const r of chosen) if (!timelines.has(r.id)) timelines.set(r.id, await api(`api/reports/${encodeURIComponent(r.id)}`));
  const full = chosen.map((r) => timelines.get(r.id)).filter((r) => r.times?.length > 1);
  const host = $("overlay-chart");
  if (!full.length) return host.replaceChildren(el("p", { class: "empty" }, "None of the chosen runs recorded this."));
  const end = Math.max(...full.map((r) => r.times.at(-1)));
  const step = Math.max(1, end / 400);
  const grid = Array.from({ length: Math.floor(end / step) + 1 }, (_, i) => i * step);
  const series = full.map((r, n) => {
    const samples = peakSensor(r, category, kind).samples;
    const gap = Math.max(step, 1.6 * r.times.at(-1) / (r.times.length - 1));
    let i = 0;
    const values = grid.map((t) => {
      while (i + 1 < r.times.length && Math.abs(r.times[i + 1] - t) <= Math.abs(r.times[i] - t)) i++;
      return Math.abs(r.times[i] - t) <= gap ? samples[i] ?? null : null;
    });
    return { name: r.name, color: css(`--s${n + 1}`), values };
  });
  const plot = el("div", { class: "plot" });
  host.replaceChildren(plot, el("div", { class: "legend" }, ...series.map((s) => el("span", {}, el("i", { class: "key", style: `background:${s.color}` }), s.name))));
  lineChart(plot, { times: grid.map((t) => t * 1000), series, format: (v) => format(kind, v), zero: kind === "power", label: `${OVERLAYS[$("overlay").value]} of the chosen runs`, height: 190,
    time: (t) => `${Math.round(t / 1000)} s` });
}

// ---------------------------------------------------------------- frame times

let recordings = [];
async function openFrames(files) {
  for (const file of files) {
    try { recordings.push({ file: file.name, ...await api("api/frames", "POST", await file.text()) }); }
    catch (e) { throw new Error(`${file.name}: ${e.message}`); }
    finally { renderFrames(); }
  }
}

function renderFrames() {
  $("clear-frames").hidden = $("frames").hidden = !recordings.length;
  $("frames-help").hidden = recordings.length > 0;
  const fps = (v) => v.toFixed(v >= 100 ? 0 : 1), ms = (v) => `${v.toFixed(1)} ms`;
  const extra = [...new Set(recordings.flatMap((r) => r.others.map((o) => o.name)))];
  $("frames").replaceChildren(
    head("Recording", ">Length", ">Average FPS", ">1 % low", ">0.1 % low", ">Median", ">99 %", ">Worst", ">Stutters", ...extra.map((n) => ">" + n)),
    el("tbody", {}, ...recordings.map((r, i) => el("tr", { class: "data" },
      el("td", {}, el("i", { class: "key", style: `background:var(--s${i % 8 + 1})` }), r.program ?? r.file, el("small", {}, `${r.program ? `${r.file}, ` : ""}${r.frames} frames`)),
      ...[format("duration", r.seconds), fps(r.average_fps), fps(r.low1_fps), fps(r.low01_fps), ms(r.median_ms), ms(r.p99_ms), ms(r.worst_ms), String(r.stutters)].map((t) => el("td", { class: "n" }, t)),
      ...extra.map((n) => r.others.find((o) => o.name === n)).map((o) => el("td", { class: "n" }, o ? `${o.mean.toFixed(0)} ${o.unit}` : "–"))))));
  // One chart per recording, all to the same scale of time.
  $("frames-chart").replaceChildren();
  for (const [i, r] of recordings.entries()) {
    const host = el("div", {});
    $("frames-chart").append(el("h3", {}, `${r.program ?? r.file}, slowest frames over time`), host);
    if (page === "benchmarks") lineChart(host, { times: r.times.map((t) => t * 1000), series: [{ name: "Slowest frame", color: css(`--s${i % 8 + 1}`), values: r.high }],
      limit: null, label: `Frame time of ${r.program ?? r.file}`, time: (t) => `${(t / 1000).toFixed(1)} s`, format: ms, height: 150, zero: true });
  }
  $("frames-notes").replaceChildren(...recordings.flatMap((r) => r.notes.map((n) => el("p", { class: "note" }, `${r.program ?? r.file}: ${n}`))));
}

// ---------------------------------------------------------------- drivers

let driverReport = null;
function fixList(fixes) {
  return fixes.map((f) => el("div", { class: "fix" }, f.text, f.command && el("div", { class: "command" }, el("code", {}, f.command),
    navigator.clipboard && el("button", { onclick: (e) => navigator.clipboard.writeText(f.command).then(() => { e.target.textContent = "Copied"; }, () => {}) }, "Copy"))));
}

async function loadDrivers(again) {
  if (driverReport && !again) return;
  $("driver-summary").textContent = "Scanning…";
  $("scan").disabled = true;
  try {
    driverReport = await api(again ? "api/drivers/scan" : "api/drivers", again ? "POST" : "GET");
    renderDrivers();
  } catch (e) {
    $("driver-summary").textContent = "";
    throw e;
  } finally {
    $("scan").disabled = false;
  }
}

function renderDrivers() {
  if (!driverReport) return;
  const bad = (x) => ["failed", "missing", "warning"].includes(x.status);
  const only = $("only-problems").checked;
  const { devices, findings, notes, system } = driverReport;
  const count = [...devices, ...findings].filter(bad).length;
  $("driver-summary").textContent = `${system} · ${devices.length} devices · ${count ? `${count} need${count === 1 ? "s" : ""} attention` : "no problems found"}`;
  $("findings").replaceChildren(
    ...findings.filter((f) => !only || bad(f)).map((f) => el("div", { class: `finding ${DRIVER[f.status][0]}` },
      badge([...DRIVER[f.status].slice(0, 2), f.title]), el("p", {}, f.detail), ...fixList(f.fixes))),
    ...notes.map((n) => el("p", { class: "note" }, n)));
  const list = devices.filter((d) => !only || bad(d));
  $("driver-table").replaceChildren(
    el("thead", {}, el("tr", {}, ...["Status", "Device", "Driver", "Version", "What to do"].map((h) => el("th", {}, h)))),
    el("tbody", {}, ...list.map((d) => el("tr", { class: "data" },
      el("td", {}, badge(DRIVER[d.status])),
      el("td", {}, d.name, el("small", {}, `${d.class} · ${d.id}`)),
      el("td", {}, d.driver ?? "–", el("small", {}, d.provider ?? "")),
      el("td", {}, d.version ?? "–"),
      el("td", {}, ...d.problems.map((p) => el("div", {}, p)), ...fixList(d.fixes))))));
}

/** Asks for newer drivers and firmware. Only on request, because it can go online. */
async function findUpdates() {
  const host = $("updates");
  $("find-updates").disabled = true;
  host.hidden = false;
  host.replaceChildren(el("h3", {}, "Updates"), el("p", { class: "muted" }, "Asking the system's update service…"));
  try {
    const u = await api("api/updates", "POST");
    host.replaceChildren(el("h3", {}, "Updates"),
      ...(u.updates.length ? u.updates.map((f) => el("div", { class: `finding ${DRIVER[f.status][0]}` }, badge([...DRIVER[f.status].slice(0, 2), f.title]), el("p", {}, f.detail), ...fixList(f.fixes)))
        : [el("p", {}, "No updates are offered.")]),
      ...u.notes.map((n) => el("p", { class: "note" }, n)));
  } catch (e) { host.hidden = true; throw e; } finally { $("find-updates").disabled = false; }
}

// ---------------------------------------------------------------- health

let health = null;
async function loadHealth(again) {
  if (health && !again) return renderHealth();
  $("check").disabled = true;
  $("health-summary").textContent = "Reading the logs…";
  try { health = await api("api/health"); } catch (e) { $("health-summary").textContent = ""; throw e; } finally { $("check").disabled = false; }
  renderHealth();
}

const INCIDENTS = { restart: "Restart", power: "Power", hardware: "Hardware", driver: "Driver", program: "Program" };
function renderHealth() {
  if (!health) return;
  const bad = (x) => ["failed", "missing", "warning"].includes(x.status);
  const tone = (x) => [...(x.status === "failed" ? ["critical", "✕"] : DRIVER[x.status].slice(0, 2))];
  const part = (name, list) => (list.length ? [el("h3", {}, name), ...list.map((f) => el("div", { class: `finding ${DRIVER[f.status][0]}` }, badge([...tone(f), f.title]), el("p", {}, f.detail), ...fixList(f.fixes)))] : []);
  $("conditions").replaceChildren(...part("Drives", health.drives), ...part("Speed", health.slowdowns), ...part("Setup", health.setup), ...part("Services", health.services),
    ...health.notes.map((n) => el("p", { class: "note" }, n)));
  const restarts = health.incidents.filter((i) => i.kind === "restart").length;
  const n = [...health.drives, ...health.slowdowns, ...health.setup, ...health.services].filter(bad).length;
  $("health-summary").textContent = `Checked ${new Date(health.time).toLocaleTimeString()} · ${n ? `${n} to look at` : "nothing to look at"} · ${restarts ? `${restarts} unexpected restart${restarts === 1 ? "" : "s"}` : "no unexpected restarts found"}`;
  const list = health.incidents.filter((i) => !$("only-trouble").checked || i.kind !== "power");
  $("incidents").replaceChildren(head("Time", "Kind", "What happened"), el("tbody", {}, ...(list.length ? list.map((i) => el("tr", { class: "data" },
    el("td", { class: "mono", style: "white-space:nowrap" }, new Date(i.time).toLocaleString()), el("td", {}, INCIDENTS[i.kind]),
    el("td", {}, bad(i) ? badge([...tone(i), i.title]) : i.title, i.count > 1 ? ` (${i.count} times)` : null, i.detail ? el("small", {}, i.detail) : null)))
    : [el("tr", {}, el("td", { colSpan: 3, class: "muted" }, "Nothing is on record."))])));
}

// ---------------------------------------------------------------- network

const MEDIA = { vpn: "VPN", wifi: "Wi-Fi", wired: "Wired", virtual: "Containers" };
const SCOPES = { here: "This PC", local: "Local network", vpn: "VPN", internet: "Internet" };
let net = null, netChart = null, netChartAt = 0;
async function loadNetwork() {
  net = await api("api/network");
  await renderNetwork();
}

/** The networks behind the choice at the top: all, only local ones, only VPNs, or a single one. */
function pickedNetworks() {
  const pick = store.get("net", "all"), all = net.interfaces;
  if (pick === "local") return all.filter((i) => i.medium === "wifi" || i.medium === "wired");
  if (pick === "vpn") return all.filter((i) => i.medium === "vpn");
  // A VPN's traffic passes the network card as well, so adding both would count it twice.
  return pick === "all" ? all.filter((i) => i.medium === "wifi" || i.medium === "wired") : all.filter((i) => i.name === pick);
}

async function renderNetwork() {
  const pick = store.get("net", "all"), vpns = net.interfaces.filter((i) => i.medium === "vpn");
  const options = [["all", "Everything"], ["local", "Without VPN"], ["vpn", vpns.length ? "Every VPN" : "VPN (none connected)"], ...net.interfaces.map((i) => [i.name, `${MEDIA[i.medium]}: ${i.name}`])];
  // A VPN that is off stays chosen, so that it is not mixed up with other traffic.
  if (!options.some(([v]) => v === pick)) options.push([pick, `${pick} (not connected)`]);
  if (JSON.stringify(options) !== $("net-pick").dataset.options) {
    $("net-pick").replaceChildren(...options.map(([v, t]) => el("option", { value: v }, t)));
    $("net-pick").dataset.options = JSON.stringify(options);
  }
  $("net-pick").value = pick;
  const picked = pickedNetworks(), names = new Set(picked.map((i) => i.name));
  const list = net.connections.filter((c) => (c.scope === "here" ? $("net-here").checked : pick === "all" || (names.has(c.interface) && (pick !== "local" || c.scope !== "vpn"))));
  const speed = (v) => (v === undefined ? "–" : format("throughput", v));
  const add = (a, b) => (b === undefined ? a : (a ?? 0) + b);

  const programs = new Map();
  for (const c of list) {
    const p = programs.get(c.program) ?? { name: c.program, count: 0, hosts: new Set() };
    p.count++; p.hosts.add(c.remote); p.down = add(p.down, c.down); p.up = add(p.up, c.up);
    programs.set(c.program, p);
  }
  const busiest = [...programs.values()].sort((a, b) => (b.down ?? 0) + (b.up ?? 0) - (a.down ?? 0) - (a.up ?? 0) || b.count - a.count).slice(0, 15);
  const none = (span, text) => [el("tr", {}, el("td", { colSpan: span, class: "muted" }, text))];
  $("net-programs").replaceChildren(head("Program", ">Down", ">Up", ">Connections", ">Addresses"), el("tbody", {}, ...(busiest.length ? busiest.map((p) => el("tr", { class: "data" },
    el("td", { class: "name" }, p.name), el("td", { class: "n now" }, speed(p.down)), el("td", { class: "n now" }, speed(p.up)), el("td", { class: "n" }, String(p.count)), el("td", { class: "n" }, String(p.hosts.size)))) : none(5, "Nothing is connected here."))));

  const shown = list.slice(0, 200), bracket = (ip) => (ip.includes(":") ? `[${ip}]` : ip);
  $("net-connections").replaceChildren(head("Program", "Other end", "Service", "Where", ">Down", ">Up"), el("tbody", {}, ...(shown.length ? shown.map((c) => el("tr", { class: "data" },
    el("td", { title: c.pid ? `Process ${c.pid}` : "" }, c.program), el("td", { class: "mono" }, `${c.incoming ? "← " : "→ "}${bracket(c.remote)}:${c.port}`, c.state === "trying" ? el("span", { class: "of" }, "no answer yet") : null),
    el("td", {}, c.service ?? "–", el("span", { class: "of" }, `${c.udp ? "UDP" : "TCP"}${c.incoming ? ` ${c.local_port}` : ""}`)), el("td", {}, SCOPES[c.scope], c.interface ? el("span", { class: "of" }, c.interface) : null),
    el("td", { class: "n now" }, speed(c.down)), el("td", { class: "n now" }, speed(c.up)))) : none(6, "Nothing is connected here."))));

  const ports = net.listening.filter((l) => (l.from.length ? pick === "all" || l.from.some((n) => names.has(n)) : $("net-here").checked));
  $("net-ports").replaceChildren(head("Port", "Program", "Service", "Open to"), el("tbody", {}, ...(ports.length ? ports.map((l) => el("tr", { class: "data" },
    el("td", { class: "mono" }, String(l.port), el("span", { class: "of" }, l.udp ? "UDP" : "TCP")), el("td", {}, l.program), el("td", {}, l.service ?? "–"), el("td", {}, l.from.length ? l.from.join(", ") : "this PC only"))) : none(4, "No port is open here."))));

  renderGuard();
  $("net-notes").replaceChildren(...net.notes.map((n) => el("p", { class: "note" }, n)));
  $("net-summary").textContent = net.on ? `${list.length} connection${list.length === 1 ? "" : "s"} · ${net.time ? `looked ${new Date(net.time).toLocaleTimeString()}` : "looking…"}` : "";
  await drawTraffic([...names]);
}

/** Findings of the live checks: what is going on now first, then what is over or accepted. */
function renderGuard() {
  if (!net.on) {
    $("guard-state").textContent = "off";
    $("guard").replaceChildren(el("p", { class: "note" }, "The network watch is off or not available on this system. In the settings file, watch_network = true turns it on."));
    return;
  }
  const now = net.findings.filter((f) => !f.ended && !f.expected), past = net.findings.filter((f) => f.ended && !f.expected), fine = net.findings.filter((f) => f.expected);
  const accept = (f, expected) => el("button", { onclick: act(async () => { await api("api/network/expected", "POST", { key: f.key, expected }); await loadNetwork(); }) }, expected ? "This is expected" : "Warn me again");
  const row = (f) => el("div", { class: `finding ${f.ended || f.expected ? "" : DRIVER[f.status][0]}` }, badge([...(f.ended || f.expected ? ["", "–"] : f.status === "failed" ? ["critical", "✕"] : DRIVER[f.status].slice(0, 2)), f.title]),
    el("small", {}, f.ended ? `${new Date(f.since).toLocaleString()} to ${new Date(f.ended).toLocaleTimeString()}` : `Since ${new Date(f.since).toLocaleString()}`), el("p", {}, f.detail), ...(f.ended || f.expected ? [] : fixList(f.fixes)), accept(f, !f.expected));
  const real = now.filter((f) => f.status !== "info").length;
  $("guard-state").textContent = net.time ? (real ? `${real} to look at` : "nothing suspicious seen") : "looking…";
  const key = JSON.stringify(net.findings);
  if (key === $("guard").dataset.key) return; // Keep buttons and selections alive.
  $("guard").dataset.key = key;
  $("guard").replaceChildren(...now.map(row), ...(now.length ? [] : [el("p", { class: "note" }, "None of the checks found anything. That is a good sign, but no proof: this is no virus scanner.")]),
    ...(past.length ? [el("h3", {}, "Over, last 24 hours"), ...past.map(row)] : []), ...(fine.length ? [el("h3", {}, "Expected"), ...fine.map(row)] : []));
}

async function drawTraffic(names) {
  const total = (what) => names.reduce((sum, n) => sum + (sensor(`net/${n}/${what}`)?.value ?? 0), 0);
  $("net-now").textContent = names.length ? `↓ ${format("throughput", total("down"))}   ↑ ${format("throughput", total("up"))}` : "";
  if (netChart?.isBusy() || (Date.now() - netChartAt < 1900 && $("net-chart").dataset.names === names.join())) return;
  [netChartAt, $("net-chart").dataset.names] = [Date.now(), names.join()];
  const ids = names.flatMap((n) => [`net/${n}/down`, `net/${n}/up`]).filter(sensor);
  $("net-chart").hidden = !ids.length;
  if (!ids.length) return;
  const data = await api("api/history", "POST", { ids, seconds: 300 });
  const sum = (what) => data.times.map((_, i) => {
    const v = names.map((n) => data.series[`net/${n}/${what}`]?.[i]).filter((x) => x !== null && x !== undefined);
    return v.length ? v.reduce((a, b) => a + b, 0) : null;
  });
  netChart = lineChart($("net-chart"), { times: data.times, series: [{ name: "Download", color: css("--s1"), values: sum("down") }, { name: "Upload", color: css("--s2"), values: sum("up") }],
    limit: null, label: "Traffic over the last five minutes", time: (t) => moment(t, 300), format: (v) => format("throughput", v), height: 150, zero: true, binary: true });
}

// ---------------------------------------------------------------- alerts

let rules = [];
async function loadAlerts() {
  const a = await api("api/alerts");
  rules = a.rules;
  $("targets").textContent = a.targets.length ? a.targets.join(", ") : "None yet. Add a [[notify]] entry to the settings file to get alerts on your phone.";
  $("test-notify").hidden = !a.targets.length;
  const choice = form2.elements.sensor.value;
  form2.elements.sensor.replaceChildren(el("option", { value: "" }, "Sensor…"), ...(snap?.sensors ?? []).filter((s) => !s.hidden).map((s) => el("option", { value: s.id }, title(s))));
  form2.elements.sensor.value = choice;
  // A star in front takes in the other PCs. The name of the own sensor says what it is.
  const own = (r) => sensor(r.sensor) ?? sensor(r.sensor.replace(/^\*/, ""));
  const what = (r) => own(r) ? title(own(r)) + (sensor(r.sensor) ? "" : ", on any PC")
    : r.sensor === "*" ? `Any ${CATEGORIES[r.category] ?? ""} ${(KINDS[r.kind] ?? "sensor").toLowerCase()}` : r.sensor;
  const kind = (r) => r.kind ?? own(r)?.kind;
  $("rules").replaceChildren(
    el("thead", {}, el("tr", {}, ...["On", "Name", "Sensor", "Condition", ""].map((h) => el("th", {}, h)))),
    el("tbody", {}, ...rules.map((r, i) => el("tr", {},
      el("td", {}, el("input", { type: "checkbox", checked: r.enabled, "aria-label": `Use ${r.name}`, onchange: act((e) => saveRules(rules.map((x, j) => (j === i ? { ...x, enabled: e.target.checked } : x)))) })),
      el("td", {}, r.name), el("td", {}, what(r)),
      el("td", {}, r.op === "missing" ? `silent for ${r.hold_secs} s` : r.op === "rises" ? "whenever it grows" : r.op === "stalls" ? `stands still while hot for ${r.hold_secs} s` : `${r.op} ${format(kind(r), r.threshold)} for ${r.hold_secs} s`),
      el("td", {}, el("button", { class: "x", onclick: act(() => saveRules(rules.filter((_, j) => j !== i))) }, "Delete"))))));
  renderEvents(a.events);
}
function renderEvents(events) {
  $("events").replaceChildren(events.length
    ? el("table", {}, el("tbody", {}, ...events.map((e) => el("tr", {}, el("td", {}, new Date(e.time).toLocaleString()),
      el("td", {}, badge(e.raised ? ["critical", "!", "Raised"] : ["good", "✓", "Cleared"])), el("td", {}, e.rule),
      el("td", {}, `${e.label} ${said(e, e.raised)}`, e.busiest ? el("small", {}, `Busiest: ${e.busiest.join(", ")}`) : null)))))
    : el("p", { class: "empty" }, "No alerts so far."));
}
async function saveRules(next) {
  try { await api("api/alerts", "PUT", next); } finally { await loadAlerts(); }
}
const form2 = $("rule-form");

// ---------------------------------------------------------------- hardware

async function loadHardware() {
  if ($("hardware-list").children.length) return;
  $("hardware-list").replaceChildren(el("p", { class: "muted" }, "Reading…"));
  try {
    const sections = await api("api/info");
    $("hardware-list").replaceChildren(...sections.map((s) => el("div", { class: "panel" }, el("h2", {}, s.title),
      el("dl", {}, ...s.rows.flatMap(([k, v]) => [el("dt", {}, k), el("dd", {}, v)])))));
  } catch (e) {
    $("hardware-list").replaceChildren();
    throw e;
  }
}

// ---------------------------------------------------------------- floating window

let floating = null;
/** The plotted sensors in a small window. Browsers with picture-in-picture keep it on top of everything. */
async function openFloating() {
  if (floating) return floating.close();
  const size = { width: 300, height: Math.min(420, 30 + 22 * Math.max(3, plotted.length)) };
  floating = window.documentPictureInPicture ? await documentPictureInPicture.requestWindow(size) : window.open("", "sm-float", `popup,width=${size.width},height=${size.height}`);
  if (!floating) throw new Error("The browser blocked the small window. Allow pop-ups for this page.");
  const d = floating.document;
  d.title = "System Monitor";
  d.documentElement.dataset.theme = document.documentElement.dataset.theme ?? "";
  d.head.replaceChildren(Object.assign(d.createElement("link"), { rel: "stylesheet", href: new URL("style.css", location.href).href }));
  d.body.className = "floating";
  d.body.replaceChildren(d.createElement("table"));
  floating.addEventListener("pagehide", () => { floating = null; $("float").setAttribute("aria-pressed", "false"); });
  $("float").setAttribute("aria-pressed", "true");
  renderFloating();
}
function renderFloating() {
  if (!floating) return;
  const list = plotted.length ? plotted.map(sensor).filter(Boolean) : highlights().map((t) => t.s);
  floating.document.querySelector("table")?.replaceChildren(el("tbody", {}, ...list.map((s) => el("tr", {},
    el("td", { class: "name", title: title(s) }, s.name), el("td", { class: `n now${s.value !== null && tooHot(s) ? " hot" : ""}` }, format(s.kind, s.value))))));
}

// ---------------------------------------------------------------- wiring

for (const [p, name] of Object.entries(PAGES)) {
  $("rail").append(el("button", { "data-page": p, title: name, "aria-label": name, onclick: () => showPage(p) }, svg("svg", { viewBox: "0 0 18 18", "aria-hidden": "true" }, svg("path", { d: ICONS[p] })), el("span", {}, name)));
}
$("category").append(el("option", { value: "" }, "All categories"), ...Object.entries(CATEGORIES).map(([v, n]) => el("option", { value: v }, n)));
for (const id of ["export-format", "report-format"]) $(id).append(...Object.entries(FORMATS).map(([v, n]) => el("option", { value: v }, n)));
$("overlay").append(...Object.entries(OVERLAYS).map(([v, n]) => el("option", { value: v }, n)));

const theme = store.get("theme", null) ?? (matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark");
document.documentElement.dataset.theme = theme;
$("theme").onclick = () => {
  const next = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
  document.documentElement.dataset.theme = next;
  if (floating) floating.document.documentElement.dataset.theme = next;
  store.set("theme", next);
  if (page === "benchmarks") renderReports();
  render();
};

$("filter").oninput = $("category").onchange = $("show-hidden").onchange = render;
$("reset").onclick = act(() => api("api/stats/reset", "POST"));
$("log").onclick = act(() => api(snap?.logging ? "api/log/stop" : "api/log/start", "POST"));
$("hold").onclick = () => { holding = !holding; $("hold").setAttribute("aria-pressed", String(holding)); render(); };
$("float").onclick = act(openFloating);
$("stop-test").onclick = act(() => api("api/tests/stop", "POST"));
$("system-report").onclick = act(async () => {
  $("system-report").disabled = true;
  try { await download("api/report", undefined, "GET"); } finally { $("system-report").disabled = false; }
});
$("custom-form").addEventListener("submit", act(async (e) => {
  const f = e.target.elements;
  if (!plotted.length) throw new Error("Tick the sensors to calculate from first.");
  await saveTuning({ ...tuning, custom: [...tuning.custom, { name: f.name.value.trim(), op: f.op.value, sensors: plotted }] });
  e.target.reset();
}));
$("range").onchange = $("lanes").onchange = render;
$("add-sensor").onchange = (e) => { if (e.target.value) togglePlot(e.target.value, true); };
$("clear-graphs").onclick = () => setPlotted([]);
$("export").onclick = act(() => {
  const ids = $("export-scope").value === "all" ? [] : plotted.filter(sensor);
  if ($("export-scope").value !== "all" && !ids.length) throw new Error("Pick at least one sensor to export.");
  return download("api/export", { ids, seconds: Number($("range").value), format: $("export-format").value });
});

form.addEventListener("input", updatePlan);
form.addEventListener("submit", act(() => startRuns(plannedRuns())));
$("enqueue").onclick = () => setQueue([...queue, ...plannedRuns()].slice(0, 50));
$("run-queue").onclick = act(() => startRuns(queue));
$("saved-plans").onchange = (e) => {
  const p = plans.find((x) => x.name === e.target.value);
  if (p) { form.elements.pause.value = p.pause; $("plan-name").value = p.name; setQueue(p.runs); }
  $("delete-plan").disabled = !p;
};
const savePlans = async (next) => { await api("api/schedules", "PUT", next); plans = await api("api/schedules"); renderQueue(); };
$("save-plan").onclick = act(async () => {
  const name = $("plan-name").value.trim();
  if (!name) throw new Error("Give the schedule a name first.");
  await savePlans([...plans.filter((p) => p.name !== name), { name, pause: Number(form.elements.pause.value), runs: queue }]);
  $("saved-plans").value = name;
  $("delete-plan").disabled = false;
});
$("delete-plan").onclick = act(async () => {
  const name = $("saved-plans").value;
  if (confirm(`Delete the schedule "${name}"?`)) await savePlans(plans.filter((p) => p.name !== name));
});
$("overlay").onchange = act(renderOverlay);
$("select-all").onclick = () => { selected = new Set(reports.map((r) => r.id)); renderReports(); };
$("select-none").onclick = () => { selected.clear(); renderReports(); };
$("export-reports").onclick = act(() => download("api/reports/export", { ids: [...selected], format: $("report-format").value }));
$("delete-reports").onclick = act(async () => {
  const n = selected.size;
  if (!confirm(`Delete ${n} saved run${n === 1 ? "" : "s"}? This cannot be undone.`)) return;
  for (const id of selected) await api(`api/reports/${encodeURIComponent(id)}`, "DELETE");
  await loadReports();
});

$("scan").onclick = act(() => loadDrivers(true));
$("only-problems").onchange = renderDrivers;
$("find-updates").onclick = act(findUpdates);
$("open-frames").onclick = () => $("frame-files").click();
$("frame-files").onchange = act(async (e) => { const files = [...e.target.files]; e.target.value = ""; await openFrames(files); });
$("clear-frames").onclick = () => { recordings = []; renderFrames(); };
$("net-pick").onchange = act(async (e) => { store.set("net", e.target.value); await renderNetwork(); });
$("net-here").onchange = act(renderNetwork);
$("check").onclick = act(() => loadHealth(true));
$("only-trouble").onchange = renderHealth;
$("test-notify").onclick = act(async () => {
  $("test-notify").disabled = true;
  try {
    const results = await api("api/notify/test", "POST");
    $("notify-results").hidden = false;
    $("notify-results").replaceChildren(...results.map((r) => el("p", {}, badge(r.error ? ["critical", "✕", `${r.target}: ${r.error}`] : ["good", "✓", `${r.target}: sent`]))));
  } finally { $("test-notify").disabled = false; }
});
form2.elements.op.onchange = () => { const gone = ["missing", "rises", "stalls"].includes(form2.elements.op.value); form2.elements.threshold.hidden = gone; form2.elements.threshold.required = !gone; };
form2.addEventListener("submit", act(async () => {
  const f = form2.elements, s = sensor(f.sensor.value);
  if (!s) throw new Error("Choose a sensor first.");
  const gone = ["missing", "rises", "stalls"].includes(f.op.value);
  const rule = { name: gone ? `${s.name} ${f.op.selectedOptions[0].textContent}` : `${s.name} ${f.op.value} ${format(s.kind, Number(f.threshold.value))}`, sensor: s.id, op: f.op.value, threshold: Number(f.threshold.value), hold_secs: Number(f.hold.value), enabled: true };
  await saveRules([...rules, rule]);
  form2.reset();
  form2.elements.op.onchange();
}));
$("notify").checked = store.get("notify", false);
$("notify").onchange = act(async (e) => {
  const on = e.target.checked && (await window.Notification?.requestPermission()) === "granted";
  if (e.target.checked && !on) { e.target.checked = false; throw new Error("The browser does not allow notifications for this page."); }
  store.set("notify", on);
});
let resizing;
addEventListener("resize", () => { clearTimeout(resizing); resizing = setTimeout(() => { if (page === "benchmarks") renderReports(); if (page === "disks") drawMap(); if (page === "memory") renderMemory(); render(); }, 150); });

(async () => {
  // The pages in the other files must be there before the first is shown.
  if (document.readyState === "loading") await new Promise((done) => addEventListener("DOMContentLoaded", done, { once: true }));
  try {
    snap = await api("api/snapshot");
    // First visit: plot temperatures and total load.
    plotted ??= snap.sensors.filter((s) => local(s) && (s.id === "cpu/load" || (s.kind === "temperature" && ["cpu", "gpu"].includes(s.category) && !/^Core \d/.test(s.name)))).map((s) => s.id).slice(0, 8);
    announce(true);
  } catch (e) { fail(e); }
  plotted ??= [];
  const start = store.get("page", "overview");
  showPage(start in PAGES ? start : "overview");
  setTimeout(poll, 500);
})();
