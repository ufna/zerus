"""Cross-machine moves with isolated profiles, private terminals and a fake SSH peer."""
import json
import os
import shlex
import sys
import unittest
import subprocess
import uuid
from pathlib import Path

import test_pause
import test_session_switch
from test_session_switch import SwitchFixture, TRANSFER_AGENT


class Move(SwitchFixture):
    def setUp(self):
        original = test_pause.AGENT
        test_pause.AGENT = TRANSFER_AGENT
        try:
            super().setUp()
            self.peer = test_session_switch.Transfer()
            self.peer.setUp()
            self.addCleanup(self.peer.tearDown)
        finally:
            test_pause.AGENT = original
        self.connect()

    def connect(self):
        self.peer.env['HGS_SELF'] = 'other'
        self.peer.script('opencode', '#!/bin/sh\nexit 127\n')
        self.script('opencode', '#!/bin/sh\nexit 127\n')
        self.env['HGS_PEERS'] = 'other'
        exports = ''.join(f'export {key}={shlex.quote(value)}\n' for key, value in self.peer.env.items()
                          if key.startswith('HGS_') or key in ('HOME', 'PATH', 'SHELL'))
        self.script('ssh', f'''#!/bin/sh
case "$*" in
*hgs-remote-v2*) echo 'hgs-remote-v2|%OS%|%SystemRoot%|:OS|:SystemRoot'; exit;;
esac
for arg do command=$arg; done
{exports}
case "$command" in
'~/.local/bin/hgs '*) eval exec {shlex.quote(str(test_pause.HGS))} "${{command#* }}";;
*) exit 7;;
esac
''')
        self.dest = self.peer.root / 'dest'
        self.dest.mkdir()

    def request(self, name, account, changes=False, origin=None):
        sender = origin or self
        row = sender.binding(name)
        profiles = json.loads(self.peer.hgs('account', 'ls'))['profiles']
        auth = next(p['auth_revision'] for p in profiles if p['id'] == account)
        return dict(request_id=str(uuid.uuid4()), name=name, source='origin' if origin else '',
                    source_machine=json.loads(sender.hgs('swarm', 'get'))['node_id'],
                    destination='other', destination_machine=self.peer.swarm('get')['node_id'], agent=row['agent'],
                    source_account=row.get('account_id') or 'native-' + row['agent'], account_id=account,
                    auth_revision=auth, folder=str(self.dest), tag='moved', changes=changes,
                    run_id=row['run_id'], conversation_id=row['conversation_id'])

    def move(self, request, ok=True):
        result = subprocess.run([str(test_pause.HGS), 'swarm', 'move-session', '--json'],
                                input=json.dumps(request), env=self.env, text=True, capture_output=True, timeout=60)
        self.assertEqual(result.returncode == 0, ok, result.stderr + result.stdout)
        if not ok:
            return result.stderr
        receipt = json.loads(result.stdout)
        self.assertTrue(receipt["confirmed"], receipt)
        self.assertEqual(receipt['request_id'], request['request_id'])
        row = self.peer.binding(receipt['name'])
        self.assertEqual(row['account_id'], request['account_id'])
        self.assertEqual(row['fork_parent_id'], request['conversation_id'])
        self.assertNotEqual(row['conversation_id'], request['conversation_id'])
        self.assertEqual(receipt['session_id'], row['session_id'])
        return row

    def test_existing_folder_and_another_profile(self):
        self.peer.hgs('account', 'add', 'next', '--provider', 'claude')
        name = self.start()
        self.hgs('pause', name)
        file = Path(self.binding(name)['transcript'])
        file.write_text(json.dumps(dict(json.loads(file.read_text()), context=['kept turn'])) + '\n')
        (self.project / 'private').write_text('must stay here')
        row = self.move(self.request(name, 'next'))
        self.assertEqual(Path(row['launch_dir']), self.dest)
        self.assertFalse((self.dest / 'private').exists())
        self.assertTrue(file.exists())
        self.assertEqual(json.loads(Path(row['transcript']).read_text())['context'], ['kept turn'])

    def test_refusals_leave_ready_source_live(self):
        self.script('claude', TRANSFER_AGENT.replace('for line in sys.stdin:', r"""
import tty
tty.setraw(0)
os.write(1, '\x1b[?2004h\x1b[2J\x1b[H❯ '.encode())
for line in sys.stdin:"""))
        name = self.start()
        request = self.request(name, 'native-claude')
        for change in (dict(auth_revision='changed'), dict(folder=str(self.dest / 'missing')),
                       dict(run_id=str(uuid.uuid4())), dict(destination_machine=request['source_machine']),
                       dict(destination_machine=str(uuid.uuid4())), dict(changes=True)):
            self.move(dict(request, **change), False)
            self.assertTrue(self.binding(name).get('pid'))
        self.move(request)
        self.assertEqual(self.binding(name)['conversation_id'], request['conversation_id'])

    def test_lost_connection_before_import_keeps_saved_source_and_starts_nothing(self):
        name = self.start()
        self.hgs('pause', name)
        row = self.binding(name)
        req = self.request(name, 'native-claude')
        before = Path(row['transcript']).read_bytes()
        ssh = self.bin / 'ssh'
        self.script('ssh', ssh.read_text().replace('case "$command" in',
                    'case "$command" in *"__session-move"*"import"*) exit 7;; esac\ncase "$command" in'))
        self.assertIn('original is saved', self.move(req, False))
        self.assertEqual(self.peer.launches(), [])
        self.assertEqual(Path(row['transcript']).read_bytes(), before)

    def test_conflicting_native_history_is_not_replaced(self):
        name = self.start()
        self.hgs('pause', name)
        req = self.request(name, 'native-claude')
        slug = ''.join(c if c.isascii() and c.isalnum() else '-' for c in str(self.dest))
        other = self.peer.root / '.claude/projects' / slug / (req['conversation_id'] + '.jsonl')
        other.parent.mkdir(parents=True, mode=0o700)
        other.write_text('existing history')
        self.move(req, False)
        self.assertEqual(other.read_text(), 'existing history')
        self.assertEqual(self.peer.launches(), [])
        self.assertTrue(Path(self.binding(name)['transcript']).exists())

    def test_detached_copy_preserves_index_new_files_and_destination(self):
        def git(folder, *args):
            return subprocess.check_output(['git', '-C', folder, *args], env=self.env)
        git(self.project, 'init', '-q')
        (self.project / 'tracked').write_text('original\n')
        (self.project / '.gitignore').write_text('ignored\n')
        git(self.project, 'add', '.')
        git(self.project, '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
            '-c', 'commit.gpgSign=false', 'commit', '-qm', 'base')
        git(self.dest, 'clone', '-q', str(self.project), '.')
        (self.dest / 'tracked').write_text('do not replace')
        (self.project / 'tracked').write_text('index\n')
        git(self.project, 'add', 'tracked')
        (self.project / 'tracked').write_text('work\n')
        (self.project / 'new file').write_bytes(b'\x00\x01')
        (self.project / 'ignored').write_text('private')
        name = self.start('codex')
        self.hgs('pause', name)
        request = self.request(name, 'native-codex', True)
        row = self.move(request)
        folder = Path(row['launch_dir'])
        self.assertNotEqual(folder, self.dest)
        self.assertEqual(git(folder, 'show', ':tracked'), b'index\n')
        self.assertEqual((folder / 'tracked').read_text(), 'work\n')
        self.assertEqual((folder / 'new file').read_bytes(), b'\x00\x01')
        self.assertFalse((folder / 'ignored').exists())
        self.assertEqual((self.dest / 'tracked').read_text(), 'do not replace')
        self.assertEqual(git(self.project, 'show', ':tracked'), b'index\n')
        self.assertIn('reserve', self.move(request, False))

    @unittest.skipUnless(sys.platform == 'linux' and os.environ.get('HGS_CODEX_TEST_BIN'),
                         'Requires isolated Linux Codex')
    def test_native_codex(self):
        from test_codex_input_native import StartupFixture
        # The real provider starts on both machines with isolated homes and a
        # keyless local model. A move must not submit another model request.
        original = StartupFixture()
        original.setUp()
        self.addCleanup(original.doCleanups)
        self.addCleanup(original.tearDown)
        original.launch()
        original.deliver_first()
        original.until('Source title', lambda: len(original.server.requests) >= 2)
        original.pause_settled_original()
        path = Path(original.binding(original.name)['transcript'])
        before = path.read_bytes()
        (self.peer.bin / 'codex').unlink()
        (self.peer.bin / 'codex').symlink_to(Path(os.environ['HGS_CODEX_TEST_BIN']).resolve())
        target = self.peer.root / '.codex'
        target.mkdir(exist_ok=True)
        config = (original.native_home / 'config.toml').read_text()
        (target / 'config.toml').write_text(config.replace('hooks=true', 'hooks=false')
                                           .replace(str(original.project), str(self.dest)))
        req = self.request(original.name, 'native-codex', origin=original)
        ssh = self.bin / 'ssh'
        exports = ''.join(f'export {key}={shlex.quote(value)}\n' for key, value in original.env.items()
                          if key.startswith('HGS_') or key in ('HOME', 'PATH', 'SHELL', 'CODEX_HOME'))
        self.env['HGS_PEERS'] = 'other origin'
        self.script('ssh', ssh.read_text().replace('case "$command" in', 'case "$*" in *" origin "*)\n' +
                    exports + ';; esac\ncase "$command" in'))
        row = self.move(req)
        self.assertEqual(Path(row['launch_dir']), self.dest)
        self.assertEqual(path.read_bytes(), before)
        histories = [json.loads(file.read_text().splitlines()[0])['payload']
                     for file in (target / 'sessions').rglob('rollout-*.jsonl')]
        child = [h for h in histories if h.get('forked_from_id') == req['conversation_id']]
        self.assertEqual([h['cwd'] for h in child], [str(self.dest)])
        self.assertEqual(len(original.server.requests), 2)

    @unittest.skipUnless(os.environ.get('HGS_CLAUDE_TEST_BIN'),
                         'Requires isolated Claude Code')
    def test_native_claude(self):
        import datetime
        name = self.start()
        self.hgs('pause', name)
        row = self.binding(name)
        first = str(uuid.uuid4())
        common = dict(sessionId=row['conversation_id'], cwd=str(self.project), isSidechain=False,
                      timestamp=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                      userType='external', version='2.1.296')
        turns = [
            dict(common, type='user', uuid=first, parentUuid=None,
                 message=dict(role='user', content='Synthetic earlier request.')),
            dict(common, type='assistant', uuid=str(uuid.uuid4()), parentUuid=first,
                 message=dict(id='fixture-reply', type='message', role='assistant', model='claude-sonnet-4-6',
                              content=[dict(type='text', text='Synthetic earlier reply.')], stop_reason='end_turn',
                              stop_sequence=None, usage=dict(input_tokens=20, output_tokens=5))),
        ]
        Path(row['transcript']).write_text(''.join(json.dumps(turn) + '\n' for turn in turns))
        self.peer.script('claude', '#!/bin/sh\nexport ANTHROPIC_API_KEY=fixture-key ANTHROPIC_BASE_URL=http://127.0.0.1:1 '
                         'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 DISABLE_AUTOUPDATER=1 '
                         'CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL=1\nexec '
                         + shlex.quote(os.environ['HGS_CLAUDE_TEST_BIN']) + ' "$@"\n')
        (self.peer.root / '.claude.json').write_text(json.dumps(dict(
            hasCompletedOnboarding=True, hasSeenAutoDefaultNudge=True, theme='dark',
            customApiKeyResponses=dict(approved=['fixture-key'], rejected=[]),
            projects={str(self.dest): dict(hasTrustDialogAccepted=True)})))
        self.peer.hgs('account', 'permissions', 'native-claude', '--mode', 'provider')
        current = self.move(self.request(name, 'native-claude'))
        self.assertEqual(Path(current['launch_dir']), self.dest)
        self.peer.wait(lambda: 'Synthetic earlier reply' in self.peer.t(
            'capture-pane', '-p', '-t', '=' + current['name'] + ':'))
