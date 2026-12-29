"use strict";
// Partitions: changes are planned on a picture of the drive first, then carried out together.

let ptState = null;   // drives, makers, what runs
let ptPath = store.get("parts-path", "");
let ptOps = [];
let ptView = null;    // the table after the planned changes
let ptPicked = null;  // {part} or {gap}
let ptImages = store.get("parts-images", []);
let ptTimer = 0;

const PT_MIB = 1048576;
const ptSize = (v) => format("data", v);
const ptMib = (v) => Math.round(v / PT_MIB);
const PT_USED = { "[SWAP]": "in use as swap" };
const ptBusy = () => ptState?.now?.state === "running";
const ptKind = (p) => ptState.kinds.find((k) => [k[1], k[2]].some((i) => i && i.toLowerCase() === p.kind.toLowerCase()))?.[0] ?? (["5", "f", "85"].includes(p.kind) ? "Extended" : p.kind);
const PT_CAN_RESIZE = ["ext2", "ext3", "ext4", "ntfs", "swap"];
const PT_CAN_NAME = [...PT_CAN_RESIZE, "vfat"];
const PT_CAN_CHECK = ["ext2", "ext3", "ext4", "ntfs", "vfat"];

/** Which part of the Disks page is open. */
function showDiskView(view) {
  $("disks").dataset.view = view;
  store.set("disks-view", view);
  for (const b of $("disk-views").children) b.setAttribute("aria-pressed", String(b.dataset.view === view));
  if (view === "parts") loadParts().catch(fail);
  if (view === "stick") loadStick().catch(fail);
  if (view === "startup") loadStartup().catch(fail);
}
for (const b of $("disk-views").children) b.onclick = () => showDiskView(b.dataset.view);

async function loadParts() {
  ptState = await api("api/partitions");
  const known = [...ptState.drives.map((d) => d.path), ...ptImages];
  if (!known.includes(ptPath)) ptPath = known[0] ?? "";
  $("pt-drive").replaceChildren(...ptState.drives.map((d) => el("option", { value: d.path }, `${d.path.slice(5)} · ${d.model} · ${ptSize(d.size)}`)), ...ptImages.map((p) => el("option", { value: p }, `Image: ${p}`)));
  $("pt-drive").value = ptPath;
  await ptPlan();
  ptFollow();
}

/** Show the drive with the changes that are planned. */
async function ptPlan() {
  if (!ptPath) { ptView = null; return ptRender(); }
  try { ptView = await api("api/partitions/preview", "POST", { path: ptPath, ops: ptOps }); } catch (e) {
    // An image may be gone since the last visit.
    if (!ptImages.includes(ptPath)) throw e;
    ptImages = ptImages.filter((p) => p !== ptPath);
    store.set("parts-images", ptImages);
    ptPath = "";
    return loadParts();
  }
  ptRender();
}
async function ptAdd(...ops) {
  const before = ptOps;
  ptOps = [...ptOps, ...ops];
  await ptPlan();
  if (ptView.problem) {
    const why = ptView.problem;
    ptOps = before;
    await ptPlan();
    throw new Error(`That is not possible: ${why}.`);
  }
}
const ptChoose = act(async (path) => {
  if (ptOps.length && !await askFirst({ heading: "Drop the planned changes?", lines: [`${ptOps.length} planned changes of ${ptPath} were not carried out.`], yes: "Drop them" })) { $("pt-drive").value = ptPath; return; }
  [ptPath, ptOps, ptPicked] = [path, [], null];
  store.set("parts-path", path);
  await ptPlan();
});
$("pt-drive").onchange = (e) => ptChoose(e.target.value);

/** How much of a partition is free, in words. It is never guessed. */
function ptFree(x) {
  if (x.free === null) return !x.fs || ["swap", "crypto_LUKS", "LVM2_member", "linux_raid_member"].includes(x.fs) ? "" : "unknown";
  return `${ptSize(x.free)} (${Math.round(100 * x.free / x.size)} %)`;
}
const ptFreeWhy = (x) => (x.free === null ? "It is not mounted, and only the administrator can read it. Press “Read free space” below." : x.read ? `As read on ${new Date(x.read).toLocaleString()}` : null);

