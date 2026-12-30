#!/usr/bin/env python3
"""Pause a private Codex team at review and return an external verdict.

Run outside live-agent ancestry on Linux with tmux, ZERUS_TEST_BWRAP=1 and
the keyless Teams contract binaries HGS_TEST_BIN, HGS_TEAMS_PERSON_BIN and
HGS_CODEX_TEST_BIN. Only the original member reports its task. The fixture
owner records and accepts the review.
"""
from contextlib import closing
import json
import os
from pathlib import Path
import shlex
import shutil
import sqlite3
import sys
import unittest
import uuid

if sys.platform == 'linux':
    import teams_native_fixture as fixture


def member_report():
    """Run inside the member's real tool shell with the original prompt's pins."""
    import subprocess

    cli, destination, team, begin_ref, begin_id, report_ref, report_id, mode = sys.argv[1:]
    if begin_ref != report_ref or str(uuid.UUID(report_id)) != report_id:
        raise AssertionError('unmatched task or malformed report attempt')
    current = fixture.wait_for_held_task(cli, report_ref, fixture.BOUND['turn'])
    if current['actor'] != dict(kind='session', person='local', team=team, member='m1'):
        raise AssertionError('unexpected member')

    def task(*args, text=None):
        return json.loads(subprocess.check_output([cli, 'task', *args, '--json'],
                                                  input=text, text=True, timeout=30))

    if mode == 'begin-attempt' and begin_id == report_id:
        task(mode, begin_ref, '--attempt', begin_id)
    elif mode == 'start' and not begin_id:
        begin = task(mode, begin_ref)
        if begin.get('reporting') != 'attempt' or begin.get('report_attempt') != report_id:
            raise AssertionError('start did not acknowledge the original managed attempt')
    else:
        raise AssertionError('missing or conflicting acknowledgement')
    reply = task('report-attempt', report_ref, '--attempt', report_id, text='Result 42')
    if reply['outcome'] != 'applied' or not reply['moved_to_review']:
        raise AssertionError('the report did not move this task to review')
    pending = Path(destination).with_suffix('.pending')
    pending.write_text(json.dumps(dict(ref=report_ref, attempt=report_id, uuid=reply['task']['uuid'])))
    pending.rename(destination)


@unittest.skipUnless(sys.platform == 'linux' and shutil.which('tmux')
                     and os.environ.get('ZERUS_TEST_BWRAP') == '1'
                     and fixture.HGS and fixture.PERSON and os.environ.get('HGS_CODEX_TEST_BIN'),
                     'Requires Linux, tmux, ZERUS_TEST_BWRAP=1 and all three Teams contract binaries')
