"use strict";
// The System page: the log, services and settings of Linux or Windows, and what was changed here.

let syInfo = null, syServices = [], syPicked = null, syLog = { lines: [], after: "" }, syTimer = 0, syStore = null, syOpened = new Map();
const syKeep = store.get("system", { view: "log", source: "", level: "", start: "0", follow: true, own: false, running: false });
const syPut = (o) => { Object.assign(syKeep, o); store.set("system", syKeep); };
const syGet = (what, q = {}) => api(`api/system/${what}?${new URLSearchParams(q)}`);

async function loadSystem() {
  syInfo = await api("api/system");
  if (page !== "system") return;
  $("system-none").hidden = syInfo.there;
  $("system-views").hidden = $("system-body").hidden = !syInfo.there;
  if (syInfo.there) showSystemView(syKeep.view);
}
function showSystemView(view) {
  clearTimeout(syTimer);
  syPut({ view });
  for (const b of $("system-views").children) b.setAttribute("aria-pressed", String(b.dataset.view === view));
  for (const s of $("system-body").children) s.hidden = s.dataset.view !== view;
  ({ log: () => syLoadLog(true), services: syLoadServices, settings: syShowSettings, changes: syShowChanges })[view]().catch(fail);
}
for (const b of $("system-views").children) b.onclick = () => showSystemView(b.dataset.view);

// ---------------------------------------------------------------- carrying out

/** Say what a change does, ask, and do it. True if it was done. */
async function syChange(change) {
  const p = await api("api/system/plan", "POST", change);
  const v = await ptAsk({ heading: `${p.text}?`, yes: "Do it", danger: Boolean(p.care), lines: [...(p.care ? [`${p.care}.`] : []), ...(p.undo ? [] : ["This cannot be taken back here."]), ...(p.administrator ? [syInfo.windows ? "Windows asks for your permission next." : "The system asks for your password next."] : [])] });
  if (!v) return false;
  await api("api/system/change", "POST", change);
  syInfo = await api("api/system");
  return true;
}
/** Edit a text. Gives the new one, or null. */
function syEdit({ heading, about, text, yes, may = true }) {
  return new Promise((done) => {
    const area = el("textarea", { class: "mono sy-text", spellcheck: "false", "aria-label": heading, wrap: "off" });
    area.value = text;
    area.readOnly = !may;
    let result = null;
    const ok = el("button", { class: "primary", disabled: true }, yes);
    area.oninput = () => { ok.disabled = area.value === text; };
    const form = el("form", { onsubmit: (e) => { e.preventDefault(); if (ok.disabled) return; result = area.value; dialog.close(); } }, el("b", {}, heading), el("p", {}, about), area,
      el("div", { class: "bar" }, el("span", { class: "spacer" }), el("button", { type: "button", onclick: () => dialog.close() }, may ? "Cancel" : "Close"), ...(may ? [ok] : [])));
    const dialog = el("dialog", { class: "ask sy-edit", "aria-label": heading }, form);
    // A slip of the finger must not lose what was typed.
    dialog.addEventListener("cancel", (e) => { if (area.value !== text && !confirm("Drop what you typed?")) e.preventDefault(); });
    dialog.addEventListener("close", () => { dialog.remove(); done(result); });
    document.body.append(dialog);
    dialog.showModal();
  });
}

// ---------------------------------------------------------------- log

const SY_LEVELS = ["Emergency", "Alert", "Critical", "Error", "Warning", "Notice", "Info", "Detail"];
const syTone = (l) => (l <= 3 ? "critical" : l === 4 ? "warning" : "muted");

