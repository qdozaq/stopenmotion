//! Which addresses this computer has in the local network.

use std::io::{ErrorKind, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

use if_addrs::{IfAddr, Interface};

/// Most addresses to use at once.
const MAX: usize = 12;

/// Addresses that a phone in the same network may reach.
pub fn addresses() -> Vec<IpAddr> {
    let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
    let mut found: Vec<IpAddr> = interfaces.iter().filter_map(usable).collect();
    // IPv4 first: the browser tries addresses in this order, and there may be many of IPv6.
    found.sort_by_key(|ip| (ip.is_ipv6(), *ip));
    found.dedup();
    found.truncate(MAX);
    found
}

fn usable(interface: &Interface) -> Option<IpAddr> {
    // Point to point is how a VPN looks. A phone is not at its other end.
    if !interface.is_oper_up() || interface.is_p2p() || interface.is_loopback() {
        return None;
    }
    match &interface.addr {
        IfAddr::V4(v4) => {
            let ip = v4.ip;
            // A network of one address has no room for a phone; some VPNs look like this.
            let usable = !ip.is_link_local() && !ip.is_unspecified() && v4.prefixlen < 32;
            usable.then_some(ip.into())
        }
        IfAddr::V6(v6) => {
            // Link-local ones do not work without naming the interface, which the phone cannot.
            let usable = !v6.ip.is_unicast_link_local() && !v6.ip.is_unspecified();
            usable.then_some(v6.ip.into())
        }
    }
}

/// Whether who comes from the network is cut off before they reach the app that listens at this address. Found
/// out by trying it: the app says nothing until it is spoken to, and a firewall hangs up at once. macOS does not
/// tell otherwise; its own tool calls a program allowed that is not. Without a connection nothing is known: the
/// network may just have gone. And once may be an accident.
pub fn is_cut_off(door: SocketAddr) -> bool {
    hangs_up(door) && hangs_up(door)
}

fn hangs_up(door: SocketAddr) -> bool {
    const PATIENCE: Duration = Duration::from_millis(700);
    let Ok(mut stream) = TcpStream::connect_timeout(&door, PATIENCE) else { return false };
    if stream.set_read_timeout(Some(PATIENCE)).is_err() {
        return false;
    }
    match stream.read(&mut [0]) {
        Ok(count) => count == 0,
        Err(error) => !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted),
    }
}

/// The one to be opened in the browser of the phone.
pub fn page_address(addresses: &[IpAddr]) -> Option<Ipv4Addr> {
    let v4 = addresses.iter().filter_map(|ip| match ip {
        IpAddr::V4(ip) => Some(*ip),
        IpAddr::V6(_) => None,
    });
    let to_internet = way_out();
    v4.min_by_key(|ip| (Some(*ip) != to_internet, !ip.is_private(), rank(*ip)))
}

/// Home networks before those that virtual machines and containers like to use.
fn rank(ip: Ipv4Addr) -> u8 {
    match ip.octets() {
        [192, 168, 64 | 65 | 99 | 122, _] => 3,
        [192, 168, ..] => 0,
        [10, ..] => 1,
        _ => 2,
    }
}

/// The address that this computer uses for the internet. Sends nothing.
fn way_out() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // An address that belongs to nobody (RFC 5737).
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn choose(addresses: &[&str]) -> Option<String> {
        let addresses: Vec<IpAddr> = addresses.iter().map(|a| a.parse().unwrap()).collect();
        page_address(&addresses).map(|ip| ip.to_string())
    }

    #[test]
    fn a_door_that_hangs_up_is_cut_off() {
        let door = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = door.local_addr().unwrap();
        // Nobody answers yet, which is how the app waits for a phone to speak first.
        assert!(!is_cut_off(at));
        let firewall = std::thread::spawn(move || door.incoming().take(3).for_each(drop));
        assert!(is_cut_off(at));
        // Once is not enough.
        assert!(!is_cut_off(at));
        firewall.join().unwrap();
        assert!(!is_cut_off(at), "nobody listens, which says nothing");
    }

    #[test]
    fn prefers_the_home_network() {
        // None of these is the address of this computer in the test network.
        assert_eq!(
            choose(&["198.51.100.7", "10.211.55.2", "192.168.64.1", "192.168.255.77"]),
            Some("192.168.255.77".into())
        );
        assert_eq!(choose(&["fd00::1"]), None);
        assert_eq!(choose(&[]), None);
    }

    #[test]
    fn lists_no_loopback_and_no_link_local_addresses() {
        for ip in addresses() {
            assert!(!ip.is_loopback() && !ip.is_unspecified(), "{ip}");
            assert!(!ip.to_string().starts_with("169.254."), "{ip}");
            assert!(!ip.to_string().starts_with("fe80"), "{ip}");
        }
    }
}
