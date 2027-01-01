"""Synthetic, in-memory Session Workflow definitions and reports."""

from copy import deepcopy
import json
import unittest

from flow_engine import flow_apply, flow_context, flow_start, flow_stop, flow_validate


def graph(first, *steps):
    nodes = [{"id": "begin", "kind": {"type": "start"}}, {"id": "end", "kind": {"type": "finish"}}]
    edges = [{"from": "begin", "outcome": "next", "to": first}]
    for key, details, routes, parent in steps:
        nodes.append({"id": key, "kind": details, "parent": parent})
        edges.extend({"from": key, "outcome": outcome, "to": target} for outcome, target in routes.items())
    return {"schema": 1, "revision": 7, "nodes": nodes, "edges": edges}


def step(key, name, routes, parent=None, **options):
    if name in ("command", "agent", "review"):
        options["outcomes"] = list(routes)
    return key, {"type": name, **options}, routes, parent


def kind(definition, key):
    return next(node["kind"] for node in definition["nodes"] if node["id"] == key)


def condition(op, value, field="scores.blur"):
    return {"input": "sample", "field": field, "op": op, "value": value}


def quality():
    """Measure, inspect two thresholds, repair, then ask for final review."""
    tests = [condition(">=", 0.8), condition("<", 5, "scores.detail")]
    return graph(
        "cycle",
        step("cycle", "loop", {"enter": "sample", "exit": "accept"}, max_iterations=2, on_exhausted="exit"),
        step("sample", "command", {"ok": "score", "retry": "cycle"}, "cycle", command="check-image"),
        step("score", "decision", {"poor": "fix", "pass": "accept"}, "cycle",
             rules=[{"when": tests, "outcome": "poor"}], otherwise="pass"),
        step("fix", "agent", {"done": "cycle", "skip": "accept"}, "cycle",
             role="artist", instructions="Adjust the image."),
        step("accept", "review", {"ok": "end", "again": "cycle"}, reviewer={"type": "person"}),
    )


def collection():
    return graph(
        "group",
        step("group", "agent", {"ready": "album"}, role="curator"),
        step("album", "for_each", {"enter": "image", "done": "end"},
             input="group", field="data.albums", max_items=2),
        step("image", "for_each", {"enter": "check", "done": "album"}, "album",
             input="album", field="item.images", max_items=2),
        step("check", "loop", {"enter": "review"}, "image", max_iterations=1),
        step("review", "review", {"yes": "image", "retry": "check", "skip": "album", "stop": "end"},
             "check", reviewer={"type": "role", "role": "editor"}),
    )


