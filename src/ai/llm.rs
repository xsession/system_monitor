//! The model behind the assistant: its settings, and the local servers
//! (Ollama, and those that speak the OpenAI protocol).

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::tools::{self, Tool};

pub const CLAUDE_MODELS: [&str; 4] = ["claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5", "claude-fable-5-2"];
/// Careful: JSON and names take more tokens than prose.
const CHARS_PER_TOKEN: usize = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Off,
    Ollama,
    /// LM Studio, llama.cpp, vLLM: anything that speaks the OpenAI protocol.
    Server,
    Claude,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub provider: Provider,
    /// Address of the local server; empty means the usual one.
    pub url: String,
    pub model: String,
    /// Key of the local server, if it wants one.
    pub key: String,
    pub claude_model: String,
    pub claude_key: String,
    pub effort: String,
    /// Tokens a local model can hold.
    pub context: u64,
    /// What the user wants the assistant to know or do.
    pub instructions: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: Provider::Off,
            url: String::new(),
            model: String::new(),
            key: String::new(),
            claude_model: CLAUDE_MODELS[0].into(),
            claude_key: String::new(),
            effort: "medium".into(),
            context: 32_768,
            instructions: String::new(),
        }
    }
}

/// Settings as the page sends them. A key that is absent stays as it is.
#[derive(Deserialize)]
pub struct Change {
    pub provider: Provider,
    #[serde(default)]
    url: String,
    #[serde(default)]
    model: String,
    key: Option<String>,
    claude_model: Option<String>,
    claude_key: Option<String>,
    effort: Option<String>,
    context: Option<u64>,
    #[serde(default)]
    instructions: String,
}

impl Change {
    /// To ask a server for its models before one is chosen.
    pub fn with_some_model(mut self) -> Self {
        self.model = "?".into();
        self
    }
}

impl Settings {
    pub fn load(folder: &Path) -> Result<Self> {
        let file = folder.join("ai.json");
        match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).with_context(|| format!("could not read {}", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("could not read {}", file.display())),
        }
    }

    /// Only the user may read the file, because it can hold keys.
    pub fn save(&self, folder: &Path) -> Result<()> {
        std::fs::create_dir_all(folder)?;
        let part = folder.join("ai.json.part");
        let _ = std::fs::remove_file(&part);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        std::io::Write::write_all(&mut options.open(&part)?, &serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&part, folder.join("ai.json"))?;
        Ok(())
    }

    /// For the page: everything but the keys.
    pub fn view(&self) -> Value {
        let mut v = json!(self);
        for key in ["key", "claude_key"] {
            v[format!("{key}_saved")] = json!(v[key] != "");
            v.as_object_mut().map(|o| o.remove(key));
        }
        v["address"] = json!(self.address());
        v["stays_here"] = json!(self.stays_here());
        v["claude_possible"] = json!(cfg!(all(feature = "claude", not(target_os = "android"))));
        v["claude_models"] = json!(CLAUDE_MODELS);
        v
    }

    pub fn changed(&self, c: Change) -> Result<Self> {
        let mut new = Self {
            provider: c.provider,
            url: c.url.trim().trim_end_matches('/').trim_end_matches("/v1").to_string(),
            model: c.model.trim().to_string(),
            claude_model: c.claude_model.unwrap_or_else(|| self.claude_model.clone()).trim().to_string(),
            effort: c.effort.unwrap_or_else(|| self.effort.clone()),
            context: c.context.unwrap_or(self.context),
            instructions: c.instructions.trim().to_string(),
            ..self.clone()
        };
        // A key goes only to the server it was given for.
        if new.address() != self.address() && new.provider != Provider::Claude && new.provider != Provider::Off {
            new.key.clear();
        }
        if let Some(k) = c.key {
            new.key = k.trim().to_string();
        }
        if let Some(k) = c.claude_key {
            new.claude_key = k.trim().to_string();
        }
        ensure!(
            new.url.is_empty() || new.url.starts_with("http://"),
            "the address must start with http://, such as http://127.0.0.1:1234"
        );
        ensure!((4096..=2_000_000).contains(&new.context), "the context must be 4096 to 2000000 tokens");
        ensure!(["low", "medium", "high"].contains(&new.effort.as_str()), "effort must be low, medium or high");
        ensure!(new.instructions.chars().count() <= 4000, "the instructions are too long (at most 4000 characters)");
        match new.provider {
            Provider::Claude => ensure!(!new.claude_model.is_empty(), "choose a model"),
            Provider::Ollama => ensure!(!new.model.is_empty(), "choose a model"),
            _ => {}
        }
        Ok(new)
    }

    pub fn address(&self) -> String {
        match self.provider {
            _ if !self.url.is_empty() => self.url.clone(),
            Provider::Ollama => "http://127.0.0.1:11434".into(),
            _ => "http://127.0.0.1:1234".into(),
        }
    }

    /// Whether what is said stays on this PC.
    fn stays_here(&self) -> bool {
        let address = self.address();
        let rest = address.trim_start_matches("http://");
        // `user@host` would hide the real host.
        let host = rest.split('/').next().unwrap_or("").rsplit('@').next().unwrap_or("");
        let name = if host.starts_with('[') { host.split(']').next() } else { host.split(':').next() };
        self.provider != Provider::Claude && matches!(name, Some("127.0.0.1" | "localhost" | "[::1"))
    }

    pub fn model_name(&self) -> &str {
        if self.provider == Provider::Claude { &self.claude_model } else { &self.model }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// Null if the model wrote no valid JSON.
    pub arguments: Value,
}

