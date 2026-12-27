//! Sends chosen sensors to an MQTT broker, announced so that Home Assistant
//! finds them by itself. It only sends; nothing can be controlled through it.
//!
//! This speaks the small part of MQTT 3.1.1 that takes: connect, publish
//! without acknowledgement, one subscription, and pings.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::hub::Hub;
use crate::model::{Category, Kind, Reading};
use crate::util::glob;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Broker {
    pub host: String,
    #[serde(default = "port")]
    pub port: u16,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    /// Seconds between two messages.
    #[serde(default = "half_minute")]
    pub seconds: u64,
    /// Sensor ids to send; `*` matches anything.
    #[serde(default = "usual")]
    pub sensors: Vec<String>,
    /// What this PC is called in Home Assistant.
    #[serde(default)]
    pub name: Option<String>,
    /// Home Assistant's discovery prefix.
    #[serde(default = "prefix")]
    pub prefix: String,
}

fn port() -> u16 {
    1883
}
fn half_minute() -> u64 {
    30
}
fn prefix() -> String {
    "homeassistant".into()
}

/// A handful that says how the PC is doing. All of them would flood Home Assistant.
fn usual() -> Vec<String> {
    let list = [
        "cpu/load",
        "memory/used-percent",
        "disk/*/used-percent",
        "hwmon/coretemp*/temp1",
        "hwmon/k10temp*/temp1",
        "hwmon/amdgpu*/temp1",
        "nvidia/*/temperature",
        "nvidia/*/load",
        "nvidia/*/power",
        "drm/*/load",
        "battery/*/charge",
        "smart/*/failing",
        "smart/*/temperature",
        "script/*",
        "custom/*",
    ];
    list.map(String::from).to_vec()
}

const MOST: usize = 200;

impl Broker {
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.host.is_empty() && !self.host.contains('/'), "[mqtt] needs a host name without mqtt://");
        ensure!((5..=3600).contains(&self.seconds), "[mqtt] seconds must be between 5 and 3600");
        let plain = |p: &str| !p.is_empty() && !p.contains(['#', '+', '\0']);
        ensure!(plain(&self.prefix), "[mqtt] has an invalid prefix");
        ensure!(self.password.is_none() || self.user.is_some(), "[mqtt] has a password but no user");
        Ok(())
    }

    fn wants(&self, id: &str) -> bool {
        // Other PCs report for themselves, unless asked for by name.
        let fits = |p: &&String| p.starts_with("remote/") || !id.starts_with("remote/");
        self.sensors.iter().filter(fits).any(|p| p == id || glob(p, id))
    }
}

/// Start sending on a thread of its own, until the hub is gone.
pub fn start(hub: &Arc<Hub>) {
    let Some(broker) = hub.config.mqtt.clone() else { return };
    let node = match identity(&hub.config.data_dir) {
        Ok(n) => n,
        Err(e) => return hub.set_problem("mqtt", Some(format!("Nothing is sent to {}: {e:#}", broker.host))),
    };
    let hub = Arc::downgrade(hub);
    std::thread::spawn(move || {
        let mut wait = 5;
        loop {
            let began = Instant::now();
            let Err(e) = session(&broker, &node, &hub) else { return };
            let Some(hub) = hub.upgrade() else { return };
            hub.set_problem("mqtt", Some(format!("The MQTT broker {} cannot be used: {e:#}", broker.host)));
            drop(hub);
            wait = if began.elapsed().as_secs() > 60 { 5 } else { (wait * 2).min(300) };
            std::thread::sleep(Duration::from_secs(wait));
        }
    });
}

/// A name for this installation that stays the same and says nothing about the PC.
fn identity(dir: &std::path::Path) -> Result<String> {
    let path = dir.join("mqtt-id");
    if let Some(id) = crate::util::read(&path).filter(|i| i.len() == 12 && i.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Ok(id);
    }
    use std::hash::{BuildHasher, Hasher};
    let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
    let id = format!("{:012x}", random & 0xffff_ffff_ffff);
    std::fs::create_dir_all(dir)?;
    std::fs::write(&path, &id).with_context(|| format!("could not write {}", path.display()))?;
    Ok(id)
}

