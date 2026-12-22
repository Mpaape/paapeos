//! What the agent says about its machine's power and heat: the [`Power`] of
//! each sample, from a [`PowerSource`]. Linux says it under `/sys`
//! ([`Sysfs`]); elsewhere nothing is reported.

use paapeos_core::pool::Power;
use std::path::{Path, PathBuf};

/// Somewhere the power and heat of a machine are read from.
pub trait PowerSource: std::fmt::Debug + Send {
    /// What it says now; `None` for a machine without a battery, or when
    /// the source says nothing.
    fn read(&mut self) -> Option<Power>;
}

/// The files of `sys/class/power_supply` and `sys/class/thermal` under a
/// root directory, `/` on a running Linux.
#[derive(Debug, Clone)]
pub struct Sysfs(PathBuf);

impl Sysfs {
    /// The files under `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Sysfs {
        Sysfs(root.into())
    }
}

impl Default for Sysfs {
    /// The running system's: a system without `/sys` says nothing.
    fn default() -> Sysfs {
        Sysfs::new("/")
    }
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
}

fn number(path: &Path) -> Option<i32> {
    read(path)?.parse().ok()
}

/// The entries of a directory of `/sys/class`, in a stable order.
fn entries(directory: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    entries
}

impl PowerSource for Sysfs {
    /// The mean charge of the machine's batteries and the hottest of them.
    /// It is on external power when a charger is online, or no battery is
    /// discharging.
    fn read(&mut self) -> Option<Power> {
        let class = self.0.join("sys/class");
        let (mut batteries, mut charges) = (0, Vec::new());
        let (mut charger, mut discharging, mut on_power) = (false, false, false);
        let mut temperature = None;
        for supply in entries(&class.join("power_supply")) {
            let Some(kind) = read(&supply.join("type")) else {
                continue;
            };
            if kind != "Battery" {
                charger |= number(&supply.join("online")).is_some_and(|online| online > 0);
                continue;
            }
            // A mouse or a headset has a battery too, which is not the
            // machine's.
            if read(&supply.join("scope")).is_some_and(|scope| scope == "Device") {
                continue;
            }
            batteries += 1;
            // A device that runs without its battery runs on its charger.
            if number(&supply.join("present")) == Some(0) {
                on_power = true;
                continue;
            }
            charges.extend(number(&supply.join("capacity")).map(|charge| charge.clamp(0, 100)));
            match read(&supply.join("status")).as_deref() {
                Some("Discharging") => discharging = true,
                Some("Charging" | "Full" | "Not charging") => on_power = true,
                _ => {}
            }
            // In tenths of a degree.
            temperature = temperature
                .max(number(&supply.join("temp")).map(|tenths| tenths.saturating_mul(100)));
        }
        if batteries == 0 {
            return None;
        }
        let count = i32::try_from(charges.len()).ok().filter(|count| *count > 0);
        let thermal = class.join("thermal");
        let mut power = Power {
            battery_percent: count
                .and_then(|count| u8::try_from(charges.iter().sum::<i32>() / count).ok()),
            charging: if charger {
                Some(true)
            } else if discharging {
                Some(false)
            } else {
                on_power.then_some(true)
            },
            temperature_millicelsius: temperature.or_else(|| battery_zone(&thermal)),
            throttled: throttled(&thermal),
        };
        // A sensor that answers nonsense must not have the whole sample
        // refused.
        if !power.valid() {
            power.temperature_millicelsius = None;
        }
        Some(power)
    }
}

/// The temperature of the thermal zone named after the battery, for a
/// battery that does not say its own. Zones are in thousandths of a degree.
/// The processor's zones are not read: they run far hotter than a battery
/// may, and their throttling says when that is too much.
fn battery_zone(thermal: &Path) -> Option<i32> {
    entries(thermal)
        .into_iter()
        .filter(|zone| {
            read(&zone.join("type"))
                .is_some_and(|kind| kind.to_ascii_lowercase().contains("battery"))
        })
        .filter_map(|zone| number(&zone.join("temp")))
        .max()
}

/// Whether the kernel holds a processor back to cool it: a cooling device
/// of the processor's speed that is not at rest.
fn throttled(thermal: &Path) -> bool {
    entries(thermal).into_iter().any(|device| {
        read(&device.join("type")).is_some_and(|kind| {
            let kind = kind.to_ascii_lowercase();
            kind.contains("cpufreq") || kind == "processor"
        }) && number(&device.join("cur_state")).is_some_and(|state| state > 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TempDir;

    /// A made-up root directory, removed when the test is done.
    struct Tree(TempDir);

    impl Tree {
        fn new(name: &str) -> Tree {
            Tree(TempDir::new(name))
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0 .0.join("sys/class").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("{text}\n")).unwrap();
        }

        fn read(&self) -> Option<Power> {
            Sysfs::new(&self.0 .0).read()
        }
    }

    /// A phone under a mainline Linux, running on its battery.
    fn phone(name: &str) -> Tree {
        let tree = Tree::new(name);
        for (file, text) in [
            ("battery/type", "Battery"),
            ("battery/capacity", "73"),
            ("battery/status", "Discharging"),
            ("battery/temp", "318"),
            ("charger/type", "USB"),
            ("charger/online", "0"),
            // A paired mouse, which is not the machine's battery.
            ("hid-mouse/type", "Battery"),
            ("hid-mouse/scope", "Device"),
            ("hid-mouse/capacity", "5"),
        ] {
            tree.write(&format!("power_supply/{file}"), text);
        }
        tree
    }

    #[test]
    fn the_battery_is_read_from_sys() {
        assert_eq!(Tree::new("empty").read(), None);
        let tree = phone("battery");
        assert_eq!(
            tree.read(),
            Some(Power {
                battery_percent: Some(73),
                charging: Some(false),
                temperature_millicelsius: Some(31_800),
                throttled: false,
            })
        );
        tree.write("power_supply/charger/online", "1");
        assert_eq!(tree.read().unwrap().charging, Some(true));
        // Taken out, the phone runs on its charger.
        tree.write("power_supply/battery/present", "0");
        let power = tree.read().unwrap();
        assert_eq!((power.battery_percent, power.charging), (None, Some(true)));
    }

    #[test]
    fn heat_is_read_from_the_thermal_zones_and_cooling_devices() {
        let tree = phone("thermal");
        std::fs::remove_file(tree.0 .0.join("sys/class/power_supply/battery/temp")).unwrap();
        for (file, text) in [
            ("thermal_zone0/type", "cpu-thermal"),
            ("thermal_zone0/temp", "71000"),
            ("thermal_zone1/type", "Battery"),
            ("thermal_zone1/temp", "46200"),
            ("cooling_device0/type", "thermal-cpufreq-0"),
            ("cooling_device0/cur_state", "0"),
        ] {
            tree.write(&format!("thermal/{file}"), text);
        }
        let power = tree.read().unwrap();
        assert_eq!(power.temperature_millicelsius, Some(46_200));
        assert!(!power.throttled);
        tree.write("thermal/cooling_device0/cur_state", "3");
        assert!(tree.read().unwrap().throttled);
        // Nonsense from a sensor is left out, not sent.
        tree.write("thermal/thermal_zone1/temp", "900000");
        assert_eq!(tree.read().unwrap().temperature_millicelsius, None);
    }
}
