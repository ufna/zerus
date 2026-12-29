"""Private subprocess transports only. Tests never invoke SSH."""

import json
import os
from pathlib import Path
import shlex
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import peer_trial
else:
    import peer_trial


@unittest.skipUnless(os.name == "posix", "private Unix sockets")
class PeerTests(unittest.TestCase):
    def test_disconnect_brackets_commit_and_revocation_survives_reconnect(self):
        report = json.loads(json.dumps(peer_trial.run_peer_trial()))
        self.assertEqual(report["transport"], "loopback")
        self.assertEqual(report["afterCommit"], "confirmed")
        self.assertEqual(report["beforeCommit"], "unknown")
        self.assertEqual(report["pending"], [1])
        self.assertEqual(report["markers"], [1, 2])
        self.assertEqual(report["duplicates"], 0)
        self.assertEqual(report["afterAcknowledgement"], 0)
        self.assertNotIn("/tmp", json.dumps(report))

    def test_exact_input_and_independent_owners(self):
        with peer_trial.Peers() as peers:
            blob = b"\0\xff" * 32768
            self.assertEqual(peers.receipt(0, "dispatch", blob), "absent")
            self.assertEqual(peers.submit(index=0, request_id="dispatch", payload=blob),
                             "confirmed")
            self.assertEqual(peers.submit(0, "dispatch", blob), "confirmed")
            self.assertEqual(peers.submit(0, "dispatch", blob + b"\x00"), "refused")
            self.assertEqual(peers.receipt(0, "dispatch", blob + b"\x00"), "refused")
            self.assertEqual(peers.receipt(1, "dispatch", blob), "absent")
            self.assertEqual(peers.submit(1, "dispatch", b"elsewhere"), "confirmed")
            self.assertEqual(peers.submit(0, "next", blob), "confirmed")
            self.assertEqual([peers.count(i) for i in range(2)], [2, 1])

    def test_lost_transport_blocks_new_submissions_until_all_owners_are_fenced(self):
        with peer_trial.Peers() as peers:
            request = (1, "late", b"sample")
            peers.peers[1].disconnect()
            self.assertEqual(peers.submit(*request), "unknown")
            self.assertEqual(peers.receipt(*request), "unknown")
            self.assertEqual(peers.revoke(), [1])
            peers.reconnect(1)
            self.assertEqual(peers.receipt(*request), "absent")
            self.assertEqual(peers.submit(*request), "refused")
            self.assertEqual(peers.revoke(), [])
            self.assertEqual(peers.revoke(), [])
            self.assertEqual(peers._call(*request), {"status": "refused", "reason": "disabled"})
            self.assertEqual(peers.count(1), 0)

    def test_no_paths_or_arbitrary_commands_and_cleanup_on_failure(self):
        with self.assertRaisesRegex(RuntimeError, "test failure"):
            with peer_trial.Peers() as peers:
                dirs = [Path(p.endpoint).parent for p in peers.peers]
                processes = [link.process for p in peers.peers for link in (p.keeper, p.link)]
                for root in dirs:
                    self.assertEqual(root.stat().st_mode & 0o777, 0o700)
                for args in [(False, "id", b""), (-1, "id", b""), (2, "id", b""),
                             (0, "x" * 65, b""), (0, "../file", b""), (1, "id", "text")]:
                    with self.assertRaises(ValueError):
                        peers.submit(*args)
                self.assertEqual([peers.count(i) for i in range(2)], [0, 0])
                raise RuntimeError("test failure")
        self.assertTrue(all(not root.exists() for root in dirs))
        self.assertTrue(all(proc.returncode == 0 for proc in processes))
        peers.close()

    def test_reserved_alias_and_noninteractive_ssh_command(self):
        command = peer_trial._command
        for host in ("", "-oProxyCommand", "user@host", "host;echo", "host\n", "a" * 64):
            with self.assertRaises(ValueError):
                command(host, peer_trial._KEEPER)

        def local_only(host, program, *args):
            cmd = command(host, program, *args)
            if host is None:
                return cmd
            self.assertEqual(cmd[0], "ssh")
            self.assertIn("BatchMode=yes", cmd)
            self.assertIn("StrictHostKeyChecking=yes", cmd)
            self.assertIn("UpdateHostKeys=no", cmd)
            self.assertIn("ControlPath=none", cmd)
            self.assertEqual(cmd[-2], "synthetic-peer")
            remote = shlex.split(cmd[-1])
            self.assertEqual(remote, ["/usr/bin/python3", "-ISB", "-c", program, *args])
            return [sys.executable, *remote[1:]]

        with patch.object(peer_trial, "_command", local_only):
            with peer_trial.Peers("synthetic-peer") as peers:
                self.assertEqual(peers.submit(1, "test", b"abc"), "confirmed")
                self.assertEqual(peers.count(1), 1)


if __name__ == "__main__":
    unittest.main()
