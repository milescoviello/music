import tempfile
import unittest
from pathlib import Path

from sonic.addresses import also_at, local

TRIE = """Main:
  +-- 0.0.0.0/0 3 0 5
     |-- 0.0.0.0
        /0 universe UNICAST
     +-- 100.64.0.0/10 2 0 2
        |-- 100.101.102.103
           /32 host LOCAL
     +-- 192.168.50.0/24 2 0 2
        |-- 192.168.50.0
           /24 link UNICAST
        |-- 192.168.50.20
           /32 host LOCAL
        |-- 192.168.50.255
           /32 link BROADCAST
Local:
  +-- 0.0.0.0/0 3 0 5
     |-- 100.101.102.103
        /32 host LOCAL
"""


class Addresses(unittest.TestCase):
    def test_the_machines_own_addresses_once_each(self):
        self.assertEqual(local(TRIE), ["100.101.102.103", "192.168.50.20"])

    def test_only_the_tailscale_one_is_offered(self):
        with tempfile.NamedTemporaryFile("w", suffix=".trie", delete=False) as handle:
            handle.write(TRIE)
        self.assertEqual(also_at([], Path(handle.name)), ["100.101.102.103"])
        Path(handle.name).unlink()

    def test_named_ones_win_and_none_without_the_table(self):
        self.assertEqual(also_at(["10.0.0.9"], Path("/nonexistent")), ["10.0.0.9"])
        self.assertEqual(also_at([], Path("/nonexistent")), [])


if __name__ == "__main__":
    unittest.main()
