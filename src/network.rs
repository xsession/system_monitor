//! Who talks to whom: every connection with its program, its network (local or
//! VPN) and, on Linux, its speed. Reads what the system knows about its own
//! connections; no packet is captured and no other machine is contacted.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::Serialize;

use crate::hub::{Hub, lock};
use crate::model::Reading;
use crate::security::{self, Guard, Shown};
use crate::util::{now_ms, run};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Listening,
    Open,
    /// Asked for, not answered yet.
    Trying,
    Closing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Socket {
    pub udp: bool,
    pub state: State,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    /// Processes that hold it, with the number they know it by.
    pub owners: Vec<(u32, u32)>,
    /// Name from the system, if the processes are hidden.
    pub name: Option<String>,
    /// Bytes received and sent so far.
    pub bytes: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Medium {
    Vpn,
    Wifi,
    Wired,
    /// Bridges for containers and virtual machines.
    Virtual,
}

#[derive(Debug, Clone, Serialize)]
pub struct Interface {
    pub name: String,
    pub medium: Medium,
    pub addresses: Vec<IpAddr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Both ends are on this PC.
    Here,
    Local,
    Vpn,
    Internet,
}

#[derive(Debug, Clone, Serialize)]
pub struct Connection {
    pub program: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    pub udp: bool,
    pub state: State,
    pub incoming: bool,
    pub local_port: u16,
    pub remote: IpAddr,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    pub scope: Scope,
    /// Bytes per second; None when the system does not tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Listener {
    pub program: String,
    pub udp: bool,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<&'static str>,
    /// Networks it can be reached from; empty means only this PC.
    pub from: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct View {
    /// Whether the watch is on.
    pub on: bool,
    pub time: u64,
    pub interfaces: Vec<Interface>,
    pub connections: Vec<Connection>,
    pub listening: Vec<Listener>,
    pub findings: Vec<Shown>,
    /// What could not be seen, and why.
    pub notes: Vec<String>,
}

pub fn service(port: u16) -> Option<&'static str> {
    Some(match port {
        20 | 21 => "FTP",
        22 => "SSH",
        23 => "Telnet",
        25 | 465 | 587 => "Mail",
        53 | 853 => "DNS",
        67 | 68 => "DHCP",
        80 | 8080 => "Web",
        123 => "Time",
        139 | 445 => "Windows file sharing",
        143 | 993 => "Mail",
        443 => "Secure web",
        631 => "Printing",
        1194 => "OpenVPN",
        1883 | 8883 => "MQTT",
        2049 => "NFS",
        2375 | 2376 => "Docker",
        3306 => "MySQL",
        3389 => "Remote desktop",
        5353 => "Device discovery",
        5432 => "PostgreSQL",
        5900..=5909 => "VNC",
        6379 => "Redis",
        9200 => "Elasticsearch",
        11211 => "Memcached",
        11434 => "Ollama",
        27017 => "MongoDB",
        51820 => "WireGuard",
        _ => return None,
    })
}

/// Guess from the name; Linux can tell for sure.
fn medium(name: &str) -> Medium {
    let n = name.to_lowercase();
    let vpn = ["tun", "tap", "wg", "tailscale", "ppp", "utun", "zt", "nordlynx", "proton", "ipsec", "vpn", "mullvad"];
    if vpn.iter().any(|v| n.starts_with(v))
        || ["vpn", "wireguard", "tailscale", "wintun", "anyconnect"].iter().any(|v| n.contains(v))
    {
        return Medium::Vpn;
    }
    if ["docker", "br-", "virbr", "veth", "vmnet", "vethernet", "lxcbr", "incusbr", "podman", "bridge", "cni"]
        .iter()
        .any(|v| n.starts_with(v))
    {
        return Medium::Virtual;
    }
    #[cfg(target_os = "linux")]
    {
        let at = std::path::Path::new("/sys/class/net").join(name);
        let kind = std::fs::read_to_string(at.join("uevent")).unwrap_or_default();
        if kind.contains("DEVTYPE=wireguard") {
            return Medium::Vpn;
        }
        if at.join("wireless").exists() {
            return Medium::Wifi;
        }
    }
    if n.starts_with("wl") || n.contains("wi-fi") || n.contains("wlan") { Medium::Wifi } else { Medium::Wired }
}

fn interfaces(networks: &sysinfo::Networks) -> Vec<Interface> {
    let mut list: Vec<Interface> = networks
        .iter()
        .map(|(name, n)| {
            let name = name.to_string_lossy().into_owned();
            let addresses: Vec<IpAddr> = n.ip_networks().iter().map(|a| a.addr).filter(|a| !a.is_loopback()).collect();
            Interface { medium: medium(&name), name, addresses }
        })
        // macOS keeps unused tunnels that only have a link-local address.
        .filter(|i| i.addresses.iter().any(|a| !link_local(a)))
        .collect();
    list.sort_by(|a, b| (a.medium == Medium::Virtual, &a.name).cmp(&(b.medium == Medium::Virtual, &b.name)));
    list
}

fn link_local(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_link_local(),
        IpAddr::V6(a) => a.is_unicast_link_local(),
    }
}

