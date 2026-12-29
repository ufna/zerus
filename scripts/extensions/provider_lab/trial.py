"""Exercise two synthetic providers through one fixed offline host contract."""

import argparse
from contextlib import ExitStack
from hashlib import sha256
import json
from pathlib import Path
import tempfile

if __package__:
    from . import cedar, lab, tide
else:
    import cedar
    import lab
    import tide


def digest(module):
    return sha256(Path(module.__file__).read_bytes()).hexdigest()


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def trial(root):
    host_hash = digest(lab)
    providers = {"forest.cedar": cedar, "sea.tide": tide}
    requirements = {name: (1, 0) for name in ("targets", "start", "send", "receipt")}
    operations = lab.negotiate(requirements)
    targets = (("west", "codex-fixture"), ("east", "claude-fixture"))
    generation, paths, reports, trace = {}, {}, {}, []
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
            paths[name] = root / generation[name]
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
                channel = host.connect(gen)
                effects = []

                def call(request):
                    if request["op"] in ("start", "send", "interrupt"):
                        effects.append(request.copy())
                        require(len(effects) <= 1, "too many effects per step")
                        # Lose a single response after the owner's durable commit.
                        if not lost and name == "forest.cedar" and request["op"] == "send":
                            host.crash = "confirmed"
                    return channel(request)

                try:
                    reports[name] = provider.step(paths[name], call)
                    require(reports[name]["status"] != "blocked", "unexpected refusal")
                except lab.Interrupted as error:
                    require(not lost and error.args == ("confirmed",), "unexpected interruption")
                    lost = True
                    host.close()
                    host = open_host()
                    channel = host.connect(gen)
                    trace.append(dict(package=name, lostReply=effects[0]["id"]))
                for request in effects:
                    rid = request["id"]
                    answer = channel({"op": "receipt", "id": rid})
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
        require(host_hash == digest(lab), "host source changed")
        for name in providers:
            require(host.revoke(generation[name]) == "revoked", "revoke")
            trace.append(dict(package=name, decision="revoked"))
    return dict(synthetic=True, hostSha256=host_hash, trustDecisions=decisions,
                effects=len(unique), lostReplies=int(lost), providers=reports), trace


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--trace", action="store_true", help="include synthetic request IDs")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="provider-lab-") as tmp:
        summary, events = trial(Path(tmp))
    if args.trace:
        summary["trace"] = events
    print(json.dumps(summary, indent=2))