/** Partitions and free room in order. */
function ptRow() {
  const t = ptView.after, all = [...t.parts.filter((p) => t.kind === "gpt" || p.number <= 4).map((p) => ({ ...p, part: true })), ...(t.kind ? ptView.gaps : []).map(([start, size]) => ({ start, size, gap: true }))];
  return all.sort((a, b) => a.start - b.start);
}
const ptIs = (x) => ptPicked && (x.gap ? ptPicked.gap === x.start : ptPicked.part === x.number);

function ptRender() {
  const box = $("pt-body"), t = ptView?.after;
  ptRenderJob();
  if (!t) return box.replaceChildren(el("p", { class: "empty" }, "No drive was found. Open an image of a drive to work on that."));
  const row = ptRow(), pick = (x) => () => { ptPicked = x.gap ? { gap: x.start } : { part: x.number }; ptRender(); };
  const logical = t.kind === "gpt" ? [] : t.parts.filter((p) => p.number > 4);
  const cell = (x) => el("button", { type: "button", class: `${x.gap ? "gap" : ""}${ptIs(x) ? " on" : ""}`, "data-pt": x.gap ? `gap ${x.start}` : `part ${x.number}`, style: `flex-grow:${Math.max(x.size / t.size, 0.03)};${x.gap ? "" : `--tone:var(--s${((x.number - 1) % 8) + 1})${x.free === null ? "" : `;--used:${100 - 100 * x.free / x.size}%`}`}`, title: `${x.gap ? "Free" : `Partition ${x.number}`}, ${ptSize(x.size)}${x.gap || !ptFree(x) ? "" : `, free: ${ptFree(x)}`}`, onclick: pick(x) },
    el("b", {}, x.gap ? "Free" : String(x.number)), el("small", {}, ptSize(x.size)), !x.gap && x.free !== null ? el("small", {}, `${ptSize(x.free)} free`) : "");
  const line = (x) => el("tr", { class: `data${ptIs(x) ? " picked" : ""}`, "data-pt": x.gap ? `gap ${x.start}` : `part ${x.number}`, onclick: pick(x) },
    ...(x.gap ? [el("td", { class: "muted" }, "free"), el("td"), el("td"), el("td")] : [el("td", {}, String(x.number)), el("td", {}, x.fs ?? "–"), el("td", {}, x.label ?? x.title ?? ""), el("td", { class: "muted" }, ptKind(x), x.active ? " · active" : "")]),
    el("td", { class: "n mono" }, ptSize(x.size)), el("td", { class: "n mono", title: x.gap ? null : ptFreeWhy(x) }, x.gap ? "" : ptFree(x)), el("td", { class: "n mono" }, ptSize(x.start)), el("td", {}, x.gap ? "" : x.mounts.map((m) => PT_USED[m] ?? m).join(", ") || (x.held ? "in use by a volume" : "")));
  box.replaceChildren(
    el("p", { class: "note" }, `${t.model}, ${ptSize(t.size)}, ${t.kind === "gpt" ? "GPT table" : t.kind === "dos" ? "MBR table" : "no partition table"}${t.read_only ? ", write-protected" : ""}${ptOps.length ? ". Shown as it will be after the planned changes" : ""}`),
    el("div", { class: "pt-bar" }, ...row.map(cell)),
    el("p", { class: "note" }, "The strong part of a block is in use, the pale part is free. A striped block does not tell."),
    el("div", { class: "wide" }, el("table", { class: "lines" }, head("No.", "Holds", "Label", "Kind", ">Size", ">Free", ">Begins at", "In use at"), el("tbody", {}, ...row.map(line), ...logical.map(line)))),
    el("div", { class: "bar pt-does" }, ...(t.parts.some((p) => ptFree(p) === "unknown") ? [el("button", { type: "button", title: "The system asks for your password. Nothing is changed on the drives.", onclick: act(async (e) => { e.target.disabled = true; try { await api("api/disks/filesystems", "POST"); } finally { await ptPlan(); } }) }, "Read free space (password)…")] : []), ...ptItems(ptFind()).filter((i) => i && !i.more).map((i) => el("button", { type: "button", class: i.danger ? "danger" : "", disabled: Boolean(i.disabled), title: i.why ?? null, onclick: act(i.run) }, i.text))));
  $("pt-plan").hidden = !ptOps.length;
  $("pt-steps").replaceChildren(...ptView.steps.map((s) => el("li", {}, s)));
  $("pt-apply").textContent = `Carry out ${ptOps.length} change${ptOps.length === 1 ? "" : "s"}…`;
  $("pt-apply").disabled = ptBusy() || !ptState.may;
  $("pt-apply").title = ptState.may ? "" : ptState.why;
}
const ptFind = () => (ptPicked && ptView ? ptRow().concat(ptView.after.parts.map((p) => ({ ...p, part: true }))).find(ptIs) : null);

