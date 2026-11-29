"""One Windows job for the accounts loopback fixture."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

path = Path('src/accounts/inspection.rs')
source = path.read_text(encoding='utf-8')
start = source.index('    fn accept_with_timeout(')
end = source.index('    fn respond(', start)
original_accept = 'Ok((stream, _)) => return stream,'
original_read = 'if stream.read_exact(&mut byte).is_err() {'
test = 'accounts::inspection::tests::loopback_test_base_forms_reach_the_stand_in'
mode = sys.argv[1]
assert mode in {'socket', 'account'}
assert source.count(original_accept) == 1 and source.count(original_read) == 1
base = subprocess.check_output(['git', 'rev-parse', 'HEAD^'], text=True).strip()
baseline_bytes = subprocess.check_output(['git', 'show', f'{base}:{path.as_posix()}'])
assert path.read_bytes() == baseline_bytes
print(f'BASE {base} fixture={hashlib.sha256(baseline_bytes).hexdigest()}', flush=True)

if mode == 'socket':
    body = r'''
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

const REQUEST: &str = "GET /me HTTP/1.1\r\nAuthorization: Bearer synthetic-token\r\n\r\n";

fn main() {
    for round in 1..=8 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut accepted = accept_with_timeout(&listener);
        accepted.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let error = accepted.read_exact(&mut [0_u8]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
        assert_eq!(error.raw_os_error(), Some(10035));
        assert!(read_request(&mut accepted).is_empty());
        client.write_all(REQUEST.as_bytes()).unwrap();
        let start = Instant::now();
        let mut queued = [0_u8; REQUEST.len()];
        loop {
            match accepted.peek(&mut queued) {
                Ok(n) if n == REQUEST.len() => break,
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => panic!("{e}"),
            }
            assert!(start.elapsed() < Duration::from_secs(1));
            thread::yield_now();
        }
        assert_eq!(read_request(&mut accepted), REQUEST);

        let mut delayed_client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut repaired = accept_with_timeout(&listener);
        repaired.set_nonblocking(false).unwrap();
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(25));
            delayed_client.write_all(REQUEST.as_bytes()).unwrap();
        });
        assert_eq!(read_request(&mut repaired), REQUEST);
        writer.join().unwrap();
        println!("round {round}: legacy raw=10035 empty before send, legacy buffered pass, blocking delayed pass");
    }
}
'''
    with tempfile.TemporaryDirectory(prefix='ok1pi-probe-') as directory:
        folder = Path(directory)
        probe = folder / 'socket_probe.rs'
        executable = folder / 'socket_probe.exe'
        probe.write_text(source[start:end] + body, encoding='utf-8')
        subprocess.run(['rustc', '+1.100.1', str(probe), '-o', str(executable)], check=True, timeout=90)
        subprocess.run([str(executable)], check=True, timeout=30)
    sys.exit()

instrumented = source.replace(original_accept, '''Ok((stream, _)) => {
                    if std::env::var_os("ZERUS_DIAG_OK1PI_BLOCKING").is_some() {
                        stream.set_nonblocking(false).unwrap();
                    }
                    return stream;
                }''').replace(original_read, '''if let Err(error) = stream.read_exact(&mut byte) {
                eprintln!("OK1PI_RECV kind={:?} raw={:?} bytes={}",
                          error.kind(), error.raw_os_error(), request.len());''')
path.write_text(instrumented, encoding='utf-8', newline='\n')
try:
    print(f'DIAGNOSTIC fixture={hashlib.sha256(path.read_bytes()).hexdigest()}', flush=True)
    curl = subprocess.check_output(['curl', '--version'], text=True).splitlines()[0]
    print(curl, flush=True)
    command = ['cargo', '+1.100.1', 'test', '--locked', '--bin', 'hgs', '--no-run', '--message-format=json']
    result = subprocess.run(command, check=True, text=True, stdout=subprocess.PIPE, timeout=1080)
    artifacts = [row['executable'] for row in map(json.loads, result.stdout.splitlines())
                 if row.get('target', {}).get('name') == 'hgs' and row.get('profile', {}).get('test')
                 and row.get('executable')]
    executable, = list(dict.fromkeys(artifacts))
    print(f'TEST_BINARY {executable} sha256={hashlib.sha256(Path(executable).read_bytes()).hexdigest()}', flush=True)
    tests = subprocess.check_output([executable, '--list', test], text=True, timeout=30)
    assert f'{test}: test' in tests, tests
    failures = {'legacy': 0, 'blocking': 0}
    received = {'legacy': 0, 'blocking': 0}
    for round_no in range(1, 13):
        for setting in ('legacy', 'blocking'):
            env = os.environ.copy()
            env.pop('ZERUS_DIAG_OK1PI_BLOCKING', None)
            if setting == 'blocking':
                env['ZERUS_DIAG_OK1PI_BLOCKING'] = '1'
            result = subprocess.run([executable, test, '--exact', '--nocapture', '--test-threads=1'],
                                    env=env, text=True, stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, timeout=30)
            errors = [line for line in result.stdout.splitlines() if 'OK1PI_RECV' in line]
            assert 'running 1 test' in result.stdout, result.stdout
            failures[setting] += int(result.returncode != 0)
            received[setting] += sum('raw=Some(10035)' in row for row in errors)
            print(f'{setting} {round_no} exit={result.returncode}', flush=True)
            if result.returncode:
                print(result.stdout, flush=True)
    print(f'ACCOUNT_FAILURES {failures} WSAEWOULDBLOCK {received}', flush=True)
    assert failures['blocking'] == 0
finally:
    path.write_bytes(baseline_bytes)
