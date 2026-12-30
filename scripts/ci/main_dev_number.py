#!/usr/bin/env python3
"""Resolve the evaluation build of an exact upstream main revision."""

import argparse
import json
import re
import subprocess
import sys

REPOSITORY = "ufna/zerus"
CONTEXT = "hgdev-ci/client-frontend"
# Both counters refer to the same main revision at the switch to Forgejo.
CUTOVER = "a7c2cfc9d1e2378d213646126876d9bd0ecfa861"
LAST_GITHUB = 6823
LAST_MIRROR = 128
RUN = re.compile(r"https://forge\.vpn\.hgdev\.com/ufna/zerus/actions/runs/([1-9][0-9]{0,8})")


def number(entries, commit):
    if not re.fullmatch("[0-9a-f]{40}", commit) or commit == CUTOVER:
        raise ValueError("Expected the exact post-cutover source commit")
    # Combined status hides previous runs in the same context. One full
    # page could conceal more history, so never guess from its newest entry.
    if not isinstance(entries, list) or not 1 <= len(entries) < 100:
        raise ValueError("Incomplete status history")
    expected = f"https://api.github.com/repos/{REPOSITORY}/statuses/{commit}"
    indices = set()
    for row in entries:
        if row.get("url") != expected:
            raise ValueError("Unexpected repository or commit")
        if row.get("context") != CONTEXT:
            continue
        link = row.get("target_url")
        if link is None and row.get("state") == "pending":
            continue
        match = RUN.fullmatch(link) if isinstance(link, str) else None
        if not match:
            raise ValueError("Invalid Zerus Forgejo run URL")
        indices.add(int(match[1]))
    if len(indices) != 1:
        raise ValueError("Expected one distinct Zerus Forgejo run URL. Check queue and reruns.")
    index = indices.pop()
    build = LAST_GITHUB + index - LAST_MIRROR
    if index <= LAST_MIRROR or build >= 10**9:
        raise ValueError("Outside the new Dev sequence")
    return build


def read(*args):
    return subprocess.check_output(args, timeout=30, text=True).strip()


def resolve(revision):
    if revision != "HEAD" and not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("Supply the full commit hash or use HEAD")
    commit = read("git", "rev-parse", "--verify", revision + "^{commit}")
    main = read("git", "rev-parse", "--verify", "refs/remotes/origin/main^{commit}")
    distance = read("git", "rev-list", "--count", "--first-parent", commit + ".." + main)
    if read("git", "rev-parse", "--verify", main + "~" + distance) != commit:
        raise ValueError("Expected a first-parent revision of origin/main")
    read("git", "merge-base", "--is-ancestor", CUTOVER, commit)
    payload = read("gh", "api", "--hostname", "github.com",
                   f"repos/{REPOSITORY}/commits/{commit}/statuses?per_page=100")
    if len(payload) > 2 * 1024**2:
        raise ValueError("Oversized status inventory")
    return number(json.loads(payload), commit)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("commit", nargs="?", default="HEAD")
    try:
        print(resolve(parser.parse_args().commit))
    except (ValueError, AttributeError, OSError, subprocess.SubprocessError) as error:
        sys.exit(str(error))