async function syLoadLog(fresh) {
  clearTimeout(syTimer);
  syLogBar();
  const q = { source: syKeep.source || (syInfo.windows ? "System" : "kernel"), start: syInfo.windows ? 0 : syKeep.start, unit: syKeep.unit ?? "", text: syKeep.text ?? "", lines: 500, after: fresh ? "" : syLog.after };
  if (syKeep.level) q.level = syKeep.level;
  const asked = JSON.stringify({ ...q, after: "" });
  syLog.asked = asked;
  try {
    const got = await syGet("log", q);
    // Something else was chosen meanwhile.
    if (syLog.asked !== asked || page !== "system" || syKeep.view !== "log") return;
    syLog = { ...got, asked, lines: fresh ? got.lines : [...syLog.lines, ...got.lines].slice(-3000) };
    if (fresh || got.lines.length) syShowLog(fresh ? null : got.lines);
  } catch (e) { fail(e); }
  if (syKeep.follow && syKeep.start === "0") syTimer = setTimeout(() => { if (page === "system" && syKeep.view === "log") syLoadLog(false); }, syInfo.windows ? 5000 : 2000);
}
function syShowLog(added) {
  const box = $("sy-log"), low = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
  const day = (t) => new Date(t).toLocaleDateString();
  const row = (l) => el("div", { class: `sy-line ${syTone(l.level)}`, tabindex: "-1" }, el("time", { title: `${day(l.time)} ${SY_LEVELS[l.level] ?? ""}` }, new Date(l.time).toLocaleTimeString([], { hour12: false })), el("span", { class: "from", title: l.unit }, l.from), el("span", { class: "sy-said" }, l.text));
  const rows = (lines, before) => lines.flatMap((l, i) => { const p = i ? lines[i - 1] : before; return p && day(p.time) === day(l.time) ? [row(l)] : [el("div", { class: "sy-day" }, day(l.time)), row(l)]; });
  if (added) {
    box.append(...rows(added, syLog.lines[syLog.lines.length - added.length - 1]));
    while (box.childElementCount > 3100) box.firstChild.remove();
  } else box.replaceChildren(...(syLog.lines.length ? rows(syLog.lines) : [el("p", { class: "su-note muted" }, "Nothing in the log fits.")]));
  $("sy-note").textContent = syLog.note ?? "";
  $("sy-note").hidden = !syLog.note;
  if (!added || low) box.scrollTop = box.scrollHeight;
}
function syLogBar() {
  if ($("sy-bar").childElementCount) return;
  const pick = (name, label, options) => { const s = el("select", { "aria-label": label, onchange: () => { syPut({ [name]: s.value }); syLoadLog(true); } }, ...options.map(([v, t]) => el("option", { value: v }, t))); s.value = syKeep[name] || options[0][0]; return s; };
  const type = (name, label) => el("input", { type: "search", placeholder: label, "aria-label": label, value: syKeep[name] ?? "", onchange: (e) => { syPut({ [name]: e.target.value.trim() }); syLoadLog(true); } });
  const windows = syInfo.windows;
  $("sy-bar").append(pick("source", "Log", windows ? [["System", "System"], ["Application", "Programs"], ["Setup", "Setup"], ["Microsoft-Windows-WindowsUpdateClient/Operational", "Windows Update"]] : [["kernel", "Kernel (dmesg)"], ["system", "Everything"], ["own", "My services"]]),
    pick("level", "Least level", [["", "All levels"], ["4", "Warnings and errors"], ["3", "Errors only"]]), ...(windows ? [] : [pick("start", "Start of the PC", [["0", "This start"], ["1", "The start before"], ["2", "Two starts ago"], ["3", "Three starts ago"]])]),
    type("unit", windows ? "Source" : "Service"), type("text", "Search the log"),
    el("label", {}, el("input", { type: "checkbox", checked: syKeep.follow ? "" : null, onchange: (e) => { syPut({ follow: e.target.checked }); syLoadLog(false); } }), " Follow"), el("span", { class: "spacer" }),
    el("button", { type: "button", onclick: act(async () => { const a = el("a", { download: "system-log.txt", href: URL.createObjectURL(new Blob([syLogText()], { type: "text/plain" })) }); a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 5000); }) }, "Save…"));
}
const syLogText = () => syLog.lines.map((l) => `${new Date(l.time).toISOString()} ${SY_LEVELS[l.level] ?? ""} ${l.from}: ${l.text}`).join("\n") + "\n";

// ---------------------------------------------------------------- services

const SY_STATE = { active: ["good", "●", "runs"], failed: ["critical", "✕", "failed"], inactive: ["muted", "○", "off"], activating: ["warning", "…", "changes"], deactivating: ["warning", "…", "changes"] };
const SY_START = { enabled: "by itself", disabled: "no", static: "when needed", masked: "forbidden", manual: "when needed", indirect: "when needed", generated: "generated", transient: "once", alias: "other name", "enabled-runtime": "until restart" };
const syPlain = (n) => n.replace(/\.service$/, "");

