"use strict";
// Bars and panels that can be dragged to size, the menus behind the right
// mouse button, and questions before something drastic.

// ---------------------------------------------------------------- sizes

/** Sizes the user dragged, by the name of their CSS variable. Columns side by side are a list of shares. */
const sizes = store.get("sizes", {});
const cssSize = (name, px) => {
  for (const p of document.querySelectorAll(`[data-height="${name}"]`)) p.classList.toggle("fixed", px !== undefined);
  if (Array.isArray(px)) return document.documentElement.style.setProperty(name, px.map((f) => `minmax(0, ${f}fr)`).join(" "));
  if (px === undefined) document.documentElement.style.removeProperty(name);
  else document.documentElement.style.setProperty(name, `${px}px`);
  // The upper and lower bar grow with everything in them.
  const usual = { "--bar": 32, "--foot": 22 }[name];
  if (usual) document.documentElement.style.setProperty(`${name}-zoom`, String((px ?? usual) / usual));
  if (name === "--rail") document.body.classList.toggle("wide-rail", (px ?? 0) >= 90);
};
for (const [name, px] of Object.entries(sizes)) cssSize(name, px);

/**
 * A bar to drag. `edge` is the side of the resized part it sits on. Arrow keys
 * work too, and a double click brings back the usual size.
 */
function splitter({ name, edge, least, most, what, redraw }) {
  const across = edge === "left" || edge === "right", sign = edge === "right" || edge === "bottom" ? 1 : -1;
  const bar = el("div", { class: `splitter ${edge}`, role: "separator", tabindex: "0", "aria-orientation": across ? "vertical" : "horizontal", "aria-label": `Resize ${what}`, title: `Drag to resize ${what}. Double-click for the usual size.` });
  const now = () => { const box = bar.parentElement === document.body || bar.dataset.of ? document.querySelector(bar.dataset.of) : bar.parentElement; const r = box.getBoundingClientRect(); return across ? r.width : r.height; };
  const set = (px) => {
    const room = across ? innerWidth : innerHeight;
    sizes[name] = Math.round(Math.max(least, Math.min(most ?? room * 0.7, px)));
    cssSize(name, sizes[name]);
    redraw?.();
  };
  const done = () => { store.set("sizes", sizes); dispatchEvent(new Event("resize")); };
  bar.addEventListener("pointerdown", (e) => {
    if (e.button) return;
    e.preventDefault();
    bar.setPointerCapture(e.pointerId);
    const from = across ? e.clientX : e.clientY, size = now();
    let moved = false;
    bar.classList.add("dragging");
    const move = (m) => { const by = (across ? m.clientX : m.clientY) - from; if (by) { moved = true; set(size + sign * by); } };
    const up = () => {
      bar.removeEventListener("pointermove", move);
      bar.classList.remove("dragging");
      if (moved) done();
    };
    bar.addEventListener("pointermove", move);
    bar.addEventListener("lostpointercapture", up, { once: true });
  });
  bar.addEventListener("dblclick", () => { delete sizes[name]; cssSize(name, undefined); done(); });
  bar.addEventListener("keydown", (e) => {
    const step = (across ? { ArrowLeft: -10, ArrowRight: 10 } : { ArrowUp: -10, ArrowDown: 10 })[e.key];
    if (!step) return;
    e.preventDefault();
    set(now() + sign * step);
    done();
  });
  return bar;
}

/** A bar beside a part that scrolls: it lies in the same cell of the grid. */
function splitBeside(selector, options) {
  const part = document.querySelector(selector), bar = splitter(options);
  bar.dataset.of = selector;
  part.after(bar);
}

