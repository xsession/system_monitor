"use strict";
// The Memory page: a map of the RAM and of every graphics card, with who holds
// what and since when, and the ways to get it back.

let memory = null, holderPicked = null;
let memoryTint = store.get("memory-tint", "what");
let holderOrder = store.get("holder-order", "ram");

/** What belongs to no single program: name, colour, explanation. */
const PARTS = {
  shared: ["Shared memory", "var(--s7)", "Used by several programs together, and by files in memory."],
  kernel: ["System", "var(--s4)", "The system's own tables and buffers."],
  other: ["Other", "var(--axis)", "Drivers, graphics, and what the system does not itemise."],
  cache: ["File cache", "var(--s3)", "Files kept to be faster. The system gives this up when a program needs it."],
  free: ["Free", "var(--line)", "Not used by anything."],
};
const AGES = [[600, "var(--s2)", "last 10 minutes"], [3600, "var(--s4)", "last hour"], [86400, "var(--s3)", "last day"], [Infinity, "var(--s1)", "longer"]];
// Held already when the monitor started: at least that long, which may not say much.
const UNSURE = ["var(--s7)", "before the monitor started"];
const ageOf = (h) => (memory.time - h.since) / 1000;
const ageColour = (h) => (h.sure || ageOf(h) >= 86400 ? AGES.find(([most]) => ageOf(h) < most)[1] : UNSURE[0]);
const clockTime = (t) => (Date.now() - t < 86400000 ? new Date(t).toLocaleTimeString([], { timeStyle: "short" }) : new Date(t).toLocaleString([], { dateStyle: "short", timeStyle: "short" }));
const heldSince = (h) => (h.sure ? `${clockTime(h.since)} (${format("duration", ageOf(h))})` : `before ${clockTime(memory.began)}`);
const holder = (pid) => memory?.holders.find((h) => h.pid === pid);
/** The loaded models that a process holds. */
const modelsOf = (h) => memory.models.filter((m) => m.pids.includes(h.pid));
const modelName = (m) => m.name ?? "everything ComfyUI has loaded";

let memoryAt = 0;
const ended = new Set();
async function loadMemory() {
  memoryAt = Date.now();
  memory = await api("api/memory");
  // What has ended is gone, even before the processes are read again.
  memory.holders = memory.holders.filter((h) => !ended.has(`${h.pid}/${h.started}`));
  renderMemory();
}
/** The processes are read every three seconds; more often would show nothing new. */
async function followMemory() {
  if (!holding && !openMenu && Date.now() - memoryAt > 2800) await loadMemory();
}

async function showHolder(pid) {
  holderPicked = pid;
  $("holder-filter").value = "";
  showPage("memory");
  await loadMemory();
  document.querySelector(`#holders tr[data-holder="${pid}"]`)?.scrollIntoView({ block: "center" });
}

async function unloadModel(m) {
  const where = m.server === "comfyui" ? "ComfyUI finishes the picture it is working on and then lets go of its models. It loads them again when they are needed." : "Ollama lets go of the model and loads it again when it is needed.";
  if (!await askFirst({ heading: `Unload ${modelName(m)}?`, lines: [`${where} No program is ended.`], yes: "Unload" })) return;
  await api("api/memory/unload", "POST", { url: m.url, name: m.name });
  notice(`Asked to unload ${modelName(m)}. It can take a few seconds.`);
  setTimeout(() => loadMemory().catch(fail), 1500);
}

function holderMenu(pid) {
  const h = holder(pid);
  if (!h) return null;
  return { heading: `${h.name} (process ${pid})`, items: programItems(h, [
    ...modelsOf(h).map((m) => ({ text: `Unload ${modelName(m)}…`, run: () => unloadModel(m) })), null,
    { text: "Show in the list", run: () => showHolder(pid) },
    { text: "Its use over time", run: () => { store.set("usage-of", h.cards.length ? "gpu_memory" : "memory"); $("show-usage").checked = true; store.set("show-usage", true); showPage("graphs"); $("usage-panel").scrollIntoView(); } }, null]) };
}

// ---------------------------------------------------------------- maps

