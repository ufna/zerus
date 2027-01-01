"""Pure schema-1 Session Workflow transitions. No command or agent runs here.

The caller owns admission, matching a report to the current visit and saving
the new state atomically. Results and list items are untrusted JSON data.
Definitions and states fit 64 KiB of compact UTF-8 JSON, reports fit 16 KiB.
"""

import hashlib as flow_hashlib
import json as flow_json
import math as flow_math
import operator as flow_operator
import re as flow_re


flow_waits = ("agent", "command", "review")
flow_containers = ("loop", "for_each")
flow_comparisons = {"<": flow_operator.lt, "<=": flow_operator.le, ">": flow_operator.gt,
                    ">=": flow_operator.ge, "==": flow_operator.eq, "!=": flow_operator.ne}


def flow_check(ok, message="Invalid workflow data"):
    if not ok:
        raise ValueError(message)


def flow_encode(value, limit=65536, depth=32):
    """Bound even shared/circular Python inputs before encoding compact UTF-8."""
    remaining = limit

    def check(part, levels):
        nonlocal remaining
        remaining -= len(part) + 1 if type(part) is str else 1
        flow_check(remaining >= 0 and levels >= 0, "Workflow JSON is too large or deeply nested")
        if type(part) is dict:
            for key, child in part.items():
                flow_check(type(key) is str)
                check(key, levels - 1)
                check(child, levels - 1)
        elif type(part) is list:
            for child in part:
                check(child, levels - 1)
        elif type(part) in (float, int):
            try:
                flow_check(flow_math.isfinite(part), "Expected a finite workflow number")
            except OverflowError:
                raise ValueError("Workflow number out of range") from None
            remaining -= len(str(part)) - 1
        else:
            flow_check(part is None or type(part) in (bool, str), "Expected JSON workflow data")

    check(value, depth)
    encoded = flow_json.dumps(value, sort_keys=True, ensure_ascii=False, allow_nan=False,
                              separators=(",", ":")).encode()
    flow_check(len(encoded) <= limit, f"Workflow JSON exceeds {limit} bytes")
    return encoded


def flow_fields(obj, required, optional=""):
    keys = set(required.split())
    flow_check(type(obj) is dict and keys <= obj.keys() <= keys.union(optional.split()),
               "Unexpected or missing workflow fields")


def flow_id(value):
    flow_check(type(value) is str and flow_re.fullmatch("[a-z0-9_-]{1,64}", value),
               "Expected a workflow ID or outcome of 1 to 64 lowercase letters, digits, - or _")
    return value


def flow_text(value):
    flow_check(type(value) is str and value.strip(), "Expected nonblank workflow text")


def flow_integer(value, low=1, high=1000):
    flow_check(type(value) is int and low <= value <= high, f"Expected an integer in {low}..{high}")


def flow_read(results, spec):
    value = results.get(spec["input"])
    for key in spec["field"].split(".", 32):
        if type(value) is not dict:
            return None
        value = value.get(key)
    return value


def flow_list(results, spec):
    value = flow_read(results, spec)
    return value if type(value) is list else []


def flow_holds(results, condition):
    value = flow_read(results, condition)
    return (type(value) in (int, float)
            and flow_comparisons[condition["op"]](float(value), float(condition["value"])))


def flow_reached(seeds, links):
    seen = set(seeds)
    todo = list(seen)
    while todo:
        for other in links[todo.pop()]:
            if other not in seen:
                todo.append(other)
                seen.add(other)
    return seen


