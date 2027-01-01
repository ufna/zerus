"""Lifetime of a foreground operator window and its single local console."""

from contextlib import suppress
import os
from pathlib import Path
from queue import Empty, Full, Queue
import sys
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import console
    import control
    import usage
    from control import execute, parse, require, Refused
finally:
    sys.path.pop(0)


class Panel:
    """Only the kit window can submit a new private review to this thread."""

    def __init__(self, parent, generation, ready):
        self.home = parent
        self.root = parent / "operator"
        self.generation = generation
        self.stop = threading.Event()
        self.closed = threading.Event()
        self.ready = ready
        self.items = Queue(maxsize=1)

    def args(self, *options):
        return console.parse(["serve", "--operator", str(self.root), "--generation", self.generation,
                              "--panel", str(self.home / "panel"), *options])

    def run(self, usage=False):
        try:
            console.execute(self.args(*(["--usage"] if usage else [])), window=self)
        finally:
            self.closed.set()

    def propose(self, options, digest):
        """The caller has approved preparation only. Execution needs a separate desktop action."""
        answer = Queue(maxsize=1)
        require(not self.stop.is_set() and not self.closed.is_set(), "panel_not_open")
        try:
            self.items.put_nowait((tuple(options), digest, answer))
        except Full:
            raise Refused("review_in_progress") from None
        while not self.closed.is_set():
            try:
                require(answer.get(timeout=.25), "review_changed_or_busy")
                return
            except Empty:
                pass
        raise Refused("panel_closed")

    def _offer(self, current, options, digest):
        require(not current.job or not current.job.is_alive(), "still_running")
        args = self.args(*options)
        gate = console.proposed_gate(args, self.root)
        require(gate is not None and digest, "missing_proposal")
        replacement = console.Console(current.owner, self.generation, gate=gate, expected=digest,
                                      snapshot=current.snapshot, stop=self.stop)
        # A stale Start must not apply to a later scope, even if a new proposal
        # was prepared before the desktop refreshed the page.
        with current.owner._lock(seconds=1), current.db:
            current.db.execute("BEGIN IMMEDIATE")
            require(not self.stop.is_set() and current.active(current.activation)
                    and not current.owner.unsettled(), "unresolved_input")
            require(not current.row("SELECT 1 FROM view_tickets WHERE activation=? AND status='unknown'",
                                    current.activation), "unresolved_input")
            current.db.execute("UPDATE view_tickets SET status='stale' WHERE activation=? AND status IS NULL",
                               (current.activation,))
        return replacement

    def serve(self, server, current):
        self.ready()
        try:
            while not self.stop.is_set() and current.active(current.activation):
                try:
                    options, digest, answer = self.items.get_nowait()
                except Empty:
                    pass
                else:
                    try:
                        current = self._offer(current, options, digest)
                    except Exception:
                        answer.put(False)
                    else:
                        answer.put(True)
                    continue
                try:
                    connection, _ = server.accept()
                except TimeoutError:
                    continue
                if self.stop.is_set():
                    connection.close()
                    return
                console.gateway.respond(connection, current)
        finally:
            if current.job and current.job.ident is not None:
                current.job.join()


def schedule(home, generation, deadline, cancel):
    """Run the existing coordinator under its original lock and CLI pin."""
    seconds = min(86400, deadline - int(time.time()))
    require(seconds > 0, "expired")
    args = parse(["watch", "--operator", str(home / "operator"), "--generation", generation,
                  "--seconds", str(seconds), "--until-done"])
    return execute(args, cancel=cancel)


def revoke(home, generation):
    return execute(parse(["revoke", "--operator", str(home / "operator")]), generation=generation)


def commit(repo):
    repo = control.canonical(str(repo))
    require(repo.is_dir(), "choose_a_checkout")
    return console.console_gate.source.git(repo, "rev-parse", "--verify", "HEAD").strip().decode("ascii")


def save_report(target, html):
    usage.resume.publish(usage._path(str(target), new=True), html.encode("utf-8"))


def new_home(home, folder, cli, prepare):
    control.canonical(str(folder))
    control.canonical(str(cli))
    control.canonical(str(home), new=True)
    control.outside_checkout(home)
    require(folder not in home.parents and control.KIT not in home.parents, "external_storage_required")
    home.mkdir(mode=0o700)
    created = home.lstat()
    try:
        return prepare()
    except Exception:
        # Never remove an existing folder or a partial installation.
        with suppress(OSError):
            if os.path.samestat(home.lstat(), created):
                home.rmdir()
        raise