/** Programs with several processes get a box around them. */
function memoryBoxes(list) {
  const groups = new Map();
  for (const p of list) {
    const key = `${p.h.container}:${p.h.group}`;
    groups.set(key, [...(groups.get(key) ?? []), p]);
  }
  return [...groups.values()].map((l) => (l.length === 1 ? l[0] : { name: `${l[0].h.group} ×${l.length}`, s: l.reduce((a, p) => a + p.s, 0), inside: l.sort((a, b) => b.s - a.s) }));
}

function drawMemory(host, { boxes, total, height, label }) {
  const width = host.clientWidth;
  if (!width) return;
  const root = svg("svg", { viewBox: `0 0 ${width} ${height}`, width, height, role: "img", "aria-label": label });
  const letters = (px) => Math.floor((px - 6) / 6.1), cut = (text, w) => (text.length > letters(w) ? text.slice(0, Math.max(1, letters(w) - 1)) + "…" : text);
  const draw = (parts, box, sum) => {
    for (const b of squarify([...parts].filter((p) => p.s > 0).sort((a, c) => c.s - a.s), box.x, box.y, box.w, box.h, sum)) {
      if (b.w < 1.5 || b.h < 1.5) continue;
      const p = b.p, deep = p.inside && b.w > 26 && b.h > 34;
      const fill = deep ? "var(--panel2)" : p.part ? (memoryTint === "age" ? PARTS[p.part === "free" ? "free" : "other"][1] : PARTS[p.part][1]) : p.held ? (memoryTint === "age" ? ageColour(p.held) : p.models?.length ? "var(--s2)" : p.h.container ? "var(--s8)" : "var(--s1)") : p.inside && memoryTint === "what" ? "var(--s1)" : "var(--axis)";
      const g = svg("g", { class: `block${p.h ? " program" : ""}${p.h && p.h.pid === holderPicked ? " picked" : ""}`, ...(p.h ? { "data-holder": p.h.pid } : {}) });
      g.info = p;
      g.append(svg("rect", { x: b.x + 0.5, y: b.y + 0.5, width: Math.max(0, b.w - 1), height: Math.max(0, b.h - 1), fill, "fill-opacity": deep ? 1 : p.part === "free" ? 0.35 : p.part ? 0.45 : 0.7, stroke: "var(--line)" }));
      const lines = deep ? [`${p.name} · ${format("data", p.s)}`] : [p.name, format("data", p.s), p.held ? `since ${p.held.sure ? clockTime(p.held.since) : `before ${clockTime(memory.began)}`}` : null].filter(Boolean);
      if (letters(b.w) >= 4) lines.forEach((t, i) => {
        if (13 + i * 12 > b.h - 2) return;
        const text = svg("text", { x: b.x + 4, y: b.y + 11 + i * 12, class: i ? "faint" : "" });
        text.textContent = cut(t, b.w);
        g.append(text);
      });
      root.append(g);
      if (deep) draw(p.inside, { x: b.x + 2, y: b.y + 15, w: b.w - 4, h: b.h - 17 }, p.s);
    }
  };
  draw(boxes, { x: 0, y: 0, w: width, h: height }, Math.max(1, boxes.reduce((a, b) => a + b.s, 0)));
  const under = (e) => e.target.closest("g")?.info;
  root.addEventListener("pointermove", (e) => {
    const p = under(e);
    if (!p || openMenu) return tooltip.hide();
    const rows = [{ value: format("data", p.s), name: `${((p.s / total) * 100).toFixed(1)} % of ${format("data", total)}` }];
    if (p.held) rows.push({ value: heldSince(p.held), name: "held since" }, { value: clockTime(p.h.started * 1000), name: "started" });
    if (p.held && p.h.swap) rows.push({ value: format("data", p.h.swap), name: "more, moved to the drive" });
    for (const m of p.models ?? []) rows.push({ value: m.vram ? format("data", m.vram) : "", name: `${modelName(m)}: can be unloaded` });
    if (p.note) rows.push({ value: "", name: p.note });
    tooltip.show(e.clientX, e.clientY, p.h ? `${p.name} (process ${p.h.pid})` : p.name, rows);
  });
  root.addEventListener("pointerleave", () => tooltip.hide());
  root.addEventListener("click", (e) => {
    const p = under(e);
    holderPicked = p?.h && p.h.pid !== holderPicked ? p.h.pid : null;
    renderMemory();
    if (holderPicked) document.querySelector(`#holders tr[data-holder="${holderPicked}"]`)?.scrollIntoView({ block: "nearest" });
  });
  host.replaceChildren(root);
}

