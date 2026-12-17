"""The pairing rules' golden cases the Rust port replays are the rules' current answers (SSOT 25).

A change to the Python rules before the port replaces them changes what the Rust side must match:
regenerate with `python3 golden_pairing_recorder.py`.
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


class PairingGoldensTest(unittest.TestCase):
    def test_the_committed_goldens_are_what_the_rules_answer(self):
        sys.path.insert(0, str(HERE))
        import golden_pairing_recorder as recorder

        with tempfile.TemporaryDirectory() as tmp:
            # A child process: the recorder runs the pairing tests, which this run may also be running.
            subprocess.run([sys.executable, str(HERE / "golden_pairing_recorder.py"), tmp], check=True, capture_output=True)
            fresh = {path.name: path.read_bytes() for path in Path(tmp).glob("*.jsonl")}
        committed = {path.name: path.read_bytes() for path in recorder.GOLDEN_DIR.glob("*.jsonl")}
        self.assertEqual(sorted(fresh), sorted(committed))
        stale = [name for name in fresh if fresh[name] != committed[name]]
        self.assertEqual(stale, [], "regenerate: python3 golden_pairing_recorder.py")


if __name__ == "__main__":
    unittest.main()
