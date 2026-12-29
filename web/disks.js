"use strict";
// The Disks page: what takes the space, how fast it grows, and the search for
// bad sectors. A file is only deleted from the menu behind the right mouse
// button, after a question.

let disks = null, look = null, surfaceDrives = null;
/** The folder on show: the scanned folder, the names below it, and the scan to compare with. */
let spot = store.get("spot", null);
let mapTint = store.get("map-tint", "kind");
const size = (v) => format("data", v);
const gain = (v) => (v === null || v === undefined ? "–" : v === 0 ? "0" : `${v > 0 ? "+" : "−"}${size(Math.abs(v))}`);
const day = (t) => new Date(t).toLocaleDateString();
/** The end of a long path says more than its middle. */
const shorten = (path, most) => {
  const names = path.split("/");
  if (names.length > 2 && path.length > most) names[1] = "…";
  while (names.length > 3 && names.join("/").length > most) names.splice(2, 1);
  return names.join("/");
};
const DAY_MS = 86400000;
/** Colours of the kinds of file, in the order the monitor lists them. The last is for the rest. */
const kindColour = (k) => (k < 8 ? `var(--s${k + 1})` : "var(--axis)");

async function loadDisks() {
  const [state, drives] = await Promise.all([api("api/disks"), api("api/disks/drives")]);
  disks = state;
  surfaceDrives = drives;
  renderDisks();
  loadFileSystems().catch(() => {});
  const known = disks.scans.some((s) => s.root === spot?.root);
  const latest = [...disks.scans].sort((a, b) => b.time - a.time)[0];
  if (known) await openFolder(spot.root, spot.at, spot.since);
  else if (latest) await openFolder(latest.root, "");
  else renderFolder();
}

/** While something runs, keep its progress up to date. */
async function followDisks() {
  if (!disks) return;
  const before = disks;
  if (before.running || before.surface?.state === "running") {
    disks = await api("api/disks");
    if (before.running && !disks.running) {
      const done = disks.scans.find((s) => s.root === before.running.root);
      if (done && !disks.problem) await openFolder(done.root, look?.root === done.root ? look.at : "");
    }
    if (before.surface?.state === "running" && disks.surface?.state !== "running") surfaceDrives = await api("api/disks/drives");
    if (page === "disks") renderDisks();
  }
}

async function openFolder(root, at, since) {
  const q = new URLSearchParams({ root, at });
  if (since) q.set("since", since);
  try {
    look = await api(`api/disks/folder?${q}`);
  } catch (e) {
    // The folder may be gone since the last visit.
    if (!at) throw e;
    return openFolder(root, "", since);
  }
  spot = { root, at: look.at, since: since ?? null };
  store.set("spot", spot);
  renderVolumes();
  renderFolder();
  await drawTrend();
}

async function startScan(root) {
  await api("api/disks/scan", "POST", { root });
  disks = await api("api/disks");
  // A small folder may be done by now.
  if (!disks.running) await loadDisks();
  renderDisks();
}

const isScan = (path) => disks.scans.find((s) => s.root === path);

function renderDisks() {
  renderVolumes();
  renderScan();
  renderSurface();
}

function renderVolumes() {
  if (!disks) return;
  const busy = Boolean(disks.running);
  const pace = (v) => {
    if (!v.growth) return el("span", { class: "muted", title: "Needs a day of history" }, "–");
    const [aDay, days] = v.growth;
    return el("span", { title: `Average of the last ${Math.round(days)} days` }, Math.abs(aDay) < 1048576 ? "steady" : `${gain(aDay)} a day`);
  };
  const left = (v) => (v.days_left === null ? "" : v.days_left < 1 ? "today" : `in ${Math.round(v.days_left).toLocaleString()} days`);
  const line = (path, name, v) => {
    const s = isScan(path);
    const full = v ? v.used / v.total : 0;
    return el("tr", { class: `data${look?.root === path ? " selected" : ""}`, "data-root": path },
      el("td", { class: "name", title: name }, s ? el("button", { class: "fold", onclick: act(() => openFolder(path, "")) }, path) : path, v ? el("span", { class: "of" }, name) : null),
      el("td", {}, v ? el("div", { class: "meter", title: `${(full * 100).toFixed(0)} % used` }, el("i", { class: full > 0.9 ? "high" : "", style: `width:${full * 100}%` })) : null),
      el("td", { class: "n" }, v ? size(v.used) : size(s.size)), el("td", { class: "n" }, v ? size(v.free) : ""),
      el("td", { class: "n" }, v ? pace(v) : ""), el("td", { class: `n${v?.days_left != null && v.days_left < 30 ? " hot" : ""}` }, v ? left(v) : ""),
      el("td", { class: "n" }, s ? new Date(s.time).toLocaleString([], { dateStyle: "short", timeStyle: "short" }) : "never"),
      el("td", {}, s && disks.kept ? el("label", { title: "Measure it once a day in the background, to see what grows" }, el("input", { type: "checkbox", checked: s.daily, "aria-label": `Measure ${path} every day`, onchange: act(async (e) => {
        try { await api("api/disks/daily", "POST", { root: path, on: e.target.checked }); } finally { disks = await api("api/disks"); renderVolumes(); }
      }) }), "daily") : null),
      el("td", {}, el("button", { disabled: busy, onclick: act(() => startScan(path)) }, s ? "Scan again" : "Scan")));
  };
  const mounts = new Set(disks.volumes.map((v) => v.mount));
  $("volumes").replaceChildren(head("Drive", "", ">Used", ">Free", ">Growth", ">Full", ">Scanned", "", ""), el("tbody", {},
    ...disks.volumes.map((v) => line(v.mount, v.name, v)),
    ...disks.scans.filter((s) => !mounts.has(s.root)).map((s) => line(s.root, s.root, null))));
}