/** What can be done with a partition, with free room, or with the drive. */
function ptItems(x) {
  const t = ptView.after, used = x?.part && (x.mounts.length || x.held), idle = used ? "It is in use. Unmount it first" : undefined;
  const on = t.read_only ? "It is write-protected" : undefined, no = idle || on;
  const item = (text, run, more = {}) => ({ text, run, disabled: Boolean(more.why), ...more });
  if (x?.gap) return [item("New partition here…", () => ptCreate(x), { why: on }), item("Copy a partition here…", () => ptCopy(x), { why: on })];
  if (x) {
    const fs = x.fs ?? "", ext = ptKind(x) === "Extended", lacks = (list, what) => (ext ? "It holds other partitions" : list.includes(fs) ? no : `${fs || "This partition"} cannot be ${what} here`);
    const live = used && fs.startsWith("ext") && x.mounts.length;
    return [
      item("Move or resize…", () => ptResize(x), { why: on || (ext || (t.kind === "dos" && x.number > 4) ? "Convert the table to GPT first" : live ? undefined : idle) }),
      item("Format…", () => ptFormat(x), { why: ext ? "It holds other partitions" : no, danger: true }),
      item("Delete", () => ptAdd({ do: "delete", part: x.number }), { why: no, danger: true }),
      item("Check…", () => ptCheck(x), { why: lacks(PT_CAN_CHECK, "checked") }),
      item("Label…", () => ptLabel(x), { why: lacks(PT_CAN_NAME, "named") }),
      ...(x.mounts.length && !x.mounts.includes("[SWAP]") ? [item("Unmount", () => ptMount(x, false), { why: x.mounts.some((m) => m === "/" || m.startsWith("/boot")) ? "The running system needs it" : undefined })] : fs && fs !== "swap" && !ptImages.includes(ptPath) ? [item("Mount", () => ptMount(x, true), { why: x.held ? idle : ptOps.length ? "Carry out or drop the planned changes first" : undefined })] : []),
      null,
      item("Split…", () => ptSplit(x), { why: lacks(PT_CAN_RESIZE, "split"), more: true }),
      item("Take all free room next to it", () => ptGrow(x), { why: on || (PT_CAN_RESIZE.includes(fs) ? idle : `${fs || "It"} cannot be resized here`), more: true }),
      item("Kind and marks…", () => ptMarks(x), { why: ext ? "An extended partition stays one" : on, more: true }),
      item("New id for the file system", () => ptAdd({ do: "new_id", part: x.number }), { why: lacks(PT_CAN_NAME, "given a new id"), more: true }),
      item("Erase for good…", () => ptWipe(x), { why: ext ? "It holds other partitions" : no, danger: true, more: true }),
      null,
      { ...copyItem("Copy its details", Object.entries(x).filter(([k, v]) => v !== null && v !== "" && !["part", "held"].includes(k)).map(([k, v]) => `${k}: ${v}`).join("\n")), more: true }];
  }
  const busy = t.parts.some((p) => p.mounts.length || p.held) ? "Partitions of it are in use" : on;
  return [
    item("New partition table…", () => ptTable(), { why: busy, danger: true }),
    item(t.kind === "dos" ? "Convert to GPT" : "Convert to MBR", () => ptAdd({ do: "convert", kind: t.kind === "dos" ? "gpt" : "dos" }), { why: t.kind ? busy : "It has no table yet" }),
    item("Clone a drive onto it…", () => ptClone(), { why: busy, danger: true }),
    item("Find lost partitions", () => ptSearch(), { why: ptOps.length ? "Carry out or drop the planned changes first" : undefined }),
    item("Put a saved table back…", () => ptRestore(), { why: busy }),
    item("Erase the drive…", () => ptWipe(null), { why: busy, danger: true })];
}
menuFor("[data-pt]", (e) => {
  const [what, n] = e.dataset.pt.split(" ");
  ptPicked = what === "gap" ? { gap: +n } : { part: +n };
  const items = ptItems(ptFind());
  ptRender();
  return { heading: what === "gap" ? "Free room" : `Partition ${n}`, items };
});
menuFor("#pt-body", (e, event) => (event.target.closest("[data-pt]") || !ptView ? null : { heading: ptPath, items: ptItems(null) }));

