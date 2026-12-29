"""Exercise two synthetic providers through one fixed offline host contract."""

import argparse
from contextlib import ExitStack
from hashlib import sha256
import json
from pathlib import Path
import tempfile

if __package__:
    from . import channel, lab
else:
    import channel
    import lab


def digest(path):
    return sha256(Path(path).read_bytes()).hexdigest()


def host_hashes():
    base = Path(__file__).parent
    return {f.name: digest(f) for f in sorted(base.glob("*.py"))
            if not f.name.startswith("test_") and f.stem not in ("cedar", "tide", "trial")}


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def trial(root, isolate=False):
    hashes = host_hashes()
    here = Path(__file__).parent
    providers = {"forest.cedar": here / "cedar.py", "sea.tide": here / "tide.py"}
    requirements = {"targets": (1, 0), "start": (1, 0), "send": (1, 0), "receipt": (2, 0)}
    operations = lab.negotiate(requirements)
    targets = (("west", "codex-fixture"), ("east", "claude-fixture"))
    generation, workers, reports, trace = {}, {}, {}, []
    with ExitStack() as stack:
        def open_host():
            host = lab.Lab(root / "host.db")
            stack.callback(host.close)
            return host

        host = open_host()
        for name, provider in providers.items():
            review = lab.Review(name, digest(provider), "orchard", targets,
                                operations, parallel=4, per_hour=100)
            generation[name] = host.trust(review)
            trace.append(dict(package=name, decision="trust", digest=review.digest,
                              operations=requirements, machines=targets, project=review.project,
                              parallel=review.parallel, perHour=review.per_hour,
                              expires=review.expires))

        lost, returned = False, False
        for tick in range(500):
            for name, provider in providers.items():
                if reports.get(name, {}).get("status") == "done":
                    continue
                gen = generation[name]
                if name not in workers:
                    workers[name] = channel.Worker(host, root, gen, provider, isolate)
                    stack.callback(workers[name].close)
                effects = []
                try:
                    # Lose the first response after a send is durably confirmed.
                    host.crash = "confirmed" if not lost and name == "forest.cedar" and host.row(
                        "SELECT count(*) FROM sessions WHERE gen=?", gen)[0] == 4 else None
                    reports[name] = workers[name].step(host, effects)
                    require(reports[name]["status"] != "blocked", "unexpected refusal")
                except lab.Interrupted as error:
                    require(not lost and error.args == ("confirmed",) and len(effects) == 1
                            and name == "forest.cedar" and effects[0]["op"] == "send",
                            "unexpected interruption")
                    lost = True
                    host.close()
                    host = open_host()
                    del workers[name]
                    trace.append(dict(package=name, lostReply=effects[0]["id"]))
                for request in effects:
                    rid = request["id"]
                    answer = host.connect(gen)({"op": "receipt", "request": request})
                    require(answer["status"] == "confirmed", "missing durable receipt")
                    event = dict(package=name, tick=tick, op=request["op"], id=rid,
                                 status=answer["status"])
                    if request["op"] == "send":
                        # Independent fixture input, never a rule in the host.
                        changes = not returned and request["text"].startswith("Review ")
                        returned |= changes
                        event["result"] = 2 if changes else 1
                        require(host.result(gen, request["session"], rid, event["result"]),
                                "delivery not bound to the initial request")
                    trace.append(event)
            if all(reports.get(k, {}).get("status") == "done" for k in providers):
                break
        require(lost and returned and all(r["status"] == "done" for r in reports.values()),
                "incomplete trial")
        require(reports["forest.cedar"]["completed"] == 30
                and reports["forest.cedar"]["returned"] == 1
                and reports["sea.tide"]["healthy"] == 2, "wrong final state")
        effects = [e for e in trace if "op" in e]
        unique = {(e["package"], e["id"]) for e in effects}
        require(len(unique) == len(effects) == 100, "unexpected or repeated effect")
        require(host.row("SELECT count(*) FROM requests")[0] == len(effects), "reservation count")
        decisions = host.row("SELECT count(*) FROM grants")[0]
        require(decisions == len(providers), "extra trust decisions")
        require(hashes == host_hashes(), "host source changed")
        for name in providers:
            require(host.revoke(generation[name]) == "revoked", "revoke")
            trace.append(dict(package=name, decision="revoked"))
    return dict(synthetic=True, execution="bubblewrap" if isolate else "trusted-child",
                hostSources=hashes, trustDecisions=decisions,
                effects=len(unique), lostReplies=int(lost), providers=reports), trace


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--trace", action="store_true", help="include synthetic request IDs")
    parser.add_argument("--isolate", action="store_true", help="require Linux Bubblewrap")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="provider-lab-") as tmp:
        summary, events = trial(Path(tmp), args.isolate)
    if args.trace:
        summary["trace"] = events
    print(json.dumps(summary, indent=2))
