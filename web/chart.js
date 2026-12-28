"use strict";
// Small SVG charts: time series with a crosshair, sparklines and bar rows.

const SVG = "http://www.w3.org/2000/svg";

function svg(name, attributes = {}, ...children) {
  const e = document.createElementNS(SVG, name);
  for (const [k, v] of Object.entries(attributes)) e.setAttribute(k, v);
  e.append(...children);
  return e;
}

const css = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

/** Round tick values covering [min, max]. */
function ticks(min, max, count = 5, binary = false) {
  if (!(max > min)) max = min + 1;
  const raw = (max - min) / count;
  // Bytes read best in powers of 1024.
  const unit = binary ? 1024 ** Math.max(0, Math.floor(Math.log(raw) / Math.log(1024))) : 1;
  const power = 10 ** Math.floor(Math.log10(raw / unit));
  const step = unit * power * [1, 2, 5, 10].find((m) => m * power * unit >= raw * 0.999);
  const out = [];
  for (let i = Math.floor(min / step); ; i++) {
    out.push(i * step);
    if (i * step >= max) return out;
  }
}

const tooltip = {
  show(x, y, title, rows) {
    const box = document.getElementById("tooltip");
    box.replaceChildren();
    const head = document.createElement("div");
    head.className = "muted";
    head.textContent = title;
    box.append(head);
    for (const r of rows) {
      const row = document.createElement("div");
      row.className = "row";
      if (r.color) {
        const key = document.createElement("i");
        key.className = "key";
        key.style.background = r.color;
        row.append(key);
      }
      const value = document.createElement("b");
      value.textContent = r.value;
      const name = document.createElement("span");
      name.textContent = r.name;
      row.append(value, name);
      box.append(row);
    }
    box.hidden = false;
    const { width, height } = box.getBoundingClientRect();
    box.style.left = Math.max(4, x + 16 + width > innerWidth ? x - width - 16 : x + 16) + "px";
    box.style.top = Math.max(4, Math.min(y + 12, innerHeight - height - 4)) + "px";
  },
  hide() { document.getElementById("tooltip").hidden = true; },
};

/**
 * Lines over time. series: [{name, color, values}], values aligned with times,
 * null where nothing was measured. limit: {name, value} or null. A series may
 * have low and high, the extremes behind each value. onpick gets a clicked time.
 */