splitBeside("#toolbar", { name: "--bar", edge: "bottom", least: 28, most: 64, what: "the upper bar" });
splitBeside("#rail", { name: "--rail", edge: "right", least: 40, most: 220, what: "the side bar" });
splitBeside("#status", { name: "--foot", edge: "top", least: 18, most: 44, what: "the status bar" });
splitBeside("#chat", { name: "--chat", edge: "left", least: 260, what: "the assistant" });
splitBeside("#inspector", { name: "--inspector", edge: "left", least: 200, what: "the details" });
splitBeside("#sy-left", { name: "--channels", edge: "right", least: 150, what: "the folders" });
splitBeside("#sy-service", { name: "--inspector", edge: "left", least: 200, what: "the details" });
splitBeside("#device-bar", { name: "--inspector", edge: "left", least: 200, what: "the details" });
splitBeside("#channels", { name: "--channels", edge: "right", least: 150, what: "the channels" });
splitBeside("#test-form", { name: "--test-form", edge: "right", least: 240, what: "the settings of the run" });

/** Give a panel a lower edge to drag. Panels with one name share their height. `redraw` is for what follows a drawing in it. */
const stretch = (panel, name, what, least = 120, redraw) => panel.append(splitter({ name, edge: "bottom", least, most: 1600, what, redraw }));
/** The same for a panel whose content scrolls when it gets less room. */
function stretchList(panel, name, what, least = 70) {
  panel.dataset.height = name;
  panel.style.height = `var(${name}, auto)`;
  panel.classList.toggle("fixed", sizes[name] !== undefined);
  stretch(panel, name, what, least);
}
/** How high a drawing has to be to fill its panel: the rest of the panel keeps its height. */
const drawnHeight = (host, name, usual) => {
  const panel = host.closest(".panel");
  return sizes[name] ? Math.max(60, sizes[name] - panel.offsetHeight + host.offsetHeight) : usual;
};

/** Bars between the columns of a grid. What one column gains, its neighbour loses. */
function splitColumns(grid, name, count, what, least = 160) {
  for (const old of grid.querySelectorAll(":scope > .splitter.between")) old.remove();
  if (sizes[name]?.length !== count) { delete sizes[name]; cssSize(name, undefined); }
  grid.classList.add("columns");
  for (let i = 0; i < count - 1; i++) {
    const bar = el("div", { class: "splitter right between", role: "separator", tabindex: "0", "aria-orientation": "vertical", "aria-label": `Resize ${what}`, title: `Drag to resize ${what}. Double-click for the usual size.`, style: `grid-column:${i + 1} / ${i + 2}` });
    const now = () => getComputedStyle(grid).gridTemplateColumns.split(" ").map(parseFloat).slice(0, count);
    const move = (before, by) => {
      const wide = [...before], room = Math.min(least, before[i], before[i + 1]);
      const step = Math.max(room - before[i], Math.min(before[i + 1] - room, by));
      wide[i] += step;
      wide[i + 1] -= step;
      sizes[name] = wide.map((w) => Math.round(w));
      cssSize(name, sizes[name]);
    };
    const done = () => { store.set("sizes", sizes); dispatchEvent(new Event("resize")); };
    bar.addEventListener("pointerdown", (e) => {
      if (e.button) return;
      e.preventDefault();
      bar.setPointerCapture(e.pointerId);
      bar.classList.add("dragging");
      const before = now(), from = e.clientX;
      const drag = (m) => { if (m.clientX !== from || sizes[name]) move(before, m.clientX - from); };
      bar.addEventListener("pointermove", drag);
      bar.addEventListener("lostpointercapture", () => { bar.removeEventListener("pointermove", drag); bar.classList.remove("dragging"); done(); }, { once: true });
    });
    bar.addEventListener("dblclick", () => { delete sizes[name]; cssSize(name, undefined); done(); });
    bar.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: -10, ArrowRight: 10 }[e.key];
      if (!step) return;
      e.preventDefault();
      move(now(), step);
      done();
    });
    grid.append(bar);
  }
}

