//! NVIDIA GPUs through NVML, which ships with the driver on Linux and Windows.

use std::collections::HashMap;

use nvml_wrapper::Nvml;
use nvml_wrapper::bitmasks::device::ThrottleReasons;
use nvml_wrapper::enum_wrappers::device::{Clock, PcieUtilCounter, TemperatureSensor, TemperatureThreshold};
use nvml_wrapper::enums::device::UsedGpuMemory;

use super::{Poll, Provider};
use crate::memory::Card;
use crate::model::{Category, Kind, Reading};

pub struct Nvidia {
    nvml: Nvml,
    /// Time of the last usage sample per GPU, so that each counts once.
    last_sample: HashMap<u32, u64>,
}

impl Nvidia {
    /// None when there is no NVIDIA driver to talk to.
    pub fn new() -> Option<Self> {
        Nvml::init().ok().map(|nvml| Self { nvml, last_sample: HashMap::new() })
    }
}

impl Provider for Nvidia {
    fn poll(&mut self, out: &mut Poll) {
        let count = self.nvml.device_count().unwrap_or(0);
        for i in 0..count {
            let gpu = match self.nvml.device_by_index(i) {
                Ok(gpu) => gpu,
                Err(e) => {
                    out.notes.push(format!("NVIDIA GPU {i} is not responding: {e}"));
                    continue;
                }
            };
            if let Some(processes) = &mut out.processes {
                let last = self.last_sample.entry(i).or_default();
                // Drivers report "not found" when nothing ran since then.
                let samples = gpu.process_utilization_stats(*last).unwrap_or_default();
                let mut busy: HashMap<u32, (u32, u32)> = HashMap::new();
                for s in samples.iter().filter(|s| s.timestamp > *last && s.sm_util <= 100) {
                    let b = busy.entry(s.pid).or_default();
                    *b = (b.0 + s.sm_util, b.1 + 1);
                }
                *last = samples.iter().map(|s| s.timestamp).max().unwrap_or(0).max(*last);
                let mut memory: HashMap<u32, u64> = HashMap::new();
                let lists = [gpu.running_compute_processes(), gpu.running_graphics_processes()];
                for p in lists.into_iter().flatten().flatten() {
                    if let UsedGpuMemory::Used(bytes) = p.used_gpu_memory {
                        let m = memory.entry(p.pid).or_default();
                        *m = bytes.max(*m); // A program can be in both lists.
                    }
                }
                if let Ok(m) = gpu.memory_info() {
                    out.cards.push(Card {
                        key: gpu.pci_info().map(|p| p.bus_id.to_lowercase()).unwrap_or_else(|_| i.to_string()),
                        name: gpu.name().unwrap_or_else(|_| "NVIDIA GPU".into()),
                        total: m.total,
                        used: m.used,
                        programs: memory.iter().map(|(pid, bytes)| (*pid, *bytes)).collect(),
                    });
                }
                for p in processes.iter_mut() {
                    if let Some((sum, n)) = busy.get(&p.pid) {
                        let use_ = *sum as f32 / *n as f32;
                        p.gpu = Some(p.gpu.unwrap_or(0.0).max(use_));
                    }
                    if let Some(bytes) = memory.get(&p.pid) {
                        p.gpu_memory = Some(p.gpu_memory.unwrap_or(0) + bytes);
                    }
                }
            }
            let name = gpu.name().unwrap_or_else(|_| "NVIDIA GPU".into());
            let device = if count > 1 { format!("GPU {i}: {name}") } else { name };
            // The PCI address stays put when another GPU is added.
            let key = gpu.pci_info().map(|p| p.bus_id.to_lowercase()).unwrap_or_else(|_| i.to_string());
            let mut add = |id: &str, name: &str, kind, value: Option<f64>, limit: Option<f64>| {
                if let Some(value) = value {
                    let id = format!("nvidia/{key}/{id}");
                    out.readings.push(Reading::new(id, device.clone(), name, Category::Gpu, kind, value).limit(limit));
                }
            };
            let slowdown = gpu.temperature_threshold(TemperatureThreshold::Slowdown).ok().map(f64::from);
            let temperature = gpu.temperature(TemperatureSensor::Gpu).ok().map(f64::from);
            add("temperature", "Core temperature", Kind::Temperature, temperature, slowdown);
            if let Ok(u) = gpu.utilization_rates() {
                add("load", "Core load", Kind::Load, Some(u.gpu as f64), None);
                add("memory-load", "Memory controller load", Kind::Load, Some(u.memory as f64), None);
            }
            // Laptop GPUs without a configurable limit report a nonsensical one.
            let cap = gpu.enforced_power_limit().ok().map(|mw| mw as f64 / 1000.0).filter(|w| *w < 2000.0);
            add("power", "Power", Kind::Power, gpu.power_usage().ok().map(|mw| mw as f64 / 1000.0), cap);
            let fastest = gpu.max_clock_info(Clock::Graphics).ok().map(f64::from);
            add("clock", "Core clock", Kind::Clock, gpu.clock_info(Clock::Graphics).ok().map(f64::from), fastest);
            add("memory-clock", "Memory clock", Kind::Clock, gpu.clock_info(Clock::Memory).ok().map(f64::from), None);
            if let Ok(m) = gpu.memory_info() {
                let (used, total) = (m.used as f64, m.total as f64);
                add("vram-percent", "Memory in use", Kind::Level, Some(used / total.max(1.0) * 100.0), None);
                add("vram-used", "Memory used", Kind::Data, Some(used), Some(total));
                add("vram-free", "Memory free", Kind::Data, Some(m.free as f64), None);
            }
            for fan in 0..gpu.num_fans().unwrap_or(0) {
                let speed = gpu.fan_speed(fan).ok().map(f64::from);
                add(&format!("fan{fan}"), &format!("Fan {}", fan + 1), Kind::Level, speed, None);
            }
            // NVML counts these in KB/s.
            for (counter, id, name) in
                [(PcieUtilCounter::Receive, "pcie-rx", "PCIe receive"), (PcieUtilCounter::Send, "pcie-tx", "PCIe send")]
            {
                add(id, name, Kind::Throughput, gpu.pcie_throughput(counter).ok().map(|k| k as f64 * 1000.0), None);
            }
            if let Ok(r) = gpu.current_throttle_reasons() {
                let thermal = ThrottleReasons::SW_THERMAL_SLOWDOWN | ThrottleReasons::HW_THERMAL_SLOWDOWN;
                let power = ThrottleReasons::SW_POWER_CAP;
                let flag = |mask| Some(f64::from(u8::from(r.intersects(mask))));
                add("throttle-thermal", "Throttling: heat", Kind::Count, flag(thermal), None);
                add("throttle-power", "Throttling: power", Kind::Count, flag(power), None);
                let brake = flag(ThrottleReasons::HW_POWER_BRAKE_SLOWDOWN);
                add("throttle-brake", "Throttling: power supply", Kind::Count, brake, None);
            }
        }
    }
}
