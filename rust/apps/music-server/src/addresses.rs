use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::sync::LazyLock;

use regex::Regex;

static LOCAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\|-- (\d+\.\d+\.\d+\.\d+)\n\s+/32 host LOCAL").expect("a valid pattern"));

/// Tailscale's address is the one named because it reaches the machine from anywhere Tailscale does;
/// the home network's depends on whatever routes that network there.
fn is_tailscale(address: &Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    first == 100 && (64..128).contains(&second)
}

fn tailscale_addresses(fib_trie: &str) -> Vec<String> {
    LOCAL
        .captures_iter(fib_trie)
        .filter_map(|found| found[1].parse().ok())
        .filter(is_tailscale)
        .collect::<BTreeSet<Ipv4Addr>>()
        .iter()
        .map(Ipv4Addr::to_string)
        .collect()
}

pub fn also_at(configured: &[String]) -> Vec<String> {
    if !configured.is_empty() {
        return configured.to_vec();
    }
    std::fs::read_to_string("/proc/net/fib_trie").map_or_else(|_| Vec::new(), |trie| tailscale_addresses(&trie))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_machines_own_tailscale_addresses_are_named_once() {
        let own = Ipv4Addr::new(100, 64, 1, 2);
        let elsewhere = Ipv4Addr::new(100, 64, 9, 9);
        let other = Ipv4Addr::new(100, 128, 1, 2);
        let trie = format!(
            "Local:\n     |-- 192.0.2.7\n        /32 host LOCAL\n     |-- {own}\n        /32 host LOCAL\n     \
             |-- {other}\n        /32 host LOCAL\n     |-- {elsewhere}\n        /32 link UNICAST\nMain:\n     \
             |-- {own}\n        /32 host LOCAL\n"
        );
        assert_eq!(tailscale_addresses(&trie), [own.to_string()]);
        assert_eq!(also_at(&["198.51.100.4".into()]), ["198.51.100.4"]);
    }
}
