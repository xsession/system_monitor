"use strict";

/* The assistant: one chat at the right side of every page. */

const chat = { version: null, running: false, shown: [], settings: null, timer: null };

const PROVIDERS = {
  off: "Off", ollama: "Ollama", server: "LM Studio, llama.cpp or vLLM", claude: "Claude",
};
const USUAL = { ollama: "http://127.0.0.1:11434", server: "http://127.0.0.1:1234" };
const QUESTIONS = [
  "How is this PC doing?", "What makes it slow right now?", "Is anything too hot?", "Does anything look suspicious?",
  "Which drivers need attention?", "Why did it crash?",
];
const STEPS = { asks: ["warning", "?"], runs: ["", "…"], done: ["good", "✓"], failed: ["warning", "!"], refused: ["", "–"] };

// ---------------------------------------------------------------- text

/** `code` and **bold** inside a line. */
function inline(text) {
  return text.split(/(`[^`]+`|\*\*[^*]+\*\*)/).filter(Boolean).map((part) => {
    if (part.length > 2 && part.startsWith("`")) return el("code", {}, part.slice(1, -1));
    if (part.length > 4 && part.startsWith("**")) return el("b", {}, part.slice(2, -2));
    return part;
  });
}

/** The little Markdown that models write. Everything else stays plain text. */
function prose(text) {
  const out = el("div", { class: "prose" });
  const lines = text.split("\n");
  const row = (line) => line.trim().replace(/^\||\|$/g, "").split("|").map((c) => c.trim());
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/^\s*```/.test(line)) {
      const code = [];
      while (++i < lines.length && !/^\s*```/.test(lines[i])) code.push(lines[i]);
      const whole = code.join("\n");
      out.append(el("div", { class: "block" }, el("pre", {}, whole), copyButton(whole)));
    } else if (line.includes("|") && /^[\s|:-]*-[\s|:-]*$/.test(lines[i + 1] ?? "") && lines[i + 1].includes("|")) {
      const table = el("table", {}, el("tr", {}, ...row(line).map((c) => el("th", {}, ...inline(c)))));
      for (i += 2; i < lines.length && lines[i].includes("|"); i++) {
        table.append(el("tr", {}, ...row(lines[i]).map((c) => el("td", {}, ...inline(c)))));
      }
      i--;
      out.append(el("div", { class: "wide" }, table));
    } else if (/^\s*([-*•]|\d+[.)])\s+/.test(line)) {
      const [, mark, rest] = /^\s*([-*•]|\d+[.)])\s+(.*)$/.exec(line);
      out.append(el("div", { class: "item" }, el("span", {}, /\d/.test(mark) ? mark : "•"), el("div", {}, ...inline(rest))));
    } else if (/^#{1,6}\s/.test(line)) {
      out.append(el("p", {}, el("b", {}, ...inline(line.replace(/^#+\s+/, "")))));
    } else if (line.trim()) {
      out.append(el("p", {}, ...inline(line)));
    }
  }
  return out;
}

function copyButton(text) {
  return el("button", {
    title: "Copy", onclick: act(async (e) => {
      const button = e.currentTarget;
      await navigator.clipboard.writeText(text);
      button.textContent = "Copied";
      setTimeout(() => { button.textContent = "Copy"; }, 1500);
    }),
  }, "Copy");
}

const brief = (args) => Object.entries(args ?? {}).map(([k, v]) => `${k.replaceAll("_", " ")}: ${Array.isArray(v) ? v.join(", ") : v}`).join(" · ");

function entryNode(e, at) {
  switch (e.type) {
    case "user": return el("div", { class: "said" }, e.text);
    case "text": return prose(e.text);
    case "note": return el("p", { class: "muted" }, e.text);
    case "problem": return el("div", { class: "finding critical" }, e.text);
    case "thought": return el("details", { class: "step" },
      el("summary", {}, e.seconds === null ? "Thinking …" : `Thought for ${Math.max(1, Math.round(e.seconds))} s`),
      el("pre", {}, e.text));
  }
  const [level, icon] = STEPS[e.state];
  const title = [el("span", { class: `status ${level}`, "data-icon": icon }, e.title), " ", el("span", { class: "muted" }, brief(e.arguments))];
  if (e.state === "asks") {
    const answer = (yes) => act(async () => { await api("/api/ai/allow", "POST", { step: at, yes }); await refresh(); });
    return el("div", { class: "finding warning" }, ...title,
      el("div", { class: "bar" }, el("button", { class: "primary", onclick: answer(true) }, "Allow"), el("button", { onclick: answer(false) }, "No")));
  }
  const inside = el("pre", {}, "…");
  let loaded = false;
  return el("details", {
    class: "step", ontoggle: act(async (event) => {
      if (!event.target.open || loaded || e.state === "runs") return;
      loaded = true;
      const { result } = await api(`/api/ai/steps/${at}`);
      let text = result;
      try { text = JSON.stringify(JSON.parse(result), null, 2); } catch { /* plain text */ }
      inside.textContent = text;
    }),
  }, el("summary", {}, ...title), inside);
}

// ---------------------------------------------------------------- chat

function drawChat(entries) {
  const log = $("chat-log");
  const atEnd = log.scrollHeight - log.scrollTop - log.clientHeight < 40;
  if (!entries.length) {
    chat.shown = [];
    log.replaceChildren(el("p", { class: "muted" }, "Ask about this PC. The assistant looks at the sensors, programs, drivers, network and history. It asks you before it starts a test or changes an alert."),
      el("div", { class: "questions" }, ...QUESTIONS.map((q) => el("button", { onclick: act(() => ask(q)) }, q))));
    return;
  }
  if (!chat.shown.length) log.replaceChildren();
  // Only what changed is drawn again, so that opened steps and selected text stay.
  entries.forEach((e, at) => {
    const key = JSON.stringify(e);
    const old = chat.shown[at];
    if (old?.key === key) return;
    const node = entryNode(e, at);
    if (old) {
      if (old.node.open) node.open = true;
      old.node.replaceWith(node);
    } else {
      log.append(node);
    }
    chat.shown[at] = { key, node };
  });
  for (const gone of chat.shown.splice(entries.length)) gone.node.remove();
  if (atEnd) log.scrollTop = log.scrollHeight;
}

async function refresh() {
  const c = await api(`/api/ai${chat.version === null ? "" : `?known=${chat.version}`}`);
  chat.version = c.version;
  if (!c.entries) return;
  chat.running = c.running;
  $("chat-send").textContent = c.running ? "Stop" : "Send";
  $("chat-send").classList.toggle("primary", !c.running);
  drawChat(c.entries);
}

/** Look for news while the panel is open, often while the model works. */
async function follow() {
  clearTimeout(chat.timer);
  if ($("chat").hidden) return;
  try { if (!document.hidden) await refresh(); } catch { /* the status bar shows a lost connection */ }
  clearTimeout(chat.timer);
  chat.timer = setTimeout(follow, chat.running ? 400 : 3000);
}

async function ask(text) {
  if (chat.settings.provider === "off") return showSettings(true);
  await api("/api/ai/send", "POST", { text });
  $("chat-text").value = "";
  await follow();
  $("chat-log").scrollTop = $("chat-log").scrollHeight;
}

async function toggleChat(open = $("chat").hidden) {
  $("chat").hidden = !open;
  $("ai").setAttribute("aria-pressed", String(open));
  store.set("chat", open);
  dispatchEvent(new Event("resize"));
  if (!open) return;
  chat.settings ??= await api("/api/ai/settings");
  showSettings(chat.settings.provider === "off");
  await follow();
  if (chat.settings.provider !== "off") $("chat-text").focus();
}

// ---------------------------------------------------------------- settings

function showSettings(on) {
  $("chat-settings").hidden = !on;
  $("chat-log").hidden = $("chat-form").hidden = on;
  $("chat-setup").setAttribute("aria-pressed", String(on));
  const s = chat.settings;
  $("chat-model").textContent = s.provider === "off" ? "no model" : s.provider === "claude" ? s.claude_model : s.model || "default model";
  if (on) fillSettings(s);
}

const ai = $("chat-settings");

function fillSettings(s) {
  ai.elements.provider.replaceChildren(...Object.entries(PROVIDERS)
    .filter(([k]) => k !== "claude" || s.claude_possible).map(([k, v]) => el("option", { value: k }, v)));
  for (const k of ["provider", "url", "model", "claude_model", "effort", "context", "instructions"]) ai.elements[k].value = s[k];
  for (const k of ["key", "claude_key"]) {
    ai.elements[k].value = "";
    ai.elements[k].placeholder = s[`${k}_saved`] ? "saved – type to replace" : "none";
  }
  suggest(ai.dataset.provider = s.provider, s.claude_models);
  settingsHints();
}

function suggest(provider, models) {
  if (provider === "claude") $("claude-models").replaceChildren(...models.map((m) => el("option", { value: m })));
  else $("local-models").replaceChildren(...models.map((m) => el("option", { value: m })));
}

/** Whether an address belongs to this PC; the monitor may run on another one. */
function isHere(url) {
  try { return ["127.0.0.1", "localhost", "[::1]"].includes(new URL(url).hostname); } catch { return false; }
}

function settingsHints() {
  const provider = ai.elements.provider.value;
  const local = provider === "ollama" || provider === "server";
  for (const e of ai.querySelectorAll("[data-for]")) e.hidden = !e.dataset.for.split(" ").includes(provider);
  ai.elements.url.placeholder = USUAL[provider] ?? "";
  const here = isHere(ai.elements.url.value || USUAL[provider]);
  $("chat-where").textContent = provider === "off" ? "Choose a model to use the assistant."
    : local && here ? "Everything stays on the PC that runs the monitor."
      : `Your questions and what the tools find go to ${local ? "that server, unencrypted" : "Anthropic, and your API account pays for them"}: sensor values, names of hardware and programs, and the addresses they are connected to.`;
}

function chosen() {
  const f = ai.elements;
  const body = {};
  for (const k of ["provider", "url", "model", "claude_model", "effort", "instructions"]) body[k] = f[k].value;
  body.context = Number(f.context.value) || 32768;
  for (const k of ["key", "claude_key"]) if (f[k].value) body[k] = f[k].value;
  return body;
}

const tell = (...what) => $("chat-tested").replaceChildren(...what);

async function saveSettings(extra = {}) {
  chat.settings = await api("/api/ai/settings", "PUT", { ...chosen(), ...extra });
  showSettings(true);
}

ai.elements.provider.addEventListener("change", () => {
  // The address belongs to the provider that was chosen before.
  if (ai.elements.provider.value !== chat.settings.provider) ai.elements.url.value = ai.elements.model.value = "";
  $("local-models").replaceChildren();
  tell();
  settingsHints();
});
ai.elements.url.addEventListener("input", settingsHints);

$("ai-find").addEventListener("click", act(async () => {
  tell("Looking …");
  const found = await api("/api/ai/servers");
  if (!found.length) return tell("No model server answers at a usual port. Start Ollama, or the server in LM Studio, and look again.");
  tell(...found.flatMap((s) => s.models.slice(0, 12).map((m) => el("button", {
    type: "button", onclick: () => {
      ai.elements.provider.value = s.provider;
      ai.elements.url.value = s.url;
      ai.elements.model.value = m;
      suggest(s.provider, s.models);
      tell();
      settingsHints();
    },
  }, `${s.name}: ${m}`))));
}));

$("ai-models").addEventListener("click", act(async () => {
  tell("Asking the server …");
  try {
    const models = await api("/api/ai/models", "POST", chosen());
    suggest(ai.elements.provider.value, models);
    tell(models.length ? `The server has: ${models.join(", ")}` : "The server has no model.");
  } catch (e) { tell(el("span", { class: "status critical", "data-icon": "✕" }, e.message)); }
}));

$("ai-forget").addEventListener("click", act(async () => {
  await saveSettings({ key: "", claude_key: "" });
  tell("The saved keys are deleted.");
}));

ai.addEventListener("submit", act(async () => {
  const button = $("ai-save");
  button.disabled = true;
  try {
    await saveSettings();
    if (chat.settings.provider === "off") return tell("Saved. The assistant is off.");
    tell("Saved. Testing whether the model uses tools; a local model may have to load first …");
    const t = await api("/api/ai/test", "POST");
    tell(t.uses_tools ? el("span", { class: "status good", "data-icon": "✓" }, `It works (${Math.round(t.seconds)} s).`)
      : el("span", { class: "status warning", "data-icon": "!" }, "The model answers but does not use tools, so it cannot look at the PC. Choose a model made for tool use."));
  } catch (e) {
    tell(el("span", { class: "status critical", "data-icon": "✕" }, e.message));
  } finally { button.disabled = false; }
}));

// ---------------------------------------------------------------- controls

$("ai").addEventListener("click", act(() => toggleChat()));
$("chat-close").addEventListener("click", act(() => toggleChat(false)));
$("chat-setup").addEventListener("click", act(() => { tell(); showSettings($("chat-settings").hidden); }));
$("chat-new").addEventListener("click", act(async () => { await api("/api/ai", "DELETE"); showSettings(false); await follow(); }));
$("chat-form").addEventListener("submit", act(async () => {
  if (chat.running) { await api("/api/ai/stop", "POST"); return follow(); }
  const text = $("chat-text").value.trim();
  if (text) await ask(text);
}));
$("chat-text").addEventListener("keydown", (e) => {
  if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
  e.preventDefault();
  if (!chat.running) $("chat-form").requestSubmit();
});
addEventListener("keydown", (e) => {
  if (e.altKey && !e.ctrlKey && !e.metaKey && e.code === "KeyA") { e.preventDefault(); $("ai").click(); }
});
if (store.get("chat", false) && innerWidth > 860) toggleChat(true).catch(fail);