stretchList($("tiles-box"), "--tiles", "the tiles", 60);
document.querySelectorAll(".grid3 > .panel").forEach((p, i) => stretch(p, i < 3 ? "--row-1" : "--row-2", "the panels", 90));
splitColumns(document.querySelector(".grid3"), "--overview-columns", 3, "the panels");
stretch($("stats-panel"), "--stats", "the table", 60);
stretch($("then"), "--then", "the table", 60);
for (const id of ["drivers", "network", "health"]) {
  splitColumns(document.querySelector(`#${id} .split-drivers`), `--${id}-columns`, 2, "the panels");
  for (const p of document.querySelectorAll(`#${id} .split-drivers > .panel`)) stretchList(p, `--${id}-row`, "the panels", 120);
}
splitColumns(document.querySelector(".split-disks"), "--disks-columns", 2, "the panels");
// Panels one above the other: each has a height of its own.
for (const id of ["cores-panel", "usage-panel", "models-panel", "folder-panel", "growth-panel", "fs-panel", "surface-panel", "quick-panel", "running-panel", "frames-panel"]) stretchList($(id), `--${id}`, "the panel");
document.querySelectorAll("#memory > .panel:has(#holders), #benchmarks > .column > .panel:not([id]), #network .column > .panel:not(:first-child), #disks > .panel:first-child, #alerts > .panel").forEach((p, i) => stretchList(p, `--${p.closest(".page").id}-${i}`, "the panel"));
stretch(document.querySelector("#network .column > .panel"), "--traffic", "the chart", 110);
stretch($("map-panel"), "--map", "the map", 140, () => drawMap());

// ---------------------------------------------------------------- menus

/** What a right click offers, by selector. Each builder gets the element and returns items. */
const menus = [];
const menuFor = (selector, build) => menus.push([selector, build]);
let openMenu = null;

function closeMenu(refocus) {
  if (!openMenu) return;
  const { root, before } = openMenu;
  openMenu = null;
  root.remove();
  if (refocus && before?.isConnected) before.focus({ preventScroll: true });
}

/** items: {text, run, danger, disabled, checked}, or null for a line between. */
function showMenu(x, y, heading, items) {
  closeMenu();
  tooltip.hide();
  const root = el("div", { class: "menu", role: "menu", tabindex: "-1", "aria-label": heading || "Menu" }, heading ? el("div", { class: "menu-head" }, heading) : null);
  let line = true; // No line at the start, or two in a row.
  for (const i of items) {
    if (!i) { if (!line) root.append(el("hr")); line = true; continue; }
    line = false;
    root.append(el("button", { type: "button", role: i.checked === undefined ? "menuitem" : "menuitemcheckbox", class: i.danger ? "danger" : "", disabled: Boolean(i.disabled), title: i.why ?? null,
      "aria-checked": i.checked === undefined ? null : String(i.checked), onclick: (e) => { closeMenu(true); act(i.run)(e); } }, i.text));
  }
  if (root.lastElementChild?.tagName === "HR") root.lastElementChild.remove();
  openMenu = { root, before: document.activeElement };
  document.body.append(root);
  const box = root.getBoundingClientRect();
  root.style.left = `${Math.max(4, Math.min(x, innerWidth - box.width - 4))}px`;
  root.style.top = `${Math.max(4, Math.min(y, innerHeight - box.height - 4))}px`;
  root.focus({ preventScroll: true });
}

document.addEventListener("contextmenu", (e) => {
  // Text fields and marked text keep the browser's own menu, and so does Shift.
  if (e.shiftKey || !(e.target instanceof Element) || e.target.closest("input:not([type=checkbox]), textarea, select, .prose") || String(getSelection())) return;
  if (e.target.closest(".menu")) return e.preventDefault();
  let heading = "";
  const items = [];
  // What lies innermost comes first.
  const found = menus.map(([selector, build]) => [e.target.closest(selector), build]).filter(([on]) => on)
    .sort(([a], [b]) => (a === b ? 0 : a.contains(b) ? 1 : -1));
  for (const [on, build] of found) {
    const made = build(on, e);
    if (!made) continue;
    heading ||= made.heading ?? "";
    items.push(null, ...made.items);
  }
  if (!items.length) return;
  e.preventDefault();
  const box = e.target.getBoundingClientRect();
  // The menu key of the keyboard has no place of its own.
  const [x, y] = e.clientX || e.clientY ? [e.clientX, e.clientY] : [box.left + 10, box.bottom];
  showMenu(x, y, heading, items);
});
document.addEventListener("pointerdown", (e) => { if (openMenu && !openMenu.root.contains(e.target)) closeMenu(); }, true);
document.addEventListener("scroll", (e) => { if (openMenu && !openMenu.root.contains(e.target)) closeMenu(); }, true);
addEventListener("blur", () => closeMenu());
addEventListener("resize", () => closeMenu());
document.addEventListener("keydown", (e) => {
  if (!openMenu) return;
  const list = [...openMenu.root.querySelectorAll("button:not(:disabled)")], at = list.indexOf(document.activeElement);
  const to = { ArrowDown: at + 1, ArrowUp: at < 0 ? list.length - 1 : at - 1, Home: 0, End: list.length - 1 }[e.key];
  if (to !== undefined) list[(to + list.length) % list.length]?.focus();
  else if (e.key === "Escape" || e.key === "Tab") closeMenu(true);
  else return;
  e.preventDefault();
  e.stopPropagation();
}, true);

