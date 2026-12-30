"""The private fixture's model label is independent of its request identifier."""
import unittest

from codex_status import assert_sol_effort, sol_footer


class CodexStatus(unittest.TestCase):
    def test_native_spellings_keep_the_measured_label(self):
        for model in ('GPT-6.1 Sol', 'GPT-6.1-Sol'):
            with self.subTest(model=model):
                screen = f'› Ask Codex to do anything\n  {model} high · ~\n  shortcuts'
                assert_sol_effort(self, screen, 'high')
                self.assertEqual(sol_footer(screen)['label'], model + ' high')

    def test_model_and_effort_must_share_the_status_row(self):
        for row in ('GPT-6.1 Sol\nhigh · ~', 'GPT-6.1 Solstice high · ~',
                    'GPT-6.3 Astra high · ~', 'Model changed to GPT-6.1 Sol high · ~',
                    'gpt-6.1-sol high · ~', 'GPT-6.1 Sol high'):
            with self.subTest(row=row):
                self.assertIsNone(sol_footer(row))

    def test_default_and_other_efforts_cannot_confirm_high(self):
        for label in ('GPT-6.1 Sol', 'GPT-6.1 Sol default', 'GPT-6.1 Sol xhigh'):
            with self.subTest(label=label), self.assertRaises(AssertionError):
                assert_sol_effort(self, f'  GPT-6.1 Sol high · ~\n  {label} · ~', 'high')