fn private(ip: &IpAddr) -> bool {
    link_local(ip)
        || ip.is_multicast()
        || match ip {
            IpAddr::V4(a) => a.is_private() || a.is_broadcast(),
            IpAddr::V6(a) => a.is_unique_local(),
        }
}

/// "[fe80::1]%wlan0:546", "127.0.0.53%lo:53", "*:22" or "0.0.0.0:*".
fn address(text: &str) -> Option<SocketAddr> {
    let (host, port) = text.rsplit_once(':')?;
    let port = if port == "*" { 0 } else { port.parse().ok()? };
    let host = host.split('%').next()?.trim_matches(['[', ']']);
    let ip = match host {
        "*" | "" => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        h => h.parse().ok()?,
    };
    Some(SocketAddr::new(ip.to_canonical(), port))
}

fn far(text: &str) -> Option<SocketAddr> {
    address(text).filter(|a| a.port() != 0)
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
/// Output of `ss -tunapieHO`.
fn parse_ss(text: &str) -> Vec<Socket> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let udp = f.next()? == "udp";
            let state = match f.next()? {
                "LISTEN" | "UNCONN" => State::Listening,
                "ESTAB" => State::Open,
                "SYN-SENT" => State::Trying,
                _ => State::Closing,
            };
            let (local, remote) = (address(f.nth(2)?)?, far(f.next()?));
            let number = |key: &str| -> Option<u64> {
                let rest = &line[line.find(key)? + key.len()..];
                rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
            };
            let owners = line
                .split("\",pid=")
                .skip(1)
                .filter_map(|p| {
                    let (pid, rest) = p.split_once(",fd=")?;
                    Some((pid.parse().ok()?, rest.split(')').next()?.parse().ok()?))
                })
                .collect();
            let unit = line
                .split(" cgroup:")
                .nth(1)
                .and_then(|c| c.split_whitespace().next())
                .and_then(|c| c.rsplit('/').next());
            Some(Socket {
                udp,
                state,
                local,
                remote,
                owners,
                name: unit.filter(|u| u.ends_with(".service")).map(|u| u.trim_end_matches(".service").to_string()),
                bytes: (!udp && state == State::Open)
                    .then(|| (number(" bytes_received:").unwrap_or(0), number(" bytes_acked:").unwrap_or(0))),
            })
        })
        .collect()
}

/// Output of `netstat -ano` on Windows, whose state names are translated.
#[cfg(any(windows, test))]
fn parse_netstat(text: &str) -> Vec<Socket> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let udp = match *f.first()? {
                "TCP" => false,
                "UDP" => true,
                _ => return None,
            };
            let (local, remote) = (address(f.get(1)?)?, far(f.get(2)?));
            let pid: u32 = f.last()?.parse().ok()?;
            let state = match (remote, f[3]) {
                (None, _) => State::Listening,
                (_, "SYN_SENT") => State::Trying,
                // Closed connections belong to nobody any more.
                _ if pid == 0 => State::Closing,
                _ => State::Open,
            };
            Some(Socket { udp, state, local, remote, owners: vec![(pid, u32::MAX)], name: None, bytes: None })
        })
        .collect()
}

