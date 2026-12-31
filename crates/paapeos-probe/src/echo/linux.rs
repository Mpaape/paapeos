//! The unprivileged ICMP socket, and the time the kernel stamps on each packet
//! it receives: not the time this program was woken.

use super::{Echo, HEADERS};
use nix::sys::socket::{getsockopt, recvmsg, setsockopt, sockopt, ControlMessageOwned, MsgFlags};
use nix::sys::time::TimeSpec;
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::io::IoSliceMut;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Echo request and echo reply, as ICMP numbers them.
const REQUEST: u8 = 8;
const REPLY: u8 = 0;

pub(crate) struct Pinger {
    socket: Socket,
    next: u16,
    packet: Vec<u8>,
    answer: Vec<u8>,
    control: Vec<u8>,
}

impl Pinger {
    /// Echoes to `target`.
    ///
    /// # Errors
    ///
    /// When the system refuses the socket.
    pub(crate) fn to(target: Ipv4Addr) -> Result<Pinger, String> {
        let open = || -> std::io::Result<Socket> {
            let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4))?;
            setsockopt(&socket, sockopt::ReceiveTimestampns, &true)?;
            socket.connect(&SockAddr::from(SocketAddrV4::new(target, 0)))?;
            Ok(socket)
        };
        let socket = open().map_err(|error| match error.kind() {
            std::io::ErrorKind::PermissionDenied => {
                "echoes are not allowed here: net.ipv4.ping_group_range leaves this account out"
                    .to_string()
            }
            _ => format!("no echo can be sent: {error}"),
        })?;
        Ok(Pinger {
            socket,
            next: 0,
            packet: Vec::new(),
            answer: vec![0; 2048],
            control: nix::cmsg_space!(TimeSpec),
        })
    }

    /// The next packet for the socket: its number and when the kernel had it.
    fn receive(&mut self) -> nix::Result<(bool, Option<Duration>)> {
        let mut room = [IoSliceMut::new(&mut self.answer)];
        let (length, stamp) = {
            let got = recvmsg::<()>(
                self.socket.as_raw_fd(),
                &mut room,
                Some(self.control.as_mut_slice()),
                MsgFlags::empty(),
            )?;
            let stamp = got.cmsgs()?.find_map(|one| match one {
                ControlMessageOwned::ScmTimestampns(at) => {
                    let seconds = u64::try_from(at.tv_sec()).ok()?;
                    let nanos = u32::try_from(at.tv_nsec()).ok()?;
                    Some(Duration::new(seconds, nanos))
                }
                _ => None,
            });
            (got.bytes, stamp)
        };
        let ours =
            length >= 8 && self.answer[0] == REPLY && self.answer[6..8] == self.next.to_be_bytes();
        Ok((ours, stamp))
    }
}

impl Echo for Pinger {
    fn echo(&mut self, size: u16, wait: Duration) -> Option<Duration> {
        self.next = self.next.wrapping_add(1);
        self.packet.clear();
        self.packet.resize(8 + usize::from(size), 0);
        self.packet[0] = REQUEST;
        // The kernel writes the identifier and the sum.
        self.packet[6..8].copy_from_slice(&self.next.to_be_bytes());
        let (begun, sent) = (Instant::now(), SystemTime::now());
        self.socket.send(&self.packet).ok()?;
        loop {
            let left = wait.checked_sub(begun.elapsed())?;
            if left.is_zero() {
                return None;
            }
            self.socket.set_read_timeout(Some(left)).ok()?;
            let (ours, stamp) = match self.receive() {
                Ok(got) => got,
                Err(nix::errno::Errno::EINTR) => continue,
                Err(_) => return None,
            };
            let took = begun.elapsed();
            if !ours {
                continue;
            }
            let sent = sent.duration_since(UNIX_EPOCH).ok()?;
            // A clock that was set meanwhile makes the stamp worthless.
            let stamped = stamp.and_then(|stamp| stamp.checked_sub(sent));
            return Some(stamped.filter(|stamped| *stamped <= took).unwrap_or(took));
        }
    }

    fn largest(&self) -> u16 {
        let whole = getsockopt(&self.socket, sockopt::IpMtu).unwrap_or(0);
        u16::try_from(whole)
            .unwrap_or(u16::MAX)
            .saturating_sub(HEADERS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_answers_itself_where_echoes_are_allowed() {
        let mut pinger = match Pinger::to(Ipv4Addr::LOCALHOST) {
            Ok(pinger) => pinger,
            // Said, and not a failure: the range is the administrator's.
            Err(why) => return assert!(why.contains("ping_group_range"), "{why}"),
        };
        assert!(pinger.largest() >= 1456);
        for size in [56, 1456] {
            let took = pinger.echo(size, Duration::from_secs(1));
            assert!(took.is_some_and(|took| took < Duration::from_secs(1)));
        }
    }
}
