//! The event log, the services and the registry of Windows, through PowerShell. Its script is
//! always the same; what is asked for goes to its input as data, so no name can become a command.
#![cfg_attr(not(windows), allow(dead_code))]

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::*;
use crate::util::exec;

pub const STORES: [(&str, &str); 1] = [("registry", "Registry")];
const HIVES: [&str; 5] =
    ["HKEY_CURRENT_USER", "HKEY_LOCAL_MACHINE", "HKEY_CLASSES_ROOT", "HKEY_USERS", "HKEY_CURRENT_CONFIG"];
const KINDS: [&str; 6] = ["String", "ExpandString", "MultiString", "DWord", "QWord", "Binary"];
/// A command line of Windows holds 32,767 letters, and each byte takes two.
const LINE: usize = 15_000;

const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
function Reply($v) { [Console]::Out.WriteLine((ConvertTo-Json -InputObject $v -Compress -Depth 6)) }
function Key($path, $write) {
  $hive, $rest = $path -split '\\', 2
  $h = @{ HKEY_CURRENT_USER = 'CurrentUser'; HKEY_LOCAL_MACHINE = 'LocalMachine'; HKEY_CLASSES_ROOT = 'ClassesRoot'; HKEY_USERS = 'Users'; HKEY_CURRENT_CONFIG = 'CurrentConfig' }[$hive]
  $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]$h, [Microsoft.Win32.RegistryView]::Registry64)
  if (-not $rest) { return $base }
  $k = $base.OpenSubKey($rest, [bool]$write)
  if ($null -eq $k) { throw "there is no $path" }
  $k
}
function Text($k, $n) {
  $v = $k.GetValue($n, $null, 'DoNotExpandEnvironmentNames')
  switch ($k.GetValueKind($n).ToString()) {
    'MultiString' { $v -join "`n" }
    'DWord' { [BitConverter]::ToUInt32([BitConverter]::GetBytes([int]$v), 0).ToString() }
    'QWord' { [BitConverter]::ToUInt64([BitConverter]::GetBytes([long]$v), 0).ToString() }
    { $_ -in 'Binary', 'None', 'Unknown' } { if ($v -is [byte[]]) { ($v | Select-Object -First 4096 | ForEach-Object { $_.ToString('x2') }) -join ' ' } else { '' } }
    default { [string]$v }
  }
}
try {
  $q = [Console]::In.ReadToEnd() | ConvertFrom-Json
  switch ($q.ask) {
    'log' {
      $f = @{ LogName = $q.log }
      if ($q.levels) { $f.Level = [int[]]$q.levels }
      if ($q.provider) { $f.ProviderName = $q.provider }
      if ($q.since) { $f.StartTime = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$q.since).LocalDateTime }
      $all = @(); try { $all = @(Get-WinEvent -FilterHashtable $f -MaxEvents $q.lines) } catch { if ($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound*') { throw } }
      Reply @($all | ForEach-Object { @{ time = [DateTimeOffset]::new($_.TimeCreated.ToUniversalTime()).ToUnixTimeMilliseconds(); level = [int]$_.Level; from = $_.ProviderName; unit = "event $($_.Id)"; text = [string]$_.Message } })
    }
    'services' { Reply @(Get-CimInstance Win32_Service | ForEach-Object { @{ name = $_.Name; about = [string]$_.DisplayName; state = $_.State; start = $_.StartMode; bad = ($_.ExitCode -ne 0 -and $_.ExitCode -ne 1077) } }) }
    'service' {
      $s = Get-CimInstance Win32_Service | Where-Object Name -eq $q.name
      if (-not $s) { throw "there is no service $($q.name)" }
      $g = Get-Service -Name ([WildcardPattern]::Escape($q.name))
      Reply @{ name = $s.Name; about = [string]$s.DisplayName; state = $s.State; start = $s.StartMode; bad = ($s.ExitCode -ne 0 -and $s.ExitCode -ne 1077); text = [string]$s.Description; path = [string]$s.PathName; pid = [string]$s.ProcessId; account = [string]$s.StartName; needs = ($g.ServicesDependedOn.Name -join ', '); needed = (($g.DependentServices | Where-Object Status -eq 'Running').Name -join ', '); code = [string]$s.ExitCode }
    }
    'act' {
      $n = [WildcardPattern]::Escape($q.name)
      switch ($q.act) {
        'start' { Start-Service -Name $n }
        'stop' { Stop-Service -Name $n -Force }
        'restart' { Restart-Service -Name $n -Force }
        'enable' { Set-Service -Name $q.name -StartupType Automatic }
        'disable' { Set-Service -Name $q.name -StartupType Manual }
        'mask' { Set-Service -Name $q.name -StartupType Disabled }
        'unmask' { Set-Service -Name $q.name -StartupType Manual }
      }
      Reply @{ ok = $true }
    }
    'tree' {
      $k = Key $q.path $false
      Reply @{ folders = @($k.GetSubKeyNames()); settings = @($k.GetValueNames() | ForEach-Object { @{ name = $_; kind = $k.GetValueKind($_).ToString(); value = [string](Text $k $_) } }) }
    }
    'value' {
      $k = Key $q.path $false
      if (@($k.GetValueNames()) -contains $q.name) { Reply @{ there = $true; kind = $k.GetValueKind($q.name).ToString(); value = [string](Text $k $q.name) } } else { Reply @{ there = $false } }
    }
    'set' {
      $k = Key $q.path $true
      $v = switch ($q.kind) {
        'DWord' { [BitConverter]::ToInt32([BitConverter]::GetBytes([uint32]$q.value), 0) }
        'QWord' { [BitConverter]::ToInt64([BitConverter]::GetBytes([uint64]$q.value), 0) }
        'MultiString' { , [string[]]@(([string]$q.value) -split "`n") }
        'Binary' { , [byte[]]@(([string]$q.value) -split ' ' | Where-Object { $_ } | ForEach-Object { [Convert]::ToByte($_, 16) }) }
        default { [string]$q.value }
      }
      $k.SetValue($q.name, $v, [Microsoft.Win32.RegistryValueKind]$q.kind); Reply @{ ok = $true }
    }
    'unset' { (Key $q.path $true).DeleteValue($q.name); Reply @{ ok = $true } }
    'newkey' { $at = $q.path.LastIndexOf('\'); [void](Key $q.path.Substring(0, $at) $true).CreateSubKey($q.path.Substring($at + 1)); Reply @{ ok = $true } }
    'deletekey' { $at = $q.path.LastIndexOf('\'); (Key $q.path.Substring(0, $at) $true).DeleteSubKeyTree($q.path.Substring($at + 1)); Reply @{ ok = $true } }
    'elevate' {
      $p = Start-Process -FilePath $q.program -ArgumentList 'control', '--work', $q.work -Verb RunAs -WindowStyle Hidden -Wait -PassThru
      Reply @{ code = $p.ExitCode }
    }
  }
} catch { Reply @{ error = $_.Exception.Message } }
"#;

/// Old versions of PowerShell read their input in the code page of the console, so only ASCII is safe.
fn ascii(v: &Value) -> String {
    let mut out = String::new();
    for c in v.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut two = [0; 2];
            out.extend(c.encode_utf16(&mut two).iter().map(|u| format!("\\u{u:04x}")));
        }
    }
    out
}

fn ask(q: Value) -> Result<Value> {
    // Someone may take a while to answer the question of Windows.
    let limit = Duration::from_secs(if q["ask"] == "elevate" { 600 } else { 120 });
    let done = exec("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", SCRIPT], Some(&ascii(&q)), limit)?;
    let v: Value = serde_json::from_str(done.stdout.trim())
        .with_context(|| format!("PowerShell gave no answer. {}", done.stderr.trim()))?;
    if let Some(e) = v["error"].as_str() {
        bail!("{}", e.trim());
    }
    Ok(v)
}

/// PowerShell makes a list of one element to the element, in some versions.
fn list(v: Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a,
        Value::Null => Vec::new(),
        one => vec![one],
    }
}
fn get(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

pub fn log(q: &Query) -> Result<Log> {
    let name = if q.source.is_empty() { "System" } else { &q.source };
    ensure!(name.len() < 200 && !name.contains(['*', '?', '[']), "there is no log {name}");
    // Windows counts 1 critical, 2 error, 3 warning, 4 information and 0 always, 5 details.
    let levels: &[u8] = match q.level {
        None | Some(7..) => &[],
        Some(..=3) => &[1, 2],
        Some(4) => &[1, 2, 3],
        Some(_) => &[0, 1, 2, 3, 4],
    };
    let since = q.after.parse::<u64>().ok();
    let lines = q.lines.clamp(1, 2000);
    // The text is searched here, so more has to be read for it.
    let read = if q.text.is_empty() { lines } else { 2000 };
    let v =
        ask(json!({ "ask": "log", "log": name, "levels": levels, "provider": q.unit, "since": since, "lines": read }))?;
    let find = q.text.to_lowercase();
    let mut all: Vec<Line> = list(v)
        .iter()
        .map(line)
        .filter(|l| find.is_empty() || l.text.to_lowercase().contains(&find))
        .take(lines)
        .collect();
    all.reverse();
    let after = all.last().map_or_else(|| q.after.clone(), |l| (l.time + 1).to_string());
    let note = (!q.text.is_empty()).then(|| "The newest 2000 entries were searched.".to_string());
    Ok(Log { lines: all, after, note })
}

fn line(v: &Value) -> Line {
    let level = match v["level"].as_u64() {
        Some(1) => 2,
        Some(2) => 3,
        Some(3) => 4,
        Some(5) => 7,
        _ => 6,
    };
    Line {
        time: v["time"].as_u64().unwrap_or(0),
        level,
        from: get(v, "from"),
        unit: get(v, "unit"),
        text: get(v, "text"),
    }
}

fn one(v: &Value) -> Service {
    let state = get(v, "state");
    let short = match state.as_str() {
        "Running" => "active",
        "Stopped" if v["bad"] == true => "failed",
        "Stopped" => "inactive",
        _ => "activating",
    };
    let start = match get(v, "start").as_str() {
        "Auto" => "enabled".to_string(),
        "Disabled" => "masked".into(),
        other => other.to_lowercase(),
    };
    Service { name: get(v, "name"), about: get(v, "about"), state: short.into(), detail: state.to_lowercase(), start }
}

pub fn services(_: bool) -> Result<Vec<Service>> {
    let mut all: Vec<Service> = list(ask(json!({ "ask": "services" }))?).iter().map(one).collect();
    all.sort_by_key(|s| s.name.to_lowercase());
    Ok(all)
}

fn care(name: &str) -> Option<&'static str> {
    let is = |all: &[&str]| all.iter().any(|n| name.eq_ignore_ascii_case(n));
    if is(&[
        "RpcSs",
        "DcomLaunch",
        "RpcEptMapper",
        "Winmgmt",
        "PlugPlay",
        "Power",
        "ProfSvc",
        "UserManager",
        "SamSs",
        "LSM",
        "BrokerInfrastructure",
        "EventLog",
        "CryptSvc",
        "Schedule",
    ]) {
        Some("Windows itself needs it. The PC may not start or not let you sign in without it")
    } else if is(&["WinDefend", "MpsSvc", "BFE", "SecurityHealthService", "wscsvc", "Sense", "WdNisSvc"]) {
        Some("It protects this PC")
    } else if is(&["Dhcp", "Dnscache", "nsi", "netprofm", "NlaSvc", "WlanSvc", "LanmanWorkstation", "TermService"]) {
        Some("The network depends on it. A connection from another PC breaks")
    } else {
        None
    }
}

pub fn service(_: bool, name: &str) -> Result<About> {
    let v = ask(json!({ "ask": "service", "name": name }))?;
    let facts = [
        ("path", "Program"),
        ("pid", "Process"),
        ("account", "Account"),
        ("needs", "Needs"),
        ("needed", "Needed by"),
        ("code", "Last result"),
    ];
    let facts =
        facts.iter().map(|(k, l)| (l.to_string(), get(&v, k))).filter(|(_, v)| !v.is_empty() && v != "0").collect();
    Ok(About { service: one(&v), facts, text: get(&v, "text"), own: None, care: care(name).map(String::from) })
}

/// A place in the registry: one of its roots, and what follows.
fn place(path: &str) -> Result<String> {
    let path = path.trim_matches('\\');
    let root = path.split('\\').next().unwrap_or("");
    ensure!(
        HIVES.contains(&root) && !path.contains("\\\\") && !path.contains(char::is_control),
        "“{path}” is no place in the registry"
    );
    Ok(path.into())
}

pub fn tree(store: &str, path: &str) -> Result<Tree> {
    ensure!(store == "registry", "there are no such settings");
    if path.trim_matches('\\').is_empty() {
        return Ok(Tree { folders: HIVES.map(String::from).to_vec(), settings: Vec::new() });
    }
    let v = ask(json!({ "ask": "tree", "path": place(path)? }))?;
    let mut folders: Vec<String> =
        list(v["folders"].clone()).iter().filter_map(|f| f.as_str().map(String::from)).collect();
    folders.sort_by_key(|f| f.to_lowercase());
    let one = |v: &Value| {
        let kind = get(v, "kind");
        let long = kind == "Binary" && v["value"].as_str().is_some_and(|t| t.len() >= 4096 * 3 - 1);
        let fixed = if long {
            Some("it is too long to edit here")
        } else if KINDS.contains(&kind.as_str()) {
            None
        } else {
            Some("this kind cannot be edited")
        };
        Setting { name: get(v, "name"), value: get(v, "value"), fixed: fixed.map(String::from), kind }
    };
    let mut settings: Vec<Setting> = list(v["settings"].clone()).iter().map(one).collect();
    settings.sort_by_key(|s| s.name.to_lowercase());
    Ok(Tree { folders, settings })
}

pub fn read_file(_: &str) -> Result<String> {
    bail!("files are not edited here")
}

/// Whether a text fits its kind.
fn fits(kind: &str, value: &str) -> Result<()> {
    let good = match kind {
        "DWord" => value.parse::<u32>().is_ok(),
        "QWord" => value.parse::<u64>().is_ok(),
        "Binary" => value.split_whitespace().all(|b| b.len() == 2 && b.chars().all(|c| c.is_ascii_hexdigit())),
        "String" | "ExpandString" => !value.contains(['\n', '\0']),
        "MultiString" => !value.contains('\0'),
        _ => bail!("values of the kind {kind} cannot be written"),
    };
    let must = match kind {
        "DWord" => "a whole number up to 4294967295",
        "QWord" => "a whole number up to 18446744073709551615",
        "Binary" => "bytes such as 0a ff 10",
        _ => "one line of text",
    };
    ensure!(good, "“{value}” does not fit: {kind} is {must}");
    Ok(())
}

/// Keys that only the administrator writes.
fn guarded(path: &str) -> bool {
    !path.starts_with("HKEY_CURRENT_USER\\")
}

/// Where a key goes before it is deleted.
fn copies() -> Result<PathBuf> {
    Ok(dirs::data_local_dir().context("there is no folder for data")?.join("system-monitor").join("registry"))
}

const CARE: &str = "Windows or programs can stop working if this is wrong";

pub fn plan(change: &Change) -> Result<Plan> {
    Ok(match change {
        Change::Service { name, act, .. } => {
            good_name(name)?;
            let now = service(false, name)?.service;
            let other = |act| Some(Change::Service { own: false, name: name.clone(), act });
            let before = match now.start.as_str() {
                "enabled" => other(Act::Enable),
                "masked" => other(Act::Mask),
                _ => other(Act::Disable),
            };
            let (text, undo) = match act {
                Act::Start => ("Start", if now.state == "active" { None } else { other(Act::Stop) }),
                Act::Stop => {
                    ("Stop, with all that need it,", if now.state == "active" { other(Act::Start) } else { None })
                }
                Act::Restart => ("Restart", None),
                Act::Reload => bail!("services of Windows cannot do that"),
                Act::Enable => ("Start by itself from now on:", before),
                Act::Disable => ("Start only when it is needed:", before),
                Act::Mask => ("Forbid every start of", before),
                Act::Unmask => ("Allow again to start", before),
            };
            let hurts = matches!(act, Act::Stop | Act::Restart | Act::Disable | Act::Mask);
            Plan {
                text: format!("{text} {name}"),
                administrator: true,
                care: care(name).filter(|_| hurts).map(String::from),
                undo,
            }
        }
        Change::Set { store, path, name, kind, value, was } => {
            ensure!(store == "registry", "there are no such settings");
            let path = place(path)?;
            ensure!(path.contains('\\'), "the roots of the registry have no values");
            ensure!(!name.contains(char::is_control) && name.len() < 16_000, "this is no name of a value");
            let now = ask(json!({ "ask": "value", "path": path, "name": name }))?;
            let there = now["there"] == true;
            ensure!(
                was.as_ref().is_none_or(|w| there && *w == get(&now, "value")),
                "it was changed in the meantime. Look at it again"
            );
            let shown = if name.is_empty() { "(default)" } else { name };
            let text = match value {
                Some(v) => {
                    fits(kind, v)?;
                    format!("Set {path}\\{shown} to “{v}” ({kind})")
                }
                None => {
                    ensure!(there, "there is no value {shown}");
                    format!("Delete the value {path}\\{shown}")
                }
            };
            let old_kind = if there { get(&now, "kind") } else { kind.clone() };
            let old = there.then(|| get(&now, "value"));
            ensure!(!there || KINDS.contains(&old_kind.as_str()), "values of the kind {old_kind} cannot be changed");
            Plan {
                text,
                administrator: guarded(&path),
                care: Some(CARE.into()),
                undo: Some(Change::Set {
                    store: store.clone(),
                    path,
                    name: name.clone(),
                    kind: old_kind,
                    value: old,
                    was: None,
                }),
            }
        }
        Change::NewKey { path } => {
            let path = place(path)?;
            ensure!(path.matches('\\').count() >= 1, "a new key needs a place");
            ensure!(ask(json!({ "ask": "tree", "path": path })).is_err(), "there is such a key already");
            Plan {
                administrator: guarded(&path),
                care: None,
                undo: Some(Change::DeleteKey { path: path.clone() }),
                text: format!("Make the key {path}"),
            }
        }
        Change::DeleteKey { path } => {
            let path = place(path)?;
            // The first level holds SOFTWARE, SYSTEM and the like.
            ensure!(path.matches('\\').count() >= 2, "a key this high up is never deleted here");
            ask(json!({ "ask": "tree", "path": path }))?;
            let name = format!("{}.reg", crate::util::now_ms());
            Plan {
                text: format!("Delete the key {path} with all in it"),
                administrator: guarded(&path),
                care: Some(CARE.into()),
                undo: Some(Change::Import { file: name }),
            }
        }
        Change::Import { file } => {
            ensure!(
                file.trim_end_matches(".reg").chars().all(|c| c.is_ascii_digit()) && copies()?.join(file).is_file(),
                "there is no such copy"
            );
            Plan { text: "Bring the deleted key back".into(), administrator: true, care: None, undo: None }
        }
        _ => bail!("this is only there on Linux"),
    })
}

/// Save a key before it goes. Without the copy it is not deleted.
pub fn save(path: &str, file: &str) -> Result<()> {
    let dir = copies()?;
    std::fs::create_dir_all(&dir)?;
    let to = dir.join(file);
    let done =
        exec("reg.exe", &["export", path, &to.to_string_lossy(), "/y", "/reg:64"], None, Duration::from_secs(120))?;
    ensure!(done.success && to.is_file(), "the key could not be copied, so it stays: {}", done.stderr.trim());
    Ok(())
}

pub fn carry_out(change: &Change) -> Result<()> {
    plan(change)?;
    let q = match change {
        Change::Service { name, act, .. } => json!({ "ask": "act", "name": name, "act": act }),
        Change::Set { path, name, value: None, .. } => json!({ "ask": "unset", "path": place(path)?, "name": name }),
        Change::Set { path, name, kind, value, .. } => {
            json!({ "ask": "set", "path": place(path)?, "name": name, "kind": kind, "value": value })
        }
        Change::NewKey { path } => json!({ "ask": "newkey", "path": place(path)? }),
        Change::DeleteKey { path } => json!({ "ask": "deletekey", "path": place(path)? }),
        Change::Import { file } => {
            let done = exec(
                "reg.exe",
                &["import", &copies()?.join(file).to_string_lossy(), "/reg:64"],
                None,
                Duration::from_secs(120),
            )?;
            ensure!(done.success, "{}", done.stderr.trim());
            return Ok(());
        }
        _ => bail!("this is only there on Linux"),
    };
    ask(q).map(|_| ())
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}
pub fn unhex(text: &str) -> Result<String> {
    let bytes: Option<Vec<u8>> =
        text.as_bytes().chunks(2).map(|b| u8::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok()).collect();
    String::from_utf8(bytes.context("this is no change")?).context("this is no change")
}

/// Start this program again with the rights, for this one change. Windows asks first.
pub fn as_administrator(change: &Change) -> Result<()> {
    let work = serde_json::to_string(change)?;
    ensure!(work.len() < LINE, "this is too long to be handed over");
    let program = std::env::current_exe()?;
    let v = ask(json!({ "ask": "elevate", "program": program, "work": hex(&work) }))?;
    ensure!(v["code"] == 0, "it was not changed. Windows refused it, or the service or key does not allow it");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_stays_data() {
        assert_eq!(ascii(&json!({ "a": "é😀'; rm" })), r#"{"a":"\u00e9\ud83d\ude00'; rm"}"#);
        assert_eq!(unhex(&hex("{\"ő\":1}")).unwrap(), "{\"ő\":1}");
        assert!(unhex("zz").is_err() && unhex("é").is_err());
    }

    #[test]
    fn values_fit_their_kind() {
        for (kind, value) in [
            ("DWord", "4294967295"),
            ("QWord", "18446744073709551615"),
            ("Binary", "0a FF"),
            ("Binary", ""),
            ("MultiString", "a\nb"),
            ("String", "%PATH%"),
        ] {
            fits(kind, value).unwrap();
        }
        for (kind, value) in [
            ("DWord", "4294967296"),
            ("DWord", "-1"),
            ("DWord", "0x10"),
            ("Binary", "abc"),
            ("Binary", "0g"),
            ("String", "a\nb"),
            ("Link", "x"),
        ] {
            assert!(fits(kind, value).is_err(), "{kind} {value}");
        }
    }

    #[test]
    fn places_in_the_registry() {
        assert_eq!(place("HKEY_CURRENT_USER\\Software\\").unwrap(), "HKEY_CURRENT_USER\\Software");
        for bad in ["", "HKCU\\x", "C:\\Windows", "HKEY_USERS\\a\\\\b", "HKEY_USERS\\a\nb"] {
            assert!(place(bad).is_err(), "{bad}");
        }
        assert!(guarded("HKEY_LOCAL_MACHINE\\SOFTWARE") && !guarded("HKEY_CURRENT_USER\\Software"));
        assert!(
            plan(&Change::DeleteKey { path: "HKEY_LOCAL_MACHINE\\SYSTEM".into() })
                .unwrap_err()
                .to_string()
                .contains("never")
        );
    }

    #[test]
    fn services_and_events_are_read() {
        let s = one(&json!({ "name": "Spooler", "about": "Print", "state": "Stopped", "start": "Auto", "bad": true }));
        assert_eq!((s.state.as_str(), s.start.as_str()), ("failed", "enabled"));
        assert_eq!(
            line(&json!({ "time": 5, "level": 2, "from": "Disk", "unit": "event 7", "text": "bad block" })).level,
            3
        );
        assert!(list(Value::Null).is_empty() && list(json!({})).len() == 1);
    }
}
