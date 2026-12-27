//! Advertise `slug.local` on the LAN when Media-Svc listens beyond localhost.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};

use mdns_sd::{ServiceDaemon, ServiceInfo};
use tracing::{info, warn};

const SERVICE_TYPE: &str = "_http._tcp.local.";

pub struct Advertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advertiser {
    pub fn start(instance_name: &str, port: u16, ip: Option<Ipv4Addr>) -> Result<Self, String> {
        let slug = slug(instance_name);
        let host = format!("{slug}.local.");
        let daemon = ServiceDaemon::new().map_err(|e| format!("cannot start LAN discovery: {e}"))?;
        let ip_text = ip.map(|addr| addr.to_string()).unwrap_or_default();
        let mut info = ServiceInfo::new(
            SERVICE_TYPE,
            instance_name,
            &host,
            ip_text.as_str(),
            port,
            &[("path", "/")][..],
        )
        .map_err(|e| format!("cannot prepare LAN discovery: {e}"))?;
        if ip.is_none() {
            info = info.enable_addr_auto();
        }
        let fullname = info.get_fullname().to_owned();
        daemon
            .register(info)
            .map_err(|e| format!("cannot advertise {slug}.local: {e}"))?;
        info!(host = %format!("{slug}.local"), port, "LAN discovery active");
        Ok(Self { daemon, fullname })
    }

    pub fn stop(self) {
        if let Err(e) = self.daemon.unregister(&self.fullname) {
            warn!(error = %e, "LAN discovery unregister failed");
        }
        if let Err(e) = self.daemon.shutdown() {
            warn!(error = %e, "LAN discovery shutdown failed");
        }
    }
}

/// Turns an instance name into a DNS label: `JacksMedia` becomes `jacksmedia`.
pub fn slug(instance_name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in instance_name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
        if out.len() >= 63 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "media-svc".into()
    } else {
        trimmed.to_owned()
    }
}

pub fn host(instance_name: &str) -> String {
    format!("{}.local", slug(instance_name))
}

pub fn lan_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

pub fn lan_enabled(bind_host: &str) -> bool {
    bind_host == "0.0.0.0" || bind_host == "::"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_from_instance_name() {
        assert_eq!(slug("JacksMedia"), "jacksmedia");
        assert_eq!(slug("Living Room TV"), "living-room-tv");
        assert_eq!(slug("@@@"), "media-svc");
        assert_eq!(host("JacksMedia"), "jacksmedia.local");
    }
}