struct Link {
    stream: TcpStream,
    buffer: Vec<u8>,
}

fn text(s: &str) -> Vec<u8> {
    let bytes = &s.as_bytes()[..s.len().min(65_535)];
    [&(bytes.len() as u16).to_be_bytes(), bytes].concat()
}

fn packet(head: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![head];
    let mut left = body.len();
    loop {
        let low = (left % 128) as u8;
        left /= 128;
        out.push(if left > 0 { low | 0x80 } else { low });
        if left == 0 {
            break;
        }
    }
    out.extend_from_slice(body);
    out
}

/// The first whole packet in the buffer: its head byte, body, and size.
fn first_packet(buffer: &[u8]) -> Result<Option<(u8, &[u8], usize)>> {
    let (mut length, mut at) = (0usize, 1);
    loop {
        let Some(&b) = buffer.get(at) else { return Ok(None) };
        ensure!(at <= 4, "the answer is not MQTT");
        length |= usize::from(b & 0x7f) << (7 * (at - 1));
        at += 1;
        if b & 0x80 == 0 {
            break;
        }
    }
    ensure!(length < 1_000_000, "the broker sent an oversized message");
    Ok(buffer.get(at..at + length).map(|body| (buffer[0], body, at + length)))
}

const KEEP_ALIVE: u16 = 60;

fn connect_packet(b: &Broker, node: &str, status: &str) -> Vec<u8> {
    // Clean session; the broker says "offline" for us, and keeps saying it, if we vanish.
    let mut flags = 0x02 | 0x04 | 0x20;
    let mut tail = [text(&format!("system-monitor-{node}")), text(status), text("offline")].concat();
    if let Some(user) = &b.user {
        flags |= 0x80;
        tail.extend(text(user));
    }
    if let Some(password) = &b.password {
        flags |= 0x40;
        tail.extend(text(password));
    }
    let mut body = text("MQTT");
    body.extend([4, flags]);
    body.extend(KEEP_ALIVE.to_be_bytes());
    body.extend(tail);
    packet(0x10, &body)
}

