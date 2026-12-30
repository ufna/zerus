"""Choose the earliest entry from a nonempty ready list."""

POLICY = "first"


def choose(ready):
    return ready[0]
