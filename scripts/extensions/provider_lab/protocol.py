"""Wire identifiers shared by the standalone display runtime and the SDK."""

import re
import secrets


EFFECTS = ("start", "send", "interrupt")


def opaque():
    return secrets.token_hex(16)


def valid_id(value):
    return isinstance(value, str) and re.fullmatch(r"[a-z0-9.-]{1,64}", value)
