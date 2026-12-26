"""Local controls for the optional benchmark. These tests never launch SSH."""

import io
from tempfile import TemporaryFile
from time import monotonic
import unittest
from unittest.mock import patch

from link import handler, packets, stream
import sender


class LinkTests(unittest.TestCase):
    def test_seed_and_churn_restore_exact_rows_and_counts(self):
        for host in range(100):
            seed = sender.frame("seed", host)["upserts"]
            self.assertEqual(len(seed), 500)
            self.assertEqual(sum(r["row"]["background"] for r in seed), 50)
        for phase in ("live", "reconnecting", "restored"):
            online = 80 if phase == "reconnecting" else 100
            for tick in range(0, 100, 2):
                flipped = sender.frame(phase, tick)
                restored = sender.frame(phase, tick + 1)
                self.assertEqual(len(flipped["computers"]), 20 if tick == 0 else 0)
                self.assertEqual(len(flipped["upserts"]), online)
                self.assertEqual(len(restored["upserts"]), online)
                background = online * 50
                for host, (update, original) in enumerate(zip(flipped["upserts"], restored["upserts"])):
                    project = int(original["row"]["project"][1:])
                    self.assertEqual(sender.row(host, project, False), original)
                    self.assertEqual(original["key"], update["key"])
                    self.assertNotEqual(update["row"]["background"], original["row"]["background"])
                    background += update["row"]["background"] - original["row"]["background"]
                self.assertEqual(flipped["background"], background)
                self.assertEqual(restored["background"], online * 50)

    def test_framing_is_bounded_and_complete(self):
        def read(data):
            with TemporaryFile() as source:
                source.write(data)
                source.seek(0)
                return list(packets(source, 2, monotonic() + 5))

        block = b"x" * (256 << 10)
        self.assertEqual(read(block + b"\nok\n"), [block, b"ok"])
        for invalid in [b"one\n", b"a\nb", b"\nb\n", b"a\nb\nc\n", block + b"x\nok\n"]:
            with self.assertRaises(ValueError):
                read(invalid)

    def test_sender_requires_a_distinct_mac_peer(self):
        for platform, connection in [
            ("darwin", "127.0.0.1 1 127.0.0.1 2"),
            ("darwin", "192.0.2.1 1 192.0.2.1 2"),
            ("linux", "192.0.2.1 1 192.0.2.2 2"),
        ]:
            with (
                patch.object(sender.sys, "platform", platform),
                patch.dict(sender.os.environ, SSH_CONNECTION=connection),
                self.assertRaises(SystemExit),
            ):
                sender.main("live", 4)

    def test_only_the_ordered_benchmark_can_request_a_fixed_stream(self):
        with patch("link.subprocess.Popen") as popen:
            for phase, seconds in [("other", 20), ("seed", 100)]:
                with self.assertRaises(ValueError):
                    next(stream(phase, seconds))
            popen.assert_not_called()

        class Fake:
            path = "/fleet"
            wfile = io.BytesIO()

            def send_error(self, code):
                self.error = code

        relay, config = handler(Fake, 4, 1, set)
        request = relay()
        with patch("link.stream") as peer:
            request.headers = {"X-Phase": "seed"}
            request.do_POST()
            self.assertEqual(request.error, 404)
            request.headers = {"X-Phase": "live", "X-Fleet": config["key"]}
            request.do_POST()
            self.assertEqual(request.error, 409)
            peer.assert_not_called()


if __name__ == "__main__":
    unittest.main()
