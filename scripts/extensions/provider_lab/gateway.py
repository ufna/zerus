"""Opt-in desktop preview over the offline provider simulator."""

import argparse
from contextlib import closing
import os
from pathlib import Path

# Preserve the preview SDK's socket entry points for standalone callers.
if __package__:
    from . import channel, lab, lifecycle, views
    from .display_socket import STORE, _identity, _recover, connect, respond, serve_at
else:
    import channel
    import lab
    import lifecycle
    import views
    from display_socket import STORE, _identity, _recover, connect, respond, serve_at


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--socket", type=Path, required=True)
    parser.add_argument("--provider", action="append", nargs=3, metavar=("ID", "FILE", "SHA256"),
                        required=True, help="trusted Python file with the exact operator-reviewed digest")
    parser.add_argument("--trusted-portable", action="store_true",
                        help="run trusted local code with all your OS rights, without Linux isolation")
    args = parser.parse_args()
    root = args.socket.parent / STORE
    os.umask(0o077)
    with serve_at(args.socket) as server:
        with closing(lab.Lab(root / "preview.db")) as host:
            sdk = lifecycle.Lifecycle(host, root / "state", isolate=not args.trusted_portable)
            service = views.Views(sdk, "preview", [name for name, _, _ in args.provider])
            for name, file, digest in args.provider:
                current = sdk.current(name, "preview")
                if current is None:
                    review = lab.Review(name, digest, "preview", (("west", "a"), ("east", "b")),
                                        (), 1, 1)
                    sdk.install(review, Path(file))
                elif not host.row("SELECT 1 FROM provider_heads WHERE activation=? AND digest=?",
                                  current, digest) or not sdk.active(current):
                    raise ValueError("preview installation changed")
            print("ready", flush=True)
            while True:
                connection, _ = server.accept()
                respond(connection, service)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