function renderScan() {
  const r = disks.running;
  $("scan-now").hidden = !r && !disks.problem;
  if (!r) return $("scan-now").replaceChildren(disks.problem ? badge(["critical", "✕", disks.problem]) : "");
  const v = disks.volumes.find((x) => x.mount === r.root);
  $("scan-now").replaceChildren(el("span", {}, `Scanning ${r.root}`),
    el("span", { class: "mono signal" }, `${size(r.bytes)}${v ? ` of ${size(v.used)}` : ""} · ${r.files.toLocaleString()} files`),
    v ? el("div", { class: "meter" }, el("i", { style: `width:${Math.min(100, (r.bytes / v.used) * 100)}%` })) : null,
    el("button", { class: "danger", onclick: act(() => api("api/disks/scan", "DELETE")) }, "Stop"));
}

// ---------------------------------------------------------------- one file or folder

/** Show the open folder again after something in it changed, or the one around it if it is gone. */
async function showAgain() {
  disks = await api("api/disks");
  renderDisks();
  let at = look.at;
  for (;;) {
    try { return await openFolder(look.root, at, spot.since); } catch (e) {
      if (!at) throw e;
      at = at.split("/").slice(0, -1).join("/");
    }
  }
}
const aboutFile = (root, at) => api(`api/disks/file?${new URLSearchParams({ root, at })}`);
const openFile = (root, at, reveal) => api("api/disks/file/open", "POST", { root, at, reveal });

/** How much is in it, in words. */
function contents(a) {
  const n = (v, one, many) => `${v.toLocaleString()} ${v === 1 ? one : many}`;
  if (!a.folder) return size(a.size);
  return `${a.partly ? "more than " : ""}${size(a.size)} in ${n(a.files, "file", "files")}${a.folders ? ` and ${n(a.folders, "folder", "folders")}` : ""}`;
}

async function deleteFile(at, forever) {
  const root = look.root, a = await aboutFile(root, at), name = at.split("/").at(-1);
  if (a.kept) throw new Error(`${name} cannot be deleted from here: ${a.kept}.`);
  const lines = [a.path, `${contents(a)}, last changed ${a.changed ? new Date(a.changed * 1000).toLocaleString() : "at an unknown time"}.`];
  if (a.names > 1) lines.push(`${a.names} names lead to this file. The room gets free only when the last of them is deleted.`);
  lines.push(forever ? "It is deleted at once and cannot be brought back." : "You can bring it back from the trash. The room gets free only when you empty the trash.");
  if (!await askFirst({ heading: forever ? `Delete ${name} for good?` : `Move ${name} to the trash?`, lines, yes: forever ? "Delete for good" : "Move to the trash" })) return;
  notice(forever ? `Deleting ${name}…` : `Moving ${name} to the trash…`);
  try {
    await api("api/disks/file", "DELETE", { root, at, mark: a.mark, forever });
    notice(forever ? `${name} is deleted.` : `${name} is in the trash.`);
  } finally {
    // It may have worked in part.
    if (look?.root === root) await showAgain();
  }
}

async function measureAgain(at) {
  notice(`Measuring ${at}…`);
  await api("api/disks/measure", "POST", { root: look.root, at });
  await showAgain();
  notice(`${at} is measured again.`);
}