// ---------------------------------------------------------------- questions

/** fields: {name, text, kind: "number"|"text"|"select"|"check", value, options, min, max}. Gives the values, or null. */
function ptAsk({ heading, lines = [], fields = [], yes, danger, watch }) {
  return new Promise((done) => {
    const inputs = {};
    const rows = fields.map((f) => {
      const input = f.kind === "select" ? el("select", {}, ...f.options.map(([v, text]) => el("option", { value: v }, text)))
        : el("input", { type: { number: "number", check: "checkbox", range: "range" }[f.kind] ?? "text", min: f.min ?? null, max: f.max ?? null, step: f.kind === "number" || f.kind === "range" ? "1" : null, spellcheck: "false", autocomplete: "off" });
      if (f.kind === "check") input.checked = Boolean(f.value); else if (f.value !== undefined) input.value = f.value;
      inputs[f.name] = input;
      return el("label", { class: "pt-field" }, el("span", {}, f.text), input);
    });
    const note = el("p", { class: "note", role: "status" });
    const ok = el("button", { class: danger ? "danger" : "primary" }, yes);
    const form = el("form", {}, el("b", {}, heading), ...lines.map((l) => el("p", {}, l)), ...rows, note, el("div", { class: "bar" }, el("span", { class: "spacer" }), el("button", { type: "button", onclick: () => dialog.close() }, "Cancel"), ok));
    const dialog = el("dialog", { class: "ask", "aria-label": heading }, form);
    const values = () => Object.fromEntries(fields.map((f) => [f.name, f.kind === "check" ? inputs[f.name].checked : ["number", "range"].includes(f.kind) ? Number(inputs[f.name].value) : inputs[f.name].value]));
    const look = (e) => { const said = watch?.(values(), inputs, e?.target); note.textContent = said?.text ?? ""; ok.disabled = Boolean(said?.stop); };
    let result = null;
    form.addEventListener("input", look);
    form.onsubmit = (e) => { e.preventDefault(); if (ok.disabled) return; result = values(); dialog.close(); };
    dialog.addEventListener("close", () => { dialog.remove(); done(result); });
    document.body.append(dialog);
    look();
    dialog.showModal();
  });
}
const ptFormats = () => [...ptState.makers.map((f) => [f, f]), ["", "nothing (leave it unformatted)"]];
const ptLacking = () => (ptState.missing.length ? [`Not offered, since their programs are not installed: ${ptState.missing.join(", ")}.`] : []);

