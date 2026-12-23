//! What the agent says about its machine's power and heat: the [`Power`] of
//! each sample, from a [`PowerSource`]. Linux says it under `/sys`
//! ([`Sysfs`]). On Android an app may not read that, so under Termux it
//! comes from a program of its Termux:API add-on ([`TermuxApi`]).
//! Elsewhere nothing is reported.

use paapeos_core::pool::Power;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Somewhere the power and heat of a machine are read from.
pub trait PowerSource: std::fmt::Debug + Send {
    /// What it says now; `None` for a machine without a battery, or when
    /// the source says nothing.
    fn read(&mut self) -> Option<Power>;
}

/// How many samples the last temperature read stands in for, while the
/// readings have none.
const HEAT_KEPT_FOR: u8 = 3;

/// The last temperature read and how many readings have had none since. A
/// hot phone that misses one reading is not cool: a sensor, or the add-on
/// that asks Android, may fail to answer once.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Heat {
    last: Option<i32>,
    missed: u8,
}

impl Heat {
    /// `reading` as it is to be reported: without a temperature, or without
    /// anything, it carries the last one read, for [`HEAT_KEPT_FOR`]
    /// readings in a row; then that one is forgotten.
    pub(crate) fn kept(&mut self, reading: Option<Power>) -> Option<Power> {
        if let Some(read) = reading.and_then(|power| power.temperature_millicelsius) {
            *self = Heat {
                last: Some(read),
                missed: 0,
            };
            return reading;
        }
        if self.missed >= HEAT_KEPT_FOR {
            self.last = None;
        }
        let Some(last) = self.last else {
            return reading;
        };
        self.missed += 1;
        Some(Power {
            temperature_millicelsius: Some(last),
            ..reading.unwrap_or_default()
        })
    }
}

/// Where this system says its power.
#[must_use]
pub fn of_this_system() -> Box<dyn PowerSource> {
    if cfg!(target_os = "android") {
        Box::new(TermuxApi::default())
    } else {
        Box::new(Sysfs::default())
    }
}

/// `termux-battery-status`, which asks Android through the Termux:API
/// add-on. Android does not say through it whether heat slows the
/// processors down.
#[derive(Debug, Clone)]
pub struct TermuxApi {
    program: String,
    args: Vec<String>,
    wait: Duration,
}

impl Default for TermuxApi {
    /// The program on the `PATH`, given five seconds: with its package but
    /// without the add-on installed it waits for an answer that never
    /// comes, and samples must go on.
    fn default() -> TermuxApi {
        TermuxApi {
            program: "termux-battery-status".into(),
            args: Vec::new(),
            wait: Duration::from_secs(5),
        }
    }
}

impl PowerSource for TermuxApi {
    fn read(&mut self) -> Option<Power> {
        from_termux(&answer(&self.program, &self.args, self.wait)?)
    }
}

/// What a program prints, or `None` when it fails or takes longer than
/// `wait`: it is then killed. What it started ends with it.
fn answer(program: &str, args: &[String], wait: Duration) -> Option<String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().ok()?;
    let until = Instant::now() + wait;
    // The answer is a few hundred bytes, which the pipe holds meanwhile.
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                #[cfg(unix)]
                crate::exec::tree::kill_group(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    // What it started and left running may hold the pipe open, and the read
    // below would wait for that.
    #[cfg(unix)]
    crate::exec::tree::kill_group(child.id());
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    status.success().then_some(text)
}

