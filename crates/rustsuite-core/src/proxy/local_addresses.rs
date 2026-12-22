//! The addresses a listener can be bound to: every address of every interface that is up.

use std::net::Ipv6Addr;

pub struct LocalAddresses;

impl LocalAddresses {
    /// Routable addresses first, then loopback, IPv6 and link-local IPv6, each once.
    pub fn all() -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in up_addresses() {
            if !out.contains(&s) {
                out.push(s);
            }
        }
        // No interfaces readable: loopback is still bindable.
        if !out.iter().any(|a| a == "127.0.0.1") {
            out.insert(0, "127.0.0.1".to_string());
        }
        out.sort_by_key(|a| rank(a));
        out
    }
}

fn rank(a: &str) -> u8 {
    if a.starts_with("fe80:") {
        3
    } else if a.contains(':') {
        2
    } else if a.starts_with("127.") {
        1
    } else {
        0
    }
}

/// Eight hex groups without `::`, then `%` and the interface name.
fn ipv6_text(ip: Ipv6Addr, interface: &str) -> String {
    let groups: Vec<String> = ip.segments().iter().map(|g| format!("{g:x}")).collect();
    format!("{}%{interface}", groups.join(":"))
}

#[cfg(unix)]
fn up_addresses() -> Vec<String> {
    use nix::net::if_::InterfaceFlags;

    let Ok(addrs) = nix::ifaddrs::getifaddrs() else {
        return Vec::new();
    };
    addrs
        .filter(|i| i.flags.contains(InterfaceFlags::IFF_UP | InterfaceFlags::IFF_RUNNING))
        .filter_map(|i| {
            let a = i.address?;
            let v4 = a.as_sockaddr_in().map(|a| a.ip().to_string());
            v4.or_else(|| a.as_sockaddr_in6().map(|a| ipv6_text(without_kame_scope(a.ip()), &i.interface_name)))
        })
        .collect()
}

/// BSD kernels keep a link-local address's scope in its second group.
#[cfg(unix)]
fn without_kame_scope(ip: Ipv6Addr) -> Ipv6Addr {
    let mut g = ip.segments();
    if cfg!(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "netbsd", target_os = "openbsd")) && g[0] & 0xffc0 == 0xfe80 {
        g[1] = 0;
    }
    Ipv6Addr::from(g)
}

/// `sysinfo` cannot tell whether an interface is up.
#[cfg(not(unix))]
fn up_addresses() -> Vec<String> {
    sysinfo_addresses().into_iter().filter_map(|a| bindable_on_windows(&a)).collect()
}

/// Windows takes a zone only as an interface number, which sysinfo does not give: link-local
/// addresses, which need one, are left out, and the others go without.
#[cfg_attr(unix, allow(dead_code))]
fn bindable_on_windows(a: &str) -> Option<String> {
    (!a.starts_with("fe80:")).then(|| a.split('%').next().unwrap_or(a).to_string())
}

/// Interfaces in name order.
#[cfg_attr(unix, allow(dead_code))] // only used off unix; compiled everywhere so it stays checked
fn sysinfo_addresses() -> Vec<String> {
    use std::net::IpAddr;

    let networks = sysinfo::Networks::new_with_refreshed_list();
    let mut list: Vec<_> = networks.iter().collect();
    list.sort_by(|a, b| a.0.cmp(b.0));
    list.into_iter()
        .flat_map(|(name, data)| {
            data.ip_networks().iter().map(move |n| match n.addr {
                IpAddr::V4(a) => a.to_string(),
                IpAddr::V6(a) => ipv6_text(a, name),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only the shape: addresses are machine-specific.
    #[test]
    fn local_addresses_shape() {
        let all = LocalAddresses::all();
        assert!(all.contains(&"127.0.0.1".to_string()), "{all:?}");
        assert!(all.windows(2).all(|w| rank(&w[0]) <= rank(&w[1])), "{all:?}");
        let mut seen = all.clone();
        seen.dedup();
        assert_eq!(seen.len(), all.len());
        for a in all.iter().chain(&sysinfo_addresses()).filter(|a| a.contains(':')) {
            let (ip, zone) = a.split_once('%').unwrap_or((a, "none on Windows"));
            assert_eq!(ip.split(':').count(), 8, "{a}");
            assert!(!zone.is_empty() && !ip.contains("::"), "{a}");
        }
        if cfg!(windows) {
            assert!(all.iter().all(|a| a.parse::<std::net::IpAddr>().is_ok()), "{all:?}");
        }
        assert_eq!(ipv6_text("fe80::1c2b:3d4e:5f60:7182".parse().unwrap(), "en0"), "fe80:0:0:0:1c2b:3d4e:5f60:7182%en0");
        assert_eq!(rank("0:0:0:0:0:0:0:1%lo0"), 2);
    }

    #[test]
    fn windows_gets_addresses_it_can_bind() {
        assert_eq!(bindable_on_windows("192.168.1.5").as_deref(), Some("192.168.1.5"));
        assert_eq!(bindable_on_windows("2001:db8:0:0:0:0:0:1%Ethernet 2").as_deref(), Some("2001:db8:0:0:0:0:0:1"));
        assert_eq!(bindable_on_windows("fe80:0:0:0:1c2b:3d4e:5f60:7182%Ethernet 2"), None);
    }
}
