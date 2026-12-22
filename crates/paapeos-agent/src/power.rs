//! What the agent says about its machine's power: the battery of each
//! sample, and whether the machine is a phone.
//!
//! Linux says both under `/sys`. On Android an app may not read that, so
//! under a terminal app the battery comes from `termux-battery-status`, the
//! program of the Termux:API add-on. Other systems report no battery.

use paapeos_core::pool::Battery;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long `termux-battery-status` may take: without its add-on installed
/// it waits for an answer that never comes, and samples must go on.
const TERMUX_WAIT: Duration = Duration::from_secs(5);

/// The battery of this machine; `None` when it has none, or the system does
/// not say.
#[must_use]
pub fn battery() -> Option<Battery> {
    if cfg!(target_os = "android") {
        termux().or_else(|| from_sys(Path::new("/sys")))
    } else if cfg!(target_os = "linux") {
        from_sys(Path::new("/sys"))
    } else {
        None
    }
}

/// Whether this machine is a phone: any Android under a terminal app, or a
/// Linux whose device tree or `/etc/machine-info` calls it a handset.
#[must_use]
pub fn is_phone() -> bool {
    cfg!(target_os = "android") || (cfg!(target_os = "linux") && is_handset(Path::new("/")))
}

fn is_handset(root: &Path) -> bool {
    let tree = read(&root.join("sys/firmware/devicetree/base/chassis-type"));
    // A device tree string ends in a zero byte.
    tree.is_some_and(|text| text.trim_end_matches('\0') == "handset")
        || read(&root.join("etc/machine-info")).is_some_and(|info| {
            info.lines().any(|line| {
                line.strip_prefix("CHASSIS=")
                    .is_some_and(|value| value.trim_matches(['"', '\'']) == "handset")
            })
        })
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
fn entries(directory: &Path) -> Vec<std::path::PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    entries
}

/// The battery as `sys` (the `/sys` directory) describes it: the mean charge
/// of the machine's batteries and the hottest of them. It is on external
/// power when a charger is online, or no battery is discharging.
fn from_sys(sys: &Path) -> Option<Battery> {
    let mut charges = Vec::new();
    let mut discharging = false;
    let mut charger = false;
    let mut temperature = None;
    for supply in entries(&sys.join("class/power_supply")) {
        let Some(kind) = read(&supply.join("type")) else {
            continue;
        };
        if kind != "Battery" {
            charger |= number(&supply.join("online")).is_some_and(|online| online > 0);
            continue;
        }
        // A mouse or a headset has a battery too, which is not the
        // machine's.
        if read(&supply.join("scope")).is_some_and(|scope| scope == "Device")
            || number(&supply.join("present")) == Some(0)
        {
            continue;
        }
        let Some(charge) = number(&supply.join("capacity")) else {
            continue;
        };
        charges.push(charge.clamp(0, 100));
        discharging |= read(&supply.join("status")).is_some_and(|status| status == "Discharging");
        // In tenths of a degree.
        temperature =
            temperature.max(number(&supply.join("temp")).map(|tenths| tenths.saturating_mul(100)));
    }
    let count = i32::try_from(charges.len())
        .ok()
        .filter(|count| *count > 0)?;
    let battery = Battery {
        percent: u8::try_from(charges.iter().sum::<i32>() / count).ok()?,
        plugged: charger || !discharging,
        temperature_millicelsius: temperature.or_else(|| battery_zone(sys)),
    };
    // A sensor that answers nonsense must not have the whole sample refused.
    Some(Battery {
        temperature_millicelsius: battery.temperature_millicelsius.filter(|_| battery.valid()),
        ..battery
    })
}

/// The temperature of the thermal zone named after the battery, for a
/// battery that does not say its own. Zones are in thousandths of a degree.
fn battery_zone(sys: &Path) -> Option<i32> {
    entries(&sys.join("class/thermal"))
        .into_iter()
        .filter(|zone| {
            read(&zone.join("type"))
                .is_some_and(|kind| kind.to_ascii_lowercase().contains("battery"))
        })
        .filter_map(|zone| number(&zone.join("temp")))
        .max()
}

/// Asks Termux:API, giving up after [`TERMUX_WAIT`].
fn termux() -> Option<Battery> {
    let mut child = Command::new("termux-battery-status")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + TERMUX_WAIT;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut answer = String::new();
    child.stdout.take()?.read_to_string(&mut answer).ok()?;
    from_termux(&answer)
}

