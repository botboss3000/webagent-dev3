//! Shared public-IP policy for server-side outbound connections and the signed-out browser.

use std::net::IpAddr;

/// Checks whether an IPv4 address belongs to a CIDR block.
fn in_v4(address: u32, network: [u8; 4], prefix: u32) -> bool {
    let network = u32::from_be_bytes(network);
    let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
    address & mask == network & mask
}

/// Checks whether an IPv6 address belongs to a CIDR block.
fn in_v6(address: u128, network: [u16; 8], prefix: u32) -> bool {
    let network = network
        .iter()
        .fold(0u128, |acc, part| acc << 16 | u128::from(*part));
    let mask = u128::MAX.checked_shl(128 - prefix).unwrap_or(0);
    address & mask == network & mask
}

/// Matches Python's ipaddress global-unicast ranges; mapped IPv4 addresses use their IPv4 range.
/// Stricter than Python in three places: the NAT64 prefix 64:ff9b::/96, the old site-local range
/// fec0::/10 and the old IPv4-compatible range ::/96 are never global here.
#[must_use]
pub fn is_global(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let address = u32::from(v4);
            let private = [
                ([0, 0, 0, 0], 8),
                ([10, 0, 0, 0], 8),
                ([127, 0, 0, 0], 8),
                ([169, 254, 0, 0], 16),
                ([172, 16, 0, 0], 12),
                ([192, 0, 0, 0], 24),
                ([192, 0, 0, 170], 31),
                ([192, 0, 2, 0], 24),
                ([192, 168, 0, 0], 16),
                ([198, 18, 0, 0], 15),
                ([198, 51, 100, 0], 24),
                ([203, 0, 113, 0], 24),
                ([240, 0, 0, 0], 4),
                ([255, 255, 255, 255], 32),
            ]
            .iter()
            .any(|(network, prefix)| in_v4(address, *network, *prefix))
                && ![[192, 0, 0, 9], [192, 0, 0, 10]]
                    .iter()
                    .any(|network| in_v4(address, *network, 32));
            !in_v4(address, [100, 64, 0, 0], 10) && !private
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_global(IpAddr::V4(mapped));
            }
            let address = u128::from(v6);
            let private = [
                // IPv4-compatible addresses, among them :: and ::1.
                ([0, 0, 0, 0, 0, 0, 0, 0], 96),
                // NAT64 (RFC 6052): a gateway would forward these to the embedded IPv4
                // address, private ones included, so the whole well-known prefix is refused.
                ([0x64, 0xff9b, 0, 0, 0, 0, 0, 0], 96),
                ([0x64, 0xff9b, 1, 0, 0, 0, 0, 0], 48),
                ([0x100, 0, 0, 0, 0, 0, 0, 0], 64),
                ([0x2001, 0, 0, 0, 0, 0, 0, 0], 23),
                ([0x2001, 0xdb8, 0, 0, 0, 0, 0, 0], 32),
                ([0x2002, 0, 0, 0, 0, 0, 0, 0], 16),
                ([0x3fff, 0, 0, 0, 0, 0, 0, 0], 20),
                ([0xfc00, 0, 0, 0, 0, 0, 0, 0], 7),
                ([0xfe80, 0, 0, 0, 0, 0, 0, 0], 10),
                ([0xfec0, 0, 0, 0, 0, 0, 0, 0], 10),
            ]
            .iter()
            .any(|(network, prefix)| in_v6(address, *network, *prefix))
                && ![
                    ([0x2001, 1, 0, 0, 0, 0, 0, 1], 128),
                    ([0x2001, 1, 0, 0, 0, 0, 0, 2], 128),
                    ([0x2001, 3, 0, 0, 0, 0, 0, 0], 32),
                    ([0x2001, 4, 0x112, 0, 0, 0, 0, 0], 48),
                    ([0x2001, 0x20, 0, 0, 0, 0, 0, 0], 28),
                    ([0x2001, 0x30, 0, 0, 0, 0, 0, 0], 28),
                ]
                .iter()
                .any(|(network, prefix)| in_v6(address, *network, *prefix));
            !private
        }
    }
}

/// Accepts only globally routable unicast addresses, including the IPv4-mapped IPv6 check.
#[must_use]
pub fn public(address: IpAddr) -> bool {
    let address = match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
        v4 => v4,
    };
    is_global(address) && !address.is_multicast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_internal_reserved_tailscale_and_mapped_private_addresses() {
        for value in [
            "127.0.0.1",
            "10.0.0.1",
            "100.64.0.1",
            "169.254.1.1",
            "::",
            "::1",
            "::8.8.8.8",
            "::ffff",
            "fd00::1",
            "fe80::1",
            "fec0::1",
            "feff::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b::808:808",
        ] {
            let address = value.parse().expect("valid test IP");
            assert!(!public(address), "{value}");
        }
    }

    #[test]
    fn accepts_public_unicast_and_rejects_multicast() {
        assert!(public("8.8.8.8".parse().expect("valid test IP")));
        assert!(!public("224.0.0.1".parse().expect("valid test IP")));
        assert!(public(
            "2606:4700:4700::1111".parse().expect("valid test IP")
        ));
    }
}
