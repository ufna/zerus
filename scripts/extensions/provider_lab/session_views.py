"""Display access to already approved session installations.

The trusted supervisor chooses the registry and its socket. Desktop callers
can request pages, tabs and session groups. They cannot select programs,
issue notifications, pump effects, alter a grant or choose the state path.
"""
from contextlib import ExitStack, closing, contextmanager
from hashlib import sha256
import json
import re

if __package__:
    from . import channel, protocol, session_update, views
    from .session_host import Host, _id as _valid_uuid, _native_origin
else:
    import channel
    import protocol
    import session_update
    import views
    from session_host import Host, _id as _valid_uuid, _native_origin


class _Display:
    """Adapt one generation to the existing one-use view ticket ledger."""

    def __init__(self, owner):
        self.owner = owner
        self.host = self
        self.db = owner.db

    def decision(self, key, status, digest=None):
        self.owner._decision("command", status, request=key, digest=digest)

    def row(self, sql, *args):
        return self.db.execute(sql, args).fetchone()

    def current(self, package, project):
        # The registry has already matched the requested ID under the lease.
        return self.owner.generation

    def active(self, token):
        return self.owner.active(token) and not session_update.pending(self.owner)

    def invoke(self, token, method, event):
        if not self.active(token) or method not in channel.DISPLAY_METHODS:
            raise channel.ProtocolError("unavailable")
        # Choose the mount before importing any guest code, including guests
        # that turn out to have no groups method.
        with self.owner._worker(read_only=method == "groups") as worker:
            return worker.invoke(self.owner, method, event)


def _identity(host):
    grant = host.db.execute("SELECT approval FROM owners LIMIT 1").fetchone()
    if not grant or not grant[0]:
        raise channel.ProtocolError("missing installation")
    review = json.loads(grant[0])
    if not _Display(host).active(host.generation) or review["generation"] != host.generation:
        raise channel.ProtocolError("inactive installation")
    return review["package"], review["project"]


def _member_origin(host, handle):
    # Starts survive approved program changes within this installation. A send
    # can share the handle but cannot establish membership.
    rows = host.db.execute("""SELECT state,request,target,slot,origin FROM effects
                              WHERE op='start' AND handle=? LIMIT 2""", (handle,)).fetchall()
    views._check(len(rows) == 1 and rows[0]["state"] == "confirmed")
    row = rows[0]
    try:
        origin = json.loads(row["origin"], object_pairs_hook=channel._unique)
    except (TypeError, ValueError, RecursionError) as error:
        raise channel.ProtocolError("invalid start origin") from error
    target = host.targets.get(row["target"])
    views._check(type(origin) is dict and type(target) is dict)
    slots = target.get("slots")
    views._check(type(slots) is list and type(row["slot"]) is int and 0 <= row["slot"] < len(slots))
    slot = slots[row["slot"]]
    views._check(type(slot) is dict and _valid_uuid(row["request"]))
    identity = {key: origin.get(key + "_id") for key in ("machine", "launch", "run", "conversation")}
    views._check(identity["machine"] == target.get("machine"))
    if "existing" in slot:
        # An attachment retains its earlier launch and native conversation ID.
        # Recheck the approved agent's exact format without changing the pin.
        views._check(origin == slot["existing"] and _native_origin(origin, slot.get("agent")))
    else:
        views._check(all(map(_valid_uuid, identity.values())) and identity["launch"] == row["request"])
    return identity


def _group_label(value):
    views._text(value)
    views._check(len(value) <= 64)
    return value


def _project_groups(host, report, *, notices=False):
    views._check(type(report) is dict and "groups" in report and set(report) <= {"groups", "memberTabs", "notices"}
                 and type(report["groups"]) is list and len(report["groups"]) <= 16)
    if "memberTabs" in report:
        views._check(type(report["memberTabs"]) is int and report["memberTabs"] == 1)
    result = {"groups": []}
    if "notices" in report:
        labels = report["notices"]
        views._check(notices and type(labels) is list and len(labels) <= 8)
        for label in labels:
            views._text(label)
        views._check(len(set(labels)) == len(labels))
        result["notices"] = labels
    bindings, ids, handles = {}, set(), set()
    for group in report["groups"]:
        views._check(type(group) is dict and set(group) == {"id", "label", "members"}
                     and protocol.valid_id(group["id"]) and group["id"] not in ids)
        ids.add(group["id"])
        label = _group_label(group["label"])
        views._check(type(group["members"]) is list and 1 <= len(group["members"]) <= 64 - len(handles))
        members, has_primary = [], False
        for member in group["members"]:
            views._check(type(member) is dict and set(member) == {"handle", "label", "primary"})
            handle, primary = member["handle"], member["primary"]
            views._token(handle)
            views._check(handle not in handles and type(primary) is bool and not (primary and has_primary))
            handles.add(handle)
            has_primary |= primary
            origin = _member_origin(host, handle)
            item = dict(label=_group_label(member["label"]), primary=primary, **origin)
            if "memberTabs" in report:
                # Bind to this installation's confirmed start and placement.
                # Presentation changes (labels, ordering) keep the same tab.
                data = [host.generation, group["id"], handle, origin]
                digest = sha256(json.dumps(data, sort_keys=True, separators=(",", ":")).encode())
                selection = views.MEMBER_PREFIX + digest.hexdigest()[:32]
                views._check(selection not in bindings)
                item["selection"] = selection
                bindings[selection] = handle
            members.append(item)
        result["groups"].append(dict(id=group["id"], label=label, members=members))
    return result, bindings