/// What a tool gave: the text, and whether it failed.
pub type Answer = (String, bool);

#[derive(Debug, Default)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<Call>,
    /// It reached the longest length before it was done.
    pub cut: bool,
    /// Something the user should know.
    pub note: Option<String>,
}

/// While a reply arrives.
#[derive(Debug)]
pub enum Piece {
    /// The whole text so far.
    Text(String),
    Thought(String),
}

/// One conversation with one model. It keeps the messages itself, as each provider wants them.
pub trait Talk: Send {
    fn user(&mut self, text: &str);
    /// The answers to all calls of the last reply, in their order.
    fn answers(&mut self, answers: Vec<(Call, Answer)>);
    fn ask(&mut self, tools: &[&Tool], stop: &Arc<AtomicBool>, tell: &mut dyn FnMut(Piece)) -> Result<Reply>;
}

pub fn talk(settings: &Settings, system: String) -> Result<Box<dyn Talk>> {
    match settings.provider {
        Provider::Off => bail!("no model is set up"),
        #[cfg(all(feature = "claude", not(target_os = "android")))]
        Provider::Claude => Ok(Box::new(super::claude::Claude::new(settings, system)?)),
        #[cfg(not(all(feature = "claude", not(target_os = "android"))))]
        Provider::Claude => bail!("this build cannot use Claude; choose a local model"),
        _ => Ok(Box::new(Local::new(settings, system))),
    }
}

fn agent(seconds: u64) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .max_redirects(0)
        .proxy(None)
        .http_status_as_error(false);
    config.build().into()
}

