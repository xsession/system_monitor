//! System Monitor: sensors, drivers, stability tests and benchmarks for any PC.

pub mod alerts;
#[cfg(target_os = "android")]
mod android;
pub mod config;
pub mod drivers;
pub mod export;
pub mod hub;
pub mod inventory;
pub mod logger;
pub mod model;
pub mod providers;
pub mod report;
pub mod server;
pub mod stress;
pub mod tuning;
pub mod util;
