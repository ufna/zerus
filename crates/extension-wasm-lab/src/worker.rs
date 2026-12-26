//! All binary validation, translation and execution happen in the child.
use crate::{Failure, Outcomes, Result, MAX_MODULE, READY};
use std::io::{self, Read, Write};
use std::process::ExitCode;
use wasmi::{
    CompilationMode, Config, EnforcedLimits, Engine, Instance, Module, Store, StoreLimitsBuilder,
    TrapCode,
};

const FUEL: u64 = 20_000;

fn execute(input: &mut impl Read, output: &mut impl Write) -> Result<()> {
    let mut length = [0; 2];
    input.read_exact(&mut length).map_err(|_| Failure::Input)?;
    let length = usize::from(u16::from_le_bytes(length));
    if !(8..=MAX_MODULE).contains(&length) {
        return Err(Failure::Input);
    }
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes).map_err(|_| Failure::Input)?;

    let mut config = Config::default();
    config
        .allow_start_fn(false)
        .floats(false)
        .wasm_tail_call(false)
        .wasm_multi_memory(false)
        .ignore_custom_sections(true)
        .enforced_limits(EnforcedLimits::strict())
        .compilation_mode(CompilationMode::Eager)
        .set_min_stack_height(1024)
        .set_max_stack_height(16 * 1024)
        .set_max_recursion_depth(32)
        .consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes).map_err(|_| Failure::Module)?;
    if module.imports().next().is_some() || module.exports().count() != 1 {
        return Err(Failure::Abi);
    }
    let limits = StoreLimitsBuilder::new()
        .instances(1)
        .memories(1)
        .memory_size(65_536)
        .tables(1)
        .table_elements(16)
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(&engine, limits);
    store.limiter(|limits| limits);
    store.set_fuel(FUEL).map_err(|_| Failure::Worker)?;
    let instance = Instance::new(&mut store, &module, &[]).map_err(|_| Failure::Module)?;
    let function = instance
        .get_typed_func::<(i32, i32), i32>(&store, "summarize_v1")
        .map_err(|_| Failure::Abi)?;

    // Nothing from the selection crossed the channel before this handshake.
    output
        .write_all(&[READY])
        .and_then(|_| output.flush())
        .map_err(|_| Failure::Worker)?;
    let mut frame = [0; 4];
    input.read_exact(&mut frame).map_err(|_| Failure::Input)?;
    let [a, b, c, d] = frame;
    let counts = Outcomes {
        finished: u16::from_le_bytes([a, b]),
        failed: u16::from_le_bytes([c, d]),
    }
    .checked()?;
    let args = (i32::from(counts.finished), i32::from(counts.failed));
    let result = function.call(&mut store, args).map_err(|e| {
        if e.as_trap_code() == Some(TrapCode::OutOfFuel) {
            Failure::Fuel
        } else {
            Failure::Trap
        }
    })?;
    counts.result(result)?;
    output
        .write_all(&result.to_le_bytes())
        .and_then(|_| output.flush())
        .map_err(|_| Failure::Worker)
}

// Neither interpreter diagnostics nor guest-controlled text cross the boundary.
const ERRORS: [Failure; 6] = [
    Failure::Input,
    Failure::Module,
    Failure::Abi,
    Failure::Fuel,
    Failure::Trap,
    Failure::Output,
];

pub fn failure(code: Option<i32>) -> Failure {
    code.and_then(|n| ERRORS.get(n.checked_sub(10)? as usize))
        .copied()
        .unwrap_or(Failure::Worker)
}

pub fn main() -> ExitCode {
    match execute(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let code = ERRORS
                .iter()
                .position(|v| *v == error)
                .map_or(1, |i| i as u8 + 10);
            ExitCode::from(code)
        }
    }
}
