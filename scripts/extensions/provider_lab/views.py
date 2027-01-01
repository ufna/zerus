"""Host-rendered local views and single-use commands for trusted trial modules."""

import hashlib
import json
import re
import time

if __package__:
    from .channel import DOCUMENT_BYTES, ProtocolError, UnsupportedMethod, safe_text, valid_document
    from .protocol import opaque, valid_id
else:
    from channel import DOCUMENT_BYTES, ProtocolError, UnsupportedMethod, safe_text, valid_document
    from protocol import opaque, valid_id


MEMBER_PREFIX = "member."


def _check(value):
    if not value:
        raise ProtocolError("invalid view protocol")


def _text(value, label=True, *, limit=96):
    _check(isinstance(value, str))
    if label:
        _check(1 <= len(value) <= limit and value.strip() == value)
    else:
        _check(len(value) <= 256)
    _check(safe_text(value))


def _edit_text(value, limit):
    _text(value, limit=limit)
    _check(value.isprintable())


def _edit(view, graph):
    edit = view["graphEdit"]
    fields = {"editable", "max"}
    _check(type(edit) is dict and fields <= set(edit))
    limit = edit["max"]
    _check(type(limit) is int and 1 <= limit <= 8)
    position = {key: i for i, key in enumerate(graph)}
    for key, deps in graph.items():
        _check(len(key) <= 8 and len(deps) <= limit)
        _check(all(d in position and position[d] < position[key] for d in deps))
    ids = edit["editable"]
    if ids == []:
        _check(set(edit) == fields)
        return
    fields.add("action")
    _check(set(edit) in (fields, fields | {"allowed"}))
    _check(any(a["id"] == edit["action"] and set(a) == {"id", "label", "input"} for a in view["actions"]))
    _check(type(ids) is list and 1 <= len(ids) <= len(graph))
    _check(all(valid_id(key) and key in graph for key in ids) and len(ids) == len(set(ids)))
    if "allowed" in edit:
        rows = edit["allowed"]
        _check(type(rows) is list and len(rows) == len(ids))
        for key, row in zip(ids, rows):
            _check(type(row) is dict and set(row) == {"id", "choices"} and row["id"] == key)
            choices = row["choices"]
            _check(type(choices) is list and len(choices) <= position[key])
            _check(all(valid_id(d) and d in position and position[d] < position[key] for d in choices))
            _check(len(set(choices)) == len(choices) and graph[key] <= set(choices))


def _graph_value(view, value):
    # Validate the canonical replacement against the freshly rendered offer.
    # The guest still decides whether the change is legal at commit.
    edit = view["graphEdit"]
    key, *deps = value.split(" ")
    _check(key in edit["editable"] and len(deps) <= edit["max"])
    order = [node["id"] for node in view["graph"]]
    _check(deps == [d for d in order[:order.index(key)] if d in deps])
    if "allowed" in edit:
        _check(set(deps) <= set(edit["allowed"][edit["editable"].index(key)]["choices"]))


def validate(view, *, surface="page"):
    _check(type(view) is dict)
    fields = {"revision", "title", "rows", "actions"}
    _check(set(view) in (fields, fields | {"graph"}, fields | {"graph", "graphEdit"}))
    _check(type(view["revision"]) is int and 0 < view["revision"] < 2**53)
    _text(view["title"])
    rows, actions = view["rows"], view["actions"]
    _check(type(rows) is list and len(rows) <= 12)
    for row in rows:
        _check(type(row) is dict and set(row) == {"label", "value"})
        _text(row["label"])
        _text(row["value"], False)
    _check(type(actions) is list and len(actions) <= 8)
    ids = set()
    for item in actions:
        _check(type(item) is dict and set(item) in ({"id", "label"}, {"id", "label", "input"},
                                                     {"id", "label", "input", "choices"},
                                                     {"id", "label", "input", "edit"},
                                                     {"id", "label", "input", "document"}))
        _check(valid_id(item["id"]) and item["id"] not in ids)
        ids.add(item["id"])
        _text(item["label"])
        if "input" in item:
            _text(item["input"])
        if "document" in item:
            doc = item["document"]
            _check(surface == "page" and type(doc) is dict and set(doc) == {"maxBytes"}
                   and type(doc["maxBytes"]) is int and 1 <= doc["maxBytes"] <= DOCUMENT_BYTES)
        if "edit" in item:
            edit = item["edit"]
            _check(type(edit) is dict and set(edit) == {"initial", "max"}
                   and type(edit["max"]) is int and 1 <= edit["max"] <= 480)
            if edit["initial"] != "":
                _edit_text(edit["initial"], edit["max"])
        if "choices" in item:
            options = item["choices"]
            _check(type(options) is list and 1 <= len(options) <= 64)
            for option in options:
                _check(type(option) is dict and set(option) == {"label", "value"})
                _text(option["label"])
                _text(option["value"])
            for field in ("label", "value"):
                _check(len({option[field] for option in options}) == len(options))
    if "graph" in view:
        nodes = view["graph"]
        _check(type(nodes) is list and 1 <= len(nodes) <= (64 if "graphEdit" in view else 12))
        graph = {}
        for node in nodes:
            _check(type(node) is dict and set(node) == {"id", "label", "after"})
            _text(node["label"])
            _check(valid_id(node["id"]) and node["id"] not in graph)
            deps = node["after"]
            _check(type(deps) is list and len(deps) < len(nodes) and all(map(valid_id, deps)))
            _check(len(set(deps)) == len(deps))
            graph[node["id"]] = set(deps)
        if "graphEdit" in view:
            _edit(view, graph)
        while graph:
            ready = {node for node, deps in graph.items() if not deps}
            _check(ready)
            graph = {node: deps - ready for node, deps in graph.items() if node not in ready}
    return hashlib.sha256(json.dumps(view, sort_keys=True).encode()).hexdigest()