impl Link {
    fn open(b: &Broker, node: &str, status: &str) -> Result<Self> {
        let limit = Duration::from_secs(10);
        let mut last = None;
        let mut stream = None;
        for address in (b.host.as_str(), b.port).to_socket_addrs().context("unknown host name")? {
            match TcpStream::connect_timeout(&address, limit) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let stream = match (stream, last) {
            (Some(s), _) => s,
            (None, Some(e)) => return Err(e.into()),
            (None, None) => bail!("unknown host name"),
        };
        stream.set_write_timeout(Some(limit))?;
        stream.set_read_timeout(Some(Duration::from_millis(500)))?;
        let mut link = Self { stream, buffer: Vec::new() };
        link.stream.write_all(&connect_packet(b, node, status))?;
        let until = Instant::now() + limit;
        while Instant::now() < until {
            if let Some((head, body)) = link.receive()? {
                ensure!(head >> 4 == 2 && body.len() == 2, "the answer is not MQTT");
                return match body[1] {
                    0 => Ok(link),
                    4 | 5 => bail!("it refuses the user name or password"),
                    code => bail!("it refuses the connection (code {code})"),
                };
            }
        }
        bail!("it does not answer")
    }

    /// The next packet, or None if there is none for now.
    fn receive(&mut self) -> Result<Option<(u8, Vec<u8>)>> {
        loop {
            if let Some((head, body, size)) = first_packet(&self.buffer)? {
                let got = (head, body.to_vec());
                self.buffer.drain(..size);
                return Ok(Some(got));
            }
            let mut chunk = [0; 4096];
            match self.stream.read(&mut chunk) {
                Ok(0) => bail!("it closed the connection"),
                Ok(n) => self.buffer.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                    return Ok(None);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn publish(&mut self, topic: &str, payload: &str, retain: bool) -> Result<()> {
        let body = [text(topic).as_slice(), payload.as_bytes()].concat();
        Ok(self.stream.write_all(&packet(0x30 | u8::from(retain), &body))?)
    }
}

/// Ends without an error only when the monitor stops.
fn session(b: &Broker, node: &str, hub: &Weak<Hub>) -> Result<()> {
    let base = format!("system-monitor/{node}");
    let (status, state) = (format!("{base}/status"), format!("{base}/state"));
    let mut link = Link::open(b, node, &status)?;
    let birth = format!("{}/status", b.prefix);
    link.stream.write_all(&packet(0x82, &[&[0, 1], text(&birth).as_slice(), &[0]].concat()))?;
    link.publish(&status, "online", true)?;
    let mut announced: BTreeMap<String, Reading> = BTreeMap::new();
    let mut announce = true;
    let (mut heard, mut pinged) = (Instant::now(), Instant::now());
    let mut sent: Option<Instant> = None;
    loop {
        while let Some((head, body)) = link.receive()? {
            heard = Instant::now();
            // Home Assistant has just started and needs to hear about us again.
            let topic = body.get(2..).and_then(|b| b.strip_prefix(birth.as_bytes()));
            announce |= head >> 4 == 3 && topic == Some(b"online");
        }
        ensure!(heard.elapsed() < Duration::from_secs(90), "it stopped answering");
        if pinged.elapsed() > Duration::from_secs(u64::from(KEEP_ALIVE) / 2) {
            link.stream.write_all(&[0xC0, 0])?;
            pinged = Instant::now();
        }
        if !announce && sent.is_some_and(|s| s.elapsed() < Duration::from_secs(b.seconds)) {
            continue;
        }
        let Some(hub) = hub.upgrade() else { return Ok(()) };
        let mut readings: Vec<Reading> = hub.current().1.into_iter().filter(|r| b.wants(&r.id)).collect();
        let too_many = readings.len() > MOST;
        readings.truncate(MOST);
        for r in &readings {
            announce |= announced.insert(key(&r.id), r.clone()).is_none();
        }
        if announce {
            let message = discovery(b, node, &announced);
            link.publish(&format!("{}/device/system_monitor_{node}/config", b.prefix), &message.to_string(), false)?;
            announce = false;
            // Give Home Assistant a moment to subscribe to the values.
            std::thread::sleep(Duration::from_millis(500));
        }
        let values: Map<String, Value> =
            readings.iter().map(|r| (key(&r.id), json!((r.value * 1000.0).round() / 1000.0))).collect();
        link.publish(&state, &Value::Object(values).to_string(), false)?;
        sent = Some(Instant::now());
        let limit = format!("More than {MOST} sensors match [mqtt] sensors; the rest are not sent.");
        hub.set_problem("mqtt", too_many.then_some(limit));
    }
}

/// A sensor id with only the characters that topics and templates allow.
fn key(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

/// Home Assistant's class and unit for a sensor.
fn class(r: &Reading) -> (Option<&'static str>, Option<&'static str>) {
    match r.kind {
        Kind::Temperature => (Some("temperature"), Some("°C")),
        Kind::Voltage => (Some("voltage"), Some("V")),
        Kind::Current => (Some("current"), Some("A")),
        Kind::Power => (Some("power"), Some("W")),
        Kind::Energy => (Some("energy_storage"), Some("Wh")),
        Kind::Clock => (Some("frequency"), Some("MHz")),
        Kind::Level if r.category == Category::Battery && r.id.ends_with("/charge") => (Some("battery"), Some("%")),
        Kind::Load | Kind::Level => (None, Some("%")),
        Kind::Data => (Some("data_size"), Some("B")),
        Kind::Throughput => (Some("data_rate"), Some("B/s")),
        Kind::Duration => (Some("duration"), Some("s")),
        Kind::Fan => (None, Some("RPM")),
        Kind::Count => (None, None),
    }
}

/// One message that describes this PC and all its sensors.
fn discovery(b: &Broker, node: &str, sensors: &BTreeMap<String, Reading>) -> Value {
    let base = format!("system-monitor/{node}");
    let component = |(key, r): (&String, &Reading)| {
        let mut c = json!({
            "platform": "sensor",
            "unique_id": format!("system_monitor_{node}_{key}"),
            // A script with one number has no name of its own for it.
            "name": if r.name == "Value" { r.device.clone() } else { format!("{} {}", r.device, r.name) },
            "state_class": "measurement",
            "value_template": format!("{{{{ value_json['{key}'] | default(none) }}}}"),
            "expire_after": (b.seconds * 3).max(60),
        });
        let (class, unit) = class(r);
        if let Some(class) = class {
            c["device_class"] = class.into();
        }
        if let Some(unit) = unit {
            c["unit_of_measurement"] = unit.into();
        }
        (key.clone(), c)
    };
    let name = b.name.clone().or_else(|| sysinfo::System::host_name().ok()).unwrap_or_else(|| "PC".into());
    json!({
        "device": { "identifiers": [format!("system_monitor_{node}")], "name": name, "model": "System Monitor" },
        "origin": { "name": "System Monitor", "sw_version": env!("CARGO_PKG_VERSION"), "support_url": env!("CARGO_PKG_REPOSITORY") },
        "availability_topic": format!("{base}/status"),
        "state_topic": format!("{base}/state"),
        "components": sensors.iter().map(component).collect::<Map<_, _>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broker(extra: &str) -> Broker {
        toml::from_str(&format!("host = 'pi'\n{extra}")).unwrap()
    }

    #[test]
    fn packets_have_the_right_shape() {
        assert_eq!(packet(0xC0, &[]), [0xC0, 0]);
        assert_eq!(packet(0x30, &[7; 321])[..3], [0x30, 0xC1, 0x02], "the example in the standard");
        let whole = packet(0x30, &[7; 321]);
        assert!(first_packet(&whole[..300]).unwrap().is_none());
        let (head, body, size) = first_packet(&whole).unwrap().unwrap();
        assert_eq!((head, body.len(), size), (0x30, 321, 324));
        assert!(first_packet(&[0x20, 0xff, 0xff, 0xff, 0xff, 0x01]).is_err());
        let c = connect_packet(&broker("user = 'u'\npassword = 'p'"), "ab", "s");
        assert_eq!(c[2..12], [0, 4, b'M', b'Q', b'T', b'T', 4, 0b1110_0110, 0, 60]);
        assert!(c.ends_with(&[0, 1, b'u', 0, 1, b'p']));
    }

    #[test]
    fn sends_a_chosen_few() {
        let b = broker("");
        assert!(b.wants("cpu/load") && b.wants("disk//used-percent"));
        assert!(!b.wants("cpu/0/load") && !b.wants("remote/nas/cpu/load"));
        assert!(broker("sensors = ['remote/nas/*']").wants("remote/nas/cpu/load"));
        assert!(!broker("sensors = ['*']").wants("remote/nas/cpu/load"));
        assert!(toml::from_str::<Broker>("host = 'mqtt://pi'").unwrap().validate().is_err());
    }

    #[test]
    fn describes_sensors_to_home_assistant() {
        let r = Reading::new("nvidia/0:1.0/temperature", "GPU", "Core", Category::Gpu, Kind::Temperature, 50.0);
        let k = key(&r.id);
        assert_eq!(k, "nvidia_0_1_0_temperature");
        let d = discovery(&broker("name = 'Desk'"), "ab", &BTreeMap::from([(k.clone(), r)]));
        assert_eq!(d["device"]["name"], "Desk");
        let c = &d["components"][&k];
        assert_eq!((c["device_class"].as_str(), c["unit_of_measurement"].as_str()), (Some("temperature"), Some("°C")));
        assert_eq!(c["value_template"], "{{ value_json['nvidia_0_1_0_temperature'] | default(none) }}");
    }
}