class FlowGraph:
    """Validate and index one immutable definition for a single transition."""

    def __init__(self, definition):
        self.digest = flow_hashlib.sha256(flow_encode(definition)).hexdigest()
        flow_fields(definition, "schema nodes", "revision edges")
        flow_integer(definition["schema"], 1, 1)
        self.revision = definition.get("revision", 0)
        flow_integer(self.revision, 0, 2**64 - 1)
        nodes, edges = definition["nodes"], definition.get("edges", [])
        flow_check(type(nodes) is list and len(nodes) <= 500 and type(edges) is list and len(edges) <= 2000,
                   "A workflow holds at most 500 nodes and 2000 edges")
        self.kinds, parent = {}, {}
        for node in nodes:
            flow_fields(node, "id kind", "parent label")
            key = flow_id(node["id"])
            flow_check(key not in self.kinds, f"Duplicate workflow step {key}")
            flow_check(type(node.get("label", "")) is str)
            kind = node["kind"]
            flow_check(type(kind) is dict and type(kind.get("type")) is str)
            self.kinds[key], parent[key] = kind, node.get("parent")

        starts = [key for key, kind in self.kinds.items() if kind["type"] == "start"]
        ends = [key for key, kind in self.kinds.items() if kind["type"] == "finish"]
        flow_check(len(starts) == 1 and ends, "A workflow needs one start and at least one finish")
        self.start = starts[0]
        self.parents = {}
        for key in self.kinds:
            outer, chain = parent[key], []
            while outer is not None:
                flow_check(flow_id(outer) in self.kinds and self.kinds[outer]["type"] in flow_containers
                           and key != outer and outer not in chain and len(chain) < 8,
                           f"Invalid or excessive nesting at {key}")
                chain.append(outer)
                outer = parent[outer]
            flow_check(not chain or self.kinds[key]["type"] not in ("start", "finish"),
                       "Start and finish must be outside loops")
            self.parents[key] = chain

        self.routes = {key: {} for key in self.kinds}
        reverse = {key: [] for key in self.kinds}
        for edge in edges:
            flow_fields(edge, "from outcome to")
            source, outcome, target = (flow_id(edge[k]) for k in ("from", "outcome", "to"))
            flow_check(source in self.kinds and target in self.kinds and target != self.start,
                       "A route has an unknown endpoint or returns to start")
            flow_check(outcome not in self.routes[source], f"Duplicate route at {source}")
            flow_check(all(p == source or p in self.parents[source] for p in self.parents[target]),
                       f"Route from {source} jumps into a loop")
            self.routes[source][outcome] = target
            reverse[target].append(source)

        for key, kind in self.kinds.items():
            flow_check(self.outcomes(key, kind) == self.routes[key].keys(),
                       f"Connect each declared outcome at {key} exactly once")
        forward = {key: routes.values() for key, routes in self.routes.items()}
        flow_check(flow_reached(starts, forward) == self.kinds.keys(), "Unreachable workflow step")
        flow_check(flow_reached(ends, reverse) == self.kinds.keys(), "A step has no path to a finish")

    def producer(self, key):
        return (flow_id(key) in self.kinds
                and self.kinds[key]["type"] in (*flow_waits, "for_each"))

    def outcomes(self, key, kind):
        name = kind["type"]
        if name in ("start", "finish"):
            flow_fields(kind, "type")
            return {"next"} if name == "start" else set()
        if name in flow_waits:
            if name == "agent":
                flow_fields(kind, "type role outcomes", "instructions")
                flow_text(kind["role"])
                flow_check(type(kind.get("instructions", "")) is str)
            elif name == "command":
                flow_fields(kind, "type command outcomes")
                flow_text(kind["command"])
            else:
                flow_fields(kind, "type reviewer outcomes")
                reviewer = kind["reviewer"]
                flow_fields(reviewer, "type", "role")
                if reviewer["type"] == "role":
                    flow_text(reviewer.get("role"))
                else:
                    flow_check(reviewer == {"type": "person"}, f"Invalid reviewer at {key}")
            values = kind["outcomes"]
            flow_check(type(values) is list and values, f"Declare outcomes at {key}")
            unique = {flow_id(item) for item in values}
            flow_check(len(unique) == len(values), f"Duplicate outcome at {key}")
            return unique
        if name == "decision":
            flow_fields(kind, "type rules otherwise")
            flow_check(type(kind["rules"]) is list and len(kind["rules"]) <= 32,
                       f"Expected at most 32 rules at {key}")
            values = {flow_id(kind["otherwise"])}
            for rule in kind["rules"]:
                flow_fields(rule, "when outcome")
                values.add(flow_id(rule["outcome"]))
                flow_check(type(rule["when"]) is list and rule["when"], f"Missing conditions at {key}")
                for test in rule["when"]:
                    flow_fields(test, "input field op value")
                    flow_text(test["field"])
                    flow_check(self.producer(test["input"]) and type(test["value"]) in (int, float)
                               and type(test["op"]) is str and test["op"] in flow_comparisons,
                               f"Invalid numeric condition at {key}")
            return values
        flow_check(name in flow_containers, f"Unknown kind at {key}")
        entry = self.routes[key].get("enter")
        flow_check(entry and self.parents[entry][:1] == [key], f"{key} must enter its own body")
        if name == "loop":
            flow_fields(kind, "type max_iterations", "on_exhausted")
            flow_integer(kind["max_iterations"])
            if kind.get("on_exhausted", "ask_person") == "ask_person":
                return {"enter"}
            flow_check(kind["on_exhausted"] == "exit", f"Invalid exhaustion policy at {key}")
            leave = "exit"
        else:
            flow_fields(kind, "type input field max_items")
            flow_integer(kind["max_items"])
            flow_text(kind["field"])
            source = kind["input"]
            flow_check(self.producer(source) and key != source and key not in self.parents[source],
                       f"{key} must read a result from outside its body")
            leave = "done"
        after = self.routes[key].get(leave)
        flow_check(after and after != key and key not in self.parents[after],
                   f"{key} needs a {leave} route outside its body")
        return {"enter", leave}

    @staticmethod
    def reason(kind, results):
        if kind["type"] == "loop":
            flow_check(kind.get("on_exhausted", "ask_person") == "ask_person")
            return f"Iteration limit reached ({kind['max_iterations']})."
        size = len(flow_list(results, kind))
        flow_check(size > kind["max_items"])
        return f"List contains {size} items. Its limit is {kind['max_items']}."

    def restore(self, state):
        """Check the graph pin and every live frame before accepting a report."""
        state = flow_json.loads(flow_encode(state))
        flow_fields(state, "revision definitionSha256 status node visit iterations items results last", "reason")
        flow_check(type(state["revision"]) is int and state["revision"] == self.revision
                   and state["definitionSha256"] == self.digest, "Workflow definition changed")
        key, status = flow_id(state["node"]), state["status"]
        flow_check(key in self.kinds, "Unknown workflow step")
        kind = self.kinds[key]
        held = kind["type"] in flow_containers
        if held:
            flow_check(status in ("ask_person", "stopped"))
        elif kind["type"] == "finish":
            flow_check(status == "finished")
        else:
            flow_check(kind["type"] in flow_waits and status in ("wait", "stopped"))
        flow_integer(state["visit"], 0 if held else 1, 2**64 - 1)
        counters, items, results = state["iterations"], state["items"], state["results"]
        flow_check(type(results) is dict and type(counters) is dict and type(items) is dict)
        if held:
            reason = self.reason(kind, results)
            if status == "ask_person":
                flow_check(state.get("reason") == reason)
        flow_check(status == "ask_person" or "reason" not in state)
        reports = set()
        for source, value in results.items():
            flow_check(self.producer(source), "Unknown workflow result")
            if self.kinds[source]["type"] == "for_each":
                flow_fields(value, "item index count")
                flow_integer(value["count"], 1, self.kinds[source]["max_items"])
                flow_integer(value["index"], 1, value["count"])
            else:
                flow_encode(value, 16384, 24)
                reports.add(source)
        completed = state["visit"] if held else state["visit"] - 1
        flow_check(len(reports) <= completed and (
            (not completed and state["last"] is None and not results)
            or (completed and flow_id(state["last"]) in reports)), "Missing or inconsistent last result")
        parents = self.parents[key]
        flow_check(set(counters) == set(parents)
                   and set(items) == {p for p in parents if self.kinds[p]["type"] == "for_each"},
                   "Missing or stale workflow frame")
        for frame in parents:
            spec, current = self.kinds[frame], counters[frame]
            if spec["type"] == "loop":
                flow_integer(current, 1, spec["max_iterations"])
                continue
            snapshot = items[frame]
            flow_check(type(snapshot) is list and len(snapshot) <= spec["max_items"])
            flow_integer(current, 1, len(snapshot))
            entry = {"item": snapshot[current - 1], "index": current, "count": len(snapshot)}
            flow_check(flow_encode(entry) == flow_encode(results.get(frame))
                       and flow_encode(snapshot) == flow_encode(flow_list(results, spec)[:spec["max_items"]]),
                       "Inconsistent list snapshot")
        return state

    def route(self, state, source, outcome, resume=False):
        """Follow internal edges only. A cycle without a wait must not spin."""
        counters, items, results = state["iterations"], state["items"], state["results"]
        # A resume re-enters the held container before following its enter edge.
        for _ in range(max(16, 4 * len(self.kinds)) + int(resume)):
            target = source if resume else self.routes[source][outcome]
            for frame in list(counters):
                if frame != target and frame not in self.parents[target]:
                    del counters[frame]
                    items.pop(frame, None)

            spec = self.kinds[target]
            name = spec["type"]
            if name in (*flow_waits, "finish"):
                flow_check(state["visit"] < 2**64 - 1, "Workflow visit limit reached")
                state.update(node=target, status="finished" if name == "finish" else "wait",
                             visit=state["visit"] + 1)
                # Even a full wait must have room to change "wait" to "stopped".
                limit = 65536 if name == "finish" else 65536 - 3
                return flow_json.loads(flow_encode(state, limit))
            if name == "decision":
                outcome = next((rule["outcome"] for rule in spec["rules"]
                                if all(flow_holds(results, test) for test in rule["when"])),
                               spec["otherwise"])
            else:
                # Returning from this body's descendant advances its frame.
                # A fresh entry, including a person's resume, starts at one.
                returning = target in self.parents[source]
                index = counters.pop(target) + 1 if returning else 1
                outcome = "enter"
                if name == "loop":
                    if index > spec["max_iterations"]:
                        outcome = spec.get("on_exhausted", "ask_person")
                else:
                    values = items.pop(target) if returning else flow_list(results, spec)
                    if resume:
                        values = values[:spec["max_items"]]
                    if len(values) > spec["max_items"]:
                        outcome = "ask_person"
                    elif index > len(values):
                        outcome = "done"
                    else:
                        items[target] = values
                        results[target] = {"item": values[index - 1], "index": index, "count": len(values)}
                if outcome == "ask_person":
                    state.update(node=target, status="ask_person", reason=self.reason(spec, results))
                    return flow_json.loads(flow_encode(state))
                if outcome == "enter":
                    counters[target] = index
            source, resume = target, False
        raise ValueError("Too many automatic workflow steps without a wait or finish")


