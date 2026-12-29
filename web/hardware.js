"use strict";
// The Hardware page: what the PC is made of, and all that is known of the
// device that was clicked.

let hardware = null;
/** The device on show: {section, name}, and what the monitor told about it. */
let deviceChosen = store.get("device", null), deviceInfo = null;
/** Lists in which each row is a device; in the others all rows describe one. */
const EACH = new Set(["Graphics", "Drives", "Memory modules", "Monitors", "PCI Express links", "USB devices", "Network", "Sound", "Batteries"]);
const sameThing = (a, b) => a?.section === b?.section && a?.name === b?.name;

async function loadHardware(again) {
  if (hardware && !again) return;
  $("hardware-again").disabled = true;
  if (!hardware) $("hardware-list").replaceChildren(el("p", { class: "muted" }, "Reading…"));
  try {
    hardware = await api("api/info", again ? "POST" : "GET");
  } catch (e) {
    if (!hardware) $("hardware-list").replaceChildren();
    throw e;
  } finally { $("hardware-again").disabled = false; }
  // What was on show may have been unplugged.
  const known = deviceChosen && hardware.some((s) => s.title === deviceChosen.section && (!deviceChosen.name || s.rows.some(([k]) => k === deviceChosen.name)));
  if (!known) deviceChosen = deviceInfo = null;
  renderHardware();
  renderDevice();
  if (deviceChosen) await showDevice(deviceChosen.section, deviceChosen.name);
}

function renderHardware() {
  const words = $("hardware-filter").value.toLowerCase().split(/\s+/).filter(Boolean);
  const fits = (...text) => words.every((w) => text.join(" ").toLowerCase().includes(w));
  const pressed = (section, name) => String(sameThing(deviceChosen, { section, name }));
  const panels = hardware.map((s) => {
    const rows = s.rows.filter(([k, v]) => fits(s.title, k, v));
    if (!rows.length) return null;
    if (EACH.has(s.title)) {
      return el("div", { class: "panel" }, el("h2", { style: "cursor:default" }, s.title), el("dl", {}, ...rows.map(([k, v]) =>
        el("button", { type: "button", class: "thing", "data-section": s.title, "data-name": k, "data-text": v, "aria-pressed": pressed(s.title, k), onclick: act(() => showDevice(s.title, k)) }, el("span", {}, k), el("span", {}, v)))));
    }
    return el("div", { class: "panel", "data-section": s.title, "data-name": "" },
      el("h2", { role: "button", tabindex: "0", "aria-pressed": pressed(s.title, ""), onclick: act(() => showDevice(s.title, "")), onkeydown: act(async (e) => { if (e.key === "Enter") await showDevice(s.title, ""); }) }, s.title),
      el("dl", { onclick: act(async () => { if (!String(getSelection())) await showDevice(s.title, ""); }) }, ...rows.flatMap(([k, v]) => [el("dt", {}, k), el("dd", {}, v)])));
  }).filter(Boolean);
  const host = $("hardware-list");
  if (!panels.length) return host.replaceChildren(el("p", { class: "muted" }, "Nothing fits the search."));
  // From top to bottom, then on to the next column; a long value takes two lines.
  const count = Math.max(1, Math.min(3, panels.length, Math.floor(host.clientWidth / 320)));
  const high = (p) => 2 + [...p.querySelectorAll(".thing, dd")].reduce((sum, e) => sum + 1 + Math.floor(e.textContent.length / 48), 0);
  const total = panels.reduce((sum, p) => sum + high(p), 0), columns = Array.from({ length: count }, () => el("div", { class: "hardware-column" }));
  let sum = 0;
  for (const p of panels) {
    columns[Math.min(count - 1, Math.floor(((sum + high(p) / 2) / total) * count))].append(p);
    sum += high(p);
    stretchList(p, `--hardware-${p.querySelector("h2").textContent.replace(/\W+/g, "-").toLowerCase()}`, "the panel", 50);
  }
  host.style.setProperty("--count", count);
  host.dataset.count = count;
  host.replaceChildren(...columns.filter((c) => c.children.length));
  splitColumns(host, "--hardware-columns", count, "the panels", 200);
}
addEventListener("resize", () => {
  const host = $("hardware-list");
  if (hardware && page === "hardware" && Number(host.dataset.count ?? 0) !== Math.min(3, Math.floor(host.clientWidth / 320))) renderHardware();
});