async function showProperties(at) {
  const a = await aboutFile(look.root, at), time = (t) => (t ? new Date(t * 1000).toLocaleString() : null);
  const rows = [["Path", a.path], ["Kind", a.folder ? "Folder" : "File"], ["Takes", contents(a)], ["Length", a.length !== a.size ? `${a.length.toLocaleString()} bytes` : null],
    ["Changed", time(a.changed)], ["Created", time(a.created)], ["Owner", a.owner], ["Rights", a.rights], ["Names", a.names > 1 ? `${a.names} names lead to this file` : null],
    ["Write-protected", a.read_only ? "Yes" : null], ["Trash", a.in_trash ? "It is in the trash" : null], ["Protected", a.kept ? `Not deleted from here: ${a.kept}` : null]].filter(([, v]) => v);
  const dialog = el("dialog", { class: "ask about", "aria-label": `Properties of ${at}` }, el("b", {}, at.split("/").at(-1)),
    el("table", {}, el("tbody", {}, ...rows.map(([k, v]) => el("tr", {}, el("th", { scope: "row" }, k), el("td", {}, v))))));
  dialog.append(el("div", { class: "bar" }, el("span", { class: "spacer" }), el("button", { type: "button", onclick: () => dialog.close() }, "Close")));
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  dialog.showModal();
}

const PROGRAM = /\.(exe|msi|bat|cmd|com|scr|ps1|vbs|vbe|js|jse|wsf|hta|lnk|url|reg|cpl|jar|sh|run|desktop|appimage|app|command|pkg|py)$/i;

/** What a right click offers for a file or folder of the scan. */
function fileItems(at, folder) {
  const { root } = look, may = disks.may, name = at.split("/").at(-1);
  const away = may.open ? undefined : "The window would open on the PC that is monitored, not here";
  const off = may.delete ? undefined : "Deleting is switched off in the settings (delete_files)";
  const binned = /(^|\/)(Trash|\.Trash-\d+)\/files\/|(^|\/)\$recycle\.bin\//i.test(`${fullPath(at)}`);
  return [
    folder ? { text: "Open", run: () => openFolder(root, at, spot.since) } : { text: "Open with its program", disabled: !may.open || PROGRAM.test(name), why: away ?? (PROGRAM.test(name) ? "Opening it would start a program" : undefined), run: () => openFile(root, at, false) },
    { text: "Show in the file manager", disabled: !may.open, why: away, run: () => openFile(root, at, true) },
    ...(folder ? [{ text: "Measure again", disabled: Boolean(disks.running), why: disks.running ? "A scan is running" : "Scans this folder only", run: () => measureAgain(at) }] : []),
    { text: "Properties…", run: () => showProperties(at) },
    null, copyItem("Copy path", fullPath(at)), copyItem("Copy name", name),
    null,
    ...(may.trash && !binned ? [{ text: "Move to the trash…", danger: true, disabled: !may.delete, why: off, run: () => deleteFile(at, false) }] : []),
    { text: "Delete for good…", danger: true, disabled: !may.delete, why: off, run: () => deleteFile(at, true) },
  ];
}

// ---------------------------------------------------------------- one folder

const inside = (name) => (look.at ? `${look.at}/${name}` : name);