fn get(url: &str, key: &str, seconds: u64) -> Result<Value> {
    let mut request = agent(seconds).get(url);
    if !key.is_empty() {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let mut response = request.call()?;
    ensure!(response.status().is_success(), "it answered {}", response.status());
    Ok(response.body_mut().read_json()?)
}

fn names(list: &Value, key: &str) -> Vec<String> {
    let all = list.as_array().into_iter().flatten();
    all.filter_map(|m| m[key].as_str()).filter(|m| !m.contains("embed")).map(String::from).collect()
}

pub fn models(s: &Settings) -> Result<Vec<String>> {
    let address = s.address();
    let list = match s.provider {
        Provider::Claude | Provider::Off => return Ok(CLAUDE_MODELS.map(String::from).to_vec()),
        Provider::Ollama => get(&format!("{address}/api/tags"), &s.key, 5).map(|v| names(&v["models"], "name")),
        Provider::Server => get(&format!("{address}/v1/models"), &s.key, 5).map(|v| names(&v["data"], "id")),
    };
    list.with_context(|| format!("no model server answers at {address}"))
}

/// Model servers that run on this PC at their usual ports.
pub fn find() -> Vec<Value> {
    let usual = [
        ("Ollama", Provider::Ollama, 11434),
        ("LM Studio", Provider::Server, 1234),
        ("llama.cpp", Provider::Server, 8080),
        ("vLLM", Provider::Server, 8000),
    ];
    std::thread::scope(|scope| {
        let look = usual.map(|(name, provider, port)| {
            scope.spawn(move || {
                let s = Settings { provider, url: format!("http://127.0.0.1:{port}"), ..Default::default() };
                let models = models(&s).ok().filter(|m| !m.is_empty())?;
                Some(json!({ "name": name, "provider": provider, "url": s.url, "models": models }))
            })
        });
        look.into_iter().filter_map(|t| t.join().ok().flatten()).collect()
    })
}

struct Local {
    ollama: bool,
    url: String,
    key: String,
    model: String,
    context: usize,
    system: String,
    messages: Vec<Value>,
}

impl Local {
    fn new(s: &Settings, system: String) -> Self {
        Self {
            ollama: s.provider == Provider::Ollama,
            url: s.address(),
            key: s.key.clone(),
            model: s.model.clone(),
            context: s.context as usize,
            system,
            messages: Vec::new(),
        }
    }

    /// Forget old tool results, then the oldest questions, until the rest fits.
    fn fit(&mut self, fixed: usize) {
        const GONE: &str = "(removed to save space; call the tool again if you need it)";
        // A quarter stays free for the answer.
        let room = (self.context * CHARS_PER_TOKEN * 3 / 4).saturating_sub(fixed);
        let size = |m: &[Value]| m.iter().map(|m| m.to_string().len()).sum::<usize>();
        let is = |m: &Value, role: &str| m["role"] == role;
        let last = self.messages.iter().rposition(|m| is(m, "assistant")).unwrap_or(0);
        for i in 0..last {
            if size(&self.messages) <= room {
                return;
            }
            if is(&self.messages[i], "tool") {
                self.messages[i]["content"] = json!(GONE);
            }
        }
        while size(&self.messages) > room {
            let Some(next) = self.messages.iter().skip(1).position(|m| is(m, "user")) else { return };
            self.messages.drain(..=next);
        }
    }

    fn body(&self, tools: &[Value]) -> Value {
        let mut messages = vec![json!({ "role": "system", "content": self.system })];
        messages.extend(self.messages.iter().cloned());
        let mut body = json!({ "model": self.model, "messages": messages, "stream": true });
        if !tools.is_empty() {
            body["tools"] = json!(tools);
        }
        let most = (self.context / 4).min(8192);
        if self.ollama {
            body["options"] = json!({ "num_ctx": self.context, "num_predict": most, "temperature": 0.3 });
        } else {
            body["max_tokens"] = json!(most);
            body["temperature"] = json!(0.3);
        }
        body
    }
}

/// Collects a reply from its parts.
#[derive(Default)]
struct Collected {
    raw: String,
    thought: String,
    /// Calls by their number in the reply: id, name, arguments as text.
    calls: Vec<(String, String, String)>,
    cut: bool,
    ended: bool,
}

impl Collected {
    /// Take one line of the stream; the text or thought changed if Some.
    fn line(&mut self, line: &str) -> Result<Option<Piece>> {
        // Server-sent events carry `data: `; Ollama sends bare JSON.
        let data = line.strip_prefix("data:").unwrap_or(line).trim();
        if data == "[DONE]" {
            self.ended = true;
            return Ok(None);
        }
        if !data.starts_with('{') {
            return Ok(None);
        }
        let v: Value = serde_json::from_str(data).context("the model server sent something unreadable")?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            bail!("{}", e["message"].as_str().or(e.as_str()).unwrap_or("the model server reported an error"));
        }
        let choice = &v["choices"][0];
        let part = if choice.is_object() { &choice["delta"] } else { &v["message"] };
        let reason = choice["finish_reason"].as_str().or(v["done_reason"].as_str());
        self.cut |= reason == Some("length");
        self.ended |= reason.is_some() || v["done"] == true;
        for call in part["tool_calls"].as_array().into_iter().flatten() {
            let f = &call["function"];
            let at = call["index"].as_u64().map_or(self.calls.len(), |i| i as usize).min(self.calls.len());
            // Ollama sends whole calls, all with the number 0 or none.
            let at = if f["arguments"].is_object() { self.calls.len() } else { at };
            if at == self.calls.len() {
                self.calls.push(Default::default());
            }
            let known = &mut self.calls[at];
            if let Some(id) = call["id"].as_str().filter(|i| !i.is_empty()) {
                known.0 = id.into();
            }
            known.1 += f["name"].as_str().unwrap_or("");
            match &f["arguments"] {
                Value::String(s) => known.2 += s,
                Value::Object(o) => known.2 = json!(o).to_string(),
                _ => {}
            }
        }
        let thought = ["reasoning_content", "reasoning", "thinking"].iter().find_map(|k| part[k].as_str());
        if let Some(t) = thought.filter(|t| !t.is_empty()) {
            self.thought += t;
            return Ok(Some(Piece::Thought(self.thought.clone())));
        }
        if let Some(t) = part["content"].as_str().filter(|t| !t.is_empty()) {
            self.raw += t;
            let (thought, text) = split_thought(&self.raw);
            return Ok(Some(if text.is_empty() && !thought.is_empty() {
                Piece::Thought(thought)
            } else {
                Piece::Text(text)
            }));
        }
        Ok(None)
    }

    fn reply(self) -> Reply {
        let mut text = split_thought(&self.raw).1;
        let mut calls: Vec<(String, String, String)> = self.calls;
        if calls.is_empty() {
            let (rest, found) = calls_in_text(&text);
            text = rest;
            calls = found.into_iter().map(|(name, args)| (String::new(), name, args)).collect();
        }
        let whole = |(i, (id, name, args)): (usize, (String, String, String))| Call {
            id: if id.is_empty() { format!("call_{}_{i}", crate::util::now_ms()) } else { id },
            name,
            arguments: if args.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&args).unwrap_or(Value::Null)
            },
        };
        // A call that was cut off must not run.
        let calls = if self.cut { Vec::new() } else { calls.into_iter().enumerate().map(whole).collect() };
        Reply { text: text.trim().to_string(), calls, cut: self.cut, note: None }
    }
}

