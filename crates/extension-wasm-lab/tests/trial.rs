use std::io::Write;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_zerus-extension-wasm-lab");
const GRANT: [&str; 2] = ["--grant", "activity.tool-outcomes/1"];

fn demo(mode: &str) -> Output {
    Command::new(BIN).arg(mode).args(GRANT).output().unwrap()
}

fn invoke(module: &[u8]) -> Output {
    let mut child = Command::new(BIN)
        .arg("--stdin")
        .args(GRANT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(module).unwrap();
    child.wait_with_output().unwrap()
}

fn rejection(out: Output, reason: &str) {
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert_eq!(String::from_utf8_lossy(&out.stderr).trim(), reason);
}

fn module(declarations: &str, body: &str) -> Vec<u8> {
    let text = format!(
        r#"(module {declarations}
        (func (export "summarize_v1") (param i32 i32) (result i32) {body}))"#
    );
    wat::parse_str(text).unwrap()
}

#[test]
fn failure_share_is_not_a_zero_when_the_denominator_is_missing() {
    let normal = demo("--demo");
    assert!(normal.status.success());
    assert_eq!(normal.stdout, b"{\"basisPoints\":1500}\n");
    let empty = demo("--empty-demo");
    assert!(empty.status.success());
    assert_eq!(empty.stdout, b"{\"basisPoints\":null}\n");
}

#[test]
fn original_module_rounds_and_handles_boundary_outcome_counts() {
    let module = wat::parse_str(include_str!("../examples/batch-watch.wat")).unwrap();
    for (finished, failed, expected) in [
        (0u16, 0u16, -1i32),
        (1, 0, 0),
        (0, 256, 10_000),
        (2, 1, 3_333),
        (1, 2, 6_667),
        (255, 1, 39),
    ] {
        let mut child = Command::new(BIN)
            .arg("--aggregate-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut request = child.stdin.take().unwrap();
        request
            .write_all(&(module.len() as u16).to_le_bytes())
            .unwrap();
        request.write_all(&module).unwrap();
        request.write_all(&finished.to_le_bytes()).unwrap();
        request.write_all(&failed.to_le_bytes()).unwrap();
        drop(request);
        let reply = child.wait_with_output().unwrap();
        assert!(reply.status.success());
        assert_eq!(reply.stdout[0], 1);
        assert_eq!(&reply.stdout[1..], expected.to_le_bytes());
    }
}

#[test]
fn no_implicit_permission_or_scope_expansion() {
    for args in [
        vec!["--demo"],
        vec!["--demo", "--grant", "activity.counts/1"],
        vec!["--demo", "--grant", "activity.tool-outcomes/1", "extra"],
    ] {
        rejection(Command::new(BIN).args(args).output().unwrap(), "Denied");
    }
}

#[test]
fn host_owns_the_child_wait_even_when_the_launcher_ignores_sigchld() {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(BIN);
    cmd.arg("--demo").args(GRANT);
    // SAFETY: only this disposable CLI's pre-exec child changes its signal
    // disposition. sigemptyset and sigaction are async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_IGN;
            if libc::sigemptyset(&mut action.sa_mask) != 0
                || libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut()) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let result = cmd.output().unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, b"{\"basisPoints\":1500}\n");
}

#[test]
fn no_imports_start_functions_other_exports_or_bad_signatures() {
    for import in [
        r#"(import "wasi_snapshot_preview1" "fd_write" (func))"#,
        r#"(import "host" "journal" (func))"#,
        r#"(import "host" "other" (memory 1))"#,
        r#"(func (export "second"))"#,
    ] {
        rejection(invoke(&module(import, "i32.const 0")), "Abi");
    }
    let wrong = wat::parse_str(r#"(module (func (export "summarize_v1") (param i32)))"#).unwrap();
    rejection(invoke(&wrong), "Abi");
    rejection(
        invoke(&module("(func $init) (start $init)", "i32.const 0")),
        "Module",
    );
    rejection(invoke(&[0; 4097]), "Input");
    rejection(invoke(b"invalid binary"), "Module");
}

#[test]
fn initial_allocation_stack_and_growth_are_limited() {
    for declared in [
        "(memory 2)",
        "(table 17 funcref)",
        "(table 1 funcref) (table 1 funcref)",
    ] {
        rejection(invoke(&module(declared, "i32.const 0")), "Module");
    }
    for (declared, body) in [
        ("(memory 1)", "i32.const 1 memory.grow"),
        ("(table 16 funcref)", "ref.null func i32.const 1 table.grow"),
        (
            "(func $recurse (result i32) call $recurse)",
            "call $recurse",
        ),
    ] {
        rejection(invoke(&module(declared, body)), "Trap");
    }
}

#[test]
fn trap_fuel_exhaustion_and_invalid_results_are_local_to_one_run() {
    rejection(invoke(&module("", "unreachable")), "Trap");
    rejection(invoke(&module("", "(loop br 0) unreachable")), "Fuel");
    for body in ["i32.const 10001", "i32.const -1", "i32.const -2"] {
        rejection(invoke(&module("", body)), "Output");
    }
    let original = wat::parse_str(include_str!("../examples/batch-watch.wat")).unwrap();
    let result = invoke(&original);
    assert!(result.status.success());
    assert_eq!(result.stdout, b"{\"basisPoints\":1500}\n");
}