async function showDevice(section, name) {
  deviceChosen = { section, name };
  store.set("device", deviceChosen);
  for (const e of document.querySelectorAll("#hardware-list [aria-pressed]")) {
    const of = e.closest("[data-section]");
    e.setAttribute("aria-pressed", String(sameThing(deviceChosen, { section: of.dataset.section, name: of.dataset.name })));
  }
  if (!sameThing(deviceInfo, deviceChosen)) $("device").replaceChildren(el("p", { class: "muted" }, "Reading…"));
  const asked = deviceChosen;
  let info;
  try { info = await api(`api/info/device?${new URLSearchParams(deviceChosen)}`); } catch (e) {
    if (asked === deviceChosen) { deviceInfo = null; renderDevice(); }
    throw e;
  }
  // Another one may have been clicked meanwhile.
  if (asked !== deviceChosen) return;
  deviceInfo = info;
  renderDevice();
}

/** The sensors of a device; "io/sda" is not one of "io/sdab". */
function deviceSensors(d) {
  const mine = (s) => d.sensors.some((m) => {
    if (m === "disk/") return s.id.startsWith("disk//");
    if (m.startsWith("(")) return s.device.includes(m);
    if (m.endsWith("/")) return s.id.startsWith(m);
    return /^(io|net|disk)\//.test(m) ? s.id.startsWith(`${m}/`) : s.id.includes(m);
  });
  return (snap?.sensors ?? []).filter((s) => local(s) && !s.hidden && mine(s));
}

/** Text of all that is shown, to paste into a message. */
const deviceText = (d) => [d.title, ...d.groups.flatMap((g) => ["", g.title, ...g.rows.map(([k, v]) => `  ${k}: ${v}`)]),
  ...(d.drive ? driveText(d.drive) : []),
  ...(d.driver ? ["", `Driver: ${[d.driver.driver, d.driver.version].filter(Boolean).join(" ")}`, ...d.driver.problems.map((p) => `  ${p}`)] : [])].join("\n");

const hardwareId = (d) => d.groups.flatMap((g) => g.rows).find(([k]) => k === "Hardware id")?.[1];

async function showDriver(d) {
  showPage("drivers");
  $("only-problems").checked = false;
  await loadDrivers(false);
  renderDrivers();
  const row = [...document.querySelectorAll("#driver-table tr[data-device]")].find((r) => r.dataset.device === d.driver.id);
  row?.scrollIntoView({ block: "center" });
  row?.classList.add("selected");
}
function plotDevice(d) {
  // More lines than this cannot be told apart.
  setPlotted(deviceSensors(d).filter((s) => s.value !== null).slice(0, 8).map((s) => s.id));
  showPage("graphs");
}
async function measureDrive(mount) {
  showPage("disks");
  await loadDisks();
  if (isScan(mount)) await openFolder(mount, ""); else await startScan(mount);
}
const searchWeb = (d) => { window.open(`https://duckduckgo.com/?q=${encodeURIComponent(`${d.title.slice(0, 120)} ${hardwareId(d) ?? ""} driver`.trim())}`, "_blank", "noopener"); };

/** What can be done with a device, for the menu and the buttons. */
function deviceDoes(d) {
  const sensors = deviceSensors(d).length;
  return [
    { text: "Plot its sensors", disabled: !sensors, why: sensors ? undefined : "It has no sensors", run: () => plotDevice(d) },
    { text: "Show its driver", disabled: !d.driver, why: d.driver ? undefined : "The driver scan does not list it", run: () => showDriver(d) },
    ...d.mounts.map((m) => ({ text: `What takes the space on ${m}`, run: () => measureDrive(m) })),
    { text: "Search the web for it", why: "Sends its name and hardware id to duckduckgo.com", run: () => searchWeb(d) },
  ];
}

