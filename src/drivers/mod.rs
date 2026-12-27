//! Which device uses which driver, which ones have a problem, and what to do
//! about it. Fixes are only ever suggested; nothing here changes the system.

#[cfg(target_os = "linux")]
pub mod linux;
pub mod macos;
pub mod windows;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// The device does not work, or not as it should.
    Failed,
    /// No driver, though the device needs one.
    Missing,
    /// Works, but something needs attention.
    Warning,
    /// Worth knowing; nothing to fix.
    Info,
    Ok,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fix {
    pub text: String,
    /// A command the user may run; empty when the fix is not a command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

impl Fix {
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), command: None }
    }
    pub fn command(text: impl Into<String>, command: impl Into<String>) -> Self {
        Self { text: text.into(), command: Some(command.into()) }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    /// PCI address, USB path or Windows device id.
    pub id: String,
    pub name: String,
    pub class: String,
    pub driver: Option<String>,
    pub version: Option<String>,
    pub provider: Option<String>,
    pub status: Status,
    pub problems: Vec<String>,
    pub fixes: Vec<Fix>,
}

impl Device {
    pub fn new(id: impl Into<String>, name: impl Into<String>, class: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            class: class.into(),
            driver: None,
            version: None,
            provider: None,
            status: Status::Ok,
            problems: Vec::new(),
            fixes: Vec::new(),
        }
    }

    pub fn report(&mut self, status: Status, problem: impl Into<String>, fixes: impl IntoIterator<Item = Fix>) {
        self.status = self.status.min(status);
        self.problems.push(problem.into());
        for fix in fixes {
            if !self.fixes.contains(&fix) {
                self.fixes.push(fix);
            }
        }
    }
}

/// A problem with the driver setup as a whole rather than one device.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    pub title: String,
    pub status: Status,
    pub detail: String,
    pub fixes: Vec<Fix>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub time: u64,
    pub system: String,
    pub findings: Vec<Finding>,
    pub devices: Vec<Device>,
    /// Checks that could not be carried out.
    pub notes: Vec<String>,
}

impl Report {
    /// Devices and findings that need the user to do something.
    pub fn problems(&self) -> usize {
        let bad = |s: Status| s <= Status::Warning;
        self.findings.iter().filter(|f| bad(f.status)).count() + self.devices.iter().filter(|d| bad(d.status)).count()
    }
}

pub fn scan() -> Report {
    #[cfg(target_os = "linux")]
    let mut report = linux::scan();
    #[cfg(windows)]
    let mut report = windows::scan();
    #[cfg(target_os = "macos")]
    let mut report = macos::scan();
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    let mut report =
        Report { notes: vec!["This system does not let apps list its drivers.".into()], ..Default::default() };
    report.time = crate::util::now_ms();
    report
        .devices
        .sort_by(|a, b| a.status.cmp(&b.status).then_with(|| a.class.cmp(&b.class)).then_with(|| a.id.cmp(&b.id)));
    report.findings.sort_by_key(|f| f.status);
    report
}
