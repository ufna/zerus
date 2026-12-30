"""Switch real desktop service binaries on one disposable, existing store."""
from contextlib import closing
import json
import os
from pathlib import Path
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
import uuid

import test_desktop_upgrade as kernel


@unittest.skipUnless(sys.platform.startswith(('linux', 'darwin')) and os.getenv('ZERUS_REDUCED_CLI'),
                     'needs the separately built Unix qualification CLI')
class Handover(unittest.TestCase):
    status = kernel.Upgrade.status
    stop = kernel.Upgrade.stop

    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix='zerus-handoff-', dir='/tmp')
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        for name in ('config', 'state', 'tmp', 'tmux', 'bin'):
            (self.root / name).mkdir(mode=0o700)
        self.desktop = self.root / 'state/desktop'
        self.database = self.desktop / 'state.sqlite3'
        index = self.root / 'state/listing-metadata'
        index.mkdir(mode=0o700)
        disabled = index / 'disabled'
        disabled.write_text('1\n')
        disabled.chmod(0o600)
        self.selected = self.root / 'bin/hgs'
        self.core = Path(os.environ['ZERUS_REDUCED_CLI']).resolve()
        self.assertNotEqual(self.core, kernel.HGS)
        self.env = dict(HOME=str(self.root), USERPROFILE=str(self.root),
                        PATH=f'{self.root}/bin:/usr/bin:/bin', TMPDIR=str(self.root / 'tmp'),
                        XDG_RUNTIME_DIR=str(self.root / 'tmp'), TMUX_TMPDIR=str(self.root / 'tmux'),
                        HGS_CONFIG_DIR=str(self.root / 'config'), HGS_STATE_DIR=str(self.root / 'state'),
                        DBUS_SESSION_BUS_ADDRESS='unix:path=' + str(self.root / 'tmp/no-bus'),
                        HGS_SELF='example', HGS_PEERS='')
        self.tools = self.root / '.local/bin'
        self.tools.mkdir(parents=True, mode=0o700)
        for tool in ('ssh', 'tmux', 'systemctl', 'launchctl'):
            stub = self.tools / tool
            stub.write_text('#!/bin/sh\nprintf called >> "$HOME/unexpected-tool"\nexit 99\n')
            stub.chmod(0o700)
        self.addCleanup(lambda: self.assertFalse((self.root / 'unexpected-tool').exists()))

    def select(self, binary):
        copy = self.root / 'bin/replacement'
        shutil.copyfile(binary, copy)
        copy.chmod(0o700)
        os.replace(copy, self.selected)

    def serve(self, binary, command, *args, active=False):
        child = subprocess.Popen([binary, 'desktop', command, *args], cwd=self.root, env=self.env,
                                 stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.addCleanup(self.stop, child)
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline:
            if child.poll() is not None:
                self.fail(child.communicate()[1])
            status = self.status()
            if status.get('running') and status['lifecycle']['pid'] == child.pid:
                self.assertEqual(status['ownership'], 'background_service' if active else 'passive')
                self.assertEqual(status['writers_enabled'], active)
                self.assertFalse(status['automatic_approvals'])
                return child, status
            time.sleep(.025)
        self.fail('private service did not start')

    def replace(self, child, binary):
        self.select(binary)
        _, err = child.communicate(timeout=16)
        self.assertEqual(child.returncode, 1, err)
        self.assertIn(b'hgs_replaced', err)

    def refuse(self, binary=None, command='qualify-passive', **env):
        result = subprocess.run([binary or self.core, 'desktop', command], cwd=self.root,
                                env=dict(self.env, **env), timeout=10, capture_output=True)
        self.assertEqual(result.returncode, 78, result.stderr)

    def frame(self, status, op, request=None):
        data = dict(abi=status['abi'], configuration=status['configuration'], op=op, request=request)
        with socket.socket(socket.AF_UNIX) as stream:
            stream.settimeout(4)
            stream.connect(str(self.desktop / 'service.sock'))
            stream.sendall(json.dumps(data).encode() + b'\n')
            with stream.makefile('rb') as reader:
                try:
                    line = reader.readline(1 << 20)
                except ConnectionResetError:
                    return None
                if not line:
                    return None
                frame = json.loads(line)
                self.assertEqual(frame['epoch'], status['epoch'])
                return frame

    def workflow(self, status):
        fixture = Path(__file__).resolve().parents[1] / 'client/fixtures/desktop-operation-port-v1.json'
        binding = json.loads(fixture.read_text())['binding']
        binding['key']['configuration'] = status['configuration']
        scope = dict(configuration=status['configuration'], service_epoch=status['epoch'])
        query = dict(request_id=str(uuid.uuid4()), scope=scope,
                     reconcile_id=str(uuid.uuid4()), binding=binding)
        return self.frame(status, 'request', dict(op='task_start_reconcile_result', query=query))

    def test_replace_and_restore(self):
        self.select(kernel.HGS)
        first, before = self.serve(self.selected, 'serve')
        self.assertFalse(self.workflow(before)['value']['found'])
        self.refuse()
        self.assertEqual(self.status()['epoch'], before['epoch'])
        self.replace(first, self.core)
        middle, passive = self.serve(self.selected, 'qualify-passive')
        self.assertEqual(passive['qualification']['operations'], ['status', 'watch', 'ping'])
        self.assertNotIn('native_readiness', passive)
        self.assertEqual(passive['operation_queue'], dict(state='unavailable'))
        self.assertEqual(self.frame(passive, 'watch')['t'], 'hello')
        request = dict(op='ping', request_id=str(uuid.uuid4()))
        self.assertEqual(self.frame(passive, 'request', request)['value'],
                         dict(op='pong', request_id=request['request_id'], accepted=True, durable=False))
        self.assertIsNone(self.workflow(passive))
        for op, payload in [('frontend_request', request), ('request', dict(request, op='revoke')),
                            ('request', dict(request, capability='test')), ('watch', request),
                            ('ownership_status', None), ('feed', None), ('request', dict(op='ping'))]:
            self.assertIsNone(self.frame(passive, op, payload), op)
        self.refuse(kernel.HGS, 'serve')
        self.assertEqual(self.status()['epoch'], passive['epoch'])
        self.replace(middle, kernel.HGS)
        _, after = self.serve(self.selected, 'serve')
        self.assertFalse(self.workflow(after)['value']['found'])
        self.assertNotIn('qualification', after)
        history = (before, passive, after)
        self.assertEqual(len({s['configuration'] for s in history}), 1)
        self.assertEqual(len({s['epoch'] for s in history}), 3)
        self.assertEqual([s['generation'] for s in history], list(range(before['generation'], before['generation'] + 3)))

    def wait_for_background(self, current):
        deadline = time.monotonic() + 10
        while True:
            presence = current['lifecycle']['background']['presence']
            code = presence['code']
            # A headless profile may have no desktop inputs. Contention on
            # the status lock, a stale observation or a dead sampler is not
            # evidence that this service has taken a sample.
            self.assertIn(code, ('starting', 'status_unavailable', 'inputs_unknown', 'published'))
            if (code in ('inputs_unknown', 'published')
                    and current['background_runtime']['transport_ready']
                    and current['qualification']['local_packets_read'] > 0):
                self.assertTrue(presence['writer_active'])
                self.assertEqual(presence['ready'], code == 'published')
                if code == 'published':
                    self.assertIsNotNone(presence['last_write_age_seconds'])
                return current
            self.assertLess(time.monotonic(), deadline, current)
            time.sleep(.025)
            current = self.status()

    def test_background_requires_a_completed_sample(self):
        def report(code, active=True):
            presence = dict(code=code, writer_active=active, ready=code == 'published',
                            last_write_age_seconds=None)
            return dict(lifecycle=dict(background=dict(presence=presence)),
                        components=dict(presence=code), background_runtime=dict(transport_ready=True),
                        qualification=dict(local_packets_read=1))

        self.status = lambda: report('inputs_unknown')
        live = self.wait_for_background(report('status_unavailable'))
        self.assertEqual(live['components']['presence'], 'inputs_unknown')
        for sample in (report('worker_failed'), report('write_failed'), report('sample_stale'),
                       report('inputs_unknown', active=False), report('published')):
            with self.subTest(sample=sample), self.assertRaises(AssertionError):
                self.wait_for_background(sample)

    def test_background_crash_releases_presence_without_granting_actions(self):
        (self.tools / 'tmux').write_text('#!/bin/sh\nexit 1\n')
        child, before = self.serve(kernel.HGS, 'serve', '--background', active=True)
        self.stop(child)
        middle, current = self.serve(self.core, 'qualify-background', active=True)
        live = self.wait_for_background(current)
        self.assertEqual(live['lifecycle']['pid'], middle.pid)
        middle.kill()
        middle.communicate(timeout=10)
        self.assertEqual(middle.returncode, -9)
        _, after = self.serve(kernel.HGS, 'serve', '--background', active=True)
        self.assertEqual(after['generation'], before['generation'] + 2)
        self.assertEqual(after['configuration'], before['configuration'])
        self.assertNotEqual(after['epoch'], live['epoch'])
        self.assertTrue(after['effect_journal']['revoked'])
        self.assertEqual(after['desktop_ownership']['state'], 'passive')
        self.assertFalse(self.workflow(after)['value']['found'])

    def test_background_owner_replacement_and_return(self):
        # The full source may ask the isolated terminal for a listing.
        (self.tools / 'tmux').write_text('#!/bin/sh\nexit 1\n')
        self.select(kernel.HGS)
        first, before = self.serve(self.selected, 'serve', '--background', active=True)
        self.assertFalse(self.workflow(before)['value']['found'])
        self.refuse(command='qualify-background')
        self.replace(first, self.core)
        middle, current = self.serve(self.selected, 'qualify-background', active=True)
        current = self.wait_for_background(current)
        self.assertEqual(current['background_runtime']['workers'], 1)
        lifecycle = current['lifecycle']['background']['fleet']
        self.assertEqual(lifecycle['code'], 'running')
        self.assertEqual(lifecycle['status'], current['background_runtime'])
        self.assertTrue(current['effect_journal']['revoked'])
        self.assertEqual(current['desktop_ownership']['state'], 'passive')
        self.assertEqual(current['upstreams'][0]['computer'], '')
        self.assertIsNone(self.workflow(current))
        self.assertIsNone(self.frame(current, 'feed'))
        self.assertIsNone(self.frame(current, 'frontend_request', {'op': 'desktop_ownership'}))
        # The production legacy writer must lose to this service's real fence.
        result = subprocess.run([kernel.HGS, 'presence', 'set', '--json'], cwd=self.root, env=self.env,
                                input=b'{"locked":true,"idle_seconds":7}', capture_output=True, timeout=5)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b'presence writer is busy', result.stderr)
        self.refuse(kernel.HGS, 'serve')
        self.replace(middle, kernel.HGS)
        _, after = self.serve(self.selected, 'serve', '--background', active=True)
        self.assertFalse(self.workflow(after)['value']['found'])
        history = before, current, after
        self.assertEqual(len({s['configuration'] for s in history}), 1)
        self.assertEqual(len({s['epoch'] for s in history}), 3)
        self.assertEqual([s['generation'] for s in history],
                         list(range(before['generation'], before['generation'] + 3)))
        with closing(sqlite3.connect(self.database)) as db:
            self.assertEqual(db.execute('SELECT count(*) FROM desktop_ownership_requests').fetchone(), (0,))

    def test_background_rejects_non_private_configuration_before_epoch_change(self):
        child, before = self.serve(kernel.HGS, 'serve')
        self.stop(child)
        refused = dict(HGS_PEERS='unused.example', TMUX='inherited', TMUX_PANE='%1',
                       XDG_RUNTIME_DIR=str(self.root), TMPDIR=str(self.root),
                       TMUX_TMPDIR=str(self.root))
        if sys.platform == 'linux':
            refused.update(WAYLAND_SOCKET='2', WAYLAND_DISPLAY='inherited', DISPLAY=':0',
                           XDG_SESSION_TYPE='x11', DBUS_SESSION_BUS_ADDRESS='unix:path=/dev/null')
        for key, value in refused.items():
            with self.subTest(key=key):
                self.refuse(command='qualify-background', **{key: value})
        marker = self.root / 'state/listing-metadata/disabled'
        other = marker.with_suffix('.original')
        marker.rename(other)
        self.refuse(command='qualify-background')
        marker.symlink_to(other)
        self.refuse(command='qualify-background')
        with closing(sqlite3.connect(self.database)) as db:
            self.assertEqual(db.execute('SELECT generation, epoch FROM service WHERE id=1').fetchone(),
                             (before['generation'], before['epoch']))

    def test_background_refuses_presence_conflict_and_revoked_owner(self):
        import fcntl

        child, before = self.serve(kernel.HGS, 'serve')
        self.stop(child)
        lock = self.root / 'state/desktop-presence.lock'
        fd = os.open(lock, os.O_CREAT | os.O_RDWR, 0o600)
        with os.fdopen(fd, 'r+b') as handle:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.refuse(command='qualify-background')
        with closing(sqlite3.connect(self.database)) as db:
            self.assertEqual(db.execute('SELECT generation FROM service').fetchone(), (before['generation'],))
        child, status = self.serve(kernel.HGS, 'serve')
        result = subprocess.run([kernel.HGS, 'desktop', 'revoke', '--json'], cwd=self.root,
                                env=self.env, capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.stop(child)
        self.refuse(command='qualify-background')
        with closing(sqlite3.connect(self.database)) as db:
            self.assertEqual(db.execute('SELECT generation FROM service').fetchone(), (status['generation'],))
            self.assertEqual(db.execute('SELECT state,rearm_required FROM desktop_ownership').fetchone(),
                             ('revoked', 1))

    def test_conflicts_cannot_advance_epoch(self):
        import fcntl

        self.refuse()
        self.assertFalse(self.database.exists())
        child, before = self.serve(kernel.HGS, 'serve')
        self.stop(child)
        self.refuse(HGS_PEERS='peer.example')
        for name in ('owner.lock', 'handoff.lock', 'notification-host.lock'):
            fd = os.open(self.desktop / name, os.O_CREAT | os.O_RDWR, 0o600)
            with os.fdopen(fd, 'r+b') as handle:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                self.refuse()
        endpoint = self.desktop / 'service.sock'
        with socket.socket(socket.AF_UNIX) as original:
            original.bind(str(endpoint))
            endpoint.chmod(0o600)
            identity = endpoint.stat().st_ino
            self.refuse()
            self.assertEqual(endpoint.stat().st_ino, identity)
        endpoint.unlink()
        with closing(sqlite3.connect(self.database)) as db:
            schema, = db.execute('PRAGMA user_version').fetchone()
            for value in (schema - 1, schema + 1):
                db.execute(f'PRAGMA user_version={value}')
                self.refuse()
                self.assertEqual(db.execute('PRAGMA user_version').fetchone(), (value,))
            db.execute(f'PRAGMA user_version={schema}')
            db.execute("INSERT INTO desktop_task_messages(request_id,task_id,fingerprint,source,plan,"
                       "receipt,writer_epoch,phase,drained,created) VALUES('pending','','','','',"
                       "'opaque','','queued',0,0)")
            db.commit()
            self.refuse()
            self.refuse(command='qualify-background')
            self.assertEqual(db.execute('SELECT epoch,generation FROM service').fetchone(),
                             (before['epoch'], before['generation']))
            self.assertEqual(db.execute('SELECT phase,receipt,drained FROM desktop_task_messages').fetchall(),
                             [('queued', 'opaque', 0)])

    def test_crash_releases_exclusion(self):
        child, before = self.serve(kernel.HGS, 'serve')
        self.stop(child)
        passive, current = self.serve(self.core, 'qualify-passive')
        # The second publication crosses the maintenance heartbeat. The
        # qualification service must keep its SQLite connection read-only.
        with socket.socket(socket.AF_UNIX) as watch:
            watch.settimeout(16)
            watch.connect(str(self.desktop / 'service.sock'))
            hello = dict(abi=current['abi'], configuration=current['configuration'], op='watch')
            watch.sendall(json.dumps(hello).encode() + b'\n')
            with watch.makefile('rb') as reader:
                for kind in ('hello', 'heartbeat'):
                    frame = json.loads(reader.readline(1 << 20))
                    self.assertEqual(frame['t'], kind)
                    self.assertEqual(frame['epoch'], current['epoch'])
                    self.assertFalse(frame['value']['writers_enabled'])
        passive.kill()
        passive.communicate(timeout=5)
        _, after = self.serve(kernel.HGS, 'serve')
        self.assertEqual(after['generation'], before['generation'] + 2)
        self.assertNotEqual(current['epoch'], after['epoch'])
        self.assertFalse(self.workflow(after)['value']['found'])


if __name__ == '__main__':
    unittest.main()
