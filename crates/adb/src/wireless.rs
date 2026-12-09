//! Finding and adding phones over Wi-Fi (ADR 0005, 0007). Every function here runs only after an
//! explicit user action (AGENTS rule 4), except [`Adb::mdns_services`], which only listens.
//!
//! - Android 11+: Wireless debugging advertises itself over mDNS. adb's built-in mDNS client
//!   lists it; pairing needs the 6-digit code (or QR) shown on the phone, once.
//! - Android 10: no Wireless debugging. `adb tcpip` (over USB) makes adbd listen on port 5555
//!   until reboot; [`scan_subnet`] finds such phones on the local network.

use crate::{Adb, AdbError, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdnsKind {
    /// "Pair device with pairing code / QR code" screen is open on the phone.
    Pairing,
    /// Wireless debugging is on and this PC can connect (already paired).
    Connect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdnsService {
    /// e.g. `adb-0123abcd-AbCdEf` (connect) or `studio-xyz` (pairing via QR).
    pub name: String,
    pub kind: MdnsKind,
    pub addr: SocketAddr,
}

impl Adb {
    /// Wireless-debugging phones adb currently sees on the network (Android 11+).
    pub fn mdns_services(&self) -> Result<Vec<MdnsService>> {
        Ok(parse_mdns_services(&self.run(&["mdns", "services"])?))
    }

    /// `adb pair <addr> <code>` (Android 11+). Needed once per phone and PC.
    pub fn pair(&self, addr: &str, code: &str) -> Result<()> {
        let out = self.run(&["pair", addr, code])?;
        if out.contains("Successfully paired") {
            Ok(())
        } else {
            Err(AdbError::Failed {
                args: format!("pair {addr}"),
                message: out.trim().to_owned(),
            })
        }
    }
}

/// Parses `adb mdns services`: `<name>\t<service type>\t<ip:port>` per line.
pub fn parse_mdns_services(text: &str) -> Vec<MdnsService> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let name = parts.next()?.to_owned();
            let kind = match parts.next()?.trim_end_matches('.') {
                "_adb-tls-pairing._tcp" => MdnsKind::Pairing,
                "_adb-tls-connect._tcp" => MdnsKind::Connect,
                _ => return None,
            };
            let addr = parts.next()?.parse().ok()?;
            Some(MdnsService { name, kind, addr })
        })
        .collect()
}

/// The text of a Wireless-debugging pairing QR code. The phone scans it, then advertises a
/// pairing service named `name`; pair with it using `password` as the code.
pub fn pairing_qr_text(name: &str, password: &str) -> String {
    format!("WIFI:T:ADB;S:{name};P:{password};;")
}

/// This PC's IPv4 address on the network with the default route. No packet is sent.
pub fn local_ipv4() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // TEST-NET-1 (RFC 5737): never routed, only used to pick the outgoing interface.
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// Every other address in `ip`'s /24 network.
pub fn subnet_hosts(ip: Ipv4Addr) -> Vec<Ipv4Addr> {
    let [a, b, c, own] = ip.octets();
    (1..=254)
        .filter(|&d| d != own)
        .map(|d| Ipv4Addr::new(a, b, c, d))
        .collect()
}

/// Opt-in network scan (Android 10 Wi-Fi mode): which hosts in this PC's /24 accept TCP on
/// `port` (adb's 5555). Only finds phones on which `adb tcpip` was run since their last reboot.
/// Takes about `timeout` x 254 / 64 (≈ 1 s with the default 250 ms).
pub fn scan_subnet(port: u16, timeout: Duration) -> Vec<SocketAddr> {
    let Some(ip) = local_ipv4() else {
        return Vec::new();
    };
    let hosts = subnet_hosts(ip);
    let (tx, rx) = mpsc::channel();
    for chunk in hosts.chunks(hosts.len().div_ceil(64)) {
        let (tx, chunk) = (tx.clone(), chunk.to_vec());
        std::thread::spawn(move || {
            for host in chunk {
                let addr = SocketAddr::from((host, port));
                if TcpStream::connect_timeout(&addr, timeout).is_ok() {
                    let _ = tx.send(addr);
                }
            }
        });
    }
    drop(tx);
    let mut found: Vec<SocketAddr> = rx.into_iter().collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mdns_listing() {
        let text = "List of discovered mdns services\n\
            adb-0123abcd-AbCdEf\t_adb-tls-connect._tcp\t192.168.1.23:37011\n\
            studio-Xy12\t_adb-tls-pairing._tcp.\t192.168.1.23:40125\n\
            something\t_other._tcp\t192.168.1.9:1\n";
        let s = parse_mdns_services(text);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].kind, MdnsKind::Connect);
        assert_eq!(s[0].addr, "192.168.1.23:37011".parse().unwrap());
        assert_eq!(s[1].name, "studio-Xy12");
        assert_eq!(s[1].kind, MdnsKind::Pairing);
    }

    #[test]
    fn qr_text_format() {
        assert_eq!(
            pairing_qr_text("studio-ab", "123456"),
            "WIFI:T:ADB;S:studio-ab;P:123456;;"
        );
    }

    #[test]
    fn subnet_excludes_own_address() {
        let hosts = subnet_hosts(Ipv4Addr::new(192, 168, 1, 23));
        assert_eq!(hosts.len(), 253);
        assert!(!hosts.contains(&Ipv4Addr::new(192, 168, 1, 23)));
        assert_eq!(hosts[0], Ipv4Addr::new(192, 168, 1, 1));
    }
}
