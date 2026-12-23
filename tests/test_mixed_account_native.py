"""Cross-agent recovery contract using both isolated clients and loopback models.

Run with HGS_TEST_BIN, HGS_CODEX_TEST_BIN and HGS_CLAUDE_TEST_BIN. This test
needs both clients in the same fixture, separate from single-client CI suites.
"""
import hashlib
import http.server
import json
import os
import shlex
import threading
import time
import unittest

import test_codex_input_native as native


@unittest.skipUnless(os.environ.get('HGS_CLAUDE_TEST_BIN') and os.environ.get('HGS_CODEX_TEST_BIN'),
                     'Requires isolated Claude and Codex')
class MixedAccountSwitch(native.StartupFixture):
    def test_limit_handoff_to_claude_studies_the_original_once(self):
        import model_api_fixture as api
        from urllib.parse import urlsplit
        requests = []

        class LocalClaude(api.Handler):
            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers.get('Content-Length', 0))) or '{}')
                if urlsplit(self.path).path.endswith('/count_tokens'):
                    return self.reply(200, {'input_tokens': 100})
                if not urlsplit(self.path).path.endswith('/messages'):
                    return self.reply(200, {})
                requests.append(body)
                reply = api.anthropic_message(body, ('text', 'Fixture complete.'), len(requests))
                if body.get('stream'):
                    return self.stream(api.anthropic_events(reply))
                return self.reply(200, reply)

        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), LocalClaude)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        binary = shlex.quote(os.environ['HGS_CLAUDE_TEST_BIN'])
        self.script('claude', '#!/bin/sh\nexport ANTHROPIC_API_KEY=fixture-key DISABLE_AUTOUPDATER=1 '
                    'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL=1 '
                    f'ANTHROPIC_BASE_URL=http://127.0.0.1:{server.server_port}\nexec {binary} "$@"\n')
        (self.root / '.claude.json').write_text(json.dumps(dict(
            hasCompletedOnboarding=True, hasSeenAutoDefaultNudge=True, theme='dark',
            bypassPermissionsModeAccepted=True, customApiKeyResponses=dict(approved=['fixture-key'], rejected=[]),
            projects={str(self.project): dict(hasTrustDialogAccepted=True, hasCompletedProjectOnboarding=True)})))
        (self.root / '.claude').mkdir(exist_ok=True)
        # Match launch() for the returning Codex in this private fixture.
        # Neither the launcher nor recovery may answer real trust questions.
        codex = shlex.quote(os.environ['HGS_CODEX_TEST_BIN'])
        (self.bin / 'codex').unlink()
        self.script('codex', '#!/bin/sh\ncase " $* " in *" --dangerously-bypass-hook-trust "*) ;; '
                    '*) set -- "$@" --dangerously-bypass-hook-trust ;; esac\n'
                    f'exec {codex} "$@"\n')
        source, before = native.NativeCodexArchiveSwitch.prepare_account_limit(self)
        row = next(r for r in json.loads(self.hgs('account', 'ls', '--provider', 'claude'))['profiles']
                   if r['id'] == 'native-claude')
        key = hashlib.sha256(f"{row['home']}:{row['id']}".encode()).hexdigest()
        cache = self.root / 'cfg/account-status' / (key + '.json')
        cache.write_text(json.dumps(dict(signature=row['auth_revision'],
            data=dict(identity={}, status='ok', auth_status='signed_in', windows=[]))))
        cache.chmod(0o600)
        policy = self.root / 'state/recovery/policy.json'
        config = json.loads(policy.read_text())
        config['account_priority']['global']['codex'].update(
            order=['native-codex', 'claude:native-claude', 'next'], allow_agent_change=True)
        policy.write_text(json.dumps(config))
        choices = json.loads(self.hgs('account', 'ls'))['account_choices']
        self.assertEqual(choices['global']['codex'], ['native-codex', 'next'])
        self.assertEqual(choices['agent_changes']['global']['codex'], {'native-codex': ['claude']})
        self.hgs('recovery', 'tick')
        job = self.inspect()['recovery']
        self.assertEqual(job['state'], 'succeeded', job)
        dest = job['switch']
        self.assertEqual((dest['agent'], dest['index'], dest['anchor']), ('claude', 1, 'codex'))
        self.assertEqual(self.binding(self.name)['run_id'], source['run_id'])
        self.assertEqual(self.binding(dest['name'])['launch_id'], dest['launch'])
        # Claude also sends the first prompt to its title generator.
        def continuations():
            return [json.dumps(req['messages']) for req in requests
                    if req.get('tools') and 'Agent change from codex to claude' in json.dumps(req['messages'])]
        self.until('Expected a Claude turn', continuations)
        self.hgs('recovery', 'tick')
        turns = continuations()
        self.assertEqual(len(turns), 1)
        self.assertIn('zerus://session?', turns[0])
        self.assertIn(source['conversation_id'], turns[0])
        self.assertEqual(len(self.server.raw_requests), before)

        # Reproduce a later confirmed Claude limit on this isolated run.
        # The next hop must use the original order, even though no separate
        # order was configured for conversations starting in Claude.
        def completed():
            binding = self.binding(dest['name'])
            return binding.get('activity') == 'idle' and binding.get('conversation_id')
        self.until('Expected Claude to finish', completed)
        state = self.root / 'state'
        paths = [*state.glob('*.json'), *(state / 'bindings').glob('*.json'), *(state / 'sessions').glob('*.json')]
        path = next(p for p in paths if json.loads(p.read_text()).get('run_id') == dest['run'])
        record = json.loads(path.read_text())
        record.update(phase='error', activity='error', provider_error=dict(
            type='StopFailure', source='provider_hook', message_id='second-limit', agent_id='',
            at=time.time(), detail="You've hit your session limit", error_kind='session_limit',
            retry_not_before=time.time() + 1800))
        path.write_text(json.dumps(record))
        self.hgs('recovery', 'tick')
        info = json.loads(self.hgs('inspect', dest['name']))
        follow = info.get('recovery', {})
        self.assertEqual(follow.get('state'), 'succeeded', (follow, info.get('provider_error')))
        final = follow['switch']
        self.assertEqual((final['agent'], final['index'], final['account']), ('codex', 2, 'next'))
        self.assertEqual(self.binding(self.name)['run_id'], source['run_id'])
        self.assertEqual(self.binding(dest['name'])['run_id'], dest['run'])
        self.until('Expected a new Codex turn', lambda: any(
            'Agent change from claude to codex' in json.dumps(req['input']) and not native.title_request(req)
            for req in self.server.raw_requests[before:]))
        self.hgs('recovery', 'tick')
        self.assertEqual(len(continuations()), 1)