/// Output of `lsof -nP -iTCP -iUDP -FpcPnT` on macOS.
#[cfg(any(target_os = "macos", test))]
fn parse_lsof(text: &str) -> Vec<Socket> {
    let mut list = Vec::new();
    let (mut pid, mut command) = (0, String::new());
    let mut add = |pid: u32, command: &str, udp: bool, name: &str, state: &str| {
        let (local, remote) = name.split_once("->").map_or((name, None), |(l, r)| (l, Some(r)));
        let Some(local) = address(local) else { return };
        let remote = remote.and_then(far);
        let state = match (remote, state) {
            (None, _) => State::Listening,
            (_, "SYN_SENT") => State::Trying,
            (_, "ESTABLISHED" | "") => State::Open,
            _ => State::Closing,
        };
        let owners = vec![(pid, u32::MAX)];
        list.push(Socket { udp, state, local, remote, owners, name: Some(command.into()), bytes: None });
    };
    let mut file: Option<(bool, String, String)> = None;
    for line in text.lines().chain(["f"]) {
        let (Some(tag), value) = (line.chars().next(), line.get(1..).unwrap_or("")) else { continue };
        if matches!(tag, 'p' | 'f')
            && let Some((udp, name, state)) = file.take()
        {
            add(pid, &command, udp, &name, &state);
        }
        match tag {
            'p' => pid = value.parse().unwrap_or(0),
            'c' => command = value.into(),
            'P' => file = Some((value == "UDP", String::new(), String::new())),
            'n' => _ = file.as_mut().map(|f| f.1 = value.into()),
            'T' => _ = value.strip_prefix("ST=").zip(file.as_mut()).map(|(s, f)| f.2 = s.into()),
            _ => {}
        }
    }
    list
}

const LIMIT: Duration = Duration::from_secs(20);

#[cfg(any(target_os = "linux", target_os = "android"))]
fn sockets() -> Result<Vec<Socket>> {
    Ok(parse_ss(&run("ss", &["-tunapieHO"], LIMIT)?))
}
#[cfg(windows)]
fn sockets() -> Result<Vec<Socket>> {
    Ok(parse_netstat(&run("netstat", &["-ano"], LIMIT)?))
}
#[cfg(target_os = "macos")]
fn sockets() -> Result<Vec<Socket>> {
    Ok(parse_lsof(&run("lsof", &["-nP", "-iTCP", "-iUDP", "-FpcPnT"], LIMIT)?))
}

/// Everything one look at the network found, for the security checks.
pub struct Look<'a> {
    pub sockets: &'a [Socket],
    pub interfaces: &'a [Interface],
    pub names: &'a HashMap<u32, String>,
    pub listening: &'a [Listener],
}

impl Look<'_> {
    pub fn program(&self, s: &Socket) -> String {
        s.owners
            .first()
            .and_then(|(pid, _)| self.names.get(pid).cloned())
            .or_else(|| s.name.clone())
            .unwrap_or_else(|| "unknown".into())
    }

    /// Whether the other end is this PC as well.
    pub fn here(&self, ip: &IpAddr) -> bool {
        ip.is_loopback() || self.interfaces.iter().any(|i| i.addresses.contains(ip))
    }
}