function lineChart(host, { times, series, format, limit, zero, binary, stack, fixed, label, height = 240, time = (t) => new Date(t).toLocaleTimeString(), onpick }) {
  const width = Math.max(280, host.clientWidth);
  const pad = { l: 66, r: 8, t: 8, b: 18 };
  const root = svg("svg", { class: "chart", viewBox: `0 0 ${width} ${height}`, height, role: "img", "aria-label": label, tabindex: 0 });
  if (stack) {
    // Each line lies on top of those before it, and the area between is its own.
    const sum = times.map(() => 0);
    series = series.map((s) => {
      const low = s.values.map((v, i) => (v === null ? null : sum[i]));
      s.values.forEach((v, i) => { sum[i] += v ?? 0; });
      const top = s.values.map((v, i) => (v === null ? null : sum[i]));
      return { ...s, own: s.values, values: top, low, high: top };
    });
  }
  let min = Infinity, max = -Infinity;
  for (const s of series) for (const v of [...s.values, ...(s.low ?? []), ...(s.high ?? [])]) if (v !== null) { if (v < min) min = v; if (v > max) max = v; }
  if (min > max) { min = 0; max = 1; }
  if (fixed) [min, max] = fixed;
  else if (zero) min = Math.min(0, min);
  else if (max - min < 1) { min -= 0.5; max += 0.5; }
  if (limit && limit.value <= max + (max - min)) max = Math.max(max, limit.value);
  const y = ticks(min, max, Math.max(2, Math.floor(height / 42)), binary);
  const [y0, y1] = [y[0], y[y.length - 1]];
  const t0 = times[0] ?? 0, t1 = Math.max(times[times.length - 1] ?? 1, t0 + 1000);
  const X = (t) => pad.l + ((t - t0) / (t1 - t0)) * (width - pad.l - pad.r);
  const Y = (v) => pad.t + (1 - (v - y0) / (y1 - y0)) * (height - pad.t - pad.b);
  const ink = css("--ink-2"), font = { "font-size": 10, "font-family": "ui-monospace, Consolas, monospace", fill: ink };
  for (const v of y) {
    root.append(svg("line", { x1: pad.l, x2: width - pad.r, y1: Y(v), y2: Y(v), stroke: css(v === y0 ? "--axis" : "--grid"), "stroke-width": 1 }));
    const text = svg("text", { x: pad.l - 6, y: Y(v) + 3.5, "text-anchor": "end", ...font });
    text.textContent = format(v);
    root.append(text);
  }
  const wanted = Math.max(2, Math.floor((width - pad.l) / Math.max(130, time(t0).length * 6.2 + 40)));
  for (let i = 0; i <= wanted; i++) {
    const t = t0 + ((t1 - t0) * i) / wanted;
    const text = svg("text", { x: X(t), y: height - 5, "text-anchor": i === 0 ? "start" : i === wanted ? "end" : "middle", ...font });
    text.textContent = time(t);
    root.append(text);
  }
  if (limit && limit.value >= y0 && limit.value <= y1) {
    root.append(svg("line", { x1: pad.l, x2: width - pad.r, y1: Y(limit.value), y2: Y(limit.value), stroke: ink, "stroke-width": 1.5, "stroke-dasharray": "6 4" }));
    const text = svg("text", { x: width - pad.r, y: Y(limit.value) + (Y(limit.value) < 24 ? 15 : -5), "text-anchor": "end", ...font });
    text.textContent = `${limit.name} ${format(limit.value)}`;
    root.append(text);
  }
  for (const s of series.filter((s) => s.low && s.high)) {
    let d = "", start = null;
    for (let i = 0; i <= times.length; i++) {
      const known = i < times.length && s.low[i] !== null;
      if (known) start ??= i;
      if (known || start === null) continue;
      const span = Array.from({ length: i - start }, (_, k) => start + k), at = (list) => (k) => `${X(times[k]).toFixed(1)} ${Y(list[k]).toFixed(1)}`;
      d += `M${span.map(at(s.high)).join("L")}L${span.reverse().map(at(s.low)).join("L")}Z`;
      start = null;
    }
    root.append(svg("path", { d, fill: s.color, "fill-opacity": stack ? 0.55 : 0.16, stroke: "none" }));
  }
  for (const s of series) {
    let d = "", pen = false;
    s.values.forEach((v, i) => {
      if (v === null) { pen = false; return; }
      d += `${pen ? "L" : "M"}${X(times[i]).toFixed(1)} ${Y(v).toFixed(1)}`;
      pen = true;
    });
    root.append(svg("path", { d, fill: "none", stroke: s.color, "stroke-width": stack ? 1 : 1.5, "stroke-linejoin": "round", "stroke-linecap": "round" }));
  }

  // The crosshair snaps to the nearest measurement and lists every series.
  const cross = svg("g", { visibility: "hidden", "data-screen-only": "" });
  root.append(cross);
  let at = -1;
  const show = (i) => {
    if (!times.length) return;
    at = Math.max(0, Math.min(times.length - 1, i));
    const x = X(times[at]);
    cross.replaceChildren(svg("line", { x1: x, x2: x, y1: pad.t, y2: height - pad.b, stroke: css("--axis"), "stroke-width": 1 }));
    const rows = [];
    for (const s of series) {
      const v = s.values[at];
      if (s.own) {
        // Only what was really used then; the biggest first.
        if (s.own[at] > 0) rows.push({ color: s.color, name: s.name, value: format(s.own[at]), by: s.own[at] });
        continue;
      }
      if (v !== null) cross.append(svg("circle", { cx: x, cy: Y(v), r: 4, fill: s.color, stroke: css("--surface"), "stroke-width": 2 }));
      rows.push({ color: s.color, name: s.name, value: v === null ? "no data" : format(v) + (s.low ? ` (${format(s.low[at])} to ${format(s.high[at])})` : "") });
    }
    if (stack) rows.sort((a, b) => b.by - a.by);
    if (limit) rows.push({ name: limit.name, value: format(limit.value) });
    cross.setAttribute("visibility", "visible");
    const box = root.getBoundingClientRect();
    tooltip.show(box.left + (x / width) * box.width, box.top + 20, time(times[at]), rows);
  };
  const hide = () => { at = -1; cross.setAttribute("visibility", "hidden"); tooltip.hide(); };
  const follow = (e) => {
    const box = root.getBoundingClientRect();
    const t = t0 + (((e.clientX - box.left) / box.width) * width - pad.l) / (width - pad.l - pad.r) * (t1 - t0);
    let lo = 0, hi = times.length - 1;
    while (lo < hi) { const mid = (lo + hi) >> 1; if (times[mid] < t) lo = mid + 1; else hi = mid; }
    show(lo > 0 && t - times[lo - 1] < times[lo] - t ? lo - 1 : lo);
  };
  root.addEventListener("pointermove", follow);
  root.addEventListener("pointerleave", hide);
  root.addEventListener("blur", hide);
  if (onpick) root.addEventListener("click", (e) => { follow(e); if (at >= 0) onpick(times[at]); });
  root.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && at >= 0) onpick?.(times[at]);
    const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
    if (!step) return;
    e.preventDefault();
    show(at < 0 ? times.length - 1 : at + step);
  });
  root.isBusy = () => at >= 0;
  host.replaceChildren(root);
  return root;
}

