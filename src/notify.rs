//! Tells a phone or a chat about alerts. Every service takes one POST request.
//!
//! This program has no TLS of its own, so https addresses go through `curl`,
//! which Windows, macOS and nearly every Linux system include. Secrets reach it
//! through its input, never its command line, where other users could see them.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::alerts::Event;
use crate::util::{self, now_ms};

const TIMEOUT: Duration = Duration::from_secs(20);
/// News this old is no longer worth a notification.
const STALE: u64 = 6 * 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Ntfy,
    Gotify,
    Discord,
    Telegram,
    Webhook,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub service: Service,
    /// The ntfy topic, Gotify server or webhook address. Not needed for Telegram.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub token: Option<String>,
    /// Telegram chat id.
    #[serde(default)]
    pub chat: Option<String>,
    /// Put before the title, to tell several PCs apart.
    #[serde(default)]
    pub name: Option<String>,
}

pub struct Message {
    pub title: String,
    pub text: String,
    pub urgent: bool,
    pub events: Vec<Event>,
}

struct Post {
    url: String,
    headers: Vec<(&'static str, String)>,
    body: Value,
}

impl Target {
    pub fn validate(&self) -> Result<()> {
        let texts = [Some(&self.url), self.token.as_ref(), self.chat.as_ref(), self.name.as_ref()];
        let clean = texts.into_iter().flatten().all(|t| !t.chars().any(char::is_control));
        ensure!(clean, "a [[notify]] entry contains a line break or control character");
        if self.service == Service::Telegram {
            ensure!(self.token.is_some() && self.chat.is_some(), "Telegram notifications need a token and a chat");
            return Ok(());
        }
        let host = self.url.strip_prefix("https://").or_else(|| self.url.strip_prefix("http://"));
        let host = host.with_context(|| format!("the notify address \"{}\" must start with http", self.url))?;
        if self.service == Service::Ntfy {
            let topic = host.trim_end_matches('/').split_once('/').map_or("", |(_, t)| t);
            ensure!(!topic.is_empty(), "the ntfy address needs a topic, such as https://ntfy.sh/a-long-random-name");
        }
        ensure!(self.service != Service::Gotify || self.token.is_some(), "Gotify notifications need a token");
        Ok(())
    }

    /// Service and host; the rest of the address may be secret.
    pub fn label(&self) -> String {
        let host = self.url.split("//").nth(1).and_then(|h| h.split('/').next()).unwrap_or("");
        let host = host.rsplit('@').next().unwrap_or(host);
        match self.service {
            Service::Telegram => "Telegram".into(),
            Service::Discord => "Discord".into(),
            Service::Ntfy => format!("ntfy at {host}"),
            Service::Gotify => format!("Gotify at {host}"),
            Service::Webhook => format!("webhook at {host}"),
        }
    }

    fn post(&self, m: &Message) -> Post {
        let title = self.name.as_ref().map_or_else(|| m.title.clone(), |n| format!("{n}: {}", m.title));
        let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
        let bearer = || self.token.iter().map(|t| ("Authorization", format!("Bearer {t}"))).collect::<Vec<_>>();
        let base = self.url.trim_end_matches('/');
        let (url, headers, body) = match self.service {
            Service::Ntfy => {
                let (server, topic) = base.rsplit_once('/').unwrap_or((base, ""));
                let tag = if m.urgent { "warning" } else { "white_check_mark" };
                let priority = if m.urgent { 4 } else { 3 };
                let body = json!({ "topic": topic, "title": title, "message": cut(&m.text, 1000), "priority": priority, "tags": [tag] });
                (format!("{server}/"), bearer(), body)
            }
            Service::Gotify => (
                format!("{base}/message"),
                vec![("X-Gotify-Key", self.token.clone().unwrap_or_default())],
                json!({ "title": title, "message": m.text, "priority": if m.urgent { 7 } else { 3 } }),
            ),
            Service::Discord => {
                // A sensor name must not be able to ping everyone.
                let text = cut(&format!("**{title}**\n{}", m.text), 1900);
                (self.url.clone(), vec![], json!({ "content": text, "allowed_mentions": { "parse": [] } }))
            }
            Service::Telegram => (
                format!("https://api.telegram.org/bot{}/sendMessage", self.token.as_deref().unwrap_or("")),
                vec![],
                json!({ "chat_id": self.chat, "text": cut(&format!("{title}\n{}", m.text), 4000) }),
            ),
            Service::Webhook => {
                (self.url.clone(), bearer(), json!({ "title": title, "text": m.text, "events": m.events }))
            }
        };
        Post { url, headers, body }
    }

