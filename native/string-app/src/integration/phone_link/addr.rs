//! Who may connect: the person's own devices on Tailscale, and this PC itself.
use std::net::{IpAddr, Ipv4Addr, UdpSocket};

/// Tailscale's IPv4 range, 100.64.0.0/10.
fn tailscale(a: Ipv4Addr) -> bool {
    let [first, second, ..] = a.octets();
    first == 100 && second & 0xC0 == 64
}

/// A Tailscale address (100.64.0.0/10 or fd7a:115c:a1e0::/48, IPv4-mapped forms included) or loopback.
pub fn allowed(peer: IpAddr) -> bool {
    match peer {
        IpAddr::V4(a) => a.is_loopback() || tailscale(a),
        IpAddr::V6(a) => {
            a.is_loopback()
                || a.to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || tailscale(v4))
                || a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0]
        }
    }
}

/// The address itself when it's this PC's Tailscale IPv4 address.
pub fn pick(local: IpAddr) -> Option<Ipv4Addr> {
    match local {
        IpAddr::V4(a) if tailscale(a) => Some(a),
        _ => None,
    }
}

/// This PC's Tailscale IPv4 address: the local end of a route towards Tailscale's own 100.100.100.100. Connecting a
/// UDP socket sends nothing. None when Tailscale isn't running (the route then leaves by another network).
pub fn tailscale_v4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket
        .connect((Ipv4Addr::new(100, 100, 100, 100), 53))
        .ok()?;
    pick(socket.local_addr().ok()?.ip())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn allows_tailscale_and_loopback() {
        for a in [
            "100.64.0.1",
            "100.127.255.254",
            "127.0.0.1",
            "::1",
            "fd7a:115c:a1e0::1",
            "::ffff:100.100.1.2",
        ] {
            assert!(allowed(ip(a)), "{a}");
        }
    }

    #[test]
    fn refuses_everything_else() {
        for a in [
            "100.63.255.255",
            "100.128.0.0",
            "192.168.1.20",
            "10.0.0.5",
            "0.0.0.0",
            "fd7a:115c:a1e1::1",
            "2001:db8::1",
            "::ffff:192.168.1.20",
        ] {
            assert!(!allowed(ip(a)), "{a}");
        }
    }

    #[test]
    fn pick_takes_only_tailscale_v4() {
        assert_eq!(
            pick(ip("100.101.102.103")),
            Some("100.101.102.103".parse().unwrap())
        );
        assert_eq!(pick(ip("192.168.1.20")), None);
        assert_eq!(pick(ip("fd7a:115c:a1e0::1")), None);
    }
}