function renderFolder() {
  $("folder-panel").hidden = $("growth-panel").hidden = $("map-panel").hidden = !look;
  $("no-scan").hidden = Boolean(look);
  if (!look) return;
  const go = (at) => act(() => openFolder(look.root, at, spot.since));
  const names = look.at ? look.at.split("/") : [];
  $("crumbs").replaceChildren(el("button", { onclick: go("") }, look.root), ...names.map((n, i) => el("button", { onclick: go(names.slice(0, i + 1).join("/")) }, n)));
  $("folder-sum").textContent = `${size(look.size)} · ${look.files.toLocaleString()} files`;
  const row = (r) => el("tr", { class: "data", ...(r.note ? {} : { "data-at": inside(r.name) }), ...(r.folder ? { "data-folder": "" } : {}) },
    el("td", { class: "name", title: r.name }, r.folder ? el("button", { class: "fold", onclick: go(inside(r.name)) }, `▸ ${r.name}`) : el("span", { class: r.note ? "muted" : "" }, r.name)),
    el("td", {}, el("div", { class: "meter" }, el("i", { style: `width:${look.size ? (r.size / look.size) * 100 : 0}%;background:${r.note ? "var(--axis)" : kindColour(r.kind)}` }))),
    el("td", { class: "n" }, `${look.size ? ((r.size / look.size) * 100).toFixed(1) : 0} %`), el("td", { class: "n" }, size(r.size)),
    el("td", { class: `n${r.grown > 0 ? " now" : ""}`, title: r.new ? "New, or too small to be recorded before" : "" }, r.folder && look.since ? gain(r.grown) + (r.new ? " new" : "") : ""),
    el("td", { class: "n" }, r.files === undefined ? "" : r.files.toLocaleString()), el("td", { class: "n" }, r.changed ? day(r.changed * 1000) : ""));
  const rest = [];
  if (look.more.count) rest.push({ note: true, name: `${look.more.count.toLocaleString()} more`, size: look.more.size });
  if (look.small.files) rest.push({ note: true, name: look.brief ? "Files, and small folders" : "Files under 1 MiB", size: look.small.size, files: look.small.files });
  $("folder").replaceChildren(head("Name", "", ">Share", ">Size", ">Grown", ">Files", ">Changed"), el("tbody", {}, ...look.rows.map(row), ...rest.map(row)));
  const notes = [];
  const volume = !look.at && disks.volumes.find((v) => v.mount === look.root);
  if (volume && volume.used - look.size > volume.used / 20) {
    notes.push(`The drive has ${size(volume.used)} in use, ${size(volume.used - look.size)} more than the scan found. That is in folders that could not be read, in deleted files that a program still holds open, or kept back by the file system.`);
  }
  if (look.brief) notes.push("Restored from the last scan, which keeps the big folders only. Scan again to see files too.");
  if (look.denied.count) notes.push(`${look.denied.count.toLocaleString()} folders could not be read, so they are missing here: ${look.denied.some.slice(0, 3).join(", ")}${look.denied.count > 3 ? " and others" : ""}. To see them, start System Monitor with administrator rights.`);
  if (look.elsewhere.length) notes.push(`Other drives are not counted: ${look.elsewhere.slice(0, 5).join(", ")}${look.elsewhere.length > 5 ? ` and ${look.elsewhere.length - 5} more` : ""}.`);
  $("folder-notes").replaceChildren(...notes.map((n) => el("p", { class: "note" }, n)));
  $("biggest").replaceChildren(...(look.biggest.length ? [head("Biggest files", ">Size", ">Changed"), el("tbody", {}, ...look.biggest.map((f) => el("tr", { class: "data", "data-at": f.at ? `${f.at}/${f.name}` : f.name },
    el("td", { class: "name", title: `${f.at}/${f.name}` }, f.name, f.at !== look.at ? el("button", { class: "fold of", onclick: go(f.at) }, shorten(f.at, 40)) : null),
    el("td", { class: "n" }, size(f.size)), el("td", { class: "n" }, day(f.changed * 1000)))))] : []));
  renderGrowth(go);
  drawMap();
}

function renderGrowth(go) {
  const pick = $("since");
  pick.replaceChildren(...[...look.times].reverse().map((t) => el("option", { value: t }, new Date(t).toLocaleString())));
  pick.hidden = !look.times.length;
  $("since-label").hidden = !look.times.length;
  if (!look.since) {
    $("growth-sum").textContent = "";
    $("areas").replaceChildren(el("tbody", {}, el("tr", {}, el("td", { class: "muted" }, disks.kept
      ? "This is the first scan. Scan again later, or tick “daily” above, to see which folders grow." : "Scans are not kept, because history_days is 0 in the settings."))));
    return;
  }
  pick.value = look.since;
  const days = (look.time - look.since) / DAY_MS;
  // A few hours say nothing about a day.
  const aDay = (v) => (days >= 0.9 ? `${gain(v / days)}` : "");
  $("growth-sum").textContent = `${gain(look.grown)} in ${format("duration", (look.time - look.since) / 1000)}`;
  // A folder's figure leaves out the folders in it that have a line of their own.
  const partly = (a) => look.areas.some((b) => b !== a && (!a.at || b.at.startsWith(`${a.at}/`)));
  const most = Math.max(1, ...look.areas.map((a) => Math.abs(a.bytes)));
  $("areas").replaceChildren(head("Where", "", ">Change", days >= 0.9 ? ">A day" : "", ">Size now"), el("tbody", {}, ...(look.areas.length ? look.areas.map((a) => el("tr", { class: "data", "data-at": a.at, "data-folder": "" },
    el("td", { class: "name", title: a.at || look.root }, el("button", { class: "fold", onclick: go(a.at) }, shorten(a.at, 56) || look.root), partly(a) ? el("span", { class: "of" }, "other places in it") : null),
    el("td", {}, el("div", { class: "meter" }, el("i", { style: `width:${(Math.abs(a.bytes) / most) * 100}%;background:var(${a.bytes > 0 ? "--s2" : "--s1"})` }))),
    el("td", { class: "n" }, gain(a.bytes)), el("td", { class: "n" }, aDay(a.bytes)), el("td", { class: "n" }, size(a.size))))
    : [el("tr", {}, el("td", { colSpan: 5, class: "muted" }, "Nothing here changed by more than 1 MiB."))])));
}