/**
 * One row of coloured cells per series, for more lines than a chart can hold.
 * rows: [{name, id, values}]. The colour runs from `low` to `high`.
 */
function heatChart(host, { times, rows, low, high, format, label, time, onpick }) {
  const STEPS = 12;
  const width = Math.max(280, host.clientWidth), pad = { l: 66, r: 8, t: 6, b: 18 };
  const line = Math.max(9, Math.min(20, Math.floor(260 / Math.max(1, rows.length)))), height = pad.t + pad.b + line * rows.length;
  const root = svg("svg", { class: "chart", viewBox: `0 0 ${width} ${height}`, height, role: "img", "aria-label": label, tabindex: 0 });
  const t0 = times[0] ?? 0, t1 = Math.max(times.at(-1) ?? 1, t0 + 1000), inner = width - pad.l - pad.r;
  // Readings are averaged into columns three pixels wide.
  const columns = Math.max(1, Math.floor(inner / 3)), wide = inner / columns;
  const column = (t) => Math.min(columns - 1, Math.floor(((t - t0) / (t1 - t0)) * columns));
  const place = times.map(column);
  const paths = Array.from({ length: STEPS }, () => "");
  const cells = rows.map((r, y) => {
    const sum = new Float64Array(columns), n = new Uint32Array(columns);
    r.values.forEach((v, i) => { if (v !== null) { sum[place[i]] += v; n[place[i]]++; } });
    const means = Array.from(sum, (s, i) => (n[i] ? s / n[i] : null));
    // A reading holds until the next one; only a pause in the recording is empty.
    for (let i = 0; i + 1 < r.values.length; i++) if (r.values[i] !== null) means.fill(means[place[i]], place[i] + 1, Math.max(place[i] + 1, place[i + 1]));
    // Neighbours of one colour become one box.
    const level = means.map((v) => (v === null ? -1 : Math.max(0, Math.min(STEPS - 1, Math.floor(((v - low) / Math.max(1e-9, high - low)) * STEPS)))));
    for (let x = 0; x < columns;) {
      let end = x + 1;
      while (end < columns && level[end] === level[x]) end++;
      if (level[x] >= 0) paths[level[x]] += `M${(pad.l + x * wide).toFixed(1)} ${pad.t + y * line}h${((end - x) * wide).toFixed(1)}v${line - 1}h${((x - end) * wide).toFixed(1)}z`;
      x = end;
    }
    return means;
  });
  paths.forEach((d, i) => { if (d) root.append(svg("path", { d, fill: css("--heat"), "fill-opacity": ((i + 1) / STEPS).toFixed(2) })); });
  const font = { "font-size": 10, "font-family": "ui-monospace, Consolas, monospace", fill: css("--ink-2") };
  rows.forEach((r, y) => {
    if (line < 11 && y % 2) return;
    const text = svg("text", { x: pad.l - 6, y: pad.t + y * line + line / 2 + 3, "text-anchor": "end", ...font });
    text.textContent = r.name;
    root.append(text);
  });
  const wanted = Math.max(2, Math.floor(inner / Math.max(130, time(t0).length * 6.2 + 40)));
  for (let i = 0; i <= wanted; i++) {
    const text = svg("text", { x: pad.l + (inner * i) / wanted, y: height - 5, "text-anchor": i === 0 ? "start" : i === wanted ? "end" : "middle", ...font });
    text.textContent = time(t0 + ((t1 - t0) * i) / wanted);
    root.append(text);
  }
  const mark = svg("rect", { fill: "none", stroke: css("--ink"), visibility: "hidden", width: Math.max(3, wide), height: line - 1 });
  root.append(mark);
  let at = null;
  const show = (x, y) => {
    at = [Math.max(0, Math.min(columns - 1, x)), Math.max(0, Math.min(rows.length - 1, y))];
    const [cx, cy] = [pad.l + at[0] * wide, pad.t + at[1] * line], box = root.getBoundingClientRect();
    mark.setAttribute("x", cx);
    mark.setAttribute("y", cy);
    mark.setAttribute("visibility", "visible");
    const v = cells[at[1]][at[0]], all = cells.map((c) => c[at[0]]).filter((c) => c !== null);
    tooltip.show(box.left + cx + wide, box.top + cy, time(timeAt(at[0])), [{ value: v === null ? "no data" : format(v), name: rows[at[1]].name },
      ...(all.length > 1 ? [{ value: format(all.reduce((a, b) => a + b, 0) / all.length), name: "all of them" }] : [])]);
  };
  const timeAt = (x) => t0 + ((x + 0.5) / columns) * (t1 - t0);
  const hide = () => { at = null; mark.setAttribute("visibility", "hidden"); tooltip.hide(); };
  root.addEventListener("pointermove", (e) => {
    const box = root.getBoundingClientRect(), y = Math.floor((e.clientY - box.top - pad.t) / line);
    if (e.clientX - box.left < pad.l || y < 0 || y >= rows.length) return hide();
    show(Math.floor((e.clientX - box.left - pad.l) / wide), y);
  });
  root.addEventListener("pointerleave", hide);
  root.addEventListener("blur", hide);
  if (onpick) root.addEventListener("click", () => { if (at) onpick(timeAt(at[0])); });
  root.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && at) onpick?.(timeAt(at[0]));
    const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (!by) return;
    e.preventDefault();
    at ? show(at[0] + by[0], at[1] + by[1]) : show(columns - 1, 0);
  });
  root.isBusy = () => at !== null;
  host.replaceChildren(root);
  return root;
}