async function syLoadServices() {
  syServices = await syGet("services", { own: syKeep.own });
  syShowServices();
  if (syPicked && syServices.some((s) => s.name === syPicked)) await syPickService(syPicked);
}
function syShowServices() {
  const find = $("sy-find").value.toLowerCase(), kind = $("sy-kind").value;
  $("sy-own").checked = syKeep.own;
  $("sy-own").parentElement.hidden = $("sy-kind").hidden = syInfo.windows;
  const fits = (s) => (syInfo.windows || !kind || s.name.endsWith(kind)) && (!$("sy-running").checked || s.state !== "inactive") && `${s.name} ${s.about}`.toLowerCase().includes(find);
  const all = syServices.filter(fits).sort((a, b) => (b.state === "failed") - (a.state === "failed"));
  $("sy-count").textContent = `${all.length} of ${syServices.length}, ${syServices.filter((s) => s.state === "failed").length} failed`;
  $("sy-services").replaceChildren(...all.map((s) => el("tr", { "data-service": s.name, tabindex: "0", "aria-selected": String(s.name === syPicked), onclick: act(() => syPickService(s.name)), onkeydown: (e) => { if (e.key === "Enter") e.target.click(); } },
    el("td", {}, badge(SY_STATE[s.state] ?? ["muted", "?", s.state])), el("td", {}, syPlain(s.name)), el("td", { class: "muted" }, s.about), el("td", {}, SY_START[s.start] ?? s.start))));
}
const syDo = (name, does) => act(async () => { if (await syChange({ do: "service", own: syKeep.own, name, act: does })) await syLoadServices(); });
function syActs(s) {
  const on = s.state === "active", auto = s.start === "enabled", masked = s.start === "masked", may = !masked;
  return [on ? null : ["Start", "start", may], on ? ["Stop", "stop", true] : null, ["Restart", "restart", on], syInfo.windows ? null : ["Read settings again", "reload", on],
    auto ? ["Do not start by itself", "disable", true] : ["Start by itself", "enable", may && ["disabled", "manual", "indirect"].includes(s.start)], masked ? ["Allow again", "unmask", true] : ["Forbid", "mask", true]].filter(Boolean);
}
async function syPickService(name) {
  syPicked = name;
  for (const r of $("sy-services").children) r.setAttribute("aria-selected", String(r.dataset.service === name));
  const a = await syGet("service", { own: syKeep.own, name });
  if (syPicked !== name) return;
  const s = a.service, logs = () => { syPut({ unit: name, source: syKeep.own ? "own" : "system", text: "", level: "" }); $("sy-bar").replaceChildren(); showSystemView("log"); };
  $("sy-service").replaceChildren(el("h2", {}, syPlain(name)), el("p", {}, s.about, " · ", badge(SY_STATE[s.state] ?? ["muted", "?", s.state]), ` (${s.detail})`),
    el("div", { class: "does" }, ...syActs(s).map(([text, does, may]) => el("button", { type: "button", disabled: !may, onclick: syDo(name, does) }, text)), ...(syInfo.windows ? [] : [el("button", { type: "button", onclick: logs }, "Show its log")]), ...(a.own === null ? [] : [el("button", { type: "button", onclick: act(() => syAdditions(name, a)) }, a.own ? "Edit additions…" : "Add settings…")])),
    ...(a.care ? [el("p", { class: "note" }, badge(["warning", "!", a.care]))] : []), el("dl", {}, el("dt", {}, "Starts"), el("dd", {}, SY_START[s.start] ?? (s.start || "not by itself")), ...a.facts.flatMap(([k, v]) => [el("dt", {}, k), el("dd", {}, v)])), a.text ? el(syInfo.windows ? "p" : "pre", { class: "sy-file" }, a.text) : "");
}
async function syAdditions(name, a) {
  const text = await syEdit({ heading: `Additions to ${syPlain(name)}`, about: "They count on top of the file of the service, which stays as it is. An empty text removes them. For example: [Service], and in the next line Restart=always.", text: a.own || "[Service]\n", yes: "Go on" });
  if (text === null) return;
  if (await syChange({ do: "additions", own: syKeep.own, name, text: text.trim() ? text : null, was: a.own || null })) await syPickService(name);
}
$("sy-find").oninput = $("sy-kind").onchange = $("sy-running").onchange = () => syShowServices();
$("sy-own").onchange = (e) => { syPut({ own: e.target.checked }); syPicked = null; $("sy-service").replaceChildren(); syLoadServices().catch(fail); };
$("sy-again").onclick = act(syLoadServices);
menuFor("#sy-services [data-service]", (e) => {
  const s = syServices.find((x) => x.name === e.dataset.service);
  return s && { heading: syPlain(s.name), items: [...syActs(s).map(([text, does, may]) => ({ text: `${text}…`, disabled: !may, run: syDo(s.name, does) })), null, { text: "Copy the name", run: () => copyText(s.name) }] };
});
menuFor(".sy-line", (e) => ({ items: [{ text: "Copy this line", run: () => copyText(e.innerText.replace(/\s+/g, " ")) }, { text: "Only from this source", run: () => {
  const unit = e.querySelector(".from").title;
  syPut(syInfo.windows ? { unit: e.querySelector(".from").textContent } : unit ? { unit, source: "system" } : { text: e.querySelector(".from").textContent }); $("sy-bar").replaceChildren(); syLoadLog(true);
} }] }));