/// Reads the answer of `termux-battery-status`. Its numbers may come as
/// text.
fn from_termux(answer: &str) -> Option<Battery> {
    let value: serde_json::Value = serde_json::from_str(answer).ok()?;
    let number = |key: &str| {
        let field = value.get(key)?;
        field
            .as_f64()
            .or_else(|| field.as_str()?.parse().ok())
            .filter(|number| number.is_finite())
    };
    let word = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped or bounded
    let battery = Battery {
        percent: number("percentage")?.round().clamp(0.0, 100.0) as u8,
        plugged: match word("plugged") {
            Some(plugged) => plugged != "UNPLUGGED",
            None => word("status")? != "DISCHARGING",
        },
        temperature_millicelsius: number("temperature")
            .map(|degrees| (degrees * 1000.0).round() as i32),
    };
    Some(Battery {
        temperature_millicelsius: battery.temperature_millicelsius.filter(|_| battery.valid()),
        ..battery
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty directory of this test, removed when the test is done.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path =
                std::env::temp_dir().join(format!("paapeos-power-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("{text}\n")).unwrap();
    }

    /// A phone under a mainline Linux, running on its battery.
    fn phone(sys: &Path) {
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
            write(sys, &format!("class/power_supply/{file}"), text);
        }
    }

    #[test]
    fn the_battery_is_read_from_sys() {
        let sys = Scratch::new("sys");
        assert_eq!(from_sys(sys.path()), None);
        phone(sys.path());
        assert_eq!(
            from_sys(sys.path()),
            Some(Battery {
                percent: 73,
                plugged: false,
                temperature_millicelsius: Some(31_800),
            })
        );
        write(sys.path(), "class/power_supply/charger/online", "1");
        assert!(from_sys(sys.path()).unwrap().plugged);
    }

    #[test]
    fn a_battery_without_a_temperature_takes_its_thermal_zone() {
        let sys = Scratch::new("zone");
        phone(sys.path());
        std::fs::remove_file(sys.path().join("class/power_supply/battery/temp")).unwrap();
        for (zone, kind, temperature) in [
            ("thermal_zone0", "cpu-thermal", "71000"),
            ("thermal_zone1", "Battery", "46200"),
        ] {
            write(sys.path(), &format!("class/thermal/{zone}/type"), kind);
            write(
                sys.path(),
                &format!("class/thermal/{zone}/temp"),
                temperature,
            );
        }
        let battery = from_sys(sys.path()).unwrap();
        assert_eq!(battery.hot(), Some(46_200));
        // Nonsense from a sensor is left out, not sent.
        write(sys.path(), "class/thermal/thermal_zone1/temp", "900000");
        assert_eq!(from_sys(sys.path()).unwrap().temperature_millicelsius, None);
    }

    #[test]
    fn a_handset_says_it_is_one() {
        let root = Scratch::new("handset");
        assert!(!is_handset(root.path()));
        write(root.path(), "etc/machine-info", "CHASSIS=\"handset\"");
        assert!(is_handset(root.path()));
        std::fs::remove_file(root.path().join("etc/machine-info")).unwrap();
        let tree = root
            .path()
            .join("sys/firmware/devicetree/base/chassis-type");
        std::fs::create_dir_all(tree.parent().unwrap()).unwrap();
        std::fs::write(tree, b"handset\0").unwrap();
        assert!(is_handset(root.path()));
    }

    #[test]
    fn the_answer_of_termux_api_is_read() {
        let answer = r#"{"present": true, "health": "GOOD", "plugged": "UNPLUGGED",
            "status": "DISCHARGING", "temperature": 29.299999, "percentage": 58}"#;
        assert_eq!(
            from_termux(answer),
            Some(Battery {
                percent: 58,
                plugged: false,
                temperature_millicelsius: Some(29_300),
            })
        );
        // Numbers as text, on a charger.
        let answer = r#"{"plugged": "PLUGGED_AC", "temperature": "46.5", "percentage": "100"}"#;
        let battery = from_termux(answer).unwrap();
        assert!(battery.plugged);
        assert_eq!((battery.percent, battery.hot()), (100, Some(46_500)));
        assert_eq!(from_termux(r#"{"error": "not installed"}"#), None);
        assert_eq!(from_termux(""), None);
    }
}