async function copyText(text) {
  try { await navigator.clipboard.writeText(text); } catch {
    // Without a secure address there is no clipboard for scripts, except this way.
    const t = el("textarea", { style: "position:fixed;opacity:0" });
    t.value = text;
    document.body.append(t);
    t.select();
    const done = document.execCommand("copy");
    t.remove();
    if (!done) throw new Error("The browser does not let this page copy.");
  }
}
const copyItem = (text, value) => ({ text, run: () => copyText(value) });

// ---------------------------------------------------------------- questions

/** Ask before doing something. True if the user says yes. */
function askFirst({ heading, lines, yes }) {
  return new Promise((done) => {
    const dialog = el("dialog", { class: "ask", "aria-label": heading }, el("b", {}, heading), ...lines.map((l) => el("p", {}, l)));
    const button = (text, value, kind) => el("button", { type: "button", class: kind, onclick: () => dialog.close(value) }, text);
    const no = button("Cancel", "", "");
    dialog.append(el("div", { class: "bar" }, el("span", { class: "spacer" }), no, button(yes, "yes", "danger")));
    dialog.addEventListener("close", () => { dialog.remove(); done(dialog.returnValue === "yes"); });
    document.body.append(dialog);
    dialog.showModal();
    // Return must not end a program by accident.
    no.focus();
  });
}

/** Ending these takes the session or the desktop along. */
const VITAL = /^(systemd|init|gnome-shell|gnome-session.*|gdm.*|Xorg|Xwayland|kwin.*|plasmashell|cinnamon|xfce4-session|mutter|sddm.*|lightdm|dbus-daemon|dbus-broker|pipewire|wireplumber|explorer\.exe|csrss\.exe|winlogon\.exe|dwm\.exe|WindowServer|loginwindow|Finder|Dock)$/;

/** p: {pid, started, name}. */
async function endProgram(p, force = false) {
  const lines = [force ? "It ends at once and cannot save anything. Work in it that is not saved is lost."
    : "It is asked to close. Work in it that is not saved may be lost."];
  if (VITAL.test(p.name)) lines.push("Your desktop needs this program. Ending it can log you out and close everything that is open.");
  if (!await askFirst({ heading: `${force ? "End by force" : "End"} ${p.name} (process ${p.pid})?`, lines, yes: force ? "End by force" : "End it" })) return;
  const { ended: gone } = await api("api/programs/end", "POST", { pid: p.pid, started: p.started, force });
  if (!gone && !force) return endProgramStuck(p);
  if (!gone) throw new Error(`${p.name} is still there. The system may be waiting for a device it uses.`);
  notice(`${p.name} (process ${p.pid}) has ended.`);
  ended.add(`${p.pid}/${p.started}`);
  if (page === "memory") await loadMemory();
}
async function endProgramStuck(p) {
  if (await askFirst({ heading: `${p.name} has not closed`, lines: ["It may still be saving, or it does not react. You can wait, or end it by force; then it cannot save anything."], yes: "End by force…" })) return endProgram(p, true);
}

