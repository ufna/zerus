from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import Mock, patch


load = runpy.run_path(str(Path(__file__).with_name("host_load.py")))
low = dict(cpu_some_pct=4, io_some_pct=1, memory_some_pct=0)
Sample = load["Sample"]


class HostLoad(unittest.TestCase):
    def test_scans_commands_without_arguments_or_zombies(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "stat").write_text("cpu  10 5 5 70 10 0 0 0 7 3\n")
            folder = root / "123"
            folder.mkdir()
            self.assertFalse(load["compiling"](root))
            for comm, state, build in [
                ("rustc", "Z", False), ("rustc", "S", True), ("clang++", "R", True),
                ("npm run build", "R", True), ("hgs-test", "S", True),
                ("worker.test", "R", True), ("node-MainThread", "R", False),
                ("a) (rustc", "R", False),
            ]:
                with self.subTest(comm=comm, state=state):
                    (folder / "stat").write_text(f"123 ({comm}) {state} 0 0 0")
                    self.assertEqual(load["linux_sample"](root)[1:], (build, 100, 20))

    def test_mac_sample_uses_all_cores_and_excludes_zombies(self):
        data = b"S 100.0 WebKit\nR 50.0 npm run build\nZ 25.0 rustc\n"
        with patch("subprocess.check_output", return_value=data), patch("os.cpu_count", return_value=8):
            self.assertEqual(load["mac_sample"]()[1:], (True, None, 18.75))

    def test_preflight_restarts_after_a_build(self):
        read = load["preflight"]
        samples = [Sample(i / 2, i == 2, i * 100, i * 5) for i in range(8)]
        live = dict(pressure_sample=Mock(), pressure_percent=Mock(return_value=low))
        with patch.dict(read.__globals__, sample=Mock(side_effect=samples)), \
                patch("time.monotonic", return_value=0), patch("time.sleep"):
            self.assertEqual(read(live), (samples[-1], dict(wait_ms=3500, wait_build_scans=1)))

    def test_preflight_fails_closed_when_the_host_stays_busy(self):
        read = load["preflight"]
        with patch.dict(read.__globals__, sample=lambda: Sample(0, True, 0, 0)), \
                patch("time.monotonic", side_effect=[0, 0, 300]), patch("time.sleep"):
            with self.assertRaisesRegex(RuntimeError, "No quiet host interval"):
                read({})

    def test_intermediate_build_cpu_spike_or_sampling_gap_invalidates_comparison(self):
        read = load["monitor"]
        for mid, expected in [((.5, False, 100, 5), True), ((.5, True, 100, 5), False),
                              ((.5, False, 100, 45), False), ((1.1, False, 100, 5), False)]:
            stop = Mock()
            stop.wait.side_effect = [False, True]
            end = (mid[0] + .5, False, 200, mid[3] + 5)
            with self.subTest(mid=mid), patch.dict(read.__globals__, sample=Mock(side_effect=[Sample(*mid), Sample(*end)])):
                result = read(stop, Sample(0, False, 0, 0))
                self.assertEqual(result["scans"], 3)
                self.assertEqual(result["clean"], expected)
                self.assertEqual(result["build_scans"], int(mid[1]))

    def test_pressure_thresholds(self):
        check = load["pressure_ok"]
        self.assertTrue(check(low))
        for field in low:
            self.assertFalse(check(dict(low, **{field: 20})))