async function drawTrend() {
  const at = look.at;
  const t = await api(`api/disks/trend?${new URLSearchParams({ root: look.root, at })}`);
  if (at !== look.at) return;
  // Small folders are not recorded one by one, so show the open one instead.
  const known = (sizes) => sizes.filter((v) => v !== null).length > 1;
  let parts = t.parts.filter((p) => known(p.sizes));
  if (!parts.length && known(t.sizes)) parts = [{ name: at || look.root, sizes: t.sizes }];
  $("trend").hidden = $("trend-keys").hidden = !parts.length;
  if (!parts.length) return;
  const series = parts.map((p, i) => ({ name: p.name, values: p.sizes, color: css(`--s${i + 1}`) }));
  const wide = t.times.at(-1) - t.times[0] > 3 * DAY_MS;
  lineChart($("trend"), { times: t.times, series, format: size, zero: true, binary: true, height: 170, label: "Size of the folders that changed most", time: (x) => (wide ? day(x) : new Date(x).toLocaleString([], { dateStyle: "short", timeStyle: "short" })) });
  $("trend-keys").replaceChildren(...series.map((s) => el("span", {}, el("i", { class: "key", style: `background:${s.color}` }), s.name)));
}

// ---------------------------------------------------------------- map

/** Divide a box among parts so that each comes out about square (Bruls, Huizing, van Wijk). */
function squarify(parts, x, y, w, h, total) {
  const out = [];
  const scale = (w * h) / total;
  let i = 0;
  while (i < parts.length && w > 0.5 && h > 0.5) {
    const side = Math.min(w, h);
    let sum = 0, worst = Infinity, end = i;
    while (end < parts.length) {
      const next = sum + parts[end].s * scale, thick = next / side;
      // The thinnest is the last one, the longest the first.
      const ratio = Math.max((parts[i].s * scale) / thick / thick, (thick * thick) / (parts[end].s * scale));
      if (ratio > worst) break;
      worst = ratio;
      sum = next;
      end++;
    }
    const thick = sum / side;
    let along = 0;
    for (; i < end; i++) {
      const long = (parts[i].s * scale) / thick;
      out.push(w >= h ? { p: parts[i], x, y: y + along, w: thick, h: long } : { p: parts[i], x: x + along, y, w: long, h: thick });
      along += long;
    }
    if (w >= h) { x += thick; w -= thick; } else { y += thick; h -= thick; }
  }
  return out;
}

/** Files are not recorded one by one. What a folder gained outside its subfolders is shown on all its files. */
function ofFiles(folder) {
  if (folder.g === undefined) return undefined;
  const inside = (folder.c ?? []).filter((p) => p.c);
  if (inside.some((p) => p.g === undefined)) return undefined;
  const sum = (key) => folder[key] - inside.reduce((a, p) => a + p[key], 0);
  return { g: sum("g"), s: sum("s") };
}

function tint(p, files) {
  if (mapTint === "kind") return [kindColour(p.k), 0.75];
  if (p.g === undefined && !p.c && files) p = files;
  if (p.g === undefined) return ["var(--axis)", 0.45];
  // The share of what is there now that came or went.
  const share = Math.min(1, Math.abs(p.g) / Math.max(1, p.s));
  return share < 0.005 ? ["var(--axis)", 0.45] : [p.g > 0 ? "var(--s2)" : "var(--s1)", 0.3 + 0.6 * share];
}