/** A short word at the bottom about something that worked. */
let noticeTimer;
function notice(text) {
  $("notice").textContent = text;
  $("notice").hidden = false;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => { $("notice").hidden = true; }, 5000);
}

// ---------------------------------------------------------------- what the menus offer

const programItems = (p, extra = []) => [
  ...extra,
  { text: "End…", danger: true, disabled: !p.own, why: p.own ? undefined : "It belongs to the system or to another user", run: () => endProgram(p) },
  { text: "End by force…", danger: true, disabled: !p.own, run: () => endProgram(p, true) },
  null, copyItem("Copy name", p.name), copyItem("Copy process id", String(p.pid)),
];

menuFor("[data-sensor]", (e) => {
  const id = e.dataset.sensor, s = sensor(id);
  if (!s) return null;
  const on = plotted.includes(id);
  return { heading: title(s), items: [
    page === "graphs" ? { text: "Take off the graphs", run: () => togglePlot(id, false) } : { text: "Plot in Graphs", checked: on, run: () => togglePlot(id, !on) },
    { text: "Show in Graphs only", run: () => { setPlotted([id]); showPage("graphs"); } },
    { text: "Rename, correct…", run: async () => { showPage("sensors"); await loadTuning(); inspect(id); } },
    { text: s.hidden ? "Show again" : "Hide", run: async () => {
      const t = await api("api/tuning"), mine = { ...(t.adjust[id] ?? {}), hidden: !s.hidden };
      await saveTuning({ ...t, adjust: { ...t.adjust, [id]: mine } });
    } },
    { text: "Alert me about it…", run: async () => { showPage("alerts"); await loadAlerts(); form2.elements.sensor.value = id; form2.elements.threshold.focus(); } },
    null, copyItem(`Copy value (${format(s.kind, s.value)})`, format(s.kind, s.value)), copyItem("Copy id", id),
  ] };
});
menuFor("[data-pid]", (e) => {
  const pid = Number(e.dataset.pid), p = snap?.processes.find((x) => x.pid === pid);
  if (!p) return null;
  const name = p.script ?? p.name;
  return { heading: `${name} (process ${pid})`, items: programItems({ ...p, name }, [{ text: "Show in the memory map", run: () => showHolder(pid) }, null]) };
});
menuFor("tr:has([data-fold])", (e) => {
  const fold = e.querySelector("[data-fold]"), name = fold.dataset.fold.replace(/^\w+:/, "");
  return { heading: name, items: [{ text: fold.getAttribute("aria-expanded") === "true" ? "Close" : "Look inside", run: () => fold.click() },
    { text: "Show in the memory map", run: () => { showPage("memory"); $("holder-filter").value = name; renderMemory(); } }, copyItem("Copy name", name)] };
});
menuFor("#charts > .panel", (e) => {
  const g = [...graphs.values()].find((x) => x.root === e);
  return g && { heading: g.title, items: [
    { text: "Save as PNG", run: () => saveChart(g, "png") }, { text: "Save as SVG", run: () => saveChart(g, "svg") }, null, ...rangeItems(),
    null, { text: "A lane each", checked: $("lanes").checked, run: () => { $("lanes").checked = !$("lanes").checked; render(); } },
    { text: "Clear the graphs", run: () => setPlotted([]) },
  ] };
});
const rangeItems = () => [...$("range").options].map((o) => ({ text: `Last ${o.textContent}`, checked: o.selected, run: () => { $("range").value = o.value; render(); } }));
menuFor("#cores-panel, #usage-panel", () => ({ items: rangeItems() }));
menuFor("#usage-panel [data-program]", (e) => ({ heading: e.dataset.program, items: [
  { text: "Show in the memory map", run: () => { showPage("memory"); $("holder-filter").value = e.dataset.program; renderMemory(); } }, copyItem("Copy name", e.dataset.program)] }));