// ---------------------------------------------------------------- settings

const sySep = () => (syStore === "registry" ? "\\" : "/");
async function syShowSettings() {
  const pick = $("sy-store");
  pick.replaceChildren(...syInfo.stores.map(([id, name]) => el("option", { value: id }, name)));
  syStore = syInfo.stores.some(([id]) => id === syKeep.store) ? syKeep.store : syInfo.stores[0][0];
  pick.value = syStore;
  $("sy-newkey").hidden = $("sy-newvalue").hidden = syStore !== "registry";
  syOpened = new Map();
  $("sy-tree").replaceChildren(await syBranch(""));
  await syOpenFolder(syKeep.at?.[syStore] ?? "").catch(() => syOpenFolder(""));
}
async function syFolder(path) {
  if (!syOpened.has(path)) syOpened.set(path, await syGet("tree", { store: syStore, path }));
  return syOpened.get(path);
}
async function syBranch(path) {
  const t = await syFolder(path);
  return el("ul", {}, ...t.folders.map((f) => {
    const at = path ? path + sySep() + f : f, box = el("li", {});
    const toggle = el("button", { type: "button", class: "fold", "aria-expanded": "false", "aria-label": `Open ${f}`, onclick: act(async () => {
      const open = toggle.getAttribute("aria-expanded") === "true";
      if (open) box.querySelector("ul")?.remove(); else box.append(await syBranch(at));
      toggle.setAttribute("aria-expanded", String(!open));
      toggle.textContent = open ? "▸" : "▾";
    }) }, "▸");
    box.append(toggle, el("button", { type: "button", class: "name", "data-at": at, onclick: act(() => syOpenFolder(at)) }, f));
    return box;
  }));
}
async function syOpenFolder(path, again) {
  if (again) syOpened.delete(path);
  const t = await syFolder(path);
  syPut({ at: { ...syKeep.at, [syStore]: path } });
  $("sy-place").value = path;
  for (const b of $("sy-tree").querySelectorAll(".name")) b.setAttribute("aria-pressed", String(b.dataset.at === path));
  const folder = (f) => el("tr", { class: "sy-into", tabindex: "0", onclick: act(() => syOpenFolder(path ? path + sySep() + f : f)), onkeydown: (e) => { if (e.key === "Enter") e.target.click(); } }, el("td", {}, `${f}${sySep()}`), el("td", {}), el("td", {}));
  const value = (s) => el("tr", { "data-setting": s.name, tabindex: "0", title: s.fixed ?? "Double-click to change it", ondblclick: act(() => syEditSetting(path, s)), onkeydown: (e) => { if (e.key === "Enter") act(() => syEditSetting(path, s))(); } }, el("td", {}, s.name || "(default)"), el("td", { class: "muted" }, s.kind === "file" ? (s.fixed ? "locked" : "file") : s.fixed && syStore === "kernel" ? "read only" : s.kind), el("td", { class: "mono" }, s.kind === "file" ? s.fixed ?? "" : s.value || (s.fixed ?? "")));
  $("sy-values").replaceChildren(...t.folders.map(folder), ...t.settings.map(value), ...(t.folders.length + t.settings.length ? [] : [el("tr", {}, el("td", { class: "muted", colspan: "3" }, syStore === "desktop" ? "Nothing here differs from its default." : "This is empty."))]));
}
async function syEditSetting(path, s) {
  if (s.fixed) throw new Error(`${s.name} cannot be changed: ${s.fixed}.`);
  const whole = path ? path + sySep() + s.name : s.name;
  if (s.kind === "file") {
    const { text } = await syGet("file", { path: whole });
    const now = await syEdit({ heading: `/etc/${whole}`, about: "The settings of a program for all users. Lines with # are notes.", text, yes: "Go on" });
    if (now !== null) await syChange({ do: "file", path: whole, text: now, was: text });
    return;
  }
  const kinds = s.isNew ? [{ name: "kind", text: "Kind", kind: "select", value: "String", options: ["String", "ExpandString", "MultiString", "DWord", "QWord", "Binary"].map((k) => [k, k]) }, { name: "name", text: "Name", kind: "text" }] : [];
  let value;
  if (s.kind === "MultiString" || s.value.includes("\n")) value = await syEdit({ heading: s.name, about: "One entry in each line.", text: s.value, yes: "Go on" });
  else {
    const v = await ptAsk({ heading: s.isNew ? "New value" : s.name, lines: s.isNew ? [] : [`Now: ${s.value || "empty"}`], yes: "Go on", fields: [...kinds, { name: "value", text: "New value", kind: "text", value: s.value }], watch: (x) => ({ stop: !s.isNew && x.value === s.value }) });
    if (v) { value = v.value; if (s.isNew) [s.name, s.kind] = [v.name, v.kind]; }
  }
  if (value === undefined || value === null) return;
  if (await syChange({ do: "set", store: syStore, path, name: s.name, kind: s.kind, value, was: s.isNew ? null : s.value })) await syOpenFolder(path, true);
}
const syHere = () => syKeep.at?.[syStore] ?? "";
const syRemove = (s) => act(async () => { if (await syChange({ do: "set", store: syStore, path: syHere(), name: s.name, kind: s.kind, value: null, was: s.value })) await syOpenFolder(syHere(), true); });
menuFor("#sy-values [data-setting]", (e) => {
  const s = syOpened.get(syHere())?.settings.find((x) => x.name === e.dataset.setting);
  return s && { heading: s.name || "(default)", items: [{ text: "Change…", disabled: Boolean(s.fixed), run: act(() => syEditSetting(syHere(), s)) }, ...(syStore === "desktop" ? [{ text: "Back to its default…", run: syRemove(s) }] : syStore === "registry" ? [{ text: "Delete…", run: syRemove(s) }] : []), null,
    { text: "Copy the name", run: () => copyText(`${syHere()}${sySep()}${s.name}`) }, ...(s.kind === "file" ? [] : [{ text: "Copy the value", run: () => copyText(s.value) }])] };
});
menuFor("#sy-tree .name", (e) => ({ heading: e.textContent, items: [{ text: "Open", run: act(() => syOpenFolder(e.dataset.at)) }, { text: "Copy the place", run: () => copyText(e.dataset.at) }, ...(syStore === "registry" ? [null, { text: "Delete this key…", danger: true, run: act(async () => { if (await syChange({ do: "delete_key", path: e.dataset.at })) await syShowSettings(); }) }] : [])] }));
$("sy-store").onchange = (e) => { syPut({ store: e.target.value }); syShowSettings().catch(fail); };
$("sy-go").onsubmit = act(() => syOpenFolder($("sy-place").value.trim().replace(/^[/\\]+|[/\\]+$/g, ""), true));
$("sy-newkey").onclick = act(async () => {
  const v = await ptAsk({ heading: "New key", lines: [syHere()], yes: "Go on", fields: [{ name: "name", text: "Name", kind: "text" }], watch: (x) => ({ stop: !x.name.trim() || x.name.includes("\\") }) });
  if (v && await syChange({ do: "new_key", path: `${syHere()}\\${v.name.trim()}` })) await syShowSettings();
});
$("sy-newvalue").onclick = act(() => syEditSetting(syHere(), { name: "", kind: "String", value: "", isNew: true }));

// ---------------------------------------------------------------- changes

async function syShowChanges() {
  const all = syInfo.changes;
  $("sy-changes").replaceChildren(...(all.length ? all.map((c) => el("tr", {}, el("td", { class: "mono" }, new Date(c.time).toLocaleString()), el("td", {}, c.text, c.undone ? el("span", { class: "muted" }, " (taken back)") : ""), el("td", {}, c.undo && !c.undone ? el("button", { type: "button", onclick: act(async () => {
    const p = await api("api/system/plan", "POST", c.undo);
    if (!await ptAsk({ heading: "Take this back?", lines: [`${p.text}.`, ...(p.administrator ? [syInfo.windows ? "Windows asks for your permission next." : "The system asks for your password next."] : [])], yes: "Take it back" })) return;
    await api("api/system/undo", "POST", { time: c.time });
    syInfo = await api("api/system");
    await syShowChanges();
  }) }, "Take back…") : ""))) : [el("tr", {}, el("td", { class: "muted" }, "Nothing was changed from here yet."))]));
}
