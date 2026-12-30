"""Use the native CLI's serialized records with a running lead-routed queue."""

from copy import deepcopy
import json
from pathlib import Path
import unittest
import uuid

from lead_offer import offer


FIXTURES = Path(__file__).resolve().parents[2] / "crates/team-plan/fixtures"


def task(row, number):
    return dict(row, id=number, rank=f"a{number:02}", title="Private task text",
                task=dict(row["task"], uuid=str(uuid.UUID(int=number, version=4))))


def example():
    source = json.loads((FIXTURES / "cli-session-groups.json").read_bytes())
    catalog = json.loads((FIXTURES / "cli-catalog.json").read_bytes())["catalog"]
    status, queue = source["status"], source["queue"]
    team = status["team"]
    team["settings"]["routing"] = "lead"
    team["bundle"] = dict(template=next(t for t in catalog["templates"] if t["id"] == "bugfix"),
                          pipelines=[p for p in catalog["pipelines"] if p["id"] == "reviewed"],
                          roles=[r for r in catalog["roles"] if r["id"] in ("developer", "reviewer")])
    status["actor"] = dict(kind="session", person=team["owner"], member=team["lead"], team=team["id"])
    queue["actor"] = status["actor"].copy()
    status["service_running"] = True
    status["members"][1]["open_work"] = 0
    # Native order follows board rank, not numeric node IDs.
    waiting = dict(queue["rows"][0], state="waiting")
    for field in ("role", "pipeline", "rounds"):
        del waiting[field]
    queue["rows"] = [dict(task(waiting, 9), rank="a00"), task(waiting, 1)]
    return status, queue


class LeadOffer(unittest.TestCase):
    def setUp(self):
        self.status, self.queue = example()

    def test_exact_pins_without_worktree_private_text_or_account(self):
        lead, first, second, _ = self.status["members"]
        second["session"]["session_id"] = "run_id:legacy-test"
        self.status["members"].reverse()
        team = self.status["team"]
        result = offer(self.status, self.queue)
        expected = dict(team=team["id"], project=team["project"], revision=team["revision"],
                        lead=lead["session"], actor=self.status["actor"], role="developer", pipeline="reviewed",
                        nodes=[dict(id=row["id"], task=row["task"]) for row in self.queue["rows"]],
                        members=[dict(id=m["id"], session=m["session"]) for m in (first, second)])
        self.assertEqual(result, expected)
        pinned = deepcopy(expected)
        first["session"]["session_id"] = "run_id:other"
        self.queue["rows"][0]["task"]["project"] = "other"
        self.assertEqual(result, pinned)

    def test_only_the_same_active_session_lead_of_a_running_team(self):
        for key in ("actor", "team", "service_running", "ok"):
            invalid = self.status.copy()
            del invalid[key]
            with self.subTest(key=key), self.assertRaises(ValueError):
                offer(invalid, self.queue)
        actor = self.status["actor"]
        for change in (dict(kind="person"), dict(kind="other"), dict(person="other"), dict(member="m1"),
                       dict(team=str(uuid.uuid4())), dict(extra="untrusted")):
            changed = dict(actor, **change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                offer(dict(self.status, actor=changed), dict(self.queue, actor=changed))
        for change in (dict(status="paused"), dict(lead="m2"), dict(revision=True), dict(revision=0),
                       dict(settings=dict(queue=True, routing="direct")), dict(settings=dict(queue=False, routing="lead"))):
            with self.subTest(change=change), self.assertRaises(ValueError):
                offer(dict(self.status, team=dict(self.status["team"], **change)), self.queue)
        for change in (dict(service_running=False), dict(service_running=1), dict(queue_transfer={})):
            with self.subTest(change=change), self.assertRaises(ValueError):
                offer(dict(self.status, **change), self.queue)

    def test_default_route_must_resolve_exactly_once(self):
        for field in ("roles", "pipelines"):
            for repeat in (0, 2):
                changed = deepcopy(self.status)
                changed["team"]["bundle"][field] *= repeat
                with self.subTest(field=field, repeat=repeat), self.assertRaises(ValueError):
                    offer(changed, self.queue)
        self.status["team"]["bundle"]["template"]["default_pipeline"] = "other"
        with self.assertRaises(ValueError):
            offer(self.status, self.queue)

    def test_only_bound_free_workers_of_the_implementing_role(self):
        lead, first, second, _ = self.status["members"]
        for change in (dict(state="paused"), dict(role="reviewer"), dict(open_work=1), dict(open_work=False),
                       dict(person_stopped=True), dict(session=lead["session"]), dict(id=first["id"]),
                       dict(session=dict(first["session"], machine=str(uuid.uuid4()))),
                       dict(session=dict(first["session"], session_id="run_id:")),
                       dict(session=dict(first["session"], session_id="launch_id:invalid"))):
            with self.subTest(change=change), self.assertRaises(ValueError):
                offer(dict(self.status, members=[lead, first, dict(second, **change)]), self.queue)
        for field in ("session", "state", "open_work", "person_stopped"):
            worker = second.copy()
            del worker[field]
            with self.subTest(field=field), self.assertRaises(ValueError):
                offer(dict(self.status, members=[lead, first, worker]), self.queue)
        del lead["session"]
        with self.assertRaises(ValueError):
            offer(self.status, self.queue)

    def test_non_candidates_never_enter_an_offer(self):
        expected = offer(self.status, self.queue)
        other = task(self.queue["rows"][1], 3)
        for change in (dict(kind="stage"), dict(phase=False), dict(phase=1), dict(source="planned"),
                       dict(state="pending"), dict(state="accepted"), dict(admitted=1), dict(hold=True),
                       dict(deps_editable=False), dict(deps=[dict(node=1)]), dict(writes=["src/"]),
                       dict(assignee="m1"), dict(role="developer"), dict(pipeline="reviewed"),
                       dict(provider_policy_stopped=True), dict(holder="m1"), dict(pending_decision="cancel"),
                       dict(assigned_base="f"*40), dict(unstaffed="no worker"), dict(round=2)):
            with self.subTest(change=change):
                more = dict(self.queue, rows=[*self.queue["rows"], dict(other, **change)])
                self.assertEqual(offer(self.status, more), expected)
        for field in ("admitted", "assigned_base", "deps_editable", "holder", "pending_decision", "task"):
            partial = deepcopy(self.queue)
            del partial["rows"][0][field]
            with self.subTest(field=field), self.assertRaises(ValueError):
                offer(self.status, partial)

    def test_incomplete_ambiguous_or_unrelated_queue_refused(self):
        first, second = self.queue["rows"]
        full = [task(first, n) for n in range(1, 33)]
        self.assertEqual(len(offer(self.status, dict(self.queue, rows=full))["nodes"]), 32)
        for change in (dict(next="more"), dict(team=str(uuid.uuid4())), dict(actor={}), dict(rows=[first]),
                       dict(rows=[*full, task(first, 33)]), dict(rows=[first, dict(second, id=first["id"])]),
                       dict(rows=[first, dict(second, task=first["task"])]),
                       dict(rows=[first, dict(second, task=dict(second["task"], project="other"))])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                offer(self.status, dict(self.queue, **change))
        del self.queue["next"]
        with self.assertRaises(ValueError):
            offer(self.status, self.queue)


if __name__ == "__main__":
    unittest.main()