/// Some models write their thoughts into the text: (thoughts, the rest).
fn split_thought(raw: &str) -> (String, String) {
    let start = raw.trim_start();
    let Some(inside) = start.strip_prefix("<think>") else {
        // The opening tag may have been part of the prompt.
        return match raw.split_once("</think>") {
            Some((t, rest)) => (t.trim().into(), rest.trim_start().into()),
            None if !start.is_empty() && "<think>".starts_with(start) => Default::default(),
            None => (String::new(), raw.into()),
        };
    };
    match inside.split_once("</think>") {
        Some((t, rest)) => (t.trim().into(), rest.trim_start().into()),
        None => (inside.trim().into(), String::new()),
    }
}

/// Small models sometimes write a call into the text instead of making it.
fn calls_in_text(text: &str) -> (String, Vec<(String, String)>) {
    let call = |s: &str| {
        let s = s.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
        let v: Value = serde_json::from_str(s).ok()?;
        let name = tools::find(v["name"].as_str()?)?.name;
        let args = v.get("arguments").or(v.get("parameters")).cloned().unwrap_or_else(|| json!({}));
        Some((name.to_string(), args.as_str().map_or_else(|| args.to_string(), String::from)))
    };
    if let Some(one) = call(text) {
        return (String::new(), vec![one]);
    }
    let (mut rest, mut found) = (String::new(), Vec::new());
    let mut left = text;
    while let Some((before, after)) = left.split_once("<tool_call>") {
        rest += before;
        let (inside, after) = after.split_once("</tool_call>").unwrap_or((after, ""));
        found.extend(call(inside));
        left = after;
    }
    (rest + left, found)
}