class Transitions(unittest.TestCase):
    def test_numeric_measurement_repairs_and_review(self):
        definition = quality()
        self.assertEqual(flow_validate(definition), definition)
        first = flow_start(definition)
        self.assertEqual((first["node"], first["status"], first["visit"]), ("sample", "wait", 1))
        self.assertEqual(first["iterations"], {"cycle": 1})
        report = {"scores": {"blur": 0.81, "detail": 3}}
        fix = flow_apply(definition, first, "ok", report)
        self.assertEqual((fix["node"], fix["visit"]), ("fix", 2))
        self.assertEqual(flow_context(definition, fix), {"item": None, "last": report})
        report["scores"].clear()
        self.assertEqual(fix["results"]["sample"]["scores"]["detail"], 3)
        self.assertEqual(first["results"], {})
        second = flow_apply(definition, fix, "done")
        self.assertEqual((second["node"], second["iterations"]), ("sample", {"cycle": 2}))
        accept = flow_apply(definition, second, "retry")
        self.assertEqual((accept["node"], accept["iterations"]), ("accept", {}))
        self.assertIsNone(accept["results"]["sample"])
        self.assertEqual(flow_apply(definition, accept, "again")["iterations"], {"cycle": 1})
        end = flow_apply(definition, accept, "ok")
        self.assertEqual((end["node"], end["status"], end["visit"]), ("end", "finished", 5))
        for action in (lambda: flow_stop(definition, end), lambda: flow_apply(definition, end, "ok")):
            with self.assertRaises(ValueError):
                action()

    def test_numeric_comparisons_first_rule_and_missing_values(self):
        for op, value in ((">", 2), (">=", 3), ("==", 3), ("<=", 3), ("<", 4), ("!=", 9)):
            with self.subTest(op=op):
                definition = quality()
                kind(definition, "score")["rules"] = [
                    {"when": [condition(op, value)], "outcome": "poor"},
                    {"when": [condition("==", 3)], "outcome": "pass"},
                ]
                first = flow_start(definition)
                for actual in (3, 3.0, False, True, None, "3", [3], {}):
                    outcome = flow_apply(definition, first, "ok", {"scores": {"blur": actual}})
                    self.assertEqual(outcome["node"], "fix" if type(actual) in (int, float) else "accept")
                self.assertEqual(flow_apply(definition, first, "ok", {})["node"], "accept")
        definition = quality()
        for blur, detail in ((0.79, 1), (0.8, 5), (1, None)):
            result = {"scores": {"blur": blur, "detail": detail}}
            state = flow_apply(definition, flow_start(definition), "ok", result)
            self.assertEqual((state["node"], state["iterations"]), ("accept", {}))

    def test_nested_snapshots_resume_skips_and_explicit_stop(self):
        definition = collection()
        albums = [{"images": [1, 2, 3]}, {"images": [4]}, {"images": [5]}]
        held = flow_apply(definition, flow_start(definition), "ready", {"data": {"albums": albums}})
        self.assertEqual((held["status"], held["node"], held["visit"]), ("ask_person", "album", 1))
        self.assertIn("3", held["reason"])
        self.assertEqual(flow_apply(definition, held, "stop"), flow_stop(definition, held))
        for outcome, result in (("ready", None), ("resume", {}), ("stop", 0)):
            with self.assertRaises(ValueError):
                flow_apply(definition, held, outcome, result)
        albums.clear()
        inner = flow_apply(definition, held, "resume")
        self.assertEqual((inner["status"], inner["node"], inner["iterations"]),
                         ("ask_person", "image", {"album": 1}))
        self.assertEqual(flow_context(definition, inner)["item"]["count"], 2)
        review = flow_apply(definition, inner, "resume")
        self.assertEqual(review["iterations"], {"album": 1, "image": 1, "check": 1})
        detached = flow_context(definition, review)
        self.assertEqual(detached["item"], {"item": 1, "index": 1, "count": 2})
        detached["last"].clear()
        self.assertIn("data", review["results"]["group"])
        self.assertEqual(flow_apply(definition, review, "stop")["status"], "finished")
        stopped = flow_stop(definition, review)
        self.assertEqual(stopped["status"], "stopped")
        with self.assertRaises(ValueError):
            flow_apply(definition, stopped, "yes")
        exhausted = flow_apply(definition, review, "retry", {"why": "color"})
        self.assertEqual((exhausted["status"], exhausted["node"], exhausted["visit"]),
                         ("ask_person", "check", 2))
        self.assertEqual(exhausted["iterations"], {"album": 1, "image": 1})
        resumed = flow_apply(definition, exhausted, "resume")
        self.assertEqual(resumed["iterations"], review["iterations"])
        self.assertEqual(flow_context(definition, resumed)["last"], {"why": "color"})
        second = flow_apply(definition, json.loads(json.dumps(resumed)), "yes")
        self.assertEqual(flow_context(definition, second)["item"], {"item": 2, "index": 2, "count": 2})
        third = flow_apply(definition, second, "yes")
        self.assertEqual(third, flow_apply(definition, second, "skip"))
        self.assertEqual(third["iterations"], {"album": 2, "image": 1, "check": 1})
        self.assertEqual(flow_context(definition, third)["item"], {"item": 4, "index": 1, "count": 1})
        end = flow_apply(definition, third, "yes")
        self.assertEqual((end["status"], end["iterations"], end["items"]), ("finished", {}, {}))
        self.assertEqual(end["results"]["image"]["item"], 4)
        self.assertIsNone(flow_context(definition, end)["item"])

    def test_empty_list_and_loop_settling_before_any_report(self):
        for value in (None, {}, {"data": {"albums": 5}}, {"data": {"albums": []}}):
            definition = collection()
            self.assertEqual(flow_apply(definition, flow_start(definition), "ready", value)["status"], "finished")
        definition = graph("one", step("one", "loop", {"enter": "choose"}, max_iterations=1),
                           step("choose", "decision", {"again": "one", "ok": "sample"}, "one",
                                rules=[{"when": [condition("==", 1)], "outcome": "ok"}], otherwise="again"),
                           step("sample", "command", {"ok": "end"}, command="sample"))
        held = flow_start(definition)
        self.assertEqual((held["status"], held["visit"]), ("ask_person", 0))
        self.assertEqual(flow_apply(definition, held, "resume"), held)
        self.assertEqual(flow_start(graph("end"))["visit"], 1)

    def test_automatic_routes_are_bounded(self):
        definition = graph("sample", step("pick", "decision", {"done": "end", "loop": "pick"},
                                          rules=[{"when": [condition("<", 1)], "outcome": "done"}],
                                          otherwise="loop"),
                           step("sample", "agent", {"ok": "pick"}, role="author"))
        first = flow_start(definition)
        with self.assertRaisesRegex(ValueError, "automatic"):
            flow_apply(definition, first, "ok", {"scores": {"blur": 5}})
        self.assertEqual(first["results"], {})
        self.assertEqual(flow_apply(definition, first, "ok", {"scores": {"blur": 0}})["status"], "finished")

    def test_decision_reads_current_item_and_skips_to_next(self):
        test = {"input": "run", "field": "item.width", "op": ">", "value": 500}
        definition = graph(
            "scan",
            step("scan", "command", {"done": "run"}, command="scan sizes"),
            step("run", "for_each", {"enter": "test", "done": "end"},
                 input="scan", field="images", max_items=1000),
            step("test", "decision", {"inspect": "check", "next": "run"}, "run",
                 rules=[{"when": [test], "outcome": "inspect"}], otherwise="next"),
            step("check", "review", {"ok": "run"}, "run", reviewer={"type": "person"}),
        )
        report = {"images": [{"width": 100}, {"width": 888}, {"width": 200}]}
        state = flow_apply(definition, flow_start(definition), "done", report)
        self.assertEqual((state["node"], state["iterations"]), ("check", {"run": 2}))
        self.assertEqual(flow_apply(definition, state, "ok")["status"], "finished")

    def test_nested_loop_limits_restart_and_early_break(self):
        definition = graph(
            "outer",
            step("outer", "loop", {"enter": "inner", "exit": "end"}, max_iterations=2, on_exhausted="exit"),
            step("inner", "loop", {"enter": "act", "exit": "outer"}, "outer",
                 max_iterations=2, on_exhausted="exit"),
            step("act", "agent", {"next": "inner", "break": "outer"}, "inner", role="tester"),
        )
        state = flow_start(definition)
        self.assertEqual(flow_apply(definition, state, "break")["iterations"], {"outer": 2, "inner": 1})
        for i in (1, 2):
            for j in (1, 2):
                self.assertEqual(state["iterations"], {"outer": i, "inner": j})
                state = flow_apply(definition, state, "next")
        self.assertEqual((state["status"], state["visit"], state["iterations"]), ("finished", 5, {}))


