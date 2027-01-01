"""Run one already reviewed local tool. Embedded by the native desktop."""

from contextlib import redirect_stderr, redirect_stdout
import fcntl
import io
import json
import os
import runpy
import sys


class Output(io.BytesIO):
    def write(self, data):
        if self.tell() + len(data) > 32768:
            raise ValueError("tool output limit")
        return super().write(data)


def invoke(program):
    out = io.TextIOWrapper(Output(), encoding="utf-8", write_through=True)
    err = io.TextIOWrapper(Output(), encoding="utf-8", write_through=True)
    sys.argv = [program]
    with redirect_stdout(out), redirect_stderr(err):
        try:
            runpy.run_path(program, run_name="__main__")
        except SystemExit as result:
            if result.code not in (0, None):
                raise
    if err.buffer.tell():
        raise ValueError("tool diagnostics")
    data = json.loads(out.buffer.getvalue())
    if (set(data) != {"status", "message"} or data["status"] not in ("done", "unknown", "refused")
            or type(data["message"]) is not str or not 1 <= len(data["message"]) <= 480):
        raise ValueError("tool result")
    return json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode() + b"\n"


def append(target, data):
    if target.write(data) != len(data):
        raise OSError("incomplete receipt")
    os.fsync(target.fileno())


def main(path, token, program):
    def private(name, flags):
        return os.open(name, (flags & ~os.O_CREAT) | os.O_NOFOLLOW | os.O_NONBLOCK)

    with open(path, "a+b", buffering=0, opener=private) as record:
        fcntl.flock(record, fcntl.LOCK_EX)
        record.seek(0)
        if (not os.path.samestat(os.fstat(record.fileno()), os.stat(path, follow_symlinks=False))
                or json.loads(record.readline(16384))["attempt"] != token or record.read(1)):
            raise SystemExit(1)
        append(record, b"entered\n")
        reply = invoke(program)
        append(record, reply)


if __name__ == "__main__":
    main(*sys.argv[1:])