    pub fn send(&self, message: &Message) -> Result<()> {
        let post = self.post(message);
        let body = serde_json::to_string(&post.body)?;
        if post.url.starts_with("https://") {
            return curl(&post, &body);
        }
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).build().into();
        let mut request = agent.post(&post.url).header("Content-Type", "application/json");
        for (k, v) in &post.headers {
            request = request.header(*k, v);
        }
        request.send(body)?;
        Ok(())
    }
}

/// curl's configuration format: values in quotes, with backslash escapes.
fn curl_config(post: &Post, body: &str) -> String {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut out = format!(
        "silent\nshow-error\nfail\ngloboff\nmax-time = {}\nproto = \"=https\"\noutput = \"{nowhere}\"\n",
        TIMEOUT.as_secs()
    );
    out += &format!("url = {}\nheader = \"Content-Type: application/json\"\n", quote(&post.url));
    for (k, v) in &post.headers {
        out += &format!("header = {}\n", quote(&format!("{k}: {v}")));
    }
    out + &format!("data-raw = {}\n", quote(body))
}

fn curl(post: &Post, body: &str) -> Result<()> {
    let config = curl_config(post, body);
    // "-q" keeps the user's own curl settings out of it.
    let done = util::exec("curl", &["-q", "--config", "-"], Some(&config), TIMEOUT + Duration::from_secs(5))
        .context("https notifications need the curl program")?;
    if !done.success {
        bail!("{}", done.stderr.trim());
    }
    Ok(())
}

fn message(events: Vec<Event>) -> Message {
    let urgent = events.iter().any(|e| e.raised);
    let title = match events.as_slice() {
        [e] if e.raised => e.rule.clone(),
        [e] => format!("Over: {}", e.rule),
        many => format!("{} alerts", many.len()),
    };
    let several = events.len() > 1;
    let line = |e: &Event| if several { format!("{}: {}", e.rule, e.describe()) } else { e.describe() };
    let mut lines: Vec<String> = events.iter().take(10).map(line).collect();
    if events.len() > 10 {
        lines.push(format!("and {} more", events.len() - 10));
    }
    Message { title, text: lines.join("\n"), urgent, events }
}

/// One thread per target, so a dead one does not hold up the others.
pub struct Notifier {
    targets: Vec<Target>,
    queues: Vec<Sender<Event>>,
    problems: Arc<Mutex<Vec<Option<String>>>>,
}

impl Notifier {
    pub fn new(targets: &[Target]) -> Self {
        let problems = Arc::new(Mutex::new(vec![None; targets.len()]));
        let start = |(i, t): (usize, &Target)| {
            let (queue, events) = channel();
            let (target, problems) = (t.clone(), problems.clone());
            std::thread::spawn(move || deliver(&target, &events, |p| set(&problems, i, p)));
            queue
        };
        let queues = targets.iter().enumerate().map(start).collect();
        Self { targets: targets.to_vec(), queues, problems }
    }

    pub fn send(&self, event: &Event) {
        for q in &self.queues {
            let _ = q.send(event.clone());
        }
    }

    pub fn labels(&self) -> Vec<String> {
        self.targets.iter().map(Target::label).collect()
    }

    pub fn problems(&self) -> Vec<String> {
        self.problems.lock().unwrap_or_else(|e| e.into_inner()).iter().flatten().cloned().collect()
    }

