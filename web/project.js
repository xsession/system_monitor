"use strict";
// Project files: all that a measurement depends on, to be saved, opened here or elsewhere, and repeated.

let prOpen = null;

const prTime = (runs, pause) => format("duration", runs.reduce((s, r) => s + r.seconds, 0) + Math.max(0, runs.length - 1) * pause);
const prRuns = (t) => (t.runs.length ? `${t.runs.length} test run${t.runs.length === 1 ? "" : "s"}, about ${prTime(t.runs, t.pause)}` : "no test runs");
const prAbout = (p) => `A reading every ${p.interval_ms} ms, ${p.log.sensors.length || "all"} sensors in the log, ${p.alerts.length} alert rules, ${prRuns(p.tests)}.`;

function prShow(open) {
  prOpen = open;
  $("project").textContent = open ? `Project: ${open.name}` : "Project";
  $("project").setAttribute("aria-pressed", String(Boolean(open)));
}

async function prExport() {
  const now = await api("api/project"), old = now.open, runs = queue.length ? queue : old?.tests.runs ?? [];
  const v = await ptAsk({ heading: "Export a project", yes: "Export", lines: [
    `It holds the corrections of the sensors, the alert rules, the plotted sensors (${plotted?.length ?? 0}), and ${prRuns({ runs, pause: 0 })} from the queue of the Tests page.`,
    "The PC's name and serial numbers are not in it."], fields: [
    { name: "name", text: "Name", kind: "text", value: old?.name ?? "Measurement" }, { name: "notes", text: "Notes", kind: "text", value: old?.notes ?? "" },
    { name: "interval", text: "A reading every … ms", kind: "number", min: 250, max: 60000, value: now.interval_ms },
    { name: "log", text: "Sensors in the log", kind: "select", value: "all", options: [["all", "all that are here now"], ["plotted", "only the plotted ones"], ...(old ? [["old", "those of the open project"]] : [])] },
    { name: "pause", text: "Seconds between two runs", kind: "number", min: 0, max: 600, value: old?.tests.pause ?? Number(form.elements.pause.value) }],
  watch: (x) => ({ stop: !x.name.trim() || !(x.interval >= 250 && x.interval <= 60000) || !(x.pause >= 0 && x.pause <= 600) || (x.log === "plotted" && !plotted?.length) }) });
  if (!v) return;
  await download("api/project/export", { name: v.name.trim(), notes: v.notes, interval_ms: v.interval, log: { all: null, plotted, old: old?.log.sensors }[v.log], pause: v.pause, runs,
    graphs: { sensors: plotted ?? [], seconds: Number($("range").value), lanes: $("lanes").checked } });
}

async function prImport(file) {
  const text = await file.text(), { project: p, differences } = await api("api/project/check", "POST", { text });
  const v = await ptAsk({ heading: `Open the project “${p.name}”?`, yes: "Open it", lines: [
    ...(p.notes ? [p.notes] : []), `${prAbout(p)}${p.made.date ? ` Made ${p.made.date}.` : ""}`,
    ...(differences.length ? ["Different from the PC and time it was made at, so results may differ:", ...differences.map((d) => `• ${d}`)] : ["Everything it needs is here, and the hardware is the same."]),
    "Your own alert rules, corrections and interval come back when you close the project. The queue of the Tests page is replaced."] });
  if (!v) return;
  await api("api/project", "POST", { text });
  store.set("queue", p.tests.runs);
  store.set("plotted", p.graphs.sensors);
  store.set("project-view", { seconds: p.graphs.seconds, lanes: p.graphs.lanes, pause: p.tests.pause });
  location.reload();
}

async function prMeasure() {
  const v = await ptAsk({ heading: `Measure “${prOpen.name}”`, yes: "Start", lines: [prAbout(prOpen), "Lowest and highest values start afresh, a log is written, and it ends with the last run. The project is saved beside the log.",
    "Close other programs first, and let the PC cool down, or the results will not be comparable."] });
  if (!v) return;
  await api("api/project/measure", "POST");
  snap = await api("api/snapshot");
  render();
}

async function prMenu() {
  prShow((await api("api/project")).open);
  const dialog = el("dialog", { class: "ask", "aria-label": "Project" });
  const go = (run) => ({ type: "button", onclick: () => { dialog.close(); act(run)(); } });
  dialog.append(el("form", { method: "dialog" }, el("b", {}, prOpen ? `Project: ${prOpen.name}` : "Project"),
    el("p", {}, prOpen ? prAbout(prOpen) : "A project file keeps all that a measurement depends on: interval, sensors, corrections, alert rules, graphs and test runs. Open it here or on another PC to measure in the same way."),
    ...(prOpen?.notes ? [el("p", { class: "note" }, prOpen.notes)] : []),
    el("div", { class: "bar" },
      ...(prOpen ? [el("button", { ...go(prMeasure), class: "primary", disabled: !prOpen.tests.runs.length || Boolean(snap?.test) || Boolean(snap?.logging) }, "Measure…")] : []),
      el("button", go(async () => $("project-file").click()), "Import…"), el("button", go(prExport), "Export…"),
      ...(prOpen ? [el("button", { ...go(async () => { await api("api/project", "DELETE"); location.reload(); }), disabled: Boolean(snap?.test) || Boolean(snap?.logging) }, "Close project")] : []),
      el("span", { class: "spacer" }), el("button", {}, "Cancel"))));
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  dialog.showModal();
}

$("project").onclick = act(prMenu);
$("project-file").onchange = act(async (e) => { const f = e.target.files[0]; e.target.value = ""; if (f) await prImport(f); });
{
  // What a project says of the page, after it was opened.
  const v = store.get("project-view", null);
  if (v) {
    if ([...$("range").options].some((o) => Number(o.value) === v.seconds)) $("range").value = String(v.seconds);
    $("lanes").checked = v.lanes;
    form.elements.pause.value = v.pause;
    store.set("project-view", null);
  }
}
api("api/project").then((v) => prShow(v.open)).catch(fail);