function renderMemory() {
  if (!memory || page !== "memory") return;
  for (const b of $("memory-tint").children) b.setAttribute("aria-pressed", String(b.dataset.tint === memoryTint));
  const part = (key) => memory.parts.find((p) => p.key === key)?.bytes ?? 0;
  const free = part("free") + part("cache");
  $("ram-sum").textContent = `${format("data", memory.total - free)} in use of ${format("data", memory.total)}`;
  drawMemory($("ram-map"), { total: memory.total, height: drawnHeight($("ram-map"), "--memory-map", 230), label: "Map of the RAM", boxes: [
    ...memoryBoxes(memory.holders.map((h) => ({ name: h.name, s: h.ram.bytes, h, held: h.ram, models: modelsOf(h).filter((m) => m.ram) }))),
    { name: `${memory.small.count} small programs`, s: memory.small.bytes, note: "Each holds less than 8 MiB." },
    ...memory.parts.map((p) => ({ name: PARTS[p.key][0], s: p.bytes, part: p.key, note: PARTS[p.key][2] })),
  ] });

  const cards = $("card-maps"), keys = memory.cards.map((c) => c.key).join();
  if (cards.dataset.keys !== keys) {
    cards.dataset.keys = keys;
    cards.replaceChildren(...memory.cards.map((c) => {
      const p = el("div", { class: "panel" }, el("h2", {}, c.name, " ", el("span")), el("div", { class: "memory-map" }));
      stretch(p, "--card-maps", "the maps", 90, () => renderMemory());
      return p;
    }));
    cards.style.setProperty("--count", memory.cards.length);
    splitColumns(cards, "--card-columns", memory.cards.length, "the maps");
  }
  // All read before the first is drawn: panels side by side are as high as the highest.
  const heights = memory.cards.map((_, i) => drawnHeight(cards.children[i].querySelector(".memory-map"), "--card-maps", 230));
  memory.cards.forEach((c, i) => {
    const on = memory.holders.flatMap((h) => h.cards.filter((x) => x.card === c.key).map((held) => ({ name: h.name, s: held.bytes, h, held, models: modelsOf(h).filter((m) => m.vram) })));
    const known = on.reduce((a, p) => a + p.s, 0);
    cards.children[i].querySelector("h2 span").textContent = c.total ? `${format("data", c.used)} in use of ${format("data", c.total)}` : `${format("data", c.used)} in use`;
    const host = cards.children[i].querySelector(".memory-map");
    drawMemory(host, { total: c.total || c.used || 1, height: heights[i], label: `Map of the memory of ${c.name}`, boxes: [...memoryBoxes(on),
      { name: "Driver and system", s: Math.max(0, c.used - known), part: "other", note: "Kept by the driver, or by programs the driver does not name." },
      { name: "Free", s: Math.max(0, c.total - Math.max(c.used, known)), part: "free", note: PARTS.free[2] }] });
  });

  const key = (colour, text) => el("span", {}, el("i", { class: "key box", style: `background:${colour}` }), text);
  $("memory-keys").replaceChildren(...(memoryTint === "age" ? [el("span", {}, "Held since:"), ...AGES.map(([, colour, text]) => key(colour, text)), key(...UNSURE)]
    : [key("var(--s1)", "Programs"), key("var(--s8)", "Containers"), key("var(--s2)", "Models that can be unloaded"), ...memory.parts.map((p) => key(PARTS[p.key][1], PARTS[p.key][0]))]));

  $("models-panel").hidden = !memory.models.length;
  $("models").replaceChildren(head("Loaded model", "Server", ">GPU memory", ">RAM", ""), el("tbody", {}, ...memory.models.map((m) => el("tr", { class: "data" },
    el("td", { class: "name" }, m.name ?? "All loaded models"), el("td", {}, m.server === "comfyui" ? "ComfyUI" : "Ollama"), el("td", { class: "n" }, format("data", m.vram)), el("td", { class: "n" }, m.ram ? format("data", m.ram) : "–"),
    el("td", {}, el("button", { onclick: act(() => unloadModel(m)) }, "Unload…"))))));
  renderHolders();
}

