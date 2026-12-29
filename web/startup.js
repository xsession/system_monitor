"use strict";
// How the PC starts: the systems on it, what is wrong, and repairs. The server judges and repairs.

let suState = null, suTimer = 0;
const suPicked = new Set();
// The order of GRUB's menu as it is being arranged, and what starts by itself.
let suMenu = null;

async function loadStartup() {
  suState = await api("api/startup");
  suRender();
}
const suBusy = () => suState?.now?.state === "running";
const suMenuSettings = act(async () => {
  const m = suState.facts.linux.find((l) => l.running)?.menu;
  const v = await ptAsk({ heading: "GRUB's menu", yes: "Go on", fields: [
    { name: "shown", text: "Show the menu at every start", kind: "check", value: m?.shown ?? true }, { name: "seconds", text: "Wait, in seconds", kind: "number", min: 0, max: 300, value: m?.seconds ?? 10 },
    { name: "others", text: "Search for other systems", kind: "check", value: !m?.alone }] });
  if (v) await suDo([{ do: "menu_settings", shown: v.shown, seconds: v.seconds, others: v.others }]);
});

/** Show the steps, ask, and carry them out. */
async function suDo(fixes) {
  const { steps } = await api("api/startup/preview", "POST", { fixes });
  const v = await ptAsk({ heading: "Change how this PC starts?", danger: true, yes: "Carry it out",
    lines: [...steps.map((s, i) => `${i + 1}. ${s}.`), "The old files and a list of the old entries are copied to /var/backups/system-monitor first. Keep a USB stick with a Linux at hand, in case the PC does not start afterwards.", "The system asks for your password next."],
    fields: [{ name: "sure", text: "I have read the steps", kind: "check" }], watch: (x) => ({ stop: !x.sure }) });
  if (!v) return;
  await api("api/startup", "POST", { fixes });
  suPicked.clear();
  suMenu = null;
  await loadStartup();
}
const suLook = act(async () => { await api("api/startup", "POST", { fixes: [] }); await loadStartup(); });

/** GRUB's menu as a list that can be put in order. */
function suGrub(m, off) {
  const ids = m.units.map((u) => u.id), stands = (id) => !id.startsWith("script:");
  // GRUB takes a number, an id or a title.
  const first = m.units[Number(m.default)]?.id ?? m.units.find((u) => [u.id, u.title].includes(m.default))?.id ?? null;
  if (!suMenu || suMenu.ids.length !== ids.length || !ids.every((i) => suMenu.ids.includes(i))) suMenu = { ids: [...ids], first };
  const s = suMenu, changed = s.first !== first || s.ids.some((id, i) => id !== ids[i]);
  const shift = (i, by) => () => { [s.ids[i], s.ids[i + by]] = [s.ids[i + by], s.ids[i]]; suRender(); };
  const row = (id, i) => {
    const u = m.units.find((x) => x.id === id);
    return el("tr", {}, el("td", { class: "n mono" }, String(i + 1)), el("td", {}, u.title),
      el("td", {}, stands(id) ? el("label", {}, el("input", { type: "radio", name: "su-first", checked: s.first === id ? "" : null, onchange: () => { s.first = id; suRender(); } }), " starts by itself") : ""),
      el("td", {}, el("button", { type: "button", "aria-label": `${u.title} up`, disabled: i === 0, onclick: shift(i, -1) }, "↑"), " ", el("button", { type: "button", "aria-label": `${u.title} down`, disabled: i === s.ids.length - 1, onclick: shift(i, 1) }, "↓")));
  };
  return el("div", { class: "panel" }, el("div", { class: "bar" }, el("h2", {}, "GRUB's menu"), el("span", { class: "note" }, m.default === "saved" ? "now the entry that was chosen last starts by itself" : "as it is shown when the PC starts"), el("span", { class: "spacer" }),
    ...(m.ordered ? [el("button", off(act(() => suDo([{ do: "menu_order", ids: [], default: "" }]))), "Usual order…")] : []),
    el("button", { type: "button", disabled: !changed, onclick: () => { suMenu = null; suRender(); } }, "Undo"),
    el("button", { ...off(act(() => suDo([{ do: "menu_order", ids: s.ids, default: s.first }]))), class: "primary", ...(!changed || !s.first ? { disabled: true } : {}) }, "Set this order…")),
  el("table", {}, el("tbody", {}, ...s.ids.map(row))));
}