fn connections(look: &Look, before: &HashMap<(SocketAddr, SocketAddr), (u64, u64)>, seconds: f64) -> Vec<Connection> {
    let open: HashSet<(bool, u16)> =
        look.sockets.iter().filter(|s| s.state == State::Listening).map(|s| (s.udp, s.local.port())).collect();
    let mut list: Vec<Connection> = look
        .sockets
        .iter()
        .filter(|s| matches!(s.state, State::Open | State::Trying))
        .filter_map(|s| {
            let remote = s.remote?;
            let incoming = !s.udp && open.contains(&(false, s.local.port()));
            let interface = look.interfaces.iter().find(|i| i.addresses.contains(&s.local.ip()));
            let scope = if look.here(&remote.ip()) {
                Scope::Here
            } else if interface.is_some_and(|i| i.medium == Medium::Vpn) {
                Scope::Vpn
            } else if private(&remote.ip()) {
                Scope::Local
            } else {
                Scope::Internet
            };
            let rate = s.bytes.zip(before.get(&(s.local, remote))).map(|(now, old)| {
                (now.0.saturating_sub(old.0) as f64 / seconds, now.1.saturating_sub(old.1) as f64 / seconds)
            });
            // A connection opened since the last look moved all its bytes since then.
            let rate = rate.or_else(|| {
                s.bytes.filter(|_| !before.is_empty()).map(|b| (b.0 as f64 / seconds, b.1 as f64 / seconds))
            });
            Some(Connection {
                program: look.program(s),
                pid: s.owners.first().map(|o| o.0),
                udp: s.udp,
                state: s.state,
                incoming,
                local_port: s.local.port(),
                remote: remote.ip(),
                port: remote.port(),
                service: service(if incoming { s.local.port() } else { remote.port() }),
                interface: interface.map(|i| i.name.clone()),
                scope,
                down: rate.map(|r| r.0),
                up: rate.map(|r| r.1),
            })
        })
        .collect();
    let speed = |c: &Connection| c.down.unwrap_or(0.0) + c.up.unwrap_or(0.0);
    list.sort_by(|a, b| speed(b).total_cmp(&speed(a)).then_with(|| a.program.cmp(&b.program)));
    list.truncate(1000);
    list
}

fn listening(look: &Look) -> Vec<Listener> {
    let mut found: BTreeMap<(u16, bool, String), HashSet<String>> = BTreeMap::new();
    for s in look.sockets.iter().filter(|s| s.state == State::Listening) {
        let from = found.entry((s.local.port(), s.udp, look.program(s))).or_default();
        let ip = s.local.ip();
        let reach = look.interfaces.iter().filter(|i| ip.is_unspecified() || i.addresses.contains(&ip));
        // Containers on this PC are not other devices.
        from.extend(reach.filter(|i| i.medium != Medium::Virtual).map(|i| i.name.clone()));
    }
    let mut list: Vec<Listener> = found
        .into_iter()
        .map(|((port, udp, program), from)| {
            let mut from: Vec<String> = from.into_iter().collect();
            from.sort();
            Listener { program, udp, port, service: service(port), from }
        })
        .collect();
    list.sort_by_key(|l| (l.from.is_empty(), l.udp, l.port));
    list
}

/// Looks at the network again and again, on its own thread.
pub struct Watcher {
    view: Mutex<View>,
    guard: Mutex<Guard>,
    /// When someone last opened the page. Looks are more frequent while it is open.
    asked: Mutex<Option<Instant>>,
}

impl Watcher {
    pub fn start(hub: &Arc<Hub>) -> Arc<Self> {
        let watcher = Arc::new(Self {
            view: Mutex::new(View { on: true, ..View::default() }),
            guard: Mutex::new(Guard::open(&hub.config.data_dir)),
            asked: Mutex::default(),
        });
        let (w, hub) = (watcher.clone(), Arc::downgrade(hub));
        std::thread::spawn(move || w.watch(hub));
        watcher
    }

    pub fn view(&self) -> View {
        *lock(&self.asked) = Some(Instant::now());
        lock(&self.view).clone()
    }

    /// Accept a finding, or stop accepting it.
    pub fn expect(&self, key: &str, expected: bool) -> Result<()> {
        let mut guard = lock(&self.guard);
        guard.expect(key, expected)?;
        lock(&self.view).findings = guard.shown();
        Ok(())
    }