class Validation(unittest.TestCase):
    def test_graph_shape_and_invalid_routes(self):
        for edit in (
            lambda d: d.update(schema=True), lambda d: d.update(revision=-1), lambda d: d.update(extra=True),
            lambda d: d.update(edges=None), lambda d: d["nodes"].append(d["nodes"][0]),
            lambda d: d["nodes"][0].update(label=[]), lambda d: d["nodes"][0].update(id="A"),
            lambda d: d["nodes"][0].update(parent="cycle"), lambda d: d["nodes"][2].update(parent="cycle"),
            lambda d: d["nodes"][2].update(parent="sample"), lambda d: d["nodes"][2].update(parent=[]),
            lambda d: d["edges"][0].update(to="sample"), lambda d: d["edges"][0].update(to="end"),
            lambda d: d["edges"][1].update(to="accept"), lambda d: d["edges"][2].update(to="sample"),
            lambda d: d["edges"][-1].update(to="begin"), lambda d: d["edges"][-1].update(to="unknown"),
            lambda d: d["edges"][-2].update(to="cycle"), lambda d: d["edges"].append(d["edges"][0]),
            lambda d: d["edges"].pop(), lambda d: d["edges"][1].update(outcome="next"),
            lambda d: kind(d, "cycle").update(max_iterations=1001),
            lambda d: kind(d, "cycle").update(max_iterations=False),
            lambda d: kind(d, "cycle").update(on_exhausted="auto"),
            lambda d: kind(d, "fix").update(outcomes=["skip", "skip"]), lambda d: kind(d, "fix").update(role=" "),
            lambda d: kind(d, "sample").update(extra=True), lambda d: kind(d, "sample").update(command=""),
            lambda d: kind(d, "accept").update(reviewer={"type": "person", "role": "guest"}),
            lambda d: kind(d, "accept").update(reviewer={"type": "role"}),
            lambda d: kind(d, "score").update(rules=[{"outcome": "poor", "when": []}]),
            lambda d: kind(d, "score").update(rules=kind(d, "score")["rules"] * 33),
            lambda d: kind(d, "score")["rules"][0]["when"][0].update(input="cycle"),
            lambda d: kind(d, "score")["rules"][0]["when"][0].update(op="is"),
            lambda d: kind(d, "score")["rules"][0]["when"][0].update(value=True),
            lambda d: kind(d, "score")["rules"][0]["when"][0].update(value=float("nan")),
            lambda d: kind(d, "score")["rules"][0]["when"][0].update(field=""),
        ):
            definition = quality()
            edit(definition)
            with self.subTest(line=edit.__code__.co_firstlineno), self.assertRaises(ValueError):
                flow_validate(definition)

    def test_list_source_size_and_nesting(self):
        for change in ({"input": "album"}, {"input": "review"}, {"input": "check"},
                       {"field": " "}, {"max_items": 1001}, {"max_items": 0}):
            definition = collection()
            kind(definition, "album").update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                flow_start(definition)
        for depth in (8, 9):
            names = [str(n) for n in range(depth + 1)]
            containers = [step(key, "loop", {"enter": names[i + 1]}, names[i - 1] if i else None,
                               max_iterations=1000) for i, key in enumerate(names[:-1])]
            definition = graph("0", *containers, step(names[-1], "agent", {"done": "end"}, names[-2], role="a"))
            if depth == 8:
                self.assertEqual(len(flow_start(definition)["iterations"]), depth)
            else:
                with self.assertRaises(ValueError):
                    flow_start(definition)

    def test_stale_definition_and_malformed_state_are_refused(self):
        definition = collection()
        first = flow_start(definition)
        state = flow_apply(definition, first, "ready", {"data": {"albums": [{"images": [1]}]}})
        copy = deepcopy(state)
        for edit in (
            lambda s: s.update(revision=True), lambda s: s.update(visit=0), lambda s: s.update(extra=7),
            lambda s: s.update(last="album"), lambda s: s.update(status="ask_person"),
            lambda s: s.update(node="begin"), lambda s: s.update(iterations={}), lambda s: s.update(items={}),
            lambda s: s["iterations"].update(image=2), lambda s: s["iterations"].update(check=True),
            lambda s: s["items"].update(album=[None]), lambda s: s["results"]["image"].update(item=True),
            lambda s: s["results"].update(check=0), lambda s: s["results"].update(unknown={}),
        ):
            invalid = deepcopy(state)
            edit(invalid)
            with self.assertRaises(ValueError):
                flow_apply(definition, invalid, "yes")
        for outcome in ("resume", "ready", [], ""):
            with self.assertRaises(ValueError):
                flow_apply(definition, state, outcome)
        kind(definition, "review")["reviewer"]["role"] = "different"
        with self.assertRaises(ValueError):
            flow_apply(definition, state, "yes")
        self.assertEqual(state, copy)

    def test_limits_are_measured_on_json_bytes_and_state(self):
        definition = quality()
        state = flow_start(definition)
        cycle = []
        cycle.append(cycle)
        for report in (float("inf"), 10**400, {"x": float("nan")}, {"bad": (1,)}, {1: "k"},
                       "\ud800", cycle, "Я" * 8192):
            with self.assertRaises(ValueError):
                flow_apply(definition, state, "ok", report)
        accepted = flow_apply(definition, state, "ok", "Я" * 8191)
        self.assertEqual(accepted["status"], "wait")
        kind(definition, "fix").update(instructions="a" * 65536)
        with self.assertRaises(ValueError):
            flow_validate(definition)
        definition = collection()
        first = flow_start(definition)
        report = {"data": {"albums": [{"images": ["x" * 16000]}]}}
        with self.assertRaises(ValueError):
            flow_apply(definition, first, "ready", report)
        self.assertEqual(first["results"], {})
