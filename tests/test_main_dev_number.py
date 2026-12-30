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
        self.entry = dict(context=dev.CONTEXT, target_url=URL + "130", state="pending",
                          description="In CI queue or building #653", id=99413)
        self.status = dict(sha=SHA, repository=dict(full_name="ufna/zerus"),
                           total_count=1, statuses=[self.entry])

    def test_only_the_repository_index_advances_the_sequence(self):
        for index, expected in [(129, 6824), (130, 6825), (132, 6827), (134, 6829)]:
            for state in ("pending", "success", "failure"):
                self.entry.update(state=state, target_url=URL + str(index))
                self.assertEqual(dev.number(self.status, SHA), expected)

    def test_no_guesses_from_other_jobs_or_ambiguous_evidence(self):
        for change in (dict(sha="a" * 40), dict(repository=dict(full_name="ufna/fork")),
                       dict(total_count=2), dict(total_count=True), dict(statuses=[]),
                       dict(statuses=[self.entry, self.entry], total_count=2)):
            with self.assertRaises(ValueError):
                dev.number({**self.status, **change}, SHA)
        other = dict(self.entry, context="hgdev-ci/other")
        with self.assertRaises(ValueError):
            dev.number(dict(self.status, statuses=[other]), SHA)
        self.assertEqual(dev.number(dict(self.status, statuses=[other, self.entry], total_count=2), SHA), 6825)

    def test_wrong_mirror_missing_old_or_invalid_index(self):
        for link in (None, 130, URL.replace("zerus/", "another/") + "130",
                     URL.replace("forge.", "other.") + "130", URL + "130?retry=1",
                     URL + "128", URL + "0130", URL + "0", URL + "999999999"):
            row = dict(self.entry, target_url=link)
            with self.assertRaises(ValueError):
                dev.number(dict(self.status, statuses=[row]), SHA)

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
            dev.number(dict(self.status, sha=dev.CUTOVER), dev.CUTOVER)


if __name__ == "__main__":
    unittest.main()
