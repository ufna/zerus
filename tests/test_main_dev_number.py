import json
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts" / "ci"))
import main_dev_number as dev


SHA = "b" * 40
URL = "https://forge.vpn.hgdev.com/ufna/zerus/actions/runs/"


class MainDevNumber(unittest.TestCase):
    def setUp(self):
        self.entry = dict(url=f"https://api.github.com/repos/ufna/zerus/statuses/{SHA}",
                          context=dev.CONTEXT, target_url=URL + "130", state="pending",
                          description="In CI queue or building #653", id=99413)
        self.status = [self.entry]

    def test_only_the_repository_index_advances_the_sequence(self):
        for index, expected in [(129, 6824), (130, 6825), (132, 6827), (134, 6829)]:
            for state in ("pending", "success", "failure"):
                self.entry.update(state=state, target_url=URL + str(index))
                self.assertEqual(dev.number(self.status, SHA), expected)

    def test_no_guesses_from_other_jobs_or_ambiguous_evidence(self):
        other = dict(self.entry, context="hgdev-ci/other")
        for history in ([], [other], [self.entry] * 100,
                        [dict(self.entry, url=self.entry["url"].replace(SHA, "a" * 40))],
                        [dict(self.entry, url=self.entry["url"].replace("ufna", "fork"))]):
            with self.assertRaises(ValueError):
                dev.number(history, SHA)
        self.assertEqual(dev.number([other, self.entry], SHA), 6825)

    def test_manual_build_cannot_replace_the_original_run(self):
        history = [dict(self.entry, state="success"), self.entry, dict(self.entry, target_url=None)]
        self.assertEqual(dev.number(history, SHA), 6825)
        retry = dict(self.entry, target_url=URL + "140")
        for rows in ([retry, *history], [*history, retry]):
            with self.assertRaises(ValueError):
                dev.number(rows, SHA)

    def test_wrong_mirror_missing_old_or_invalid_index(self):
        for link in (None, 130, URL.replace("zerus/", "another/") + "130",
                     URL.replace("forge.", "other.") + "130", URL + "130?retry=1",
                     URL + "128", URL + "0130", URL + "0", URL + "999999999"):
            row = dict(self.entry, target_url=link)
            with self.assertRaises(ValueError):
                dev.number([row], SHA)

    def test_pr_parent_is_not_a_main_build(self):
        with patch.object(dev, "read", side_effect=[SHA, "d" * 40, "1", "f" * 40]) as read:
            with self.assertRaisesRegex(ValueError, "first-parent"):
                dev.resolve("HEAD")
            self.assertEqual(read.call_count, 4)
        with self.assertRaises(ValueError):
            dev.resolve("feature")

    def test_exact_main_revision_and_no_relabeling_after_a_retry(self):
        with patch.object(dev, "read", side_effect=[SHA, SHA, "0", SHA, "", json.dumps(self.status)]) as read:
            self.assertEqual(dev.resolve(SHA), 6825)
        self.assertIn(("git", "merge-base", "--is-ancestor", dev.CUTOVER, SHA),
                      [call.args for call in read.call_args_list])
        self.assertIn("/commits/" + SHA + "/", read.call_args.args[-1])
        with self.assertRaises(ValueError):
            dev.number([dict(self.entry, url=self.entry["url"].replace(SHA, dev.CUTOVER))], dev.CUTOVER)


if __name__ == "__main__":
    unittest.main()
