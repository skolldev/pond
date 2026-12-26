//! Being found by others on the network, and finding them.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV6, UdpSocket};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use if_addrs::{IfAddr, Interface};
use mdns_sd::{IfKind, ResolvedService, ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::api::{DeviceKind, Me, PeerId};
use crate::engine::Pond;
use crate::home::hex;
use crate::names;
use crate::peers::Announcement;

const SERVICE: &str = "_pond._tcp.local.";
const VERSION: &str = "1";
/// How long to wait for the goodbye to go out.
const GOODBYE: Duration = Duration::from_millis(300);

pub struct Discovery {
    daemon: ServiceDaemon,
}

impl Discovery {
    /// `None` if the system doesn't let us.
    pub fn start(pond: &Arc<Pond>, me: &Me) -> Option<Self> {
        let daemon = ServiceDaemon::new().ok()?;
        let is_local = pond.tuning.loopback;
        if is_local {
            let _ = daemon.disable_interface(IfKind::All);
            let _ = daemon.enable_interface(IfKind::LoopbackV4);
        } else {
            let _ = daemon.disable_interface(vec![IfKind::LoopbackV4, IfKind::LoopbackV6]);
        }
        let events = daemon.browse(SERVICE).ok()?;
        let discovery = Self { daemon };
        discovery.announce(me, pond.port);
        let pond = Arc::downgrade(pond);
        thread::spawn(move || {
            let mut names = HashMap::new();
            // Ends when the daemon does.
            while let Ok(event) = events.recv() {
                let Some(pond) = pond.upgrade() else { return };
                match event {
                    ServiceEvent::ServiceResolved(service) => {
                        if let Some(announcement) = read(&service, is_local) {
                            names.insert(service.get_fullname().to_string(), announcement.id);
                            pond.announced(announcement);
                        }
                    }
                    ServiceEvent::ServiceRemoved(_, name) => {
                        if let Some(id) = names.remove(&name) {
                            pond.unannounced(id);
                        }
                    }
                    _ => {}
                }
            }
        });
        Some(discovery)
    }

    /// Tells the network who we are, or what is new about us.
    pub fn announce(&self, me: &Me, port: u16) {
        let id = hex(&me.id.0);
        // The key makes the name one of a kind, so nobody has to be asked whether it is free.
        let label = format!("pond-{}", &id[..16]);
        let properties = [
            ("v", VERSION),
            ("id", id.as_str()),
            ("name", within(&me.name, 200)),
            (
                "kind",
                match me.kind {
                    DeviceKind::Laptop => "laptop",
                    DeviceKind::Desktop => "desktop",
                },
            ),
        ];
        let host = format!("{label}.local.");
        if let Ok(service) = ServiceInfo::new(SERVICE, &label, &host, "", port, &properties[..]) {
            let mut service = service.enable_addr_auto();
            service.set_requires_probe(false);
            let _ = self.daemon.register(service);
        }
    }

    /// Says goodbye, and stops.
    pub fn stop(self, me: PeerId) {
        let name = format!("pond-{}.{SERVICE}", &hex(&me.0)[..16]);
        if let Ok(done) = self.daemon.unregister(&name) {
            let _ = done.recv_timeout(GOODBYE);
        }
        if let Ok(done) = self.daemon.shutdown() {
            let _ = done.recv_timeout(GOODBYE);
        }
    }
}

/// The start of `text`, in at most so many bytes.
fn within(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn read(service: &ResolvedService, is_local: bool) -> Option<Announcement> {
    let port = service.get_port();
    let text = |key| service.get_property_val_str(key);
    Some(Announcement {
        id: read_id(text("id")?)?,
        ours: text("v") == Some(VERSION),
        name: names::device(text("name").unwrap_or_default()),
        kind: match text("kind") {
            Some("laptop") => DeviceKind::Laptop,
            _ => DeviceKind::Desktop,
        },
        addresses: {
            let mut addresses: Vec<_> = service
                .get_addresses()
                .iter()
                .filter(|address| address.is_loopback() == is_local)
                .map(|address| socket_address(address, port))
                .collect();
            // IPv4 first: it is there on every home network, and never needs a scope.
            addresses.sort_by_key(|address| (address.is_ipv6(), *address));
            addresses
        },
    })
}

fn socket_address(address: &ScopedIp, port: u16) -> SocketAddr {
    match address {
        ScopedIp::V6(v6) if v6.addr().is_unicast_link_local() => {
            SocketAddrV6::new(*v6.addr(), port, 0, v6.scope_id().index).into()
        }
        other => SocketAddr::new(other.to_ip_addr(), port),
    }
}

fn read_id(text: &str) -> Option<PeerId> {
    let text = text.as_bytes();
    if text.len() != 64 {
        return None;
    }
    let digit = |byte: u8| char::from(byte).to_digit(16).map(|digit| digit as u8);
    let mut id = [0; 32];
    for (byte, pair) in id.iter_mut().zip(text.as_chunks::<2>().0) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(PeerId(id))
}

/// The interfaces that other people's devices can be behind.
fn usable() -> Vec<Interface> {
    let mut interfaces = if_addrs::get_if_addrs().unwrap_or_default();
    interfaces.retain(|interface| {
        let is_apples_own = ["awdl", "llw"]
            .iter()
            .any(|prefix| interface.name.starts_with(prefix));
        interface.is_oper_up() && !interface.is_loopback() && !interface.is_p2p() && !is_apples_own
    });
    interfaces
}

/// Where others can reach us, the address to read out to somebody first.
pub fn addresses(port: u16) -> Vec<SocketAddr> {
    let mut addresses: Vec<_> = usable()
        .iter()
        .map(Interface::ip)
        // These need the name of an interface on the other computer to be of any use.
        .filter(|ip| !matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local()))
        .map(|ip| SocketAddr::new(ip, port))
        .collect();
    let is_last_resort = |ip: IpAddr| matches!(ip, IpAddr::V4(v4) if v4.is_link_local());
    addresses.sort_by_key(|address| (address.is_ipv6(), is_last_resort(address.ip()), *address));
    addresses.dedup();
    addresses
}

/// Whether the system lets us ask everybody. On a Mac the user decides that, and a refusal shows
/// only in that nothing can be sent.
pub fn can_ask() -> bool {
    /// "Who offers `_pond._tcp`?", with a wish for a direct answer, so that nobody else is
    /// bothered.
    const QUESTION: &[u8] = b"\0\0\0\0\0\x01\0\0\0\0\0\0\x05_pond\x04_tcp\x05local\0\0\x0c\x80\x01";
    let ask = |ip: Ipv4Addr| -> io::Result<usize> {
        let socket = UdpSocket::bind((ip, 0))?;
        let socket = socket2::Socket::from(socket);
        socket.set_multicast_if_v4(&ip)?;
        UdpSocket::from(socket).send_to(QUESTION, (Ipv4Addr::new(224, 0, 0, 251), 5353))
    };
    let mut v4 = usable()
        .into_iter()
        .filter_map(|interface| match interface.addr {
            IfAddr::V4(address) => Some(address.ip),
            IfAddr::V6(_) => None,
        })
        .peekable();
    // With IPv6 only there is nothing to go by, and no reason to complain.
    v4.peek().is_none() || v4.any(|ip| ask(ip).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_read_as_it_is_written_and_nothing_else_is() {
        let id = PeerId([0xab; 32]);
        assert_eq!(read_id(&hex(&id.0)), Some(id));
        assert_eq!(read_id(&"é".repeat(32)), None);
        assert_eq!(read_id(&"g".repeat(64)), None);
        assert_eq!(read_id("ab"), None);
    }

    #[test]
    fn a_long_name_is_cut_between_letters() {
        assert_eq!(within("aé", 2), "a");
        assert_eq!(within("aé", 3), "aé");
    }
}