impl Talk for Local {
    fn user(&mut self, text: &str) {
        // Some chat templates refuse two questions in a row.
        if let Some(last) = self.messages.last_mut().filter(|m| m["role"] == "user") {
            last["content"] = json!(format!("{}\n\n{text}", last["content"].as_str().unwrap_or("")));
            return;
        }
        self.messages.push(json!({ "role": "user", "content": text }));
    }

    fn answers(&mut self, answers: Vec<(Call, Answer)>) {
        for (call, (text, _)) in answers {
            self.messages.push(if self.ollama {
                json!({ "role": "tool", "tool_name": call.name, "content": text })
            } else {
                json!({ "role": "tool", "tool_call_id": call.id, "content": text })
            });
        }
    }

    fn ask(&mut self, tools: &[&Tool], stop: &Arc<AtomicBool>, tell: &mut dyn FnMut(Piece)) -> Result<Reply> {
        let tools: Vec<Value> = tools
            .iter()
            .map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema() } }))
            .collect();
        self.fit(self.system.len() + json!(tools).to_string().len());
        let url = format!("{}{}", self.url, if self.ollama { "/api/chat" } else { "/v1/chat/completions" });
        let (body, key) = (self.body(&tools), self.key.clone());
        // Reading can wait for minutes, so a thread does it and this one looks for the stop.
        let (send, lines) = mpsc::channel::<Result<String>>();
        std::thread::spawn(move || {
            if let Err(e) = read_lines(&url, &key, &body, &send) {
                let _ = send.send(Err(e));
            }
        });
        let mut got = Collected::default();
        while !stop.load(Relaxed) {
            match lines.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => {
                    if let Some(p) = got.line(&line?)? {
                        tell(p);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    ensure!(got.ended, "the model server stopped in the middle of the answer");
                    break;
                }
            }
        }
        let reply = got.reply();
        if stop.load(Relaxed) {
            return Ok(reply);
        }
        if !reply.text.is_empty() || !reply.calls.is_empty() {
            let mut m = json!({ "role": "assistant", "content": reply.text });
            if !reply.calls.is_empty() {
                let made = |c: &Call| {
                    let args = c.arguments.as_object().cloned().unwrap_or_else(Map::new);
                    // Ollama wants the arguments as an object, the others as text.
                    let args = if self.ollama { json!(args) } else { json!(json!(args).to_string()) };
                    json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": args } })
                };
                m["tool_calls"] = reply.calls.iter().map(made).collect();
            }
            self.messages.push(m);
        }
        Ok(reply)
    }
}

