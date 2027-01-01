"""Read-only desktop summary of the 20 most recent runner reservations.

Pages are zero-based slices of the current window, newest reservation first.
Each refresh reads a fresh window. Use runner.py history with its nextBefore
cursor for older reservations or to keep a position across new reservations.
"""

from collections import Counter
from pathlib import Path
import sqlite3
import time

if __package__:
    from . import attention, runner
else:
    import attention
    import runner


WINDOW = 20  # One indexed runner.history page, including its receipt checks.
PAGE = 5     # One heading and two rows per reservation.
FAILED = {"failed", "timeout", "crashed", "output_limit", "wrong_output"}
BUILD = FAILED | {"passed", "reused", "invalid_artifact", "wrong_artifact", "unconfirmed"}
TESTS = ("passed", "failed", "flaky", "not_run", "reused", "unconfirmed")


def _row(label, value):
    for field in (label, value):
        if not (field and len(field) <= 80 and field.isascii() and field.isprintable()):
            raise ValueError("invalid_summary")
    return dict(label=label, value=value)


def _summary(db, item):
    # History omits artifact identity. Look up only the visible receipts, never
    # the artifact itself. The caller checks that the database did not change.
    saved = runner._read_result(db, item["ticket"])
    status = item["status"]
    if (status not in ("applied", "unconfirmed", "unknown", "refused", "stale")
            or status != saved["status"] or item["evidenceSha256"] != saved.get("evidenceSha256")):
        raise ValueError("changed_receipt")

    task = attention.number(item["task"], 64)
    attempt = attention.number(item["attempt"], 10)
    steps = item["steps"]
    if (type(item["full"]) is not bool or not 2 <= len(steps) <= 9
            or steps[0]["name"] != "build" or steps[0]["state"] not in BUILD):
        raise ValueError("invalid_build")
    scope = "full" if item["full"] else "affected"
    title = f"Task #{task} / attempt {attempt} / {scope}"
    build = steps[0]["state"].replace("_", " ")
    artifact = "no artifact recorded"
    receipt = saved.get("receipt")
    if receipt is None:
        if status != "unconfirmed" or item["verdict"] is not None:
            raise ValueError("missing_receipt")
        outcome = "No receipt yet / delivery unconfirmed"
    else:
        verdict = receipt["verdict"]
        when = attention.number(receipt["measuredAt"], 253402300799)
        title += time.strftime(" / measured %Y-%m-%d %H:%M UTC", time.gmtime(when))
        outcome = f"Build {build} / verdict {verdict} / delivery {status}"
        digest = receipt["artifactSha256"]
        if digest is not None:
            if not runner._hex(digest):
                raise ValueError("invalid_artifact")
            artifact = f"artifact SHA-256 {digest[:12]}"

    # Never render identifiers from the recipe, diagnostics or command output.
    counts = Counter()
    for step in steps[1:]:
        state = step["state"]
        if state in FAILED:
            state = "failed"
        if state not in TESTS:
            raise ValueError("invalid_test")
        counts[state] += 1
    tests = " / ".join(f"{counts[key]} {key.replace('_', ' ')}" for key in TESTS if counts[key])
    return [_row(title, outcome), _row("Test suites / " + artifact, tests)]


def rows(root: Path, page: int = 0) -> tuple[list[dict[str, str]], bool]:
    """Return up to 11 display rows and whether another recent page exists."""
    try:
        if type(page) is not int or not 0 <= page < WINDOW // PAGE or root.resolve(strict=True) != root:
            raise ValueError("invalid_page")
        path = root / "operator.db"
        with attention.snapshot(path, operator=True) as db:
            # Even mode=ro can create SQLite sidecars for a WAL database.
            # Check the on-disk read and write versions before runner.history.
            with path.open("rb") as source:
                if source.read(20)[18:20] != b"\x01\x01":
                    raise ValueError("unsupported_journal")
            start = page * PAGE
            history = runner.history(root, limit=start + PAGE)
            items = history["items"][start:]
            if not items:
                return [_row("Build history", "No reservations on this page.")], False
            more = history["nextBefore"] is not None
            end = start + len(items)
            note = f"Reservations {start + 1}-{end}, newest first."
            if more and end == WINDOW:
                note += " See runner history for older runs."
            result = [_row("Build history", note)]
            for item in items:
                result.extend(_summary(db, item))
            return result, more and end < WINDOW
    except (OSError, sqlite3.Error, runner.ReviewError, ValueError, TypeError, LookupError, OverflowError,
            AttributeError, RuntimeError):
        return [_row("History unavailable", "Check the source operator and refresh this page.")], False