async function ptCreate(gap) {
  const most = Math.floor(gap.size / PT_MIB);
  const v = await ptAsk({ heading: "New partition", lines: [`${most} MiB are free here.`, ...ptLacking()], yes: "Plan it", fields: [
    { name: "size", text: "Size in MiB", kind: "number", min: 1, max: most, value: most }, { name: "after", text: "Free before it, in MiB", kind: "number", min: 0, max: most - 1, value: 0 },
    { name: "fs", text: "Format with", kind: "select", options: ptFormats() }, { name: "label", text: "Label", kind: "text" }],
  watch: (x) => (x.size + x.after > most ? { text: `Only ${most} MiB are free.`, stop: true } : null) });
  if (v) await ptAdd({ do: "create", start: gap.start + v.after * PT_MIB, size: v.size * PT_MIB, fs: v.fs || null, label: v.label || null, kind: null });
}
/** Free room on both sides of a partition. */
function ptAround(x) {
  const row = ptRow(), at = row.findIndex((r) => r.number === x.number), left = row[at - 1]?.gap ? row[at - 1] : null, right = row[at + 1]?.gap ? row[at + 1] : null;
  return { from: left ? left.start : x.start, to: right ? right.start + right.size : x.start + x.size };
}
async function ptResize(x) {
  const { from, to } = ptAround(x), all = Math.floor((to - from) / PT_MIB), before = ptMib(x.start - from), size = Math.floor(x.size / PT_MIB);
  const can = !x.fs || PT_CAN_RESIZE.includes(x.fs), used = x.mounts.length;
  const lines = [`It can lie anywhere in ${all} MiB.`];
  if (!can) lines.push(`${x.fs} can be moved here, but not resized.`);
  if (used) lines.push("It is in use, so it can only grow at its end.");
  const v = await ptAsk({ heading: `Move or resize partition ${x.number}`, lines, yes: "Plan it", fields: [
    { name: "before", text: "Free before it, in MiB", kind: "number", min: 0, max: all - 1, value: before }, { name: "slide", text: "", kind: "range", min: 0, max: all - 1, value: before },
    { name: "size", text: "Size in MiB", kind: "number", min: 1, max: all, value: size }, { name: "grow", text: "", kind: "range", min: 1, max: all, value: size }],
  watch: (n, i, source) => {
    if (source === i.slide) i.before.value = n.before = n.slide; else i.slide.value = n.before;
    if (source === i.grow) i.size.value = n.size = n.grow; else i.grow.value = n.size;
    if (!can && n.size !== size) { i.size.value = i.grow.value = size; return { text: "Its size stays." }; }
    const after = all - n.before - n.size;
    if (after < 0) return { text: `That is ${-after} MiB too much.`, stop: true };
    return { text: `${after} MiB stay free after it.${n.before !== before ? " Moving copies all of its room and can take hours; the PC must not lose power meanwhile." : ""}`, stop: n.before === before && n.size === size };
  } });
  if (v) await ptAdd({ do: "resize", part: x.number, start: v.before === before ? x.start : from + v.before * PT_MIB, size: v.size === size ? x.size : v.size * PT_MIB });
}
async function ptGrow(x) {
  const { from, to } = ptAround(x);
  await ptAdd({ do: "resize", part: x.number, start: from, size: to - from });
}
async function ptSplit(x) {
  const size = Math.floor(x.size / PT_MIB);
  const v = await ptAsk({ heading: `Split partition ${x.number}`, lines: ["It becomes smaller, and a new partition takes the room after it. The files stay in the first one."], yes: "Plan it", fields: [
    { name: "keep", text: "Size of the first one in MiB", kind: "number", min: 1, max: size - 1, value: Math.ceil(size / 2) }, { name: "fs", text: "Format the new one with", kind: "select", options: ptFormats() }, { name: "label", text: "Its label", kind: "text" }] });
  if (!v) return;
  const start = x.start + v.keep * PT_MIB;
  await ptAdd({ do: "resize", part: x.number, start: x.start, size: v.keep * PT_MIB }, { do: "create", start, size: Math.floor((x.start + x.size - start) / PT_MIB) * PT_MIB, fs: v.fs || null, label: v.label || null, kind: null });
}
async function ptFormat(x) {
  const v = await ptAsk({ heading: `Format partition ${x.number}`, lines: ["Everything on it is lost.", ...ptLacking()], yes: "Plan it", danger: true, fields: [{ name: "fs", text: "Format with", kind: "select", options: ptFormats().slice(0, -1) }, { name: "label", text: "Label", kind: "text", value: x.label ?? "" }] });
  if (v) await ptAdd({ do: "format", part: x.number, fs: v.fs, label: v.label || null });
}
async function ptCheck(x) {
  const v = await ptAsk({ heading: `Check partition ${x.number}`, lines: ["Back up what matters before a repair: it can drop damaged files.", ...(x.fs === "ntfs" ? ["For NTFS only the most common faults are mended here. Windows does it thoroughly, with chkdsk /f."] : [])], yes: "Plan it", fields: [{ name: "repair", text: "Repair what is wrong", kind: "check" }] });
  if (v) await ptAdd({ do: "check", part: x.number, repair: v.repair });
}
async function ptLabel(x) {
  const v = await ptAsk({ heading: `Label of partition ${x.number}`, yes: "Plan it", fields: [{ name: "label", text: "Label", kind: "text", value: x.label ?? "" }] });
  if (v) await ptAdd({ do: "label", part: x.number, label: v.label });
}
async function ptMarks(x) {
  const gpt = ptView.after.kind === "gpt", marks = gpt ? [["hidden", "Hidden", 62], ["read_only", "Read-only", 60], ["no_letter", "No drive letter in Windows", 63], ["legacy_boot", "Start from it in old BIOS mode", 2], ["required", "Needed by the PC", 0]] : [["active", "Active (the BIOS starts from it)"]];
  const is = (m) => (gpt ? Math.floor(x.attrs / 2 ** m[2]) % 2 === 1 : x.active);
  const kinds = ptState.kinds.map((k) => [k[gpt ? 1 : 2], k[0]]).filter(([id]) => id), known = kinds.some(([id]) => id.toLowerCase() === x.kind.toLowerCase());
  const v = await ptAsk({ heading: `Kind and marks of partition ${x.number}`, lines: ["The files on it stay as they are."], yes: "Plan it", fields: [
    { name: "kind", text: "Kind", kind: "select", options: known ? kinds : [[x.kind, x.kind], ...kinds], value: x.kind }, ...(gpt ? [{ name: "title", text: "Name in the table", kind: "text", value: x.title ?? "" }] : []), ...marks.map((m) => ({ name: m[0], text: m[1], kind: "check", value: is(m) }))] });
  if (!v) return;
  const ops = [...(v.kind && v.kind !== x.kind ? [{ do: "kind", part: x.number, kind: v.kind }] : []), ...(gpt && v.title !== (x.title ?? "") ? [{ do: "title", part: x.number, title: v.title }] : []),
    ...marks.filter((m) => v[m[0]] !== is(m)).map((m) => ({ do: "flag", part: x.number, flag: m[0], on: v[m[0]] }))];
  if (ops.length) await ptAdd(...ops);
}
async function ptWipe(x) {
  const image = ptView.after.file;
  const v = await ptAsk({ heading: x ? `Erase partition ${x.number} for good` : "Erase the whole drive", lines: ["Nothing on it can be brought back, by nobody."], yes: "Plan it", danger: true, fields: [{ name: "how", text: "How", kind: "select", options: [["zero", "Write zeros"], ["random", "Write random data"], ...(image ? [] : [["discard", "Discard (SSD, quick)"]])] }] });
  if (v) await ptAdd({ do: "wipe", part: x?.number ?? null, how: v.how });
}
async function ptTable() {
  const v = await ptAsk({ heading: "New partition table", lines: ["All partitions on the drive are lost."], yes: "Plan it", danger: true, fields: [{ name: "kind", text: "Kind", kind: "select", options: [["gpt", "GPT (for all newer PCs)"], ["dos", "MBR (for old PCs, up to 2 TiB)"]] }] });
  if (v) await ptAdd({ do: "table", kind: v.kind });
}
const ptOthers = (own) => [...ptState.drives.map((d) => [d.path, `${d.path.slice(5)} · ${d.model}`]), ...ptImages.map((p) => [p, `Image: ${p}`])].filter(([p]) => (own || p !== ptPath) && ptImages.includes(p) === ptImages.includes(ptPath));
async function ptCopy(gap) {
  const tables = await Promise.all(ptOthers(true).map(async ([path, text]) => [path, text, (await api("api/partitions/preview", "POST", { path, ops: [] })).after]));
  const all = tables.flatMap(([path, text, t]) => t.parts.filter((p) => p.size <= gap.size && !p.mounts.length && !p.held).map((p) => [`${p.number} ${path}`, `${text}, partition ${p.number}${p.label ? ` “${p.label}”` : ""}, ${ptSize(p.size)}`, p]));
  if (!all.length) throw new Error("No partition that is not in use fits into this room.");
  const v = await ptAsk({ heading: "Copy a partition here", lines: [`There are ${ptSize(gap.size)} free here.`], yes: "Plan it", fields: [{ name: "from", text: "Copy", kind: "select", options: all }] });
  if (!v) return;
  const [number, ...path] = v.from.split(" "), p = all.find(([id]) => id === v.from)[2];
  await ptAdd({ do: "copy", from: path.join(" "), from_part: +number, start: gap.start, size: p.size });
}
async function ptClone() {
  const others = ptOthers(false);
  if (!others.length) throw new Error("There is no other drive to copy from.");
  const v = await ptAsk({ heading: `Clone a drive onto ${ptPath}`, lines: ["Everything on this drive is lost. A drive that is in use, such as the one of the running system, can only be cloned after starting from a USB stick."], yes: "Plan it", danger: true, fields: [{ name: "from", text: "Copy all of", kind: "select", options: others }] });
  if (v) await ptAdd({ do: "clone", from: v.from });
}
async function ptRestore() {
  const { names } = await api(`api/partitions/saved?${new URLSearchParams({ path: ptPath })}`);
  if (!names.length) throw new Error("No table of this drive was saved yet. One is saved before every change.");
  const v = await ptAsk({ heading: "Put a saved table back", lines: ["Only the table changes. This helps after partitions were deleted, as long as nothing was written since. It does not undo moving or formatting."], yes: "Plan it", fields: [{ name: "name", text: "Saved", kind: "select", options: names.map((n) => [n, n.replace(/^.*?_(\d{4}-.*)\.sfdisk$/, "$1").replace("_", " ")]) }] });
  if (v) await ptAdd({ do: "restore", script: (await api(`api/partitions/saved?${new URLSearchParams({ path: ptPath, name: v.name })}`)).script });
}
async function ptMount(x, on) {
  await api("api/partitions/mount", "POST", { path: ptPath, part: x.number, on });
  await loadParts();
}
async function ptSearch() {
  if (!ptView.after.file) notice("The system asks for your password in a window of its own.");
  await api("api/partitions/search", "POST", { path: ptPath });
  await loadParts();
}
const ptOpen = act(async () => {
  const path = await ptBrowse("Open the image of a drive"), v = { path };
  if (!path) return;
  await api("api/partitions/preview", "POST", { path: v.path, ops: [] });
  if (!ptImages.includes(v.path)) store.set("parts-images", ptImages = [...ptImages, v.path]);
  await ptChoose(v.path);
  await loadParts();
});
const ptNewImage = act(async () => {
  const v = await ptAsk({ heading: "New, empty image", lines: ["A drive in a file, to try things on or for a virtual machine. It takes room only for what is written."], yes: "Make it", fields: [{ name: "path", text: "File", kind: "text" }, { name: "size", text: "Size in MiB", kind: "number", min: 8, value: 1024 }] });
  if (!v?.path) return;
  await api("api/partitions/image", "POST", { path: v.path, size: v.size * PT_MIB });
  store.set("parts-images", ptImages = [...ptImages, v.path]);
  await ptChoose(v.path);
  await loadParts();
});
$("pt-open").onclick = ptOpen;
$("pt-new").onclick = ptNewImage;
$("pt-again").onclick = act(() => loadParts());

