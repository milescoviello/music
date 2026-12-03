"""The machine's other addresses, for the apps: its Tailscale address (100.64.0.0/10), which
reaches it from anywhere Tailscale does, where the home network's address reaches it only
through whatever routes that network there. The service runs on the host's network, so it
reads them from the kernel's own table of local addresses; `SONIC_ALSO_AT` names them instead.
"""
from __future__ import annotations

import ipaddress
import re
from pathlib import Path

TAILSCALE = ipaddress.ip_network("100.64.0.0/10")


def local(fib_trie: str) -> list[str]:
    """Every address the kernel holds as this machine's own, from `/proc/net/fib_trie`."""
    found = re.findall(r"\|-- (\d+\.\d+\.\d+\.\d+)\n\s+/32 host LOCAL", fib_trie)
    return sorted(set(found), key=lambda address: ipaddress.ip_address(address))


def also_at(configured: list[str], fib_trie: Path = Path("/proc/net/fib_trie")) -> list[str]:
    if configured:
        return configured
    try:
        text = fib_trie.read_text()
    except OSError:
        return []
    return [address for address in local(text) if ipaddress.ip_address(address) in TAILSCALE]