function suRender() {
  clearTimeout(suTimer);
  const { facts: f, findings, now, may } = suState, b = f.firmware, box = $("startup-view");
  const tones = { bad: ["critical", "✕", "Broken"], warn: ["warning", "!", "Take care"], info: ["muted", "i", "Hint"] };
  const at = (node) => node.slice(5), off = (run) => ({ type: "button", disabled: !may || suBusy(), title: may ? null : "Only from the PC itself", onclick: run });
  const panel = (title, about, ...body) => el("div", { class: "panel" }, el("div", { class: "bar" }, el("h2", {}, title), ...about), ...body);
  const found = findings.map(({ finding: x, steps }, n) => el("div", { class: "su-find" }, el("div", {}, badge(tones[x.level]), " · ", el("b", {}, x.title)), el("p", {}, x.text),
    ...(x.fixes.length ? [el("label", {}, el("input", { type: "checkbox", checked: suPicked.has(x.title) ? "" : null, onchange: (e) => { suPicked[e.target.checked ? "add" : "delete"](x.title); suRender(); } }), el("span", {}, steps.join(". Then: ")))] : [])));
  const chosen = findings.filter((x) => suPicked.has(x.finding.title)).flatMap((x) => x.finding.fixes);
  // The same repair can answer two findings.
  const once = [...new Map(chosen.map((x) => [JSON.stringify(x), x])).values()];
  const order = b ? [...b.order.map((id) => b.entries.find((e) => e.id === id)).filter(Boolean), ...b.entries.filter((e) => !b.order.includes(e.id))] : [];
  const move = (id, by) => act(() => { const ids = [...b.order], i = ids.indexOf(id); [ids[i], ids[i + by]] = [ids[i + by], ids[i]]; return suDo([{ do: "order", ids }]); });
  const systems = [...f.linux.map((l) => [l.name, l.node, [l.running ? "runs now" : "", l.menu ? `${l.menu.titles.length} entries in its menu` : ""]]), ...f.windows.map((w) => ["Windows", w.node, [w.asleep ? "not shut down completely" : ""]])];
  const hidden = f.places.filter((p) => !p.seen && ["vfat", "ntfs", "ext4", "ext3", "ext2", "btrfs", "xfs"].includes(p.fs));
  const row = (...cells) => el("tr", {}, ...cells.map((c) => el("td", {}, ...[c].flat())));
  const tone = now && { running: ["muted", "…", "Working"], done: ["good", "✓", "Done"], failed: ["critical", "✕", "Failed"], stopped: ["warning", "!", "Stopped"] }[now.state];
  const open = box.querySelector("details")?.open;
  box.replaceChildren(...[
    panel("Start-up", [el("span", { class: "note" }, `${f.uefi ? "UEFI" : "Old BIOS"}${f.secure === null ? "" : `, Secure Boot ${f.secure ? "on" : "off"}`}`), el("span", { class: "spacer" }), el("button", { type: "button", onclick: act(loadStartup) }, "Look again"), el("button", off(suLook), "Look into all partitions (password)")],
      hidden.length ? el("p", { class: "note su-note" }, `Not looked into yet: ${hidden.map((p) => at(p.node)).join(", ")}. What is on them can only be told with the password.`) : null,
      ...(found.length ? found : [el("p", { class: "su-note" }, badge(["good", "✓", hidden.length ? "Nothing wrong in what could be read" : "Nothing is wrong"]))]),
      el("div", { class: "bar" }, el("span", { class: "spacer" }), el("button", { ...off(act(() => suDo(once))), class: "danger", disabled: !may || suBusy() || !once.length }, once.length ? `Repair (${once.length})…` : "Repair…"))),
    now ? panel("Last work", [badge(tone)], el("ol", { class: "pt-list" }, ...now.steps.map((s, i) => el("li", { class: i < now.step ? "past" : "" }, s))), now.problem ? el("p", { class: "note su-note" }, badge(["critical", "✕", now.problem])) : null,
      now.log.length ? el("details", { open: Boolean(open) }, el("summary", {}, "What the programs said"), el("pre", {}, now.log.join("\n"))) : null) : null,
    panel("Systems", [el("span", { class: "spacer" }), f.linux.some((l) => l.running && l.tools) ? el("button", off(suMenuSettings), "GRUB's menu…") : null, f.linux.some((l) => l.running && l.tools) ? el("button", off(act(() => suDo([{ do: "grub", node: f.linux.find((l) => l.running).node }]))), "Install GRUB again…") : null].filter(Boolean),
      el("table", {}, el("tbody", {}, ...systems.map(([name, node, more]) => row(name, el("span", { class: "mono" }, at(node)), more.filter(Boolean).join(", ")))))),
    f.linux.some((l) => l.running && l.tools && l.menu?.units.length) ? suGrub(f.linux.find((l) => l.running).menu, off) : null,
    b ? panel("Entries of the firmware", [el("span", { class: "note" }, "tried from top to bottom")], order.length ? el("table", {}, el("tbody", {}, ...order.map((e) => { const i = b.order.indexOf(e.id); return row(`${e.name}${e.id === b.current ? " (used now)" : ""}${e.id === b.next ? " (next start)" : ""}`, el("span", { class: "mono" }, e.file ?? ""), [
      el("button", { ...off(move(e.id, -1)), "aria-label": `${e.name} earlier`, disabled: !may || suBusy() || i < 1 }, "↑"), el("button", { ...off(move(e.id, 1)), "aria-label": `${e.name} later`, disabled: !may || suBusy() || i < 0 || i === b.order.length - 1 }, "↓"),
      el("button", off(act(() => suDo([{ do: "next", id: e.id }]))), "Start next time"), el("button", off(act(() => suDo([{ do: "remove_entry", id: e.id }]))), "Remove…")]); }))) : el("p", { class: "su-note note" }, "There are none.")) : null].filter(Boolean));
  if (suBusy()) suTimer = setTimeout(() => loadStartup().catch(fail), 1200);
}