fn read_lines(url: &str, key: &str, body: &Value, send: &mpsc::Sender<Result<String>>) -> Result<()> {
    let mut request = agent(1800).post(url);
    if !key.is_empty() {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let mut response = request.send_json(body).with_context(|| format!("no model server answers at {url}"))?;
    if !response.status().is_success() {
        let mut said = String::new();
        let _ = response.body_mut().as_reader().take(4000).read_to_string(&mut said);
        let v: Value = serde_json::from_str(&said).unwrap_or_default();
        let e = &v["error"];
        let said = e["message"].as_str().or(e.as_str()).unwrap_or(said.trim());
        bail!("the model server answered {}: {said}", response.status());
    }
    for line in BufReader::new(response.body_mut().as_reader()).lines() {
        // Nobody listens any more: closing the connection stops the model.
        if send.send(Ok(line?)).is_err() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(v: Value) -> Change {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn keys_stay_private_and_with_their_server() {
        let first = Settings::default()
            .changed(change(json!({ "provider": "server", "url": "http://127.0.0.1:1234/v1/", "key": "secret", "claude_key": "other" })))
            .unwrap();
        assert_eq!(first.url, "http://127.0.0.1:1234");
        let seen = first.view();
        assert!(!seen.to_string().contains("secret") && !seen.to_string().contains("other"), "{seen}");
        assert_eq!(
            (&seen["key_saved"], &seen["claude_key_saved"], &seen["stays_here"]),
            (&json!(true), &json!(true), &json!(true))
        );
        let same = first
            .changed(change(json!({ "provider": "server", "url": "http://127.0.0.1:1234", "model": "m" })))
            .unwrap();
        assert_eq!(same.key, "secret");
        let moved = same.changed(change(json!({ "provider": "server", "url": "http://10.0.0.9:1234" }))).unwrap();
        assert_eq!((moved.key.as_str(), moved.claude_key.as_str()), ("", "other"));
        assert_eq!(moved.view()["stays_here"], false);
        for hidden in ["http://127.0.0.1@evil.example", "http://localhost.evil.example", "http://[::2]:1"] {
            assert!(
                !Settings { url: hidden.into(), provider: Provider::Server, ..Default::default() }.stays_here(),
                "{hidden}"
            );
        }
        assert!(first.changed(change(json!({ "provider": "server", "url": "https://x" }))).is_err());
    }

    #[test]
    fn settings_file_is_for_the_user_only() {
        let dir = std::env::temp_dir().join(format!("system-monitor-ai-{}", std::process::id()));
        assert_eq!(Settings::load(&dir).unwrap(), Settings::default());
        let s = Settings { claude_key: "k".into(), ..Default::default() };
        s.save(&dir).unwrap();
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir).unwrap(), s);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join("ai.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn thoughts_and_calls_are_found_in_text() {
        assert_eq!(split_thought("<think>hm"), ("hm".into(), "".into()));
        assert_eq!(split_thought("<thi"), Default::default());
        assert_eq!(split_thought("<think>hm</think>\n\nYes"), ("hm".into(), "Yes".into()));
        assert_eq!(split_thought("a < b"), ("".into(), "a < b".into()));
        let (rest, calls) =
            calls_in_text("Let me see. <tool_call>{\"name\": \"overview\", \"arguments\": {}}</tool_call>");
        assert_eq!((rest.as_str(), calls), ("Let me see. ", vec![("overview".to_string(), "{}".to_string())]));
        assert_eq!(calls_in_text("```json\n{\"name\":\"health\"}\n```").1.len(), 1);
        assert_eq!(calls_in_text("{\"name\":\"format_disk\"}").1.len(), 0);
    }

    #[test]
    fn streams_of_both_kinds_are_read() {
        let mut open = Collected::default();
        for line in [
            r#"data: {"choices":[{"delta":{"reasoning_content":"hm"}}]}"#,
            "",
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"history","arguments":"{\"min"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"utes\":5}"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            "data: [DONE]",
        ] {
            open.line(line).unwrap();
        }
        assert!(open.ended);
        assert_eq!(
            open.reply().calls,
            [Call { id: "a".into(), name: "history".into(), arguments: json!({ "minutes": 5 }) }]
        );
        let mut ollama = Collected::default();
        ollama.line(r#"{"message":{"tool_calls":[{"function":{"name":"health","arguments":{}}},{"function":{"name":"alerts","arguments":{}}}]},"done":false}"#).unwrap();
        ollama.line(r#"{"message":{"content":""},"done":true,"done_reason":"stop"}"#).unwrap();
        assert_eq!(ollama.reply().calls.len(), 2);
        assert!(
            Collected::default()
                .line(r#"data: {"error":{"message":"too long"}}"#)
                .unwrap_err()
                .to_string()
                .contains("too long")
        );
    }

    #[test]
    fn a_full_context_loses_the_oldest_first() {
        let mut l = Local::new(&Settings { context: 4096, ..Default::default() }, String::new());
        for i in 0..4 {
            l.messages.push(json!({ "role": "user", "content": format!("question {i}") }));
            l.messages.push(json!({ "role": "assistant", "content": "", "tool_calls": [] }));
            l.messages.push(json!({ "role": "tool", "content": "x".repeat(4000) }));
        }
        l.fit(0);
        let left = json!(l.messages).to_string();
        assert!(
            left.len() < 9300 && left.contains("question 3") && left.contains("removed to save space"),
            "{}",
            left.len()
        );
        assert!(l.messages.last().unwrap()["content"].as_str().unwrap().len() == 4000);
        l.fit(5000);
        assert_eq!(l.messages[0]["role"], "user");
        assert!(!json!(l.messages).to_string().contains("question 0"));
    }
}