def flow_validate(definition):
    FlowGraph(definition)
    return definition


def flow_start(definition):
    graph = FlowGraph(definition)
    state = dict(revision=graph.revision, definitionSha256=graph.digest, visit=0,
                 iterations={}, items={}, results={}, last=None)
    return graph.route(state, graph.start, "next")


def flow_apply(definition, state, outcome, result=None):
    """Report one declared wait outcome, or resume/stop a held container."""
    graph = FlowGraph(definition)
    updated = graph.restore(state)
    key = updated["node"]
    if updated["status"] == "ask_person":
        flow_check(result is None and outcome in ("resume", "stop"), "Expected resume or stop")
        del updated["reason"]
        if outcome == "stop":
            updated["status"] = "stopped"
            return updated
        return graph.route(updated, key, "enter", resume=True)
    flow_check(updated["status"] == "wait" and flow_id(outcome) in graph.routes[key],
               "The workflow is not waiting for that outcome")
    flow_encode(result, 16384, 24)
    updated["results"][key] = result
    updated["last"] = key
    return graph.route(updated, key, outcome)


def flow_stop(definition, state):
    """Stop explicitly without interpreting a wait's own 'stop' outcome."""
    updated = FlowGraph(definition).restore(state)
    flow_check(updated["status"] in ("ask_person", "wait"), "This workflow has ended")
    updated.pop("reason", None)
    updated["status"] = "stopped"
    flow_encode(updated)
    return updated


def flow_context(definition, state):
    """Return detached, untrusted current item metadata and last reported JSON."""
    graph = FlowGraph(definition)
    saved = graph.restore(state)
    frame = next((key for key in graph.parents[saved["node"]] if key in saved["items"]), None)
    return {"item": saved["results"].get(frame), "last": saved["results"].get(saved["last"])}
