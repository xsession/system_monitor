//! System Monitor: sensors, drivers, stability tests and benchmarks for any PC.

pub mod ai;
pub mod alerts;
#[cfg(target_os = "android")]
mod android;
pub mod archive;
pub mod autostart;
pub mod config;
pub mod diary;
pub mod disks;
pub mod drivers;
pub mod export;
pub mod frames;
pub mod health;
pub mod hub;
pub mod incidents;
pub mod inventory;
pub mod logger;
pub mod memory;
pub mod model;
pub mod mqtt;
pub mod network;
pub mod notify;
pub mod providers;
pub mod report;
pub mod security;
pub mod server;
pub mod setup;
pub mod stress;
pub mod tuning;
pub mod updates;
pub mod usage;
pub mod util;
