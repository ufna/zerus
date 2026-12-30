"""Display-only assertions for the fixture model in a plain Codex terminal."""
import re

# The native footer has rendered both spellings for the same gpt-6.1-sol
# request. Keep protocol IDs, provider replies and stored defaults exact.
SOL_LABEL = r'GPT-6\.1[ -]Sol'
SOL_STATUS = re.compile(
    rf'^[ \t]*(?P<label>{SOL_LABEL}(?:[ \t]+(?P<effort>default|none|minimal|low|medium|high|xhigh|max|ultra))?)[ \t]+·(?=[ \t]|$)'
)


def sol_footer(screen):
    for line in reversed(screen.splitlines()):
        if status := SOL_STATUS.match(line):
            return status
    return None


def assert_sol_effort(case, screen, expected):
    status = sol_footer(screen)
    case.assertIsNotNone(status, 'Missing Codex fixture model footer\n' + screen)
    case.assertEqual(status['effort'], expected, status.string)