def _token(key):
    _check(isinstance(key, str) and re.fullmatch("[0-9a-f]{32}", key))


def validate_status(report):
    _check(type(report) is dict and set(report) == {"status"} and report["status"] in
           ("applied", "refused", "stale", "unknown"))


def create_tickets(db):
    db.execute("""CREATE TABLE IF NOT EXISTS view_tickets(
        token TEXT PRIMARY KEY, activation TEXT, surface TEXT, selection TEXT,
        digest TEXT, expires INTEGER, status TEXT)""")
    db.execute("CREATE UNIQUE INDEX IF NOT EXISTS command_in_flight "
               "ON view_tickets(activation) WHERE status='unknown'")


class Views:
    """One serialized gateway. Retain 64 offers and 256 command receipts."""

    def __init__(self, sdk, project, providers, *, resolve_member=None):
        _check(1 <= len(providers) <= 4 and len(set(providers)) == len(providers))
        for name in providers:
            _check(len(name) <= 64 and re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+", name))
        self.sdk, self.project, self.names = sdk, project, tuple(providers)
        self.resolve_member = resolve_member
        self.db = sdk.host.db
        create_tickets(self.db)

    def _pending(self, activation):
        return self.sdk.host.row("SELECT surface,selection,token FROM view_tickets WHERE "
                                 "activation=? AND status='unknown'", activation)

    def _prune(self):
        # Never evict an undecided receipt or a currently actionable offer.
        self.db.execute("DELETE FROM view_tickets WHERE rowid IN (SELECT rowid FROM "
                        "view_tickets WHERE status IS NOT NULL AND status!='unknown' "
                        "ORDER BY rowid DESC LIMIT -1 OFFSET 256)")

    def _active(self, name):
        token = self.sdk.current(name, self.project)
        if token and self.sdk.active(token):
            return token
        return None

    def _retire(self, key):
        # A changed view, missing member or outcome lookup before admission
        # retires the exact offer even if the earlier state returns.
        with self.db:
            changed = self.db.execute("UPDATE view_tickets SET status='stale' "
                                      "WHERE token=? AND status IS NULL", (key,))
            self._prune()
        return {"status": "stale" if changed.rowcount else "unknown"}

    def request(self, req):
        _check(type(req) is dict)
        if req == {"op": "list"}:
            return {"providers": [name for name in self.names if self._active(name)]}
        if req.get("op") == "groups":
            # Simulator installations have no native session origins.
            _check(set(req) == {"op", "provider"} and req["provider"] in self.names)
            return {"status": "unsupported"}
        base = {"op", "provider", "surface", "selection"}
        _check(base <= set(req) and req["provider"] in self.names)
        activation = self._active(req["provider"])
        surface, selection = req["surface"], req["selection"]
        member = isinstance(selection, str) and selection.startswith(MEMBER_PREFIX)
        guest_selection = selection.removeprefix(MEMBER_PREFIX) if member else selection
        if surface == "tab":
            _check(not member or self.resolve_member is not None)
            _token(guest_selection)
        else:
            _check(surface == "page" and selection is None)

        def guest_context():
            # Keep the original selection on the ticket, including for
            # outcome recovery after the member has left the projection.
            if not member:
                return {"surface": surface, "selection": selection}
            handle = self.resolve_member(selection)
            if handle is None:
                return None
            _token(handle)
            return {"surface": surface, "selection": guest_selection, "member": handle}

        if req["op"] == "view":
            _check(activation and set(req) == base)
            context = guest_context()
            _check(context)
            view = self.sdk.invoke(activation, "view", context)
            digest = validate(view, surface=surface)
            token = opaque()
            with self.db:
                self.db.execute("UPDATE view_tickets SET status='stale' WHERE status IS NULL AND "
                                "activation=? AND surface=?", (activation, surface))
                self.db.execute("INSERT INTO view_tickets VALUES(?,?,?,?,?,?,NULL)",
                                (token, activation, surface, selection, digest, int(time.time()) + 600))
                self.db.execute("UPDATE view_tickets SET status='stale' WHERE rowid IN (SELECT rowid FROM "
                                "view_tickets WHERE status IS NULL ORDER BY rowid DESC LIMIT -1 OFFSET 64)")
                self._prune()
            response = {"view": view, "token": token}
            pending = self._pending(activation)
            if pending:
                response["unresolved"] = dict(pending)
            return response
        _check("token" in req)
        key = req["token"]
        _token(key)
        ticket = self.sdk.host.row("SELECT * FROM view_tickets WHERE token=? AND activation=? "
                                   "AND surface=? AND selection IS ?", key, activation, surface, selection)
        if req["op"] == "outcome":
            _check(set(req) == base | {"token"})
            if not ticket:
                return {"status": "unknown"}
            if ticket["status"] is None:
                return self._retire(key)
            if ticket["status"] != "unknown":
                return {"status": ticket["status"]}
            report = self.sdk.invoke(activation, "outcome", {"request": key})
            # Only a settled worker's explicit proof for this pending command
            # can close it without a committed outcome. Never retry the command.
            if report == {"status": "absent"}:
                report = {"status": "refused"}
            return self._finish(key, report)
        fields = base | {"token", "id"}
        _check(req["op"] == "command" and set(req) in (fields, fields | {"value"}, fields | {"document"}))
        if "document" in req:
            _check(surface == "page" and valid_document(req["document"]))
        if not ticket or ticket["status"]:
            return {"status": "stale"}
        if ticket["expires"] <= time.time() or self._pending(activation):
            return self._retire(key)
        context = guest_context()
        if context is None:
            return self._retire(key)
        view = self.sdk.invoke(activation, "view", context)
        if validate(view, surface=surface) != ticket["digest"]:
            return self._retire(key)
        item = next((a for a in view["actions"] if a["id"] == req["id"]), None)
        _check(item and ("document" in item) == ("document" in req)
               and ("input" in item) == ("value" in req or "document" in req))
        event = dict(context, revision=view["revision"], request=key, id=item["id"])
        if "document" in req:
            _check(valid_document(req["document"], item["document"]["maxBytes"]))
            event["document"] = req["document"]
        if "value" in req:
            if "edit" in item:
                _edit_text(req["value"], item["edit"]["max"])
            else:
                _text(req["value"])
            if view.get("graphEdit", {}).get("action") == item["id"]:
                _graph_value(view, req["value"])
            event["value"] = req["value"]
        # A view callback may itself have changed the provider's checkpoint.
        if member and guest_context() != context:
            return self._retire(key)
        with self.db:
            # Never grant a second execution, even after losing the first response.
            self.db.execute("BEGIN IMMEDIATE")
            if not self.sdk.active(activation) or self._pending(activation) or not self.db.execute(
                    "DELETE FROM view_tickets WHERE token=? AND status IS NULL AND expires>?",
                    (key, int(time.time()))).rowcount:
                return {"status": "stale"}
            self.db.execute("INSERT INTO view_tickets VALUES(?,?,?,?,?,?,'unknown')", tuple(ticket)[:-1])
            if hasattr(self.sdk, "decision"):
                self.sdk.decision(key, "unknown", hashlib.sha256(json.dumps(event, sort_keys=True).encode()).hexdigest())
            if "choices" in item and not any(option["value"] == req["value"] for option in item["choices"]):
                # Settle the original ticket without involving the guest. The
                # client can recover the same refusal if its response is lost.
                self.db.execute("UPDATE view_tickets SET status='refused' WHERE token=?", (key,))
                if hasattr(self.sdk, "decision"):
                    self.sdk.decision(key, "refused")
                return {"status": "refused"}
        try:
            report = self.sdk.invoke(activation, "command", event)
        except UnsupportedMethod:
            report = {"status": "refused"}
        return self._finish(key, report)

    def _finish(self, key, report):
        validate_status(report)
        with self.db:
            if report["status"] != "unknown" and hasattr(self.sdk, "decision"):
                self.sdk.decision(key, report["status"])
            self.db.execute("UPDATE view_tickets SET status=? WHERE token=? AND status='unknown'",
                            (report["status"], key))
            self._prune()
        return report
