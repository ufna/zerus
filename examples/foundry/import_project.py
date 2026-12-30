"""Trusted offline companion for Foundry. Never loaded by the session worker."""

import argparse
import ctypes
import errno
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import uuid

import foundry


BATCH = 30
MAX_DOCUMENT = 128 * 1024
UNSUPPORTED = ("team", "team_review_link", "worker", "execution", "review_assignment",
               "review_report_id", "quick_review", "quick_review_status")


def _document(row, task, project):
    if (task["project"] != project or task["uuid"] != row["uuid"]
            or not row["history_revision"] or task["history_revision"] != row["history_revision"]
            or task.get("title") != row.get("title")
            or (not row.get("text_truncated") and task["text"] != row["text"])):
        raise ValueError("Source changed during import")
    if (task["writable"] is not True or task["stage"] != "todo" or task["session"] is not None
            or task["dispatch_id"] is not None or task["cancelled_at"] is not None
            or task["start_confirmed"] is not False or task["target"]["kind"] not in ("any", "session")
            or task.get("attachments") or task.get("team_invalid")
            or any(key in task for key in UNSUPPORTED)):
        raise ValueError("Expected ordinary queued work without attachments or execution")
    log = task["log"]
    if (task["history_schema"] != 1 or task["history_next"] is not None
            or not 1 <= len(log) == task["log_total"] <= 80
            or log[0]["kind"] != "created" or any(e["kind"] != "comment" for e in log[1:])
            or any(e.get("attachments") for e in log)):
        raise ValueError("Expected complete creation and comment history without attachments")
    document = json.dumps(task, sort_keys=True, ensure_ascii=False)
    if len(document.encode()) > MAX_DOCUMENT:
        raise ValueError("Task snapshot exceeds 128 KiB")
    return document


def _snapshot(read, project, mapping):
    def listing():
        return read("list", "--stage", "todo", "--limit", str(BATCH))

    source = listing()
    page = source["page"]
    if (source["project"]["id"] != project or not source["revision"]
            or source["damaged_total"] or source["damaged"]
            or source["counts"] != dict(todo=BATCH, active=0, review=0, done=0, backlog=0)
            or page["schema"] != 1 or page["stage"] != "todo" or page["position"] != 0
            or page["next"] is not None or page["total"] != BATCH or len(source["tasks"]) != BATCH):
        raise ValueError("Expected one complete project of 30 queued tasks")

    if not isinstance(mapping, list) or len(mapping) != BATCH:
        raise ValueError("Map exactly 30 tasks in dependency order")
    rows = {row["uuid"]: row for row in source["tasks"]}
    jobs, documents = [], {}
    for item in mapping:
        if (not isinstance(item, dict) or set(item) != {"uuid", "history_revision", "add"}
                or type(item["add"]) is not int or not 1 <= item["add"] <= 9):
            raise ValueError("Expected UUID, history revision and addition from 1 to 9")
        key = item["uuid"]
        if not isinstance(key, str) or str(uuid.UUID(key)) != key or key in documents or key not in rows:
            raise ValueError("Invalid, duplicate or unlisted task UUID")
        if rows[key]["history_revision"] != item["history_revision"]:
            raise ValueError("Source changed since mapping")
        task = read("get", key, "--history-limit", "80", "--attachments", "metadata")["task"]
        documents[key] = _document(rows[key], task, project)
        jobs.append({"source": key, "add": item["add"], "attempts": []})
    if listing() != source:
        raise ValueError("Source changed during import")
    return jobs, documents


def _check_retry(path, jobs, documents):
    marker = path.with_name(path.name + ".initialized")
    if (path.parent.is_symlink() or path.is_symlink() or not path.is_file()
            or marker.is_symlink() or not marker.is_file()):
        raise ValueError("Destination is not a complete import")
    with foundry._read_only(path) as db:
        db.execute("BEGIN")
        if not db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='source_tasks'").fetchone():
            raise ValueError("Destination already contains a batch")
        # Foundry edits and progress are independent of the frozen originals.
        saved = foundry._load(db)["jobs"]
        if ([job.get("source") for job in saved] != [job["source"] for job in jobs]
                or db.execute("SELECT uuid, addition, document FROM source_tasks ORDER BY number LIMIT 31").fetchall()
                != _sources(jobs, documents)):
            raise ValueError("Destination belongs to a different snapshot")


def _sources(jobs, documents):
    return [(job["source"], job["add"], documents[job["source"]]) for job in jobs]


def _publish(staged, directory):
    # A plain POSIX rename can replace a directory created after the preflight.
    # Both APIs below take two (directory fd, basename) pairs and one flags word.
    if sys.platform == "linux":
        name, flags = "renameat2", 1  # RENAME_NOREPLACE
    elif sys.platform == "darwin":
        name, flags = "renameatx_np", 4  # RENAME_EXCL
    else:
        raise OSError(errno.ENOTSUP, "Exclusive directory publication unavailable")
    rename = getattr(ctypes.CDLL(None, use_errno=True), name, None)
    if rename is None:
        raise OSError(errno.ENOTSUP, f"{name} unavailable")
    rename.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
    rename.restype = ctypes.c_int
    target = os.fsencode(directory.name)
    if b"\0" in target:
        raise ValueError("Invalid directory name")
    fd = os.open(directory.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        if rename(fd, os.fsencode(staged.name), fd, target, flags):
            code = ctypes.get_errno()
            raise OSError(code, os.strerror(code), directory)
    finally:
        os.close(fd)


def import_project(directory, project, cli, *, mapping, env=None):
    """Make a private draft from a quiescent project identified by its exact ID."""
    def read(*args):
        reply = subprocess.run([cli, "task", *args, "--project", project, "--json"],
                               stdin=subprocess.DEVNULL, capture_output=True, check=True,
                               timeout=30, env=env)
        return json.loads(reply.stdout)

    jobs, documents = _snapshot(read, project, mapping)
    path = directory / "checkpoint"
    if directory.exists() or directory.is_symlink():
        _check_retry(path, jobs, documents)
        return "unchanged"

    # Publish both the database and initialization marker together. Never
    # present Foundry's default draft as a partially successful import.
    with tempfile.TemporaryDirectory(dir=directory.parent) as tmp:
        with foundry._store(Path(tmp) / path.name) as db:
            plan = foundry._load(db)
            plan.update(jobs=jobs, edited=True)
            db.execute("CREATE TABLE source_tasks (number INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, "
                       "addition INTEGER NOT NULL, document TEXT NOT NULL)")
            db.executemany("INSERT INTO source_tasks (uuid, addition, document) VALUES (?, ?, ?)",
                           _sources(jobs, documents))
            foundry._save(db, plan)
        try:
            _publish(Path(tmp), directory)
        except FileExistsError:
            _check_retry(path, jobs, documents)
            return "unchanged"
    return "imported"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hgs", type=Path, required=True)
    parser.add_argument("--project", required=True, help="exact project ID")
    parser.add_argument("--mapping", type=Path, required=True, help="ordered JSON job mapping")
    parser.add_argument("--output", type=Path, required=True, help="new private directory")
    args = parser.parse_args()
    try:
        with args.mapping.open("rb") as source:
            data = source.read(16385)
        if len(data) > 16384:
            raise ValueError("Mapping exceeds 16 KiB")
        print(import_project(args.output, args.project, args.hgs, mapping=json.loads(data)))
    except (ValueError, KeyError, TypeError, OSError, sqlite3.Error, subprocess.SubprocessError) as error:
        parser.error(str(error))
