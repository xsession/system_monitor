"use strict";
// Benchmarks and stress tests for the CPU, the RAM and the graphics cards that
// need no settings. Their runs are saved like all others.

const QUICK = { cpu: "CPU", ram: "RAM", gpu: "GPU" };
const QUICK_NAME = "Quick benchmark: ";

/** The runs behind one button. The names are the same every time, so that results can be compared. */
function quickRuns(part, seconds) {
  const usual = { seconds, cpu_limit: Number(form.elements.cpu_limit.value), gpu_limit: Number(form.elements.gpu_limit.value) };
  const run = (name, more) => ({ ...usual, label: QUICK_NAME + name, ...more });
  if (part === "cpu") return [run("CPU, one thread", { test: "cpu", threads: 1 }), run("CPU, all threads", { test: "cpu" })];
  // Always the same amount, and little enough to write and check it in time.
  if (part === "ram") return [run("RAM speed", { test: "memory", memory_mb: 1024 }), run("RAM delay", { test: "latency" })];
  return abilities.gpus.flatMap((g) => [run(`${g.name}, shaders`, { test: "gpu", gpus: [g.index] }), run(`${g.name}, memory`, { test: "vram", gpus: [g.index] })]);
}

/** The scores of one run that belong on the card. */
function quickScores(r) {
  if (r.config.test !== "latency") return r.scores.slice(0, 1);
  // The deepest level is the RAM itself.
  return r.scores.filter((s) => /RAM/i.test(s.unit));
}

function renderQuick() {
  if (!abilities) return;
  const busy = Boolean(snap?.test);
  const cards = Object.entries(QUICK).filter(([part]) => part !== "gpu" || abilities.gpus.length).map(([part, name]) => {
    const lines = quickRuns(part, 15).map((q) => {
      const all = reports.filter((r) => r.name === q.label && r.outcome === "passed" && quickScores(r).length);
      const what = q.label.slice(QUICK_NAME.length).replace(/^(CPU|RAM),? /, "");
      // A run that did not finish says why, for example that it got too hot.
      const last = reports.find((r) => r.name === q.label);
      const failed = last && last !== all[0] && last.outcome !== "passed" ? el("tr", { title: last.message }, el("td", {}, what), el("td", { class: "n", colSpan: 2 }, badge(OUTCOMES[last.outcome]))) : null;
      if (failed && !all.length) return failed;
      if (!all.length) return el("tr", {}, el("td", {}, what), el("td", { class: "n muted", colSpan: 2 }, "not measured yet"));
      return [failed, ...quickScores(all[0]).map((s) => {
        const low = lowerIsBetter(s.unit), values = all.flatMap((r) => quickScores(r).filter((x) => x.unit === s.unit).map((x) => x.value));
        const best = (low ? Math.min : Math.max)(...values), share = low ? best / s.value : s.value / best;
        return el("tr", { title: `${new Date(all[0].started).toLocaleString()}, ${all.length} run${all.length === 1 ? "" : "s"} so far. ${low ? "Lower" : "Higher"} is better.` },
          el("td", {}, q.test === "latency" && !low ? "speed, one core" : what), el("td", { class: "n now" }, `${score(s.value)} ${s.unit}`),
          el("td", { class: "n muted" }, all.length > 1 ? `${(share * 100).toFixed(0)} % of best` : "first run"));
      })];
    }).flat().filter(Boolean);
    return el("div", { class: "quick" }, el("div", { class: "bar" }, el("b", {}, name), el("span", { class: "spacer" }),
      el("button", { class: "primary", disabled: busy, title: "Short runs that measure the speed", onclick: act(() => quickStart(part)) }, "▶ Benchmark"),
      el("button", { disabled: busy, title: "Full load for the time chosen above, checking every result", onclick: act(() => stressStart(part)) }, "Stress test")),
    el("table", {}, el("tbody", {}, ...lines)));
  });
  const hot = Object.keys(QUICK).some((part) => quickRuns(part, 15).some((q) => reports.find((r) => r.name === q.label)?.outcome === "overheated"));
  $("quick").replaceChildren(...cards, hot ? el("p", { class: "note wide-note" }, "A run was stopped because it got too hot. Let the PC cool down and close other programs, or raise the limit on the left if your processor allows more. The Sensors page shows its own limit.") : "");
  $("quick-all").disabled = $("stress-all").disabled = busy;
}

async function quickStart(...parts) {
  await startRuns(parts.flatMap((p) => quickRuns(p, 15)));
  renderQuick();
}

/** One long run at full load. */
async function stressStart(part) {
  const seconds = Number($("stress-time").value), gpus = abilities.gpus.map((g) => g.index);
  const test = { cpu: "cpu", ram: "memory", gpu: "gpu", all: gpus.length ? "combined" : "cpu-ram" }[part];
  const name = part === "all" ? "everything" : QUICK[part];
  const f = form.elements;
  await startRuns([{ test, seconds, label: `Stress test: ${name}, ${format("duration", seconds)}`, gpus: ["gpu", "all"].includes(part) ? gpus : [],
    cpu_limit: Number(f.cpu_limit.value), gpu_limit: Number(f.gpu_limit.value) }]);
  renderQuick();
}

$("quick-all").onclick = act(() => quickStart(...Object.keys(QUICK).filter((p) => p !== "gpu" || abilities.gpus.length)));
$("stress-all").onclick = act(() => stressStart("all"));
$("stress-time").value = store.get("stress-time", "600");
$("stress-time").onchange = () => store.set("stress-time", $("stress-time").value);
