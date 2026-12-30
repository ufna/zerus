"""Choose the latest entry from a nonempty ready list."""

POLICY = "last"


def choose(ready):
    return ready[-1]
