//! One event per image. The host passes only the module and its event over
//! private stdio. No store, target, request metadata or grants reach Wasmi.
use std::io::{self, Read, Write};
use std::os::unix::fs::FileTypeExt;
use std::process::ExitCode;
use std::time::{Duration, Instant};
use wasmi::{
    CompilationMode, Config, EnforcedLimits, Engine, ExternType, Instance, MemoryType, Module,
    Store, StoreLimitsBuilder, TrapCode,
};
use zerus_client_core::{
    actions::{Exit, Invocation},
    run::run_isolated_joined,
};

use super::super::worker_limits as limits;

pub(super) const MAX_MODULE: usize = 65_536;
pub(super) const MAX_IO: usize = 8192;
const INPUT: usize = 98_304;
const OUTPUT: usize = 114_688;
const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_FRAME: usize = 8 + MAX_MODULE + MAX_IO;

#[cfg(test)]
pub(super) static FIXTURE_CLI: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

type Reply = Result<Vec<u8>, &'static str>;

pub(super) fn invoke(module: &[u8], input: &[u8]) -> Reply {
    if !(8..=MAX_MODULE).contains(&module.len()) || input.len() > MAX_IO {
        return Err("size");
    }
    #[cfg(not(test))]
    let program = {
        crate::self_exec::ensure().map_err(|_| "worker")?;
        std::path::Path::new("/proc/self/exe")
    };
    // libtest replaces the dispatcher. It must never invoke itself. Only
    // the isolated terminal fixture supplies a separate CLI executable.
    #[cfg(test)]
    let program = FIXTURE_CLI.get().ok_or("worker")?.as_path();
    // The launcher is the sole waiter. Refuse inherited auto-reaping before
    // the bounded helper can use the PID of a child whose exit it must own.
    // SAFETY: query only, with initialized storage for the native ABI.
    let mut policy: libc::sigaction = unsafe { std::mem::zeroed() };
    if unsafe { libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut policy) } != 0
        || policy.sa_sigaction != libc::SIG_DFL
        || policy.sa_flags & libc::SA_NOCLDWAIT != 0
    {
        return Err("worker");
    }
    let mut frame = Vec::with_capacity(8 + module.len() + input.len());
    frame.extend((module.len() as u32).to_le_bytes());
    frame.extend((input.len() as u32).to_le_bytes());
    frame.extend_from_slice(module);
    frame.extend_from_slice(input);
    let request = Invocation {
        args: ["extension", "service", "--worker-v1"]
            .map(str::to_owned)
            .into(),
        stdin: Some(frame),
        timeout: TIMEOUT,
        request_id: None,
    };
    let start = Instant::now();
    let reply = run_isolated_joined(program, &request, MAX_IO);
    if start.elapsed() >= TIMEOUT || matches!(reply, Ok(Exit::TimedOut)) {
        return Err("timeout");
    }
    match reply {
        Ok(Exit::Code {
            code: 0,
            stdout,
            stderr,
        }) if stderr.is_empty() && !stdout.is_empty() => Ok(stdout),
        Ok(Exit::Code {
            code: 1,
            stderr,
            stdout,
        }) if stdout.is_empty() => {
            // Never forward untrusted diagnostics, paths or interpreter errors.
            Err(["size", "module", "abi", "fuel", "trap", "output"]
                .into_iter()
                .find(|&code| code == stderr)
                .unwrap_or("worker"))
        }
        _ => Err("worker"),
    }
}

pub(super) fn worker() -> ExitCode {
    // Neither a direct invocation from the terminal nor a redirected file
    // is a service channel. The runner owns a socket pair and two pipes.
    if std::env::vars_os().next().is_some()
        || !std::fs::metadata("/proc/self/fd/0").is_ok_and(|m| m.file_type().is_socket())
        || !["/proc/self/fd/1", "/proc/self/fd/2"]
            .iter()
            .all(|fd| std::fs::metadata(fd).is_ok_and(|m| m.file_type().is_fifo()))
        || limits::apply().is_err()
    {
        return ExitCode::FAILURE;
    }
    match receive(io::stdin().lock()) {
        Ok(bytes) => {
            let mut out = io::stdout().lock();
            if out.write_all(&bytes).and_then(|_| out.flush()).is_ok() {
                return ExitCode::SUCCESS;
            }
        }
        Err(code) => {
            let _ = io::stderr().write_all(code.as_bytes());
        }
    }
    ExitCode::FAILURE
}

