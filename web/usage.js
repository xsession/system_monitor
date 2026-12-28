"use strict";
// Two more views on the Graphs page: every CPU thread over time, and which
// programs used the processor, the graphics card and the memory.

// ---------------------------------------------------------------- threads

const CORE_KINDS = { load: "Load", clock: "Clock", temperature: "Temperature" };
/** The sensors of one kind, one per thread or core, in their order. */
function coreSensors(kind) {
  const n = (s) => Number(/\d+/.exec(kind === "temperature" ? s.name : s.id)[0]);
  const fits = (s) => (kind === "temperature" ? s.category === "cpu" && s.kind === kind && /^Core \d+/.test(s.name) : new RegExp(`^cpu/\\d+/${kind}$`).test(s.id));
  return snap.sensors.filter((s) => local(s) && fits(s)).sort((a, b) => n(a) - n(b));
}

const views = { cores: { at: 0, key: "" }, usage: { at: 0, key: "" } };
/** Whether it is time to ask again. Long ranges gain a point a minute. */
function due(view, key, seconds) {
  if (view.busy || view.chart?.isBusy?.()) return false;
  const same = view.key === key;
  if (same && (holding || Date.now() - view.at < (seconds > 3600 ? 60000 : seconds > 300 ? 5000 : 1900))) return false;
  view.key = key;
  view.at = Date.now();
  return true;
}

async function renderCores() {
  const v = views.cores, on = $("show-cores").checked;
  const kinds = Object.keys(CORE_KINDS).filter((k) => coreSensors(k).length);
  $("cores-panel").hidden = !on || !kinds.length;
  if (!on || !kinds.length) return;
  if ($("cores-kind").options.length !== kinds.length) {
    $("cores-kind").replaceChildren(...kinds.map((k) => el("option", { value: k }, CORE_KINDS[k])));
    $("cores-kind").value = kinds.includes(store.get("cores-kind", "load")) ? store.get("cores-kind", "load") : kinds[0];
  }
  const kind = $("cores-kind").value, small = $("cores-look").value === "small", seconds = Number($("range").value), list = coreSensors(kind);
  const width = $("cores").clientWidth;
  if (!due(v, [kind, small, seconds, width, list.length, document.documentElement.dataset.theme].join(), seconds)) return;
  v.busy = true;
  try {
    const h = await api("api/history", "POST", { ids: list.map((s) => s.id), seconds });
    const rows = list.map((s) => ({ name: kind === "temperature" ? s.name.replace(/ temperature$/i, "") : `CPU ${s.id.split("/")[1]}`, id: s.id, values: h.series[s.id] ?? [] }));
    const top = kind === "load" ? 100 : Math.max(...rows.flatMap((r) => r.values.filter((x) => x !== null)), 1);
    const low = kind === "load" ? 0 : Math.min(...rows.flatMap((r) => r.values.filter((x) => x !== null)), top);
    const time = (t) => moment(t, seconds), form = (x) => format(kind, x);
    // First, because a chart takes the width it finds.
    $("cores").classList.toggle("small-charts", small);
    if (small) {
      v.chart = null;
      if ($("cores").dataset.look !== "small" || $("cores").children.length !== rows.length) {
        $("cores").replaceChildren(...rows.map((r) => el("div", { "data-sensor": r.id }, el("div", { class: "core-head" }, el("span", {}, r.name), el("b", { class: "mono signal" })), el("div"))));
      }
      rows.forEach((r, i) => {
        const host = $("cores").children[i], now = r.values.at(-1);
        host.querySelector("b").textContent = form(now);
        if (host.lastElementChild.firstChild?.isBusy?.()) return;
        lineChart(host.lastElementChild, { times: h.times, series: [{ name: r.name, color: css("--s1"), values: r.values }], format: form, zero: kind === "load", fixed: kind === "load" ? [0, 100] : null,
          label: `${r.name}, ${CORE_KINDS[kind].toLowerCase()} over time`, height: 84, time, onpick: (t) => showThen(t).catch(fail) });
      });
    } else {
      if ($("cores").dataset.look !== "map") $("cores").replaceChildren();
      v.chart = heatChart($("cores"), { times: h.times, rows, low, high: top, format: form, time, label: `${CORE_KINDS[kind]} of every CPU thread over time`, onpick: (t) => showThen(t).catch(fail) });
    }
    $("cores").dataset.look = small ? "small" : "map";
    $("cores-key").hidden = small;
    $("cores-key").replaceChildren(el("span", {}, form(low)), el("i", { class: "ramp" }), el("span", {}, form(top)));
  } finally { v.busy = false; }
}