function renderDevice() {
  const d = deviceInfo;
  if (!d) return $("device").replaceChildren(el("p", { class: "muted" }, "Click a device to see all that is known of it. A right click shows what you can do with it."));
  const rows = (list) => el("dl", {}, ...list.flatMap(([k, v]) => [el("dt", {}, k), el("dd", {}, v)]));
  // The first group repeats the list; the title says it already.
  const groups = d.groups.filter((g) => g.title !== "In the list" || d.groups.length === 1);
  $("device").replaceChildren(el("b", {}, d.title), el("small", {}, d.name ? `${d.section} · ${d.name}` : d.section),
    el("div", { class: "does" }, ...deviceDoes(d).filter((i) => !i.disabled).map((i) => el("button", { type: "button", title: i.why ?? null, onclick: act(i.run) }, i.text)),
      el("button", { type: "button", onclick: act(() => copyText(deviceText(d))) }, "Copy all")),
    ...(d.driver ? [el("div", {}, badge(DRIVER[d.driver.status]), ...d.driver.problems.map((p) => el("p", {}, p)), ...fixList(d.driver.fixes))] : []),
    ...[...d.worries, ...(d.drive?.worries ?? [])].map((w) => el("p", { class: "worry" }, badge(["warning", "!", w]))),
    ...(d.drive ? driveParts(d.drive) : []),
    el("div", { id: "device-sensors" }),
    ...groups.flatMap((g) => [el("h3", {}, g.title), rows(g.rows)]));
  renderDeviceSensors();
}

/** What file systems have on record: tone, mark and word. */
const FS_STATE = { ok: ["good", "✓", "No errors"], errors: ["critical", "✕", "Errors"], dirty: ["warning", "!", "Needs a check"], unknown: ["muted", "?", "Not read"], none: ["muted", "–", "No record"] };
const inBytes = (v) => format("data", v);
const partFacts = (p) => [["Mounted at", p.mounts.join(", ")], ["File system", p.fs], ["Errors on record", p.check.errors ?? null], ["Last error", p.check.last && new Date(p.check.last).toLocaleString()],
  ["In use", p.used !== null && p.free !== null ? `${inBytes(p.used)}, ${inBytes(p.free)} free` : null], ["Written in its life", p.written && inBytes(p.written)], ["Label", p.label], ["Name in the table", p.title], ["Kind", p.kind], ["Inside", p.inside],
  ["Begins at", p.start !== null && inBytes(p.start)], ["File system id", p.uuid], ["Partition id", p.id], ["Write-protected", p.read_only ? "yes" : null], ["Looked at", p.check.read && new Date(p.check.read).toLocaleString()]].filter(([, v]) => v !== null && v !== undefined && v !== "" && v !== false);
/** Partitions and the room between them, in order. */
function partsAndGaps(l) {
  const out = [];
  let end = 0;
  for (const p of l.parts.filter((x) => !x.inside && x.start !== null)) {
    if (p.start - end > 16 << 20) out.push({ gap: true, start: end, size: p.start - end });
    out.push(p);
    end = Math.max(end, p.start + p.size);
  }
  if (l.table && l.size - end > 16 << 20) out.push({ gap: true, start: end, size: l.size - end });
  return out;
}
const driveText = (v) => [...v.life.flatMap((g) => ["", g.title, ...g.rows.map(([k, x]) => `  ${k}: ${x}`)]), "", `Partitions${v.layout.table ? ` (${v.layout.table})` : ""}`,
  ...v.layout.parts.flatMap((p) => [`  ${p.name}: ${inBytes(p.size)}, ${p.check.text}`, ...partFacts(p).map(([k, x]) => `    ${k}: ${x}`)])];

/** Asks for the administrator's password on this PC, once for all drives. */
const readDrives = act(async () => {
  notice("The system asks for your password in a window of its own.");
  await api("api/disks/filesystems", "POST");
  if (deviceChosen?.section === "Drives") await showDevice(deviceChosen.section, deviceChosen.name);
});