    pub fn readings(&self) -> Vec<Reading> {
        // Before the first look there is nothing to say, which differs from "nothing found".
        if lock(&self.view).time == 0 { Vec::new() } else { lock(&self.guard).readings() }
    }

    fn watch(&self, hub: Weak<Hub>) {
        let mut networks = sysinfo::Networks::new_with_refreshed_list().ok();
        let mut before: HashMap<(SocketAddr, SocketAddr), (u64, u64)> = HashMap::new();
        let mut last = Instant::now();
        loop {
            // The hub is gone when the program ends or a test drops it.
            let Some(names) = hub.upgrade().map(|h| h.program_names()) else { return };
            let started = Instant::now();
            let mut notes = Vec::new();
            let sockets = sockets().unwrap_or_else(|e| {
                notes.push(format!("The system did not list its connections: {e:#}"));
                Vec::new()
            });
            let seconds = last.elapsed().as_secs_f64().max(0.1);
            last = Instant::now();
            if let Some(n) = &mut networks {
                n.refresh(true);
            }
            let interfaces = networks.as_ref().map(interfaces).unwrap_or_default();
            let mut look = Look { sockets: &sockets, interfaces: &interfaces, names: &names, listening: &[] };
            let list = listening(&look);
            look.listening = &list;
            let connections = connections(&look, &before, seconds);
            before = sockets.iter().filter_map(|s| Some(((s.local, s.remote?), s.bytes?))).collect();
            if connections.iter().any(|c| c.program == "unknown") || list.iter().any(|l| l.program == "unknown") {
                notes.push("Programs of other users show as “unknown”. Start System Monitor with administrator rights to see them.".into());
            }
            // Slow checks run here too: they may delay the next look, but never the sensors.
            // The sensors ask the guard for its counts, so it must not stay locked meanwhile.
            let mut memory = std::mem::take(&mut lock(&self.guard).memory);
            let found = security::check(&look, &mut memory);
            let findings = {
                let mut guard = lock(&self.guard);
                guard.memory = memory;
                guard.update(now_ms(), found);
                guard.shown()
            };
            *lock(&self.view) =
                View { on: true, time: now_ms(), interfaces, connections, listening: list, findings, notes };
            let open = lock(&self.asked).is_some_and(|t| t.elapsed() < Duration::from_secs(10));
            let pause = Duration::from_secs(if open { 2 } else { 5 });
            std::thread::sleep(pause.saturating_sub(started.elapsed()).max(Duration::from_millis(500)));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    pub fn lan() -> Vec<Interface> {
        let i = |name: &str, medium, ip: [u8; 4]| Interface {
            name: name.into(),
            medium,
            addresses: vec![Ipv4Addr::from(ip).into()],
        };
        vec![
            i("wlan0", Medium::Wifi, [192, 168, 1, 5]),
            i("tailscale0", Medium::Vpn, [100, 64, 0, 7]),
            i("docker0", Medium::Virtual, [172, 17, 0, 1]),
        ]
    }

    pub const SS: &str = r#"tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* ino:1 sk:1 cgroup:/system.slice/ssh.service <->
tcp LISTEN 0 128 127.0.0.1:631 0.0.0.0:* users:(("cups d",pid=7,fd=3)) ino:2 sk:2 <->
tcp LISTEN 0 128 172.17.0.1:9000 0.0.0.0:* users:(("dev",pid=8,fd=3)) ino:2 sk:2 <->
udp UNCONN 0 0 [fe80::1]%wlan0:546 [::]:* ino:3 sk:3 <->
tcp ESTAB 0 0 192.168.1.5:40000 93.184.216.34:443 users:(("curl",pid=9,fd=5),("curl",pid=10,fd=5)) uid:1000 cubic bytes_sent:900 bytes_acked:500 bytes_received:3000 segs_out:2
tcp ESTAB 0 0 100.64.0.7:22 100.64.0.9:5000 users:(("sshd",pid=11,fd=4)) uid:0 cubic
tcp SYN-SENT 0 1 192.168.1.5:40001 192.168.1.9:80 users:(("curl",pid=9,fd=6))
tcp TIME-WAIT 0 0 192.168.1.5:40002 1.1.1.1:80"#;

    #[test]
    fn linux_connections() {
        let sockets = parse_ss(SS);
        assert_eq!(sockets.len(), 8);
        assert_eq!(sockets[4].owners, [(9, 5), (10, 5)]);
        assert_eq!(sockets[4].bytes, Some((3000, 500)));
        let interfaces = lan();
        let names = HashMap::from([(9, "curl".to_string()), (7, "cupsd".into())]);
        let look = Look { sockets: &sockets, interfaces: &interfaces, names: &names, listening: &[] };
        let before = HashMap::from([((sockets[4].local, sockets[4].remote.unwrap()), (1000, 100))]);
        let list = connections(&look, &before, 2.0);
        assert_eq!(list.len(), 3);
        let c = &list[0];
        assert_eq!((c.program.as_str(), c.down, c.up, c.scope), ("curl", Some(1000.0), Some(200.0), Scope::Internet));
        assert!(!c.incoming);
        let vpn = list.iter().find(|c| c.scope == Scope::Vpn).unwrap();
        assert!(vpn.incoming && vpn.interface.as_deref() == Some("tailscale0") && vpn.service == Some("SSH"));
        assert!(list.iter().any(|c| c.scope == Scope::Local && c.state == State::Trying));
        let open = listening(&look);
        let from = |port| open.iter().find(|l| l.port == port).unwrap().from.clone();
        assert_eq!(from(22), ["tailscale0", "wlan0"]);
        assert!(from(631).is_empty() && from(9000).is_empty(), "only this PC and its containers get there");
        assert_eq!(open.iter().find(|l| l.port == 22).unwrap().program, "ssh");
    }

    #[test]
    fn windows_connections() {
        let text = "\r\nAktive Verbindungen\r\n\r\n  Proto  Lokale Adresse  Remoteadresse  Status  PID\r\n\
  TCP    0.0.0.0:135    0.0.0.0:0    ABHÖREN    1100\r\n  TCP    192.168.1.5:50000    1.2.3.4:443    HERGESTELLT    42\r\n\
  TCP    192.168.1.5:50001    1.2.3.4:443    WARTEND    0\r\n  UDP    [::]:5353    *:*    900\r\n";
        let s = parse_netstat(text);
        let states: Vec<State> = s.iter().map(|s| s.state).collect();
        assert_eq!(states, [State::Listening, State::Open, State::Closing, State::Listening]);
        assert_eq!(s[1].owners[0].0, 42);
        assert!(s[3].udp);
    }

    #[test]
    fn mac_connections() {
        let text = "p10\ncSafari\nf20\nPTCP\nn192.168.1.5:5000->1.2.3.4:443\nTST=ESTABLISHED\nTQR=0\nf21\nPUDP\nn*:5353\np11\ncsshd\nf3\nPTCP\nn*:22\nTST=LISTEN\n";
        let s = parse_lsof(text);
        assert_eq!(s.len(), 3);
        assert_eq!((s[0].state, s[0].owners[0].0, s[0].name.as_deref()), (State::Open, 10, Some("Safari")));
        assert_eq!((s[1].state, s[1].udp), (State::Listening, true));
        assert_eq!((s[2].state, s[2].owners[0].0, s[2].local.port()), (State::Listening, 11, 22));
    }

    #[test]
    fn names_of_networks() {
        assert_eq!(medium("tun0"), Medium::Vpn);
        assert_eq!(medium("Mullvad VPN"), Medium::Vpn);
        assert_eq!(medium("br-12ab"), Medium::Virtual);
        assert_eq!(medium("Wi-Fi 2"), Medium::Wifi);
        assert_eq!(medium("Ethernet"), Medium::Wired);
    }
}
