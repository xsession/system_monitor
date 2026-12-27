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
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const r = await fetch(path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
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

async function download(path, body) {
  const r = await request(path, "POST", body);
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
const FORMATS = { csv: "CSV", xlsx: "Excel (XLSX)", json: "JSON", jsonl: "JSON Lines", tsv: "TSV", md: "Markdown" };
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

const PAGES = { overview: "Overview", sensors: "Sensors", graphs: "Graphs", benchmarks: "Tests & benchmarks", drivers: "Drivers", alerts: "Alerts", hardware: "Hardware" };
let page = "overview";
let snap = null;
const sensor = (id) => snap?.sensors.find((s) => s.id === id);

function open(name) {
  page = name;
  store.set("page", name);
  for (const p of Object.keys(PAGES)) $(p).hidden = p !== name;
  for (const b of $("tabs").children) {
    if (b.dataset.page === name) b.setAttribute("aria-current", "page");
    else b.removeAttribute("aria-current");
  }
  tooltip.hide();
  ({ benchmarks: loadBenchmarks, drivers: () => loadDrivers(false), alerts: loadAlerts, hardware: loadHardware })[name]?.()?.catch(fail);
  render();
}

function render() {
  if (!snap) return;
  showBanner();
  if (page === "overview") renderOverview();
  if (page === "sensors") renderSensors();
  if (page === "graphs") renderGraphs().catch(() => {});
  if (page === "benchmarks") renderRunning();
}

let bannerText = "";
function showBanner() {
  const alerts = (snap?.alerts ?? []).map((a) => `${a.rule}: ${a.label} is at ${format(a.kind, a.value)}`);
  const lines = [problem, snap?.log_error, ...alerts].filter(Boolean);
  const text = lines.join("\n");
  if (text === bannerText) return; // Do not make screen readers repeat it.
  bannerText = text;
  $("banner").hidden = !lines.length;
  $("banner").replaceChildren(...lines.map((l) => el("div", {}, l)));
}

async function poll() {
  try {
    const next = await api("api/snapshot");
    const wasTesting = snap?.test;
    snap = next;
    $("connection").textContent = "";
    if (wasTesting && !next.test) await loadReports();
    render();
  } catch {
    $("connection").textContent = "Not connected. Trying again…";
  }
  setTimeout(poll, document.hidden ? 5000 : Math.max(500, snap?.interval_ms ?? 1000));
}

// ---------------------------------------------------------------- overview

/** The figures worth a tile, given what this machine has. */
function highlights() {
  const live = snap.sensors.filter((s) => s.value !== null);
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
function renderOverview() {
  const tiles = highlights();
  const used = tiles.map(({ label, s, detail }) => {
    let t = tileNodes.get(label);
    if (!t) {
      t = { value: el("div", { class: "value" }), detail: el("div", { class: "detail" }), spark: svg("svg", { "aria-hidden": "true" }) };
      t.root = el("div", { class: "card tile" }, el("div", { class: "label" }, label), t.value, t.detail, t.spark);
      tileNodes.set(label, t);
    }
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

  const threads = snap.sensors.filter((s) => /^cpu\/\d+\/load$/.test(s.id) && s.value !== null);
  $("threads").replaceChildren(...threads.map((s, i) => el("div", {},
    el("div", { class: "head" }, el("span", { class: "muted" }, `Thread ${i}`), el("span", {}, format("load", s.value))),
    el("div", { class: "meter" }, el("i", { style: `width:${Math.min(100, s.value)}%` })))));
  $("processes").replaceChildren(
    el("thead", {}, el("tr", {}, el("th", {}, "Program"), el("th", { class: "n" }, "CPU"), el("th", { class: "n" }, "Memory"))),
    el("tbody", {}, ...snap.processes.slice(0, 10).map((p) => el("tr", {}, el("td", { title: `Process ${p.pid}` }, p.name),
      el("td", { class: "n" }, format("load", p.cpu)), el("td", { class: "n" }, format("data", p.memory))))));
  $("notes").replaceChildren(...snap.notes.map((n) => el("p", { class: "note" }, n)));
}

// ---------------------------------------------------------------- sensors

let plotted = store.get("plotted", null);
function setPlotted(ids) {
  plotted = ids;
  store.set("plotted", ids);
  render();
}

let sensorRows = { key: "", rows: new Map() };
function renderSensors() {
  const words = $("filter").value.toLowerCase().split(/\s+/).filter(Boolean);
  const category = $("category").value;
  const list = snap.sensors.filter((s) => (!category || s.category === category) && words.every((w) => `${title(s)} ${KINDS[s.kind]}`.toLowerCase().includes(w)));
  const key = list.map((s) => s.id).join("\n");
  if (key !== sensorRows.key) {
    // Rebuild only when the set changes, so ticking and scrolling stay undisturbed.
    sensorRows = { key, rows: new Map() };
    const body = el("tbody");
    for (const device of new Set(list.map((s) => s.device))) {
      body.append(el("tr", { class: "group" }, el("td", { colSpan: 6 }, device)));
      for (const s of list.filter((s) => s.device === device)) {
        const cells = Array.from({ length: 5 }, () => el("td", { class: "n" }));
        const box = el("input", { type: "checkbox", onchange: () => setPlotted(box.checked ? [...plotted, s.id] : plotted.filter((p) => p !== s.id)) });
        body.append(el("tr", { class: "data" }, el("td", { title: s.id }, el("label", {}, box, s.name)), ...cells));
        sensorRows.rows.set(s.id, { cells, box });
      }
    }
    const head = ["Sensor", "Now", "Lowest", "Highest", "Average", "Limit"];
    $("sensor-table").replaceChildren(el("thead", {}, el("tr", {}, ...head.map((h, i) => el("th", { class: i ? "n" : "" }, h)))), body);
  }
  for (const s of list) {
    const row = sensorRows.rows.get(s.id);
    [s.value, s.min, s.max, s.avg, s.limit].forEach((v, i) => { row.cells[i].textContent = format(s.kind, v); });
    row.box.checked = plotted.includes(s.id);
  }
  $("log").textContent = snap.logging ? "Stop logging" : "Start logging";
  $("log-status").textContent = snap.logging ? `${snap.logging.rows} rows in ${snap.logging.path}` : "";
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

let graphKey = "";
const graphs = new Map();
async function renderGraphs() {
  const chosen = plotted.map(sensor).filter(Boolean);
  const all = snap.sensors.map((s) => s.id).join("\n") + "|" + plotted.join("\n");
  if (all !== graphKey) {
    graphKey = all;
    const groups = Object.entries(CATEGORIES).map(([c, name]) => el("optgroup", { label: name },
      ...snap.sensors.filter((s) => s.category === c && !plotted.includes(s.id)).map((s) => el("option", { value: s.id }, title(s)))));
    $("add-sensor").replaceChildren(el("option", { value: "" }, "Add a sensor…"), ...groups.filter((g) => g.children.length));
    $("chips").replaceChildren(...chosen.map((s) => el("span", { class: "chip" }, title(s),
      el("button", { "aria-label": `Remove ${title(s)}`, onclick: () => setPlotted(plotted.filter((p) => p !== s.id)) }, "×"))));
  }
  // One axis per chart: every kind of quantity gets its own, eight lines at most.
  const charts = [];
  for (const kind of Object.keys(KINDS)) {
    const own = chosen.filter((s) => s.kind === kind);
    for (let i = 0; i < own.length; i += 8) charts.push({ key: kind + i, kind, sensors: own.slice(i, i + 8) });
  }
  if (!charts.length) {
    graphs.clear();
    $("charts").replaceChildren(el("p", { class: "empty" }, "Pick a sensor above, or tick some on the Sensors page."));
    return;
  }
  const data = await api("api/history", "POST", { ids: chosen.map((s) => s.id), seconds: Number($("range").value) });
  if (page !== "graphs") return;
  for (const [k, g] of graphs) if (!charts.some((c) => c.key === k)) { g.root.remove(); graphs.delete(k); }
  if (!graphs.size) $("charts").replaceChildren();
  for (const c of charts) {
    let g = graphs.get(c.key);
    if (!g) {
      g = { host: el("div"), legend: el("div", { class: "legend" }) };
      const button = (type) => el("button", { class: "quiet", onclick: act(() => saveChart(g, type)) }, "Save " + type.toUpperCase());
      g.root = el("div", { class: "card" }, el("div", { class: "chart-head" }, el("h2", {}, KINDS[c.kind]), button("png"), button("svg")), g.host, g.legend);
      graphs.set(c.key, g);
      $("charts").append(g.root);
    }
    if (g.chart?.isBusy()) continue; // Hold still while someone reads the values.
    const ids = c.sensors.map((s) => s.id);
    g.series = c.sensors.map((s) => ({ name: title(s), color: colour(s.id, ids), values: data.series[s.id] ?? [] }));
    g.title = c.sensors.length === 1 ? title(c.sensors[0]) : KINDS[c.kind];
    g.root.querySelector("h2").textContent = g.title;
    const limits = new Set(c.sensors.map((s) => s.limit));
    const limit = limits.size === 1 && c.sensors[0].limit !== null ? { name: "Limit", value: c.sensors[0].limit } : null;
    g.chart = lineChart(g.host, {
      times: data.times, series: g.series, limit, label: `${g.title} over time`, format: (v) => format(c.kind, v),
      zero: ["load", "level", "throughput", "fan", "power", "count"].includes(c.kind), binary: ["data", "throughput"].includes(c.kind),
    });
    g.legend.replaceChildren(...(g.series.length > 1 ? g.series.map((s) => el("span", {}, el("i", { class: "key", style: `background:${s.color}` }), s.name)) : []));
  }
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
const form = $("test-form");

async function loadBenchmarks() {
  loadReports().catch(fail);
  if (!abilities) {
    abilities = await api("api/tests");
    const values = { SSE2: "base", NEON: "base", AVX2: "avx2", "AVX-512": "avx512" };
    $("simd").append(...abilities.simd.map((n, i) => el("label", {}, el("input", { type: "checkbox", value: values[n], checked: i === abilities.simd.length - 1 }), n)));
    $("gpus").append(...abilities.gpus.map((g) => el("label", {}, el("input", { type: "checkbox", value: String(g.index), checked: g.index === 0 }), g.name)));
    if (!abilities.gpus.length) $("gpus").append(el("small", {}, "No GPU that can be tested was found."));
  }
  updatePlan();
}

const numbers = (text) => [...new Set(text.split(/[\s,]+/).filter(Boolean).map(Number))];

/** One run for every combination of the chosen settings. */
function plannedRuns() {
  const f = form.elements, test = f.test.value;
  const applies = (name) => form.querySelector(name).closest("[data-for]").dataset.for.split(" ").includes(test);
  const pick = (values) => (values.length ? values : [null]);
  const ticked = (id) => [...$(id).querySelectorAll("input:checked")].map((i) => i.value);
  const threads = applies("[name=threads]") ? pick(numbers(f.threads.value)) : [null];
  const simd = applies("#simd") ? ticked("simd") : ["auto"];
  const memory = applies("[name=memory]") ? pick(numbers(f.memory.value)) : [null];
  const gpus = applies("#gpus") ? ticked("gpus").map(Number) : [0];
  const runs = [];
  for (const t of threads) for (const s of simd) for (const m of memory) for (const g of gpus) {
    runs.push({
      test, seconds: Number(f.seconds.value), threads: t, simd: s, memory_mb: m, gpu: g,
      cpu_limit: Number(f.cpu_limit.value), gpu_limit: Number(f.gpu_limit.value), stop_on_error: !f.keep_going.checked,
    });
  }
  return runs;
}

function updatePlan() {
  const test = form.elements.test.value;
  for (const e of form.querySelectorAll("[data-for]")) {
    e.hidden = !e.dataset.for.split(" ").includes(test);
    for (const i of e.querySelectorAll("input")) i.disabled = e.hidden;
  }
  const n = plannedRuns().length, f = form.elements;
  const seconds = n * Number(f.seconds.value) + Math.max(0, n - 1) * Number(f.pause.value);
  $("plan").textContent = n ? `${n} run${n === 1 ? "" : "s"}, about ${format("duration", seconds)}.` : "Choose at least one option in every group.";
  form.querySelector(".primary").disabled = !n || Boolean(snap?.test);
}

function renderRunning() {
  const t = snap.test;
  form.querySelector(".primary").disabled = Boolean(t) || !abilities || !plannedRuns().length;
  if (!t) {
    if ($("running").dataset.state !== "idle") $("running").replaceChildren(el("p", { class: "muted" }, "Nothing is running."));
    $("running").dataset.state = "idle";
    return;
  }
  $("running").dataset.state = "busy";
  const hot = (c) => snap.sensors.filter((s) => s.category === c && s.kind === "temperature" && s.value !== null).sort((a, b) => b.value - a.value)[0];
  const rows = [["Run", `${t.position} of ${t.total}`], ["Wrong results", String(t.errors)]];
  for (const [c, name] of [["cpu", "Hottest CPU sensor"], ["gpu", "Hottest GPU sensor"]]) if (hot(c)) rows.push([name, format("temperature", hot(c).value)]);
  const share = Math.min(100, (t.elapsed / t.config.seconds) * 100);
  let stop = $("running").querySelector("button");
  stop ??= el("button", { class: "danger", onclick: act(() => api("api/tests/stop", "POST")) }, "Stop");
  $("running").replaceChildren(
    el("div", {}, t.name),
    el("div", { class: "big" }, t.cooling_down ? "Cooling down" : t.scores.map((s) => `${score(s.value)} ${s.unit}`).join(" · ") || "Preparing"),
    el("p", { class: "muted" }, `${Math.floor(t.elapsed)} of ${t.config.seconds} s`),
    el("div", { class: "meter" }, el("i", { style: `width:${share}%` })),
    el("dl", { style: "margin:14px 0" }, ...rows.flatMap(([k, v]) => [el("dt", {}, k), el("dd", {}, v)])),
    stop);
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

function peak(r, category, kind) {
  const values = r.sensors.filter((s) => s.category === category && s.kind === kind).map((s) => s.max);
  return values.length ? Math.max(...values) : null;
}

function renderReports() {
  store.set("reports", [...selected]);
  const chosen = reports.filter((r) => selected.has(r.id));
  for (const id of ["export-reports", "delete-reports"]) $(id).disabled = !chosen.length;
  // Scores with different units cannot share an axis.
  const units = [...new Set(chosen.flatMap((r) => r.scores.map((s) => s.unit)))];
  $("comparison").replaceChildren();
  for (const unit of units) {
    const rows = chosen.filter((r) => r.scores.some((s) => s.unit === unit)).map((r) => ({ r, value: r.scores.find((s) => s.unit === unit).value }));
    const best = Math.max(...rows.map((x) => x.value));
    const host = el("div");
    $("comparison").append(el("div", { class: "run-bars" }, el("h2", {}, `Score in ${unit} (higher is better)`), host));
    barChart(host, {
      label: `Scores in ${unit}`, format: score,
      rows: rows.map(({ r, value }) => ({
        name: r.name, value,
        detail: [
          { value: `${score(value)} ${unit}`, name: "score" },
          { value: `${((value / best) * 100).toFixed(0)}%`, name: "of the best" },
          { value: format("temperature", peak(r, "cpu", "temperature")), name: "CPU peak" },
          { value: format("temperature", peak(r, "gpu", "temperature")), name: "GPU peak" },
          { value: new Date(r.started).toLocaleString(), name: "" },
        ],
      })),
    });
  }
  const head = ["Run", "Started", "Result", "Score", "CPU peak", "GPU peak", "Power peak", "Slowed down"];
  $("reports").replaceChildren(
    el("thead", {}, el("tr", {}, ...head.map((h, i) => el("th", { class: i > 2 && i < 7 ? "n" : "" }, h)))),
    el("tbody", {}, ...reports.map((r) => {
      const box = el("input", { type: "checkbox", checked: selected.has(r.id), onchange: () => { box.checked ? selected.add(r.id) : selected.delete(r.id); renderReports(); } });
      const watts = [peak(r, "cpu", "power"), peak(r, "gpu", "power")].filter((w) => w !== null);
      return el("tr", { class: "data" },
        el("td", {}, el("label", {}, box, r.name)),
        el("td", {}, new Date(r.started).toLocaleString()),
        el("td", {}, badge(OUTCOMES[r.outcome]), el("small", {}, r.message)),
        el("td", { class: "n" }, ...r.scores.map((s) => el("div", {}, `${score(s.value)} ${s.unit}`))),
        el("td", { class: "n" }, format("temperature", peak(r, "cpu", "temperature"))),
        el("td", { class: "n" }, format("temperature", peak(r, "gpu", "temperature"))),
        el("td", { class: "n" }, watts.length ? format("power", Math.max(...watts)) : "–"),
        el("td", {}, r.throttling.join("; ") || "No"));
    })));
  if (!reports.length) $("comparison").replaceChildren(el("p", { class: "empty" }, "Finished runs appear here, ready to compare."));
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
    ...findings.filter((f) => !only || bad(f)).map((f) => el("div", { class: `card finding ${DRIVER[f.status][0]}` },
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

// ---------------------------------------------------------------- alerts

let rules = [];
async function loadAlerts() {
  const a = await api("api/alerts");
  rules = a.rules;
  const choice = form2.elements.sensor.value;
  form2.elements.sensor.replaceChildren(el("option", { value: "" }, "Sensor…"), ...(snap?.sensors ?? []).map((s) => el("option", { value: s.id }, title(s))));
  form2.elements.sensor.value = choice;
  const what = (r) => sensor(r.sensor) ? title(sensor(r.sensor))
    : r.sensor === "*" ? `Any ${CATEGORIES[r.category] ?? ""} ${(KINDS[r.kind] ?? "sensor").toLowerCase()}` : r.sensor;
  const kind = (r) => r.kind ?? sensor(r.sensor)?.kind;
  $("rules").replaceChildren(
    el("thead", {}, el("tr", {}, ...["On", "Name", "Sensor", "Condition", ""].map((h) => el("th", {}, h)))),
    el("tbody", {}, ...rules.map((r, i) => el("tr", {},
      el("td", {}, el("input", { type: "checkbox", checked: r.enabled, "aria-label": `Use ${r.name}`, onchange: act((e) => saveRules(rules.map((x, j) => (j === i ? { ...x, enabled: e.target.checked } : x)))) })),
      el("td", {}, r.name), el("td", {}, what(r)),
      el("td", {}, `${r.op} ${format(kind(r), r.threshold)} for ${r.hold_secs} s`),
      el("td", {}, el("button", { class: "quiet", onclick: act(() => saveRules(rules.filter((_, j) => j !== i))) }, "Delete"))))));
  $("events").replaceChildren(a.events.length
    ? el("table", {}, el("tbody", {}, ...a.events.map((e) => el("tr", {}, el("td", {}, new Date(e.time).toLocaleString()),
      el("td", {}, badge(e.raised ? ["critical", "!", "Raised"] : ["good", "✓", "Cleared"])), el("td", {}, e.rule),
      el("td", {}, `${e.label}: ${format(e.kind, e.value)}`)))))
    : el("p", { class: "muted" }, "No alerts since the monitor started."));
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
    $("hardware-list").replaceChildren(...sections.map((s) => el("div", { class: "card" }, el("h2", {}, s.title),
      el("dl", {}, ...s.rows.flatMap(([k, v]) => [el("dt", {}, k), el("dd", {}, v)])))));
  } catch (e) {
    $("hardware-list").replaceChildren();
    throw e;
  }
}

// ---------------------------------------------------------------- wiring

for (const [p, name] of Object.entries(PAGES)) $("tabs").append(el("button", { "data-page": p, onclick: () => open(p) }, name));
$("category").append(el("option", { value: "" }, "All categories"), ...Object.entries(CATEGORIES).map(([v, n]) => el("option", { value: v }, n)));
for (const id of ["export-format", "report-format"]) $(id).append(...Object.entries(FORMATS).map(([v, n]) => el("option", { value: v }, n)));

const theme = store.get("theme", null);
if (theme) document.documentElement.dataset.theme = theme;
$("theme").onclick = () => {
  const dark = getComputedStyle(document.documentElement).colorScheme === "dark";
  document.documentElement.dataset.theme = dark ? "light" : "dark";
  store.set("theme", document.documentElement.dataset.theme);
  if (page === "benchmarks") renderReports();
  render();
};

$("filter").oninput = $("category").onchange = render;
$("reset").onclick = act(() => api("api/stats/reset", "POST"));
$("log").onclick = act(() => api(snap?.logging ? "api/log/stop" : "api/log/start", "POST"));
$("range").onchange = render;
$("add-sensor").onchange = (e) => { if (e.target.value) setPlotted([...plotted, e.target.value]); };
$("clear-graphs").onclick = () => setPlotted([]);
$("export").onclick = act(() => {
  const ids = $("export-scope").value === "all" ? [] : plotted.filter(sensor);
  if ($("export-scope").value !== "all" && !ids.length) throw new Error("Pick at least one sensor to export.");
  return download("api/export", { ids, seconds: Number($("range").value), format: $("export-format").value });
});

form.addEventListener("input", updatePlan);
form.addEventListener("submit", act(async () => {
  await api("api/tests/start", "POST", { runs: plannedRuns(), pause: Number(form.elements.pause.value) });
  form.querySelector(".primary").disabled = true;
}));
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
form2.addEventListener("submit", act(async () => {
  const f = form2.elements, s = sensor(f.sensor.value);
  if (!s) throw new Error("Choose a sensor first.");
  const rule = { name: `${s.name} ${f.op.value} ${format(s.kind, Number(f.threshold.value))}`, sensor: s.id, op: f.op.value, threshold: Number(f.threshold.value), hold_secs: Number(f.hold.value), enabled: true };
  await saveRules([...rules, rule]);
  form2.reset();
}));
let resizing;
addEventListener("resize", () => { clearTimeout(resizing); resizing = setTimeout(() => { if (page === "benchmarks") renderReports(); render(); }, 150); });

(async () => {
  try {
    snap = await api("api/snapshot");
    // First visit: plot temperatures and total load.
    plotted ??= snap.sensors.filter((s) => s.id === "cpu/load" || (s.kind === "temperature" && ["cpu", "gpu"].includes(s.category) && !/^Core \d/.test(s.name))).map((s) => s.id).slice(0, 8);
  } catch (e) { fail(e); }
  plotted ??= [];
  const start = store.get("page", "overview");
  open(start in PAGES ? start : "overview");
  setTimeout(poll, 500);
})();