fn receive(reader: impl Read) -> Reply {
    let mut bytes = Vec::with_capacity(MAX_FRAME + 1);
    reader
        .take(MAX_FRAME as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "worker")?;
    let (header, payload) = bytes.split_first_chunk::<8>().ok_or("size")?;
    let [module, input] = header.as_chunks::<4>().0 else {
        return Err("size");
    };
    let module = u32::from_le_bytes(*module) as usize;
    let input = u32::from_le_bytes(*input) as usize;
    if !(8..=MAX_MODULE).contains(&module) || input > MAX_IO || payload.len() != module + input {
        return Err("size");
    }
    execute(&payload[..module], &payload[module..])
}

// Wasmi validates the complete module first. Skip section payloads by their
// u32 LEB lengths and refuse element segments. Clang may emit a single null
// funcref slot, but no imports, initializers or table mutations can fill it.
fn no_elements(mut sections: &[u8]) -> bool {
    while let Some((&id, tail)) = sections.split_first() {
        if id == 9 {
            return false;
        }
        let Some(end) = tail.iter().take(5).position(|b| b & 0x80 == 0) else {
            return false;
        };
        let len = tail[..=end]
            .iter()
            .rev()
            .fold(0usize, |n, b| n << 7 | usize::from(b & 0x7f));
        let Some(rest) = tail[end + 1..].get(len..) else {
            return false;
        };
        sections = rest;
    }
    true
}

fn execute(binary: &[u8], input: &[u8]) -> Reply {
    let mut config = Config::default();
    config
        .allow_start_fn(false)
        .floats(false)
        .wasm_tail_call(false)
        .wasm_multi_memory(false)
        .wasm_multi_value(false)
        .wasm_bulk_memory(false)
        .wasm_reference_types(false)
        .ignore_custom_sections(true)
        .enforced_limits(EnforcedLimits::strict())
        .compilation_mode(CompilationMode::Eager)
        .set_min_stack_height(1024)
        .set_max_stack_height(16 * 1024)
        .set_max_recursion_depth(32)
        .consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, binary).map_err(|_| "module")?;
    if module.imports().next().is_some()
        || module.exports().count() != 2
        || !matches!(module.get_export("memory"), Some(ExternType::Memory(ty)) if ty == MemoryType::new(2, Some(2)))
        || !no_elements(&binary[8..])
    {
        return Err("abi");
    }
    let limits = StoreLimitsBuilder::new()
        .instances(1)
        .memories(1)
        .memory_size(131_072)
        .tables(1)
        .table_elements(1)
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(&engine, limits);
    store.limiter(|limits| limits);
    store.set_fuel(500_000).map_err(|_| "worker")?;
    let instance = Instance::new(&mut store, &module, &[]).map_err(|_| "module")?;
    let memory = instance.get_memory(&store, "memory").ok_or("abi")?;
    let step = instance
        .get_typed_func::<(i32, i32, i32, i32), i32>(&store, "zerus_step_v1")
        .map_err(|_| "abi")?;
    memory.write(&mut store, INPUT, input).map_err(|_| "abi")?;
    let args = (
        INPUT as i32,
        input.len() as i32,
        OUTPUT as i32,
        MAX_IO as i32,
    );
    let len = step.call(&mut store, args).map_err(|e| {
        if e.as_trap_code() == Some(TrapCode::OutOfFuel) {
            "fuel"
        } else {
            "trap"
        }
    })?;
    if !(1..=MAX_IO as i32).contains(&len) {
        return Err("output");
    }
    Ok(memory.data(&store)[OUTPUT..OUTPUT + len as usize].to_vec())
}

#[cfg(test)]
mod tests;