menuFor("[data-holder]", (e) => holderMenu(Number(e.dataset.holder)));
menuFor("#reports tr[data-run]", (e) => {
  const r = reports.find((x) => x.id === e.dataset.run);
  return r && { heading: r.name, items: [
    { text: "Compare", checked: selected.has(r.id), run: () => { selected.has(r.id) ? selected.delete(r.id) : selected.add(r.id); renderReports(); } },
    { text: "Compare only this", run: () => { selected = new Set([r.id]); renderReports(); } },
    { text: "Run it again", disabled: Boolean(snap?.test), run: () => startRuns([r.config]) },
    { text: "Export as web page", run: () => download("api/reports/export", { ids: [r.id], format: "html" }) },
    null, { text: "Delete…", danger: true, run: async () => {
      if (!await askFirst({ heading: `Delete the saved run "${r.name}"?`, lines: ["This cannot be undone."], yes: "Delete" })) return;
      await api(`api/reports/${encodeURIComponent(r.id)}`, "DELETE");
      await loadReports();
    } },
  ] };
});
menuFor("#volumes tr[data-root]", (e) => {
  const root = e.dataset.root;
  return { heading: root, items: [{ text: "Open", disabled: !isScan(root), run: () => openFolder(root, "") },
    { text: isScan(root) ? "Scan again" : "Scan", disabled: Boolean(disks.running), run: () => startScan(root) },
    { text: "Show in the file manager", disabled: !disks.may.open || !isScan(root), why: isScan(root) ? undefined : "Scan it first", run: () => openFile(root, "", false) },
    null, copyItem("Copy path", root)] };
});
const fullPath = (at) => (at ? `${look.root.replace(/\/$/, "")}/${at}` : look.root);
menuFor("#folder tr[data-at], #areas tr[data-at], #biggest tr[data-at], #map g[data-path]", (e) => {
  const at = e.dataset.at ?? e.dataset.path, folder = e.dataset.folder !== undefined || e.classList.contains("folder");
  if (!at) return { heading: look.root, items: [{ text: "Open", run: () => openFolder(look.root, "", spot.since) }, copyItem("Copy path", look.root)] };
  return { heading: at, items: fileItems(at, folder) };
});
/** The names of the pages beside their symbols, or only the symbols. */
function toggleRail() {
  if (document.body.classList.contains("wide-rail")) delete sizes["--rail"]; else sizes["--rail"] = 140;
  cssSize("--rail", sizes["--rail"]);
  store.set("sizes", sizes);
  dispatchEvent(new Event("resize"));
}
const railButton = el("button", { type: "button", id: "rail-names", onclick: toggleRail }, svg("svg", { viewBox: "0 0 18 18", "aria-hidden": "true" }, svg("path", { d: "M2.5 3h13v12h-13zM6.5 3v12M9.5 6.5 12 9l-2.5 2.5" })), el("span", {}, "Collapse"));
$("rail").prepend(railButton);
/** It says what a click does; the bar gets its names by dragging too. */
function nameRailButton() {
  const wide = document.body.classList.contains("wide-rail");
  railButton.title = wide ? "Show only the symbols" : "Show the names of the pages";
  railButton.setAttribute("aria-label", railButton.title);
  railButton.setAttribute("aria-expanded", String(wide));
}
nameRailButton();
addEventListener("resize", nameRailButton);
menuFor("#rail button[data-page]", (e) => ({ heading: PAGES[e.dataset.page], items: [{ text: "Open", run: () => showPage(e.dataset.page) },
  { text: "Names beside the symbols", checked: document.body.classList.contains("wide-rail"), run: toggleRail }] }));
menuFor("#toolbar, #rail, #status, .splitter", () => ({ items: [{ text: "Usual sizes for all bars", disabled: !Object.keys(sizes).length, run: () => {
  for (const name of Object.keys(sizes)) { delete sizes[name]; cssSize(name, undefined); }
  store.set("sizes", sizes);
  dispatchEvent(new Event("resize"));
} }] }));
menuFor("tr.data", (e) => ({ items: [copyItem("Copy row", [...e.cells].map((c) => c.innerText.trim().replace(/\s+/g, " ")).filter(Boolean).join("\t"))] }));
