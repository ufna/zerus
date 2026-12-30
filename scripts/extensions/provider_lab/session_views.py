"""Display access to already approved session installations.

The trusted supervisor chooses the registry and its socket. Desktop callers
only see the existing page and tab contract. They cannot select programs,
issue notifications, pump effects, alter a grant or choose the state path.
"""
from contextlib import ExitStack, closing, contextmanager
import json
import re

if __package__:
    from . import channel, gateway, session_update, views
    from .session_host import Host
else:
    import channel
    import gateway
    import session_update
    import views
    from session_host import Host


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
        if not self.active(token) or method not in ("view", "command", "outcome"):
            raise channel.ProtocolError("unavailable")
        with self.owner._worker() as worker:
            reply = worker.invoke(self.owner, method, event)
            if method == "outcome" and reply == {"status": "absent"}:
                return {"status": "refused"}
            return reply


def _identity(host):
    grant = host.db.execute("SELECT approval FROM owners LIMIT 1").fetchone()
    if not grant or not grant[0]:
        raise channel.ProtocolError("missing installation")
    review = json.loads(grant[0])
    if not _Display(host).active(host.generation) or review["generation"] != host.generation:
        raise channel.ProtocolError("inactive installation")
    return review["package"], review["project"]


class SessionViews:
    """Closed registry. A reinstallation must be bound by the supervisor again."""

    def __init__(self, hosts):
        self.registry = {}
        for host in hosts:
            with host._lock():
                name, project = _identity(host)
                if (len(name) > 64 or not re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+", name)
                        or name in self.registry or len(self.registry) >= 4):
                    raise channel.ProtocolError("invalid display registry")
                self.registry[name] = (host.root, host.cli, project, host.generation)

    def request(self, req):
        if req == {"op": "list"}:
            result = []
            for name, (root, cli, _, generation) in self.registry.items():
                with closing(Host(root, cli=cli)) as host:
                    if _Display(host).active(generation):
                        result.append(name)
            return {"providers": result}
        if (type(req) is not dict or req.get("op") not in ("view", "command", "outcome")
                or not isinstance(req.get("provider"), str) or req["provider"] not in self.registry):
            raise channel.ProtocolError("unsupported display request")
        name = req["provider"]
        root, cli, project, generation = self.registry[name]
        with closing(Host(root, cli=cli)) as host:
            with self._access(host, req) as acquired:
                if not acquired:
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
                if req["op"] == "command" and host.unsettled():
                    return {"status": "stale"}
                if req["op"] == "outcome" and host._has("view_tickets"):
                    # This installation has one package and project for life.
                    # Never call a successor to resolve an earlier generation.
                    archived = _archived(host, req)
                    if archived:
                        return archived
                return views.Views(_Display(host), project, [name]).request(req)

    @staticmethod
    @contextmanager
    def _access(host, req):
        with ExitStack() as stack:
            try:
                stack.enter_context(host._lock(seconds=.25))
            except BlockingIOError:
                if req["op"] != "command":
                    raise
                yield False
                return
            yield True

    def serve(self, path):
        with gateway.serve_at(path) as server:
            while True:
                connection, _ = server.accept()
                gateway.respond(connection, self)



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