function drawMap() {
  const host = $("map");
  if (!look || !host.clientWidth) return;
  for (const b of $("map-tint").children) b.setAttribute("aria-pressed", String(b.dataset.tint === mapTint));
  const width = host.clientWidth, height = drawnHeight(host, "--map", 340);
  const root = svg("svg", { viewBox: `0 0 ${width} ${height}`, width, height, role: "img", "aria-label": `Map of ${look.path}: the same as the list, as boxes` });
  const letters = (px) => Math.floor((px - 6) / 6.1);
  const draw = (parts, box, at, total, files) => {
    const sorted = [...parts].sort((a, b) => b.s - a.s);
    for (const b of squarify(sorted, box.x, box.y, box.w, box.h, total)) {
      if (b.w < 2 || b.h < 2) continue;
      const path = at ? `${at}/${b.p.n}` : b.p.n;
      const [fill, opacity] = tint(b.p, files);
      const g = svg("g", b.p.rest ? {} : { "data-path": path, ...(b.p.c ? { class: "folder", "data-at": path } : {}) });
      g.info = { path, p: b.p };
      const deep = b.p.c?.length && b.w > 26 && b.h > 30;
      g.append(svg("rect", { x: b.x + 0.5, y: b.y + 0.5, width: Math.max(0, b.w - 1), height: Math.max(0, b.h - 1), fill: deep ? "var(--panel2)" : fill, "fill-opacity": deep ? 1 : opacity, stroke: "var(--line)" }));
      if (letters(b.w) >= 4 && b.h > 14) {
        const text = svg("text", { x: b.x + 4, y: b.y + 11 });
        text.textContent = b.p.n.length > letters(b.w) ? b.p.n.slice(0, letters(b.w) - 1) + "…" : b.p.n;
        g.append(text);
      }
      root.append(g);
      if (deep) draw(b.p.c, { x: b.x + 2, y: b.y + 14, w: b.w - 4, h: b.h - 16 }, path, b.p.s, ofFiles(b.p));
    }
  };
  // What is too small for a box of its own gets one together.
  const rest = look.size - look.map.reduce((a, p) => a + p.s, 0);
  const all = rest > 0 ? [...look.map, { n: "everything smaller", s: rest, k: 8, rest: true }] : look.map;
  draw(all, { x: 0, y: 0, w: width, h: height }, look.at, Math.max(1, look.size), ofFiles({ s: look.size, g: look.since ? look.grown : undefined, c: look.map }));
  const under = (e) => e.target.closest("g");
  root.addEventListener("pointermove", (e) => {
    const info = under(e)?.info;
    if (!info) return tooltip.hide();
    const rows = [{ value: size(info.p.s), name: `${((info.p.s / look.size) * 100).toFixed(1)} %` }];
    if (info.p.g !== undefined) rows.push({ value: gain(info.p.g), name: `since ${day(look.since)}` });
    rows.push({ color: kindColour(info.p.k), value: "", name: `${info.p.c ? "mostly " : ""}${disks.kinds[info.p.k].toLowerCase()}` });
    tooltip.show(e.clientX, e.clientY, info.p.rest ? info.p.n : info.path, rows);
  });
  root.addEventListener("pointerleave", () => tooltip.hide());
  root.addEventListener("click", act(async (e) => {
    const info = under(e)?.info;
    if (!info) return;
    tooltip.hide();
    const at = info.p.c ? info.path : info.path.split("/").slice(0, -1).join("/");
    if (at !== look.at) await openFolder(look.root, at, spot.since);
  }));
  host.replaceChildren(root);
  const key = (colour, text) => el("span", {}, el("i", { class: "key box", style: `background:${colour}` }), text);
  const total = look.kinds.reduce((a, b) => a + b, 0);
  $("map-keys").replaceChildren(...(mapTint === "kind"
    ? (total ? look.kinds.map((v, k) => [v, k]).filter(([v]) => v > total / 200).sort((a, b) => b[0] - a[0]).map(([v, k]) => key(kindColour(k), `${disks.kinds[k]} ${size(v)}`)) : [el("span", {}, "Scan again to see the kinds of file.")])
    : look.since ? [key("var(--s2)", "Grew"), key("var(--s1)", "Shrank"), key("var(--axis)", "The same, or not known"), el("span", {}, `since ${new Date(look.since).toLocaleString()}`)]
    : [el("span", {}, "Growth shows from the second scan on.")]));
}

// ---------------------------------------------------------------- file systems

let fileSystems = null;
async function loadFileSystems(read) {
  fileSystems = await api("api/disks/filesystems", read ? "POST" : "GET");
  renderFileSystems();
}
function renderFileSystems() {
  const all = fileSystems.flatMap((d) => d.parts.filter((p) => p.fs && p.check.state !== "none").map((p) => ({ ...p, drive: d })));
  const rank = { errors: 0, dirty: 1, unknown: 2, ok: 3 };
  all.sort((a, b) => rank[a.check.state] - rank[b.check.state]);
  const n = (s) => all.filter((p) => p.check.state === s).length, bad = n("errors") + n("dirty"), closed = n("unknown");
  $("fs-panel").hidden = !all.length;
  $("fs-sum").replaceChildren(bad ? badge(["critical", "✕", `${bad} of ${all.length} with errors or in need of a check`]) : closed ? badge(["muted", "?", `No errors in ${all.length - closed} of ${all.length}; ${closed} not read`]) : badge(["good", "✓", "No errors in any"]));
  $("fs-table").replaceChildren(head("Partition", "Errors", "Where", "Drive"), el("tbody", {}, ...all.map((p) => el("tr", { class: "data", "data-drive": p.drive.path.slice(5) },
    el("td", {}, p.name, el("small", {}, ` ${p.fs}`)), 
    el("td", { title: p.check.read ? `Read ${new Date(p.check.read).toLocaleString()}` : p.check.text }, badge([...FS_STATE[p.check.state].slice(0, 2), p.check.state === "unknown" ? "Not read" : p.check.text])),
    el("td", {}, p.mounts[0] ?? p.label ?? "not mounted"), el("td", { class: "muted" }, p.drive.model)))));
}
$("fs-read").onclick = act(async () => { notice("The system asks for your password in a window of its own."); await loadFileSystems(true); });
menuFor("#fs-table tr[data-drive]", (e) => ({ heading: e.cells[0].innerText.trim(), items: [
  { text: "Show the drive's details", run: async () => { showPage("hardware"); await loadHardware(); await showDevice("Drives", e.dataset.drive); } }, copyItem("Copy row", [...e.cells].map((c) => c.innerText.trim()).join("\t"))] }));