/// Reads the answer of `termux-battery-status`. Its numbers may come as
/// text.
fn from_termux(answer: &str) -> Option<Power> {
    let value: serde_json::Value = serde_json::from_str(answer).ok()?;
    let number = |key: &str| {
        let field = value.get(key)?;
        field
            .as_f64()
            .or_else(|| field.as_str()?.trim().parse().ok())
            .filter(|number| number.is_finite())
    };
    let word = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped, or saturates
    let mut power = Power {
        battery_percent: number("percentage")
            .map(|percent| percent.round().clamp(0.0, 100.0) as u8),
        charging: match (word("plugged"), word("status")) {
            (Some("UNPLUGGED"), _) => Some(false),
            (Some(plugged), _) if plugged.starts_with("PLUGGED") => Some(true),
            (_, Some("DISCHARGING")) => Some(false),
            (_, Some("CHARGING" | "FULL")) => Some(true),
            _ => None,
        },
        temperature_millicelsius: number("temperature")
            .map(|degrees| (degrees * 1000.0).round() as i32),
        throttled: false,
    };
    // An answer without either is an error of the add-on, not a battery.
    if power.battery_percent.is_none() && power.charging.is_none() {
        return None;
    }
    if !power.valid() {
        power.temperature_millicelsius = None;
    }
    Some(power)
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
    fn the_answer_of_termux_api_is_read() {
        let unplugged = r#"{
          "present": true,
          "technology": "Li-poly",
          "health": "GOOD",
          "plugged": "UNPLUGGED",
          "status": "DISCHARGING",
          "temperature": 29.299999237060547,
          "voltage": 3893,
          "current": -412,
          "percentage": 58,
          "level": 58,
          "scale": 100
        }"#;
        assert_eq!(
            from_termux(unplugged),
            Some(Power {
                battery_percent: Some(58),
                charging: Some(false),
                temperature_millicelsius: Some(29_300),
                throttled: false,
            })
        );
        // Numbers as text; full on a charger is on external power.
        let full = r#"{"health": "GOOD", "percentage": "100", "plugged": "PLUGGED_AC",
            "status": "FULL", "temperature": "46.5"}"#;
        assert_eq!(
            from_termux(full),
            Some(Power {
                battery_percent: Some(100),
                charging: Some(true),
                temperature_millicelsius: Some(46_500),
                throttled: false,
            })
        );
        // Without `plugged`, or with a word this build does not know, the
        // status says it; nonsense from the sensor is left out.
        let odd = r#"{"percentage": 12, "plugged": "DOCK?", "status": "DISCHARGING",
            "temperature": 9000}"#;
        let power = from_termux(odd).unwrap();
        assert_eq!(power.charging, Some(false));
        assert_eq!(power.temperature_millicelsius, None);
        for not_a_battery in ["", "null", r#"{"error": "Termux:API is not installed"}"#] {
            assert_eq!(from_termux(not_a_battery), None, "{not_a_battery}");
        }
    }

    #[test]
    fn a_hot_phone_that_misses_a_reading_is_not_cool() {
        let hot = Power {
            battery_percent: Some(80),
            charging: Some(true),
            temperature_millicelsius: Some(47_000),
            throttled: false,
        };
        // A reading that fails altogether, and one without its temperature.
        for missing in [
            None,
            Some(Power {
                temperature_millicelsius: None,
                ..hot
            }),
        ] {
            let mut heat = Heat::default();
            assert_eq!(heat.kept(missing), missing, "nothing was read yet");
            assert_eq!(heat.kept(Some(hot)), Some(hot));
            let temperatures: Vec<_> = (0..5)
                .map(|_| {
                    heat.kept(missing)
                        .and_then(|power| power.temperature_millicelsius)
                })
                .collect();
            let kept = Some(47_000);
            assert_eq!(temperatures, [kept, kept, kept, None, None]);
            // The rest is what this reading said.
            let mut heat = Heat::default();
            heat.kept(Some(hot));
            let filled = heat.kept(missing).unwrap();
            assert_eq!(filled.charging, missing.and_then(|power| power.charging));
        }
        // A new reading counts from the start.
        let mut heat = Heat::default();
        for reading in [Some(hot), None, None, Some(hot), None, None, None] {
            assert!(heat.kept(reading).is_some());
        }
        assert_eq!(heat.kept(None), None);
    }

    #[test]
    fn a_phone_without_the_add_on_says_nothing() {
        let mut missing = TermuxApi {
            program: "paapeos-no-such-program".into(),
            ..TermuxApi::default()
        };
        assert_eq!(missing.read(), None);
    }

    #[cfg(unix)]
    #[test]
    fn an_add_on_that_does_not_answer_is_left_behind_with_what_it_started() {
        let shell = |script: &str, wait| TermuxApi {
            program: "sh".into(),
            args: vec!["-c".into(), script.into()],
            wait,
        };
        let long = Duration::from_secs(20);
        let power = shell(r#"echo '{"percentage": "7"}'"#, long).read();
        assert_eq!(power.unwrap().battery_percent, Some(7));
        assert_eq!(
            shell(r#"echo '{"percentage": 7}'; exit 1"#, long).read(),
            None
        );

        // One that answers and leaves a process behind with its output open.
        let asked = Instant::now();
        let power = shell(r#"sleep 60 & echo '{"percentage": 7}'"#, long).read();
        assert_eq!(power.unwrap().battery_percent, Some(7));
        assert!(asked.elapsed() < long);

        let dir = TempDir::new("termux-api");
        let pid = dir.0.join("pid");
        let script = format!("sleep 60 & echo $! > '{}'; wait", pid.display());
        let asked = Instant::now();
        assert_eq!(shell(&script, Duration::from_secs(1)).read(), None);
        assert!(asked.elapsed() < Duration::from_secs(20));
        let pid = std::fs::read_to_string(pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while crate::exec::tree::alive(pid) {
            assert!(Instant::now() < until, "{pid} was left running");
            std::thread::sleep(Duration::from_millis(50));
        }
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