function sparkline(root, values) {
  const width = 240, height = 22;
  const known = values.filter((v) => v !== null);
  root.setAttribute("viewBox", `0 0 ${width} ${height}`);
  root.setAttribute("preserveAspectRatio", "none");
  if (known.length < 2) return root.replaceChildren();
  let min = Math.min(...known), max = Math.max(...known);
  // A calm sensor should look calm.
  const middle = (min + max) / 2, least = Math.max(1, Math.abs(middle) * 0.1);
  if (max - min < least) { min = middle - least / 2; max = middle + least / 2; }
  let d = "", pen = false;
  values.forEach((v, i) => {
    if (v === null) { pen = false; return; }
    d += `${pen ? "L" : "M"}${((i / (values.length - 1)) * width).toFixed(1)} ${(height - 3 - ((v - min) / (max - min)) * (height - 6)).toFixed(1)}`;
    pen = true;
  });
  root.replaceChildren(svg("path", { d, fill: "none", stroke: css("--signal"), "stroke-width": 1.2, "stroke-linejoin": "round", "vector-effect": "non-scaling-stroke" }));
}

/** Horizontal bars for one measure. rows: [{name, value, detail}] */
function barChart(host, { rows, format, label }) {
  const width = Math.max(280, host.clientWidth), slot = 19;
  const names = Math.min(300, width * 0.4), room = 120;
  const height = rows.length * slot + 6;
  const root = svg("svg", { class: "chart", viewBox: `0 0 ${width} ${height}`, height, role: "img", "aria-label": label });
  const max = Math.max(...rows.map((r) => r.value), 1e-9);
  const font = { "font-size": 11, "font-family": "ui-monospace, Consolas, monospace" };
  rows.forEach((r, i) => {
    const y = i * slot + 4, h = 13, w = Math.max(2, (r.value / max) * (width - names - room)), c = Math.min(2, w);
    const name = svg("text", { x: names - 10, y: y + 10.5, "text-anchor": "end", fill: css("--ink"), ...font });
    const room4 = Math.floor((names - 10) / 6.7);
    name.textContent = r.name.length > room4 ? r.name.slice(0, room4 - 1) + "…" : r.name;
    const bar = svg("path", { d: `M${names} ${y}h${w - c}q${c} 0 ${c} ${c}v${h - 2 * c}q0 ${c} ${-c} ${c}h${c - w}z`, fill: css("--s1") });
    const value = svg("text", { x: names + w + 8, y: y + 10.5, fill: css("--ink"), "font-weight": 600, ...font });
    value.textContent = format(r.value);
    const hit = svg("rect", { x: 0, y: i * slot, width, height: slot, fill: "transparent" });
    hit.addEventListener("pointermove", (e) => {
      bar.setAttribute("opacity", 0.8);
      tooltip.show(e.clientX, e.clientY, r.name, r.detail);
    });
    hit.addEventListener("pointerleave", () => { bar.removeAttribute("opacity"); tooltip.hide(); });
    root.append(name, bar, value, hit);
  });
  root.append(svg("line", { x1: names, x2: names, y1: 0, y2: height, stroke: css("--axis"), "stroke-width": 1 }));
  host.replaceChildren(root);
  return root;
}