// ---------------------------------------------------------------- programs

const MEASURES = { cpu: ["CPU", "load"], memory: ["RAM", "data"], gpu: ["GPU", "load"], gpu_memory: ["GPU memory", "data"] };
async function renderUsage() {
  const v = views.usage, on = $("show-usage").checked;
  $("usage-panel").hidden = !on;
  if (!on) return;
  const of = store.get("usage-of", "cpu"), seconds = Number($("range").value), [, kind] = MEASURES[of];
  for (const b of $("usage-of").children) b.setAttribute("aria-pressed", String(b.dataset.of === of));
  if (!due(v, [of, seconds, $("usage").clientWidth, document.documentElement.dataset.theme].join(), seconds)) return;
  v.busy = true;
  try {
    const u = await api(`api/programs/usage?${new URLSearchParams({ of, seconds })}`);
    const form = (x) => format(kind, x);
    if (!u.programs.length) {
      v.chart = null;
      $("usage").replaceChildren(el("p", { class: "empty" }, of.startsWith("gpu") ? "No program used the graphics card in this time, or the system does not tell." : "Nothing was recorded in this time."));
      $("usage-table").replaceChildren();
      return;
    }
    const series = u.programs.map((p, i) => ({ name: p.name, color: css(`--s${i + 1}`), values: p.values }));
    if (u.other.some((x) => x > 0)) series.push({ name: "all others", color: css("--axis"), values: u.other });
    v.chart = lineChart($("usage"), { times: u.times, series, format: form, stack: true, zero: true, binary: kind === "data", height: 220, label: `${MEASURES[of][0]} by program over time`,
      time: (t) => moment(t, seconds), onpick: (t) => showThen(t).catch(fail) });
    // Used recently means more than a trace of its own peak.
    const line = (s) => {
      const known = s.values.filter((x) => x !== null), peak = Math.max(...known, 0);
      const top = u.times[s.values.findIndex((x) => x === peak)], last = s.values.findLastIndex((x) => x !== null && x > 0 && x >= peak / 10);
      const now = last >= s.values.length - 2;
      return el("tr", { class: "data", "data-program": s.name }, el("td", { class: "name", title: s.name }, el("i", { class: "key box", style: `background:${s.color}` }), s.name),
        el("td", { class: "n now" }, form(s.values.at(-1))), el("td", { class: "n" }, form(known.reduce((a, b) => a + b, 0) / Math.max(1, known.length))), el("td", { class: "n" }, form(peak)),
        el("td", { class: "n" }, moment(top, seconds)), el("td", { class: "n" }, now ? "now" : last < 0 ? "–" : moment(u.times[last], seconds)));
    };
    $("usage-table").replaceChildren(head("Program", ">Now", ">Average", ">Most", ">Most at", ">Last busy"), el("tbody", {}, ...series.map(line)));
  } finally { v.busy = false; }
}

for (const [of, [name]] of Object.entries(MEASURES)) {
  $("usage-of").append(el("button", { "data-of": of, onclick: () => { store.set("usage-of", of); renderUsage().catch(fail); } }, name));
}
for (const [id, usual] of [["show-cores", true], ["show-usage", true]]) {
  $(id).checked = store.get(id, usual);
  $(id).onchange = () => { store.set(id, $(id).checked); render(); };
}
$("cores-look").value = store.get("cores-look", "map");
$("cores-look").onchange = () => { store.set("cores-look", $("cores-look").value); renderCores().catch(fail); };
$("cores-kind").onchange = () => { store.set("cores-kind", $("cores-kind").value); renderCores().catch(fail); };
