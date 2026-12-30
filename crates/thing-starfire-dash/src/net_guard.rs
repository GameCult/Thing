//! Loopback-only-by-construction bind-address guard.
//!
//! Refuses non-loopback addresses (`0.0.0.0`, `::`, RFC 1918, CGNAT, link-local, public IPs)
//! unless `allow_non_private` (`--allow-non-private`) is explicitly enabled.

use std::net::{IpAddr, SocketAddr};

use anyhow::{Result, bail};

/// Returns `true` if `ip` (after IPv4-mapped IPv6 canonicalization) is loopback (`127.0.0.0/8` or `::1`).
pub fn is_loopback_bind_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

/// Validates that `addr` binds only to a loopback interface unless `allow_non_private` is `true`.
pub fn validate_bind_addr(addr: SocketAddr, allow_non_private: bool) -> Result<SocketAddr> {
    if allow_non_private {
        return Ok(addr);
    }
    let canonical = addr.ip().to_canonical();
    if is_loopback_bind_ip(canonical) {
        return Ok(addr);
    }
    if canonical.is_unspecified() {
        bail!(
            "refusing wildcard bind address {addr} (canonical {canonical}): \
             bind to 127.0.0.1:<port> or [::1]:<port>, or pass --allow-non-private explicitly"
        );
    }
    bail!(
        "refusing non-loopback bind address {addr} (canonical {canonical}): \
         only loopback (127.0.0.0/8, ::1) is permitted unless --allow-non-private is passed"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_bind_guard() {
        let allowed = [
            "127.0.0.1:18891",
            "127.1.2.3:8080",
            "[::1]:18891",
            "[::ffff:127.0.0.1]:18891",
        ];
        for raw in allowed {
            let addr: SocketAddr = raw.parse().unwrap();
            assert_eq!(validate_bind_addr(addr, false).unwrap(), addr, "{raw} must be allowed");
        }

        let refused = [
            "0.0.0.0:18891",
            "[::]:18891",
            "[::ffff:0.0.0.0]:18891",
            "10.77.0.1:18891",
            "192.168.1.10:18891",
            "172.16.0.5:18891",
            "8.8.8.8:18891",
            "100.64.0.1:18891",
            "[fd00::1]:18891",
            "[fe80::1]:18891",
        ];
        for raw in refused {
            let addr: SocketAddr = raw.parse().unwrap();
            assert!(
                validate_bind_addr(addr, false).is_err(),
                "{raw} must be refused when allow_non_private=false"
            );
            assert_eq!(
                validate_bind_addr(addr, true).unwrap(),
                addr,
                "{raw} must be allowed when allow_non_private=true"
            );
        }
    }
}