/** A standalone copy of a chart, with title and legend, as SVG text. */
function chartFile(chart, title, series) {
  const [, , w, h] = chart.getAttribute("viewBox").split(" ").map(Number);
  const line = 20, top = 34, legend = series.length > 1 ? series.length * line + 8 : 0;
  const copy = chart.cloneNode(true);
  copy.querySelectorAll("[data-screen-only]").forEach((e) => e.remove());
  const total = h + top + legend;
  const root = svg("svg", { xmlns: SVG, viewBox: `0 0 ${w} ${total}`, width: w, height: total });
  root.append(svg("rect", { width: w, height: total, fill: css("--surface") }));
  const font = { "font-family": "system-ui, sans-serif", fill: css("--ink") };
  const head = svg("text", { x: 12, y: 22, "font-size": 15, "font-weight": 600, ...font });
  head.textContent = title;
  const body = svg("g", { transform: `translate(0 ${top})` });
  body.append(...copy.childNodes);
  root.append(head, body);
  if (legend) series.forEach((s, i) => {
    const y = top + h + 12 + i * line;
    root.append(svg("line", { x1: 14, x2: 32, y1: y, y2: y, stroke: s.color, "stroke-width": 3 }));
    const text = svg("text", { x: 40, y: y + 4, "font-size": 12, ...font });
    text.textContent = s.name;
    root.append(text);
  });
  return { text: new XMLSerializer().serializeToString(root), width: w, height: total };
}

async function chartPng(file) {
  const image = new Image();
  image.src = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(file.text);
  await image.decode();
  const canvas = document.createElement("canvas");
  canvas.width = file.width * 2;
  canvas.height = file.height * 2;
  canvas.getContext("2d").drawImage(image, 0, 0, canvas.width, canvas.height);
  return new Promise((done) => canvas.toBlob(done, "image/png"));
}