function renderHolders() {
  const cards = memory.cards, onCard = (h, c) => h.cards.find((x) => x.card === c.key);
  if (holderOrder !== "ram" && holderOrder !== "swap" && !cards.some((c) => c.key === holderOrder)) holderOrder = "ram";
  const value = (h) => (holderOrder === "ram" ? h.ram.bytes : holderOrder === "swap" ? h.swap ?? 0 : h.cards.find((x) => x.card === holderOrder)?.bytes ?? 0);
  const words = $("holder-filter").value.toLowerCase().split(/\s+/).filter(Boolean);
  const list = memory.holders.filter((h) => words.every((w) => `${h.name} ${h.group} ${h.pid}`.toLowerCase().includes(w))).sort((a, b) => value(b) - value(a));
  const swapped = memory.holders.some((h) => h.swap);
  const sorted = (key, name) => el("th", { class: "n", "aria-sort": key === holderOrder ? "descending" : "none" }, el("button", { class: "x", title: `Sort by ${name}`, onclick: () => { holderOrder = key; store.set("holder-order", key); renderHolders(); } }, name));
  // Redrawing must not take the focus from a button in the list.
  const at = document.activeElement?.closest?.("#holders tr")?.dataset.holder, which = document.activeElement?.dataset?.do;
  $("holders").replaceChildren(el("thead", {}, el("tr", {}, el("th", {}, "Program"), el("th", { class: "n" }, "Process"), sorted("ram", "RAM"), swapped ? sorted("swap", "On the drive") : null,
    el("th", {}, "RAM held since"), ...cards.flatMap((c) => [sorted(c.key, cards.length > 1 ? c.name.replace(/^NVIDIA |^Tesla |GeForce /g, "") : "GPU memory"), el("th", {}, "Since")]), el("th", {}, "Started"), el("th", {}, ""))),
  el("tbody", {}, ...list.map((h) => el("tr", { class: `data${h.pid === holderPicked ? " selected" : ""}`, "data-holder": h.pid, onclick: (e) => { if (!e.target.closest("button")) { holderPicked = h.pid === holderPicked ? null : h.pid; renderMemory(); } } },
    el("td", { class: "name", title: h.name }, h.name), el("td", { class: "n muted" }, String(h.pid)), el("td", { class: `n${holderOrder === "ram" ? " now" : ""}` }, format("data", h.ram.bytes)),
    swapped ? el("td", { class: `n${holderOrder === "swap" ? " now" : ""}` }, h.swap ? format("data", h.swap) : "–") : null, el("td", { class: "mono" }, heldSince(h.ram)),
    ...cards.flatMap((c) => { const o = onCard(h, c); return [el("td", { class: `n${holderOrder === c.key ? " now" : ""}` }, o ? format("data", o.bytes) : "–"), el("td", { class: "mono" }, o ? heldSince(o) : "")]; }),
    el("td", { class: "mono" }, clockTime(h.started * 1000)),
    el("td", { class: "does" }, ...modelsOf(h).slice(0, 1).map((m) => el("button", { "data-do": "unload", onclick: act(() => unloadModel(m)) }, "Unload…")),
      el("button", { class: "danger", "data-do": "end", disabled: !h.own, title: h.own ? "Ask it to close" : "It belongs to the system or to another user", onclick: act(() => endProgram(h)) }, "End…"))))));
  if (at && which) document.querySelector(`#holders tr[data-holder="${at}"] [data-do="${which}"]`)?.focus({ preventScroll: true });
  $("holder-count").textContent = words.length ? `${list.length} of ${memory.holders.length}` : `${memory.holders.length} programs, and ${memory.small.count} small ones`;
}

for (const b of $("memory-tint").children) b.onclick = () => { memoryTint = b.dataset.tint; store.set("memory-tint", memoryTint); renderMemory(); };
$("holder-filter").oninput = () => { if (memory) renderHolders(); };
stretch($("ram-panel"), "--memory-map", "the map", 90, () => renderMemory());