    /// Send a test message to every target and say how each went.
    pub fn test(&self) -> Vec<(String, Option<String>)> {
        let message = Message {
            title: "Test".into(),
            text: "System Monitor can reach you here.".into(),
            urgent: false,
            events: Vec::new(),
        };
        self.targets.iter().map(|t| (t.label(), t.send(&message).err().map(|e| format!("{e:#}")))).collect()
    }
}

fn set(problems: &Mutex<Vec<Option<String>>>, i: usize, problem: Option<String>) {
    problems.lock().unwrap_or_else(|e| e.into_inner())[i] = problem;
}

/// Send what arrives; keep it and try again while the target cannot be reached.
fn deliver(target: &Target, events: &Receiver<Event>, report: impl Fn(Option<String>)) {
    let mut waiting: Vec<Event> = Vec::new();
    let mut pause = 5;
    loop {
        if waiting.is_empty() {
            let Ok(e) = events.recv() else { return };
            waiting.push(e);
        }
        waiting.extend(events.try_iter());
        match target.send(&message(waiting.clone())) {
            Ok(()) => {
                report(None);
                waiting.clear();
                pause = 5;
            }
            Err(e) => {
                report(Some(format!("Notifications do not reach {}: {e:#}", target.label())));
                std::thread::sleep(Duration::from_secs(pause));
                pause = (pause * 3).min(300);
                let now = now_ms();
                waiting.retain(|e| now.saturating_sub(e.time) < STALE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn target(text: &str) -> Target {
        toml::from_str(text).unwrap()
    }

    fn event() -> Event {
        let mut engine = crate::alerts::Engine::new(vec![crate::alerts::Rule {
            name: "Hot \"CPU\"".into(),
            sensor: "a".into(),
            category: None,
            kind: None,
            op: crate::alerts::Op::Above,
            threshold: 90.0,
            hold_secs: 0,
            enabled: true,
        }]);
        use crate::model::{Category, Kind, Reading};
        engine.evaluate(now_ms(), &[Reading::new("a", "CPU", "Core", Category::Cpu, Kind::Temperature, 97.0)]).remove(0)
    }

    #[test]
    fn each_service_gets_its_own_request() {
        let m = message(vec![event()]);
        let p = target("service='ntfy'\nurl='https://ntfy.sh/topic'\ntoken='tk'\nname='nas'").post(&m);
        assert_eq!((p.url.as_str(), p.body["topic"].as_str()), ("https://ntfy.sh/", Some("topic")));
        assert_eq!(p.body["title"], "nas: Hot \"CPU\"");
        assert_eq!(p.headers, [("Authorization", "Bearer tk".to_string())]);
        let config = curl_config(&p, &p.body.to_string());
        assert!(config.contains(r#"\"title\":\"nas: Hot \\\"CPU\\\"\""#), "{config}");
        let p = target("service='gotify'\nurl='http://box/'\ntoken='k'").post(&m);
        assert_eq!((p.url.as_str(), p.headers[0].1.as_str()), ("http://box/message", "k"));
        let t = target("service='telegram'\ntoken='1:a'\nchat='5'");
        assert_eq!(t.post(&m).url, "https://api.telegram.org/bot1:a/sendMessage");
        assert_eq!(t.label(), "Telegram");
        assert!(target("service='ntfy'\nurl='https://ntfy.sh'").validate().is_err());
        assert!(target("service='webhook'\nurl='ftp://x'").validate().is_err());
        assert!(target("service='webhook'\nurl=\"http://x\\nheader\"").validate().is_err());
    }

    #[test]
    fn delivers_over_http() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("service='webhook'\nurl='http://{}/hook'", server.local_addr().unwrap());
        let notifier = Notifier::new(&[target(&url)]);
        notifier.send(&event());
        let (mut peer, _) = server.accept().unwrap();
        let mut seen = String::new();
        let mut buffer = [0; 4096];
        while !seen.contains("\"events\"") || !seen.ends_with('}') {
            let n = peer.read(&mut buffer).unwrap();
            assert!(n > 0, "{seen}");
            seen += &String::from_utf8_lossy(&buffer[..n]);
        }
        peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").unwrap();
        assert!(seen.starts_with("POST /hook ") && seen.contains("Core is at 97.0"), "{seen}");
    }
}
