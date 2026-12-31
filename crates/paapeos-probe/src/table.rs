//! The system's table of neighbours, as each system writes it.

use paapeos_core::detect::report::{real, Neighbour, Seat, NEIGHBOURS_MAX};
use paapeos_core::detect::MacAddr;
use std::net::Ipv4Addr;

/// The neighbours in `text`: any line with an address and a hardware address,
/// as `/proc/net/arp` and `arp -a` write them in every language. An entry that
/// Linux marks as not complete is none.
fn read(text: &str) -> Vec<Neighbour> {
    let line = |line: &str| {
        let words = || line.split_whitespace();
        if words().any(|word| word == "0x0") {
            return None;
        }
        let bare = |word: &str| word.trim_matches(['(', ')']).parse::<Ipv4Addr>().ok();
        let hardware = |word: &str| word.replace('-', ":").parse::<MacAddr>().ok();
        let one = Neighbour {
            address: words().find_map(bare)?,
            hardware: words().find_map(hardware)?,
        };
        real(one.hardware).then_some(one)
    };
    text.lines().filter_map(line).collect()
}

/// Whom this machine has met on the network of `seat`, itself left out.
pub(crate) fn neighbours(seat: &Seat) -> Vec<Neighbour> {
    let mut all: Vec<Neighbour> = read(&text(seat))
        .into_iter()
        .filter(|one| seat.reaches(one.address) && one.hardware != seat.hardware)
        .collect();
    all.sort_unstable();
    all.dedup();
    all.truncate(NEIGHBOURS_MAX);
    all
}

#[cfg(target_os = "linux")]
fn text(_: &Seat) -> String {
    std::fs::read_to_string("/proc/net/arp").unwrap_or_default()
}

/// Only the entries of the interface that has the address of `seat`.
#[cfg(windows)]
fn text(seat: &Seat) -> String {
    use std::os::windows::process::CommandExt;
    /// Without a window of its own.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let asked = std::process::Command::new("arp")
        .args(["-a", "-N", &seat.address.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    asked.map_or_else(
        |_| String::new(),
        |out| String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[cfg(not(any(target_os = "linux", windows)))]
fn text(_: &Seat) -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> Vec<String> {
        let one = |one: Neighbour| format!("{} {}", one.address, one.hardware);
        read(text).into_iter().map(one).collect()
    }

    #[test]
    fn the_tables_of_linux_and_windows_are_read() {
        let linux = "\
IP address       HW type     Flags       HW address            Mask     Device
192.0.2.1        0x1         0x2         00:00:5e:00:53:01     *        eth0
192.0.2.7        0x1         0x0         00:00:5e:00:53:07     *        eth0
192.0.2.8        0x1         0x2         00:00:00:00:00:00     *        eth0
";
        assert_eq!(seen(linux), ["192.0.2.1 00:00:5e:00:53:01"]);
        let windows = "\r
Interface: 192.0.2.30 --- 0x5\r
  Endere\u{e7}o IP           Endere\u{e7}o f\u{ed}sico      Tipo\r
  192.0.2.1             00-00-5e-00-53-01     din\u{e2}mico\r
  192.0.2.255           ff-ff-ff-ff-ff-ff     est\u{e1}tico\r
  224.0.0.251           01-00-5e-00-00-fb     est\u{e1}tico\r
";
        assert_eq!(seen(windows), ["192.0.2.1 00:00:5e:00:53:01"]);
        assert!(seen("nothing here").is_empty());
    }
}
