"""Bounded program and state copies shared by both provider operators."""

from contextlib import contextmanager
import fcntl
from hashlib import sha256
import os
from pathlib import Path
import shutil
import stat

if __package__:
    from .channel import PROGRAM_BYTES, SESSION_PROGRAM_BYTES, ProtocolError
else:
    from channel import PROGRAM_BYTES, SESSION_PROGRAM_BYTES, ProtocolError


def _program(path, digest, schema, *, session=False):
    if type(schema) is not int or not 1 <= schema < 2**31:
        raise ProtocolError("invalid state schema")
    limit = SESSION_PROGRAM_BYTES if session else PROGRAM_BYTES
    with Path(path).open("rb") as source:
        code = source.read(limit + 1)
    if not code or len(code) > limit or sha256(code).hexdigest() != digest:
        raise ProtocolError("unapproved fixture")
    return code


def _checkpoint(source, destination=None):
    """Bound the disposable copy, including private SQLite sidecars."""
    pending = [source]
    entries, size = 0, 0
    while pending:
        for path in pending.pop().iterdir():
            entries += 1
            info = path.lstat()
            directory = stat.S_ISDIR(info.st_mode)
            if directory:
                pending.append(path)
            elif stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
                size += info.st_size
            else:
                raise ProtocolError("unsupported state entry")
            if entries > 128 or size > 16 * 1024 * 1024:
                raise ProtocolError("state copy limit")
            if destination is not None:
                target = destination / path.relative_to(source)
                if directory:
                    target.mkdir(mode=0o700)
                else:
                    shutil.copyfile(path, target)


@contextmanager
def _freeze(state):
    """A surviving worker may still hold this directory after its parent exits."""
    fd = os.open(state, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise ProtocolError("checkpoint busy") from error
        yield
    finally:
        os.close(fd)