function driveParts(v) {
  const list = (rows) => el("dl", {}, ...rows.flatMap(([k, x]) => [el("dt", {}, k), el("dd", {}, String(x))]));
  const l = v.layout, whole = partsAndGaps(l);
  const part = (p) => el("details", { class: "partition" }, el("summary", {}, el("b", {}, p.name), ` ${inBytes(p.size)}${p.fs ? ` · ${p.fs}` : ""}${p.mounts.length ? ` · ${p.mounts[0]}` : ""} `, p.check.state === "none" ? null : badge(FS_STATE[p.check.state])),
    el("p", {}, p.check.text), list(partFacts(p)));
  return [
    ...v.life.slice(0, 1).flatMap((g) => [el("h3", {}, g.title), list(g.rows)]),
    v.problem ? el("p", { class: "note" }, v.problem) : null,
    v.more ? el("div", { class: "does" }, el("button", { type: "button", class: "primary", title: "Reads all counters and the error records of all file systems. Nothing is written", onclick: readDrives }, "Read everything (password)")) : null,
    v.read ? el("p", { class: "note" }, `The counters are of ${new Date(v.read).toLocaleString()}.`) : null,
    el("h3", {}, `Partitions${l.table ? ` · ${l.table} table` : ""}`),
    whole.length ? el("div", { class: "partition-bar", role: "img", "aria-label": "Partitions in their order" }, ...whole.map((p, i) => el("span", { class: p.gap ? "gap" : "", style: `flex-grow:${Math.max(p.size / l.size, 0.02)};${p.gap ? "" : `--tone:var(--s${(i % 8) + 1})`}`, title: p.gap ? `Not used by a partition: ${inBytes(p.size)}` : `${p.name}: ${inBytes(p.size)}` }, p.gap ? "" : p.name.replace(/^.*?(\d+)$/, "$1")))) : null,
    ...l.parts.map(part),
    ...whole.filter((p) => p.gap).map((p) => el("p", { class: "note" }, `${inBytes(p.size)} at ${inBytes(p.start)} belong to no partition.`)),
    ...v.life.slice(1).flatMap((g) => [el("h3", {}, g.title), list(g.rows)])].filter(Boolean);
}

/** The values change with every reading; the rest of the bar stays, so that text can be marked. */
function renderDeviceSensors() {
  const host = $("device-sensors");
  if (!host || !deviceInfo) return;
  const list = deviceSensors(deviceInfo).filter((s) => s.value !== null);
  if (!list.length) return host.replaceChildren();
  const most = 24, key = list.slice(0, most).map((s) => s.id).join("\n");
  if (host.dataset.key !== key) {
    host.dataset.key = key;
    host.replaceChildren(el("h3", {}, "Now"), el("dl", {}, ...list.slice(0, most).flatMap((s) => [el("dt", { "data-sensor": s.id }, s.name), el("dd", { class: "mono", "data-sensor": s.id })])),
      list.length > most ? el("p", { class: "note" }, `${list.length - most} more on the Sensors page.`) : "");
  }
  const cells = host.querySelectorAll("dd");
  list.slice(0, most).forEach((s, i) => { const text = format(s.kind, s.value); if (cells[i].textContent !== text) cells[i].textContent = text; });
}

/** The menu knows only what the list says; the rest is read when it is needed. */
menuFor("#hardware-list [data-section]", (e) => {
  const { section, name, text } = e.dataset;
  const shown = sameThing(deviceInfo, { section, name }) ? deviceInfo : null;
  const with_ = (what) => async () => { await showDevice(section, name); if (deviceInfo) await what(deviceInfo); };
  const later = [
    { text: "Plot its sensors", run: with_((d) => { if (!deviceSensors(d).length) throw new Error("This device has no sensors."); plotDevice(d); }) },
    { text: "Show its driver", run: with_((d) => { if (!d.driver) throw new Error("The driver scan does not list this device."); return showDriver(d); }) },
    { text: "Search the web for it", why: "Sends its name and hardware id to duckduckgo.com", run: with_(searchWeb) },
  ];
  return { heading: name ? `${name} · ${text}` : section, items: [
    { text: "Show details", checked: Boolean(shown), run: () => showDevice(section, name) }, null,
    ...(shown ? deviceDoes(shown) : later), null,
    copyItem("Copy name", name ? text : hardware.find((s) => s.title === section).rows.map(([k, v]) => `${k}: ${v}`).join("\n")),
    { text: "Copy hardware id", disabled: Boolean(shown && !hardwareId(shown)), run: with_((d) => { const id = hardwareId(d); if (!id) throw new Error("It has no hardware id."); return copyText(id); }) },
    { text: "Copy all details", run: with_((d) => copyText(deviceText(d))) }, null,
    { text: "Read the hardware again", run: () => loadHardware(true) },
  ] };
});
menuFor("#device", () => deviceInfo && { heading: deviceInfo.title, items: [...deviceDoes(deviceInfo), null, { text: "Copy all details", run: () => copyText(deviceText(deviceInfo)) }] });
menuFor("#device dt, #device dd", (e) => {
  const value = e.matches("dd") ? e : e.nextElementSibling;
  return e.dataset.sensor ? null : { heading: "", items: [copyItem(`Copy ${value.previousElementSibling.textContent.toLowerCase()}`, value.textContent)] };
});
$("hardware-again").onclick = act(() => loadHardware(true));
$("hardware-filter").oninput = () => { if (hardware) renderHardware(); };