// ---------------------------------------------------------------- bad sectors

const CHECKED = {
  running: ["", "…", "Reading"], finished: ["good", "✓", "Everything could be read"], stopped: ["", "–", "Stopped"], failed: ["critical", "✕", "Not finished"],
};
const drivePick = () => $("surface-drive").value;

/** The check on show: the running or last one if it fits the chosen drive, else the saved one. */
function shownCheck() {
  const now = disks.surface;
  if (now && (now.state === "running" || now.drive === drivePick())) return now;
  const d = surfaceDrives?.drives.find((x) => x.path === drivePick());
  return d && surfaceDrives.past.find((c) => c.name === d.name && c.size === d.size);
}

function renderSurface() {
  const pick = $("surface-drive"), running = disks.surface?.state === "running";
  const list = surfaceDrives?.drives ?? [];
  const chosen = running ? disks.surface.drive : pick.value || store.get("surface-drive", "");
  pick.replaceChildren(...list.map((d) => el("option", { value: d.path }, `${d.name} · ${size(d.size)} (${d.path})`)));
  if (list.some((d) => d.path === chosen)) pick.value = chosen;
  pick.disabled = running;
  $("surface-quick").disabled = $("surface-full").disabled = running || !list.length;
  $("surface-stop").hidden = !running;
  const drive = list.find((d) => d.path === pick.value), c = shownCheck();
  const out = [];
  if (!list.length) out.push(el("p", { class: "note" }, "No drive can be read directly on this system."));
  // What the drive itself counted, if smartctl may ask it.
  const own = (snap?.sensors ?? []).filter((s) => s.id.startsWith("smart/") && s.value !== null && drive && drive.path.startsWith(/\((.+)\)$/.exec(s.device)?.[1] ?? "\0")
    && /\/(pending|reallocated|uncorrectable|media-errors)$/.test(s.id));
  if (own.length) out.push(el("p", { class: "note" }, `The drive's own count: ${own.map((s) => `${s.value} ${s.name.toLowerCase()}`).join(", ")}.`));
  if (c) out.push(...describeCheck(c, drive));
  $("surface").replaceChildren(...out);
  if (c) drawFields(c, drive);
}

function describeCheck(c, drive) {
  const found = c.bad_bytes > 0;
  const [tone, icon, text] = CHECKED[c.state];
  const word = found ? ["critical", "✕", `${size(c.bad_bytes)} cannot be read`] : c.state === "finished" && c.quick ? ["good", "✓", "All samples could be read"] : [tone, icon, text];
  const speed = c.seconds > 0 ? c.done / c.seconds : 0, left = speed ? (c.total - c.done) / speed : null;
  const facts = [`${size(c.done)} of ${size(c.total)}`, `${size(speed)}/s`, c.state === "running" ? (left !== null && c.done ? `${format("duration", left)} left` : "waiting for the rights or the drive") : new Date(c.started).toLocaleString(), c.quick ? "quick check" : "whole drive"];
  const out = [el("div", { class: "bar" }, badge(word), el("span", { class: "mono signal" }, facts.join(" · ")))];
  if (c.state === "running") out.push(el("div", { class: "meter" }, el("i", { style: `width:${c.total ? (c.done / c.total) * 100 : 0}%` })));
  if (c.error) out.push(el("p", { class: "note" }, c.error));
  out.push(el("div", { id: "fields", role: "img", "aria-label": `Map of the drive: ${found ? "some places cannot be read" : "no unreadable place found"}` }),
    el("div", { class: "legend" }, ...[["g", "Read"], ["s", `Slow (${c.slow.toLocaleString()} blocks, longest ${c.slowest_ms} ms)`], ["b", "Cannot be read"], [".", "Not read yet"]].map(([k, t]) => el("span", {}, el("i", { class: `key box cell-${k === "." ? "n" : k}` }), t))),
    el("div", { id: "surface-speed", class: "plot" }));
  if (found) {
    out.push(el("p", {}, "Back up this drive now, then replace it. Drives with unreadable sectors usually get more of them."));
    const where = (at) => {
      const p = drive?.parts.find((x) => at >= x.start && at < x.start + x.size);
      return p ? `${p.name}${p.mount ? `, ${p.mount}` : ""}` : "outside the partitions";
    };
    out.push(el("table", { class: "lines" }, head("Where", ">At", ">Length"), el("tbody", {}, ...c.bad.slice(0, 200).map(([at, length]) => el("tr", { class: "data" },
      el("td", {}, where(at)), el("td", { class: "n", title: `byte ${at}` }, `${(at / 2 ** 20).toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 })} MiB`), el("td", { class: "n" }, size(length)))))));
    if (c.bad.length > 200) out.push(el("p", { class: "note" }, `${(c.bad.length - 200).toLocaleString()} more places are not listed.`));
  }
  return out;
}