class NativeTeamHandover(unittest.TestCase):
    def setUp(self):
        self.fx = fixture.TeamFixture('codex', os.environ['HGS_CODEX_TEST_BIN'], type(self).__name__,
                                      delegations=dict(merge_accepted=True))
        self.addCleanup(self.cleanup_fixture)
        self.fx.bring_up()

    def cleanup_fixture(self):
        self.assertEqual(self.fx.teardown(), [])

    def owner(self, kind, **fields):
        fx = self.fx
        previous = None
        for _ in range(3):
            revision = fx.status()['team']['revision']
            self.assertNotEqual(revision, previous)
            reply = fx.person_team_action(dict(kind=kind, **fields), revision)
            if reply.get('ok') is True:
                return
            self.assertEqual((reply.get('error') or {}).get('code'), 'stale_revision', reply)
            previous = revision
        self.fail(f'{kind} did not settle')

    def task(self):
        return self.fx.json('task', 'get', self.task_uuid, '--project', 'teams-fixture',
                            '--history-limit', '80', '--attachments', 'metadata', '--json')['task']

    def recorded_node(self, task):
        # A task observation can move the node to Reported before RecordReport
        # commits the matching report and its ready result.
        db = self.fx.root / 'state/teams/teams-v1.sqlite3'
        with closing(sqlite3.connect(db.as_uri() + '?mode=ro', uri=True, timeout=2)) as conn:
            row = conn.execute("""
                SELECT e.node FROM effects e
                JOIN reports r USING(team,node,generation)
                JOIN task_results t USING(team,node,generation)
                JOIN nodes n ON n.team=e.team AND n.id=e.node AND n.generation=e.generation
                JOIN live_tasks l ON l.team=e.team AND l.node=e.node
                WHERE e.team=? AND e.member='m1' AND e.state='reported' AND e.request_id=?
                  AND t.attempt=e.request_id AND t.outcome='ready' AND t.commit_id=r.commit_id
                  AND n.node_state='reported' AND n.task_revision=?
                  AND l.task_project=? AND l.task_uuid=?
            """, (self.fx.team, self.attempt, task['history_revision'], task['project'], self.task_uuid)).fetchone()
        return row and row[0]

    def report(self, stage):
        task = self.task()
        self.assertEqual(task['stage'], stage)
        self.assertIsNone(task['history_next'])
        reports = [row for row in task['log'] if row['kind'] == 'report']
        self.assertEqual([row.get('text') for row in reports], ['Result 42'])
        self.assertIsNone(reports[0].get('stale'))
        self.assertEqual(reports[0]['reported_attempt'], self.attempt)
        self.assertEqual(reports[0]['report_outcome'], 'ready')
        self.assertIs(reports[0]['report_applied'], True)
        db = self.fx.root / 'state/teams/teams-v1.sqlite3'
        with closing(sqlite3.connect(db.as_uri() + '?mode=ro', uri=True, timeout=2)) as conn:
            effects = conn.execute('SELECT member, state FROM effects WHERE team=? ORDER BY seq LIMIT 2',
                                   (self.fx.team,)).fetchall()
        self.assertEqual(effects, [('m1', 'reported')])
        return reports[0]

    def test_return_external_review(self):
        from handover_fixture import external_review

        fx = self.fx
        out = fx.root / 'out/receipt.json'
        script = shlex.join(['python3', '-B', '-c', 'import sys; sys.path.insert(0, '
                             + repr(str(Path(__file__).resolve().parent))
                             + '); import test_team_handover_native as t; t.member_report()'])
        fx.script('delivered', f'exec {script} "$H" {shlex.quote(str(out))} {shlex.quote(fx.team)} "$@"\n')
        ref, self.task_uuid = fx.add_task('Add 19 and 23', 'Add 19 and 23')
        fx.wait('member reported', out.is_file, fixture.BOUND['handout'] + fixture.BOUND['turn'])
        receipt = json.loads(out.read_text())
        self.assertEqual((receipt['ref'], receipt['uuid']), (ref, self.task_uuid))
        self.attempt = receipt['attempt']
        task = self.task()
        self.assertEqual((task['ref'], task['uuid']), (ref, self.task_uuid))
        node = fx.wait('team recorded the original ready report', lambda: self.recorded_node(task),
                       fixture.BOUND['turn'])
        self.owner('pause')
        self.assertEqual(fx.status()['team']['status'], 'paused')
        self.assertEqual(fx.node_of(self.task_uuid)['id'], node)
        original = self.report('review')
        verdict = external_review(fx, ref, self.task_uuid)
        self.assertEqual(verdict['verdict'], 'accept')
        self.assertEqual(verdict['result'], 42)
        self.assertEqual(str(uuid.UUID(verdict['request'])), verdict['request'])
        self.assertEqual(fx.status()['team']['status'], 'paused')
        self.assertEqual(self.report('review'), original)
        # A recommendation cannot itself authorize a team decision or resume.
        self.owner('accept', node=node)
        self.owner('resume')
        fx.wait('task completed', lambda: self.task()['stage'] == 'done', fixture.BOUND['turn'])
        self.assertEqual(self.report('done'), original)
        self.assertEqual(fx.handouts(node), ['m1'])
        prompts = fx.requests_with(lambda r: (r.get('prompt') or '').startswith('[Zerus task ' + ref))
        self.assertTrue(prompts)
        self.assertTrue(all(r['users'].count(prompts[0]['prompt']) == 1 for r in prompts))


if __name__ == '__main__':
    unittest.main()
