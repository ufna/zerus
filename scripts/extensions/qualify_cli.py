"""Black-box checks for a CLI built without the bundled workflows on Unix."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def qualify(hgs, root):
    runtime = root / "runtime"
    sockets = root / "tmux"
    for folder in runtime, sockets:
        folder.mkdir(mode=0o700)
    # No inherited session, agent settings, user bus, peers or terminal server.
    env = dict(HOME=str(root), HGS_CONFIG_DIR=str(root / "config"),
               HGS_STATE_DIR=str(root / "state"), XDG_RUNTIME_DIR=str(runtime),
               XDG_CONFIG_HOME=str(root / "xdg"), XDG_STATE_HOME=str(root / "local"),
               XDG_DATA_HOME=str(root / "data"), TMUX_TMPDIR=str(sockets),
               PATH=f"{root}:/usr/bin:/bin", LANG="C")
    ssh = root / "ssh"
    ssh.write_text('#!/bin/sh\ntouch "$HOME/forwarded"\nexit 99\n')
    ssh.chmod(0o700)
    count = 0

    def run(*args, stdin="", error=None, code=None):
        nonlocal count
        p = subprocess.run([hgs, *args], input=stdin, env=env, cwd=root,
                           timeout=15, capture_output=True, text=True)
        count += 1
        check(not (root / "forwarded").exists(), "unexpected remote forwarding")
        ok = p.returncode == 0 if error is None else (
            p.returncode > 0 and error in p.stderr and (code is None or p.returncode == code))
        check(ok, f"{args}: exit {p.returncode}, {p.stderr[:220]}")
        return p.stdout

    # A missing state root could mask a worker that still starts. Test the
    # private entry points before any other operation can create a cache.
    private = Path(env["HGS_STATE_DIR"])
    private.mkdir(mode=0o700)
    run("__state", "task-binding-index-worker", error="routing is unavailable in this build")
    run("__state", "archive-catalog-worker", "--teams-repair",
        error="Unexpected archive catalog worker arguments")
    check(not any(private.iterdir()), "a disabled worker wrote session state")
    run("__state", "archive-catalog-worker")
    check((private / "archive-catalog-v1.sqlite3").is_file(), "ordinary archive refresh missing")

    help_text = run("--help")
    for marker in ("hgs task ", "hgs team ", "hgs desktop ", "desktop-v1"):
        check(marker not in help_text, f"advertised {marker}")
    for marker in ("launch-parent-v1", "claimed-parent-v1", "watch-v1", "hgs extension"):
        check(marker in help_text, f"lost {marker}")
    capabilities = {line.strip() for line in help_text.splitlines()}
    for marker in ("child-project-v1", "child-startup-trust-v1"):
        check((marker in capabilities) == (sys.platform in ("linux", "darwin")),
              f"wrong child launch support for {marker}")
    guide = run("guide")
    for topic in ("tasks", "team", "team-planning", "advisor"):
        check(f"hgs guide {topic}" not in guide, f"advertised {topic}")
        run("guide", topic, error="unknown guide topic")
    check("advisor_request" not in run("guide", "wait"), "unavailable Advisor")
    check("team-planning" not in run("guide", "extension-runtime"), "dangling guide link")
    extension_help = run("extension", "--help")
    for command in ("plan", "propose"):
        check(f"hgs extension {command} " not in extension_help, f"advertised {command}")
        run("extension", command, "--describe", error="unavailable", code=1)
    for command in ("task", "team"):
        for route in ([], ["@fixture"]):
            run(*route, command, "list", error="no bundled task or team provider")
    service = "desktop service requires"
    config, state = root / "service-config", root / "service-state"
    run("desktop", "serve", "--config-dir", str(config), "--state-dir", str(state),
        "--background", error=service, code=78)
    check(not config.exists() and not state.exists(), "service configuration created")
    for action in ("revoke", "request", "verified-send", "verified-fresh-send"):
        run("desktop", action, "--json", error=service, code=2)

    replica = json.loads(run("swarm", "hello"))["replica"]
    check(set(replica) == {"unavailable"} and replica["unavailable"], "unsafe replica hello")
    for action in ("inventory", "exchange", "relay", "task"):
        run("swarm", f"replica-{action}", stdin="invalid", error="task replication is unavailable")
    for action in (["worker"], ["sync"], ["join", "fixture"], ["preview", "fixture"],
                   ["exchange"], ["adopt"], ["bind"], ["disconnect", "fixture"],
                   ["inventory"], ["export"], ["drive-folders", "exchange"]):
        run("swarm", *action, error="unavailable")
    subscribe = '{"op":"subscribe","topic":"tasks","project":"fixture"}\n'
    run("@fixture", "swarm", "sync", error="unavailable")
    # Keep stdin open until the pong. EOF can discard queued frames.
    frames = []
    with subprocess.Popen([hgs, "watch", "--json"], cwd=root, env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as stream:
        count += 1
        limit = threading.Timer(15, stream.kill)
        limit.start()
        try:
            stream.stdin.write(subscribe + '{"op":"ping","id":"barrier"}\n')
            stream.stdin.flush()
            for line in stream.stdout:
                frames.append(json.loads(line))
                if frames[-1]["t"] == "pong" or len(frames) >= 32:
                    break
            stream.stdin.close()
            check(stream.wait() == 0 and frames and frames[-1].get("id") == "barrier",
                  "watch stream did not complete its handshake")
        finally:
            limit.cancel()
            if stream.poll() is None:
                stream.kill()
    first = frames[0]
    check(first["t"] == "hello" and "tasks" not in first["topics"]
          and "activity" in first["topics"], "wrong watch topics")
    check(first["limits"]["tasks_subscriptions"] == first["limits"]["tasks_window"] == 0,
          "advertised tasks capacity")
    check(any(f.get("t") == "error" and f.get("code") == "unsupported_topic"
              for f in frames), "expected an explicit subscription refusal")
    example = Path(__file__).resolve().parents[2] / "client/src/extensions/examples/tool-outcomes-widget.json"
    check(json.loads(run("extension", "check", str(example)))["digest"], "extension check failed")
    return count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hgs", type=Path, required=True, help="Reduced binary, never installed")
    hgs = parser.parse_args().hgs.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="provider-cli-") as home:
        calls = qualify(hgs, Path(home).resolve())
    digest = hashlib.sha256()
    with hgs.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    print(json.dumps({"calls": calls, "sha256": digest.hexdigest()}))


if __name__ == "__main__":
    main()