function drawFields(c) {
  const width = $("fields").clientWidth;
  if (!width || !c.map) return;
  const n = c.map.length, step = Math.max(8, Math.min(16, Math.floor(width / 60))), across = Math.floor(width / step);
  const root = svg("svg", { width, height: Math.ceil(n / across) * step });
  // One path per state is far quicker to draw than a thousand boxes.
  const paths = { g: "", s: "", b: "", n: "" };
  [...c.map].forEach((k, i) => { paths[k === "." ? "n" : k] += `M${(i % across) * step} ${Math.floor(i / across) * step}h${step - 1}v${step - 1}h${1 - step}z`; });
  for (const [k, d] of Object.entries(paths)) if (d) root.append(svg("path", { d, class: `cell-${k}` }));
  root.addEventListener("pointermove", (e) => {
    const box = root.getBoundingClientRect();
    const column = Math.floor((e.clientX - box.left) / step), i = Math.floor((e.clientY - box.top) / step) * across + column;
    if (column >= across || !c.map[i]) return tooltip.hide();
    tooltip.show(e.clientX, e.clientY, `${size((i / n) * c.size)} to ${size(((i + 1) / n) * c.size)}`, [{ value: { g: "read", s: "slow", b: "bad", ".": "not read" }[c.map[i]], name: c.speeds[i] ? `${size(c.speeds[i])}/s` : "" }]);
  });
  root.addEventListener("pointerleave", () => tooltip.hide());
  $("fields").replaceChildren(root);
  // A chart of a handful of places says nothing.
  if (c.state !== "running" && n > 20) {
    lineChart($("surface-speed"), { times: c.speeds.map((_, i) => (i / n) * c.size), series: [{ name: "Reading speed", color: css("--s1"), values: c.speeds.map((v) => v || null) }], format: (v) => `${size(v)}/s`, zero: true, binary: true, height: 130, label: "Reading speed along the drive", time: size });
  }
}

const startSurface = (quick) => act(async () => {
  store.set("surface-drive", drivePick());
  await api("api/disks/surface", "POST", { drive: drivePick(), quick });
  disks = await api("api/disks");
  renderSurface();
});

// ---------------------------------------------------------------- wiring

$("scan-form").addEventListener("submit", act(async (e) => {
  e.preventDefault();
  await startScan($("scan-folder").value.trim());
  $("scan-folder").value = "";
}));
$("since").onchange = act((e) => openFolder(look.root, look.at, Number(e.target.value)));
for (const b of $("map-tint").children) b.onclick = () => { mapTint = b.dataset.tint; store.set("map-tint", mapTint); drawMap(); };
$("surface-drive").onchange = () => { store.set("surface-drive", drivePick()); renderSurface(); };
$("surface-quick").onclick = startSurface(true);
$("surface-full").onclick = startSurface(false);
$("surface-stop").onclick = act(() => api("api/disks/surface", "DELETE"));
let redraw;
/** The charts hold their size and colours, so draw them again when either changes. */
const drawAgain = () => {
  clearTimeout(redraw);
  redraw = setTimeout(() => {
    if (page !== "disks" || !disks) return;
    renderSurface();
    if (look) { drawMap(); drawTrend().catch(() => {}); }
  }, 150);
};
addEventListener("resize", drawAgain);
$("theme").addEventListener("click", drawAgain);
