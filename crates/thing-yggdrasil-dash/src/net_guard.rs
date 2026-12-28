//! Private-by-construction bind-address guard.
//!
//! Refuses `0.0.0.0`, `::`, `::ffff:0.0.0.0`, CGNAT, link-local, and public addresses unless
//! `allow_non_private` (`--allow-non-private`) is explicitly enabled.

use std::net::{IpAddr, SocketAddr};

use anyhow::{Result, bail};

/// Returns `true` if `ip` (after IPv4-mapped IPv6 canonicalization) is loopback, RFC 1918, or
/// IPv6 ULA (`fc00::/7`).
pub fn is_private_bind_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
    }
}

/// Validates that `addr` binds only to a private/loopback/ULA interface unless
/// `allow_non_private` is `true`.
pub fn validate_bind_addr(addr: SocketAddr, allow_non_private: bool) -> Result<SocketAddr> {
    if allow_non_private {
        return Ok(addr);
    }
    let canonical = addr.ip().to_canonical();
    if is_private_bind_ip(canonical) {
        return Ok(addr);
    }
    if canonical.is_unspecified() {
        bail!(
            "refusing wildcard bind address {addr} (canonical {canonical}): \
             bind to 127.0.0.1:<port>, a WireGuard/RFC1918 IP such as 10.77.0.1:<port>, \
             or an IPv6 ULA address, or pass --allow-non-private explicitly"
        );
    }
    bail!(
        "refusing non-private bind address {addr} (canonical {canonical}): \
         only loopback (127.0.0.0/8, ::1), RFC 1918 (10/8, 172.16/12, 192.168/16), \
         and IPv6 ULA (fc00::/7) are permitted unless --allow-non-private is passed"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_bind_guard() {
        let allowed = [
            "127.0.0.1:18890",
            "127.1.2.3:8080",
            "[::1]:18890",
            "10.77.0.1:18890",
            "172.16.0.5:18890",
            "172.31.255.254:18890",
            "192.168.1.10:18890",
            "[fd00::1]:18890",
            "[fc00::1]:18890",
            "[::ffff:127.0.0.1]:18890",
            "[::ffff:10.77.0.1]:18890",
        ];
        for raw in allowed {
            let addr: SocketAddr = raw.parse().unwrap();
            assert_eq!(validate_bind_addr(addr, false).unwrap(), addr, "{raw} must be allowed");
        }

        let refused = [
            "0.0.0.0:18890",
            "[::]:18890",
            "[::ffff:0.0.0.0]:18890",
            "8.8.8.8:18890",
            "100.64.0.1:18890",
            "100.127.255.254:18890",
            "172.15.255.255:18890",
            "172.32.0.1:18890",
            "192.169.0.1:18890",
            "[fe80::1]:18890",
            "[2001:db8::1]:18890",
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