// ---------------------------------------------------------------- carrying it out

$("pt-undo").onclick = act(async () => { ptOps = ptOps.slice(0, -1); await ptPlan(); });
$("pt-clear").onclick = act(async () => { ptOps = []; await ptPlan(); });
/** The last question before a drive is changed. */
async function ptSure(view, path, ops = [{ do: "wipe" }]) {
  const t = view.after, name = path.split("/").at(-1);
  const risky = ops.some((o) => !["check", "label", "new_id", "title", "kind", "flag"].includes(o.do));
  return ptAsk({ heading: `Change ${name} (${t.model}, ${ptSize(t.size)})?`, danger: true, yes: "Carry it out",
    lines: [...view.steps.map((s, i) => `${i + 1}. ${s}.`), ...(risky ? ["Do you have a copy of what matters on this drive? A power cut or a failing drive can lose data in every such change."] : []), ...(t.file ? [] : ["The system asks for your password next."])],
    fields: [{ name: "sure", text: `Type ${name} to go on`, kind: "text" }], watch: (x) => ({ stop: x.sure.trim() !== name }) });
}
$("pt-apply").onclick = act(async () => {
  if (!await ptSure(ptView, ptPath, ptOps)) return;
  await api("api/partitions/apply", "POST", { path: ptPath, stamp: ptView.stamp, ops: ptOps });
  [ptOps, ptPicked] = [[], null];
  await loadParts();
});
function ptFollow() {
  clearTimeout(ptTimer);
  ptRenderJob();
  if (ptBusy()) ptTimer = setTimeout(async () => {
    try {
      const { now, found } = await api("api/partitions/now");
      [ptState.now, ptState.found] = [now, found];
      if (!ptBusy()) return $("disks").dataset.view === "stick" ? loadStick() : loadParts();
    } catch { /* The next try may work. */ }
    ptFollow();
  }, 700);
}
function ptRenderJob() {
  const j = ptState?.now, box = $("pt-job");
  box.hidden = !j;
  if (!j) return;
  const tone = { running: ["muted", "…", "Working"], done: ["good", "✓", "Done"], stopped: ["warning", "!", "Stopped"], failed: ["critical", "✕", "Failed"] }[j.state];
  const open = box.querySelector("details")?.open, found = ptState.found ?? [], here = j.path === ptPath;
  const add = (l) => act(() => ptAdd({ do: "create", start: l.start, size: l.size, fs: null, label: null, kind: null }));
  box.replaceChildren(...[el("div", { class: "bar" }, el("h2", {}, j.steps[0]?.startsWith("Look for") ? "Search" : "Last changes"), el("span", { class: "mono" }, j.path), badge(tone), el("span", { class: "spacer" }), j.state === "running" && j.steps.length > 1 ? el("button", { type: "button", title: "What is under way is finished first, since half of it would lose data", onclick: act(() => api("api/partitions/apply", "DELETE")) }, "Stop after this step") : null),
    el("ol", { class: "pt-list" }, ...j.steps.map((s, i) => el("li", { class: i < j.step ? "past" : "" }, s, i === j.step && j.state === "running" && j.total ? ` (${ptSize(j.done)} of ${ptSize(j.total)})` : ""))),
    j.state === "running" && j.total ? el("div", { class: "meter" }, el("i", { style: `width:${(j.done / j.total) * 100}%` })) : null, j.problem ? el("p", { class: "note" }, badge(["critical", "✕", j.problem])) : null,
    ...(j.state === "done" && here && !j.log.length && j.steps[0]?.startsWith("Look for") ? (found.length ? found.map((l) => el("div", { class: "bar" }, el("span", {}, `${l.fs}${l.label ? ` “${l.label}”` : ""}, ${ptSize(l.size)} at ${ptSize(l.start)}${l.inside ? ". It overlaps the one before, so at most one of them is real" : ""}`), el("span", { class: "spacer" }), el("button", { type: "button", onclick: add(l) }, "Bring it back"))) : [el("p", { class: "note" }, "No lost partition was found.")]) : []),
    j.log.length ? el("details", { open: Boolean(open) }, el("summary", {}, "What the programs said"), el("pre", {}, j.log.join("\n"))) : null].filter(Boolean));
}