class SessionViews:
    """Closed registry. A reinstallation must be bound by the supervisor again."""

    # A standalone client may adapt its own page events. The registry still
    # resolves the installation, selection and one-use tickets on every call.
    display_type = _Display
    # Opening a registry and serving a request contend with the same worker.
    # A client constructing a registry per request needs a bounded wait at
    # both points, before any command can be admitted.
    access_timeout = .25

    def __init__(self, hosts):
        self.registry = {}
        self._installed = False
        for host in hosts:
            with host._lock(seconds=self.access_timeout):
                name, project = _identity(host)
                if (len(name) > 64 or not re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+", name)
                        or name in self.registry or len(self.registry) >= 4):
                    raise channel.ProtocolError("invalid display registry")
                self.registry[name] = (host.root, host.cli, project, host.generation)

    @classmethod
    def installed(cls, host, name, project):
        """Bind a verified registration. request() rechecks it under _access."""
        registry = cls([])
        registry._installed = True
        registry.registry[name] = (host.root, host.cli, project, host.generation)
        return registry

    def _projection(self, host, generation, *, notices=False):
        views._check(_valid_uuid(generation))
        display = _Display(host)
        projection = ({"groups": []}, {})
        # The installed desktop starts a fresh operator per request. Keep
        # just the explicit negative capability in the operator journal,
        # never a projection, a transient error or any guest state.
        if not (host._has("unsupported_groups") and host.db.execute(
                "SELECT 1 FROM unsupported_groups WHERE generation=?", (generation,)).fetchone()):
            try:
                report = display.invoke(generation, "groups", {"notices": "1"} if notices else {})
            except channel.UnsupportedMethod:
                with host.db:
                    host.db.execute("""CREATE TABLE IF NOT EXISTS unsupported_groups(
                        singleton INTEGER PRIMARY KEY CHECK(singleton=1), generation TEXT NOT NULL)""")
                    host.db.execute("INSERT OR REPLACE INTO unsupported_groups VALUES(1, ?)", (generation,))
            else:
                projection = _project_groups(host, report, notices=notices)
        if not display.active(generation):
            return None
        return projection

    def request(self, req):
        if req == {"op": "list"}:
            result = []
            for name, (root, cli, _, generation) in self.registry.items():
                with closing(Host(root, cli=cli)) as host:
                    if _Display(host).active(generation):
                        result.append(name)
            return {"providers": result}
        if (type(req) is not dict or req.get("op") not in channel.DISPLAY_METHODS
                or not isinstance(req.get("provider"), str) or req["provider"] not in self.registry):
            raise channel.ProtocolError("unsupported display request")
        if req["op"] == "groups":
            # Desktop management requests use string versions. Member
            # resolution always makes the original request without a hint.
            views._check(set(req) == {"op", "provider"}
                         or (set(req) == {"op", "provider", "notices"} and req["notices"] == "1"))
        name = req["provider"]
        root, cli, project, generation = self.registry[name]
        with closing(Host(root, cli=cli)) as host:
            host.desktop_limits = self._installed
            with self._access(host, req) as acquired:
                if req["op"] == "groups" and not _Display(host).active(generation):
                    return {"status": "unavailable"}
                if req["op"] == "command" and (not acquired or host.unsettled()):
                    # No command was admitted. Consume only this offer. A
                    # concurrent or lost earlier admission needs an outcome.
                    if host._has("view_tickets"):
                        with host.db:
                            changed = host.db.execute(
                                """UPDATE view_tickets SET status='stale' WHERE token=? AND activation=?
                                   AND surface=? AND selection IS ? AND status IS NULL""",
                                (req.get("token"), generation, req.get("surface"), req.get("selection")))
                            if changed.rowcount:
                                return {"status": "stale"}
                    return {"status": "unknown"}
                if generation != host.generation or _identity(host) != (name, project):
                    raise channel.ProtocolError("stale installation")
                if req["op"] == "groups":
                    if not acquired:
                        # Only an active, matching registration can report contention.
                        views._check(_valid_uuid(generation))
                        return {"status": "busy", "generation": generation}
                    projection = self._projection(host, generation, notices="notices" in req)
                    if projection is None:
                        return {"status": "unavailable"}
                    return {"generation": generation, **projection[0]}
                if req["op"] == "outcome" and host._has("view_tickets"):
                    # This installation has one package and project for life.
                    # Never call a successor to resolve an earlier generation.
                    archived = _archived(host, req)
                    if archived:
                        return archived

                def resolve_member(selection):
                    # The handle map is private and lasts only for this check.
                    projection = self._projection(host, generation)
                    return projection[1].get(selection) if projection is not None else None

                return views.Views(self.display_type(host), project, [name], resolve_member=resolve_member).request(req)

    @classmethod
    @contextmanager
    def _access(cls, host, req):
        with ExitStack() as stack:
            try:
                stack.enter_context(host._lock(seconds=cls.access_timeout))
            except BlockingIOError:
                if req["op"] not in ("command", "groups"):
                    raise
                yield False
                return
            yield True

    def serve(self, path):
        # The socket bridge belongs to source operators only. Installed
        # requests enter through session_desktop and never open a listener.
        if __package__:
            from . import display_socket
        else:
            import display_socket
        with display_socket.serve_at(path) as server:
            while True:
                connection, _ = server.accept()
                display_socket.respond(connection, self)



def _archived(host, req):
    if (set(req) != {"op", "provider", "surface", "selection", "token"}
            or not isinstance(req["token"], str)):
        raise channel.ProtocolError("invalid outcome")
    row = host.db.execute("""SELECT status FROM view_tickets WHERE token=? AND surface=?
                             AND selection IS ? AND activation!=?""",
                          (req["token"], req["surface"], req["selection"], host.generation)).fetchone()
    if row and row[0] in ("refused", "applied", "stale"):
        return {"status": row[0]}
    return None
