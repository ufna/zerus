#![forbid(unsafe_code)]
//! Isolated developer experiment. No Zerus library is linked here.

mod host;
mod worker;

use signal_hook::{
    consts::{SIGCHLD, SIGHUP, SIGINT, SIGTERM},
    flag,
};
use std::io::{self, Read};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const CAPABILITY: &str = "activity.tool-outcomes/1";
const MAX_MODULE: usize = 4096;
const READY: u8 = 1;
const CHILD: &str = "--aggregate-worker";
const EXAMPLE: &str = include_str!("../examples/batch-watch.wat");

type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Denied,
    Cancelled,
    Busy,
    Input,
    Module,
    Abi,
    Fuel,
    Trap,
    Output,
    Timeout,
    Worker,
}

#[derive(Clone, Copy)]
struct Outcomes {
    finished: u16,
    failed: u16,
}

impl Outcomes {
    fn checked(self) -> Result<Self> {
        if u32::from(self.finished) + u32::from(self.failed) > 256 {
            return Err(Failure::Input);
        }
        Ok(self)
    }

    fn encode(self) -> [u8; 4] {
        let [a, b] = self.finished.to_le_bytes();
        let [c, d] = self.failed.to_le_bytes();
        [a, b, c, d]
    }

    fn result(self, value: i32) -> Result<Option<u16>> {
        match (self.finished == 0 && self.failed == 0, value) {
            (true, -1) => Ok(None),
            (false, 0..=10_000) => Ok(Some(value as u16)),
            _ => Err(Failure::Output),
        }
    }
}

fn trial(mode: &str, permission: &str) -> Result<Option<u16>> {
    if permission != CAPABILITY {
        return Err(Failure::Denied);
    }
    let bytes = match mode {
        "--demo" | "--empty-demo" => wat::parse_str(EXAMPLE).map_err(|_| Failure::Module)?,
        "--stdin" => {
            let mut bytes = Vec::new();
            io::stdin()
                .take(MAX_MODULE as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| Failure::Input)?;
            bytes
        }
        _ => return Err(Failure::Input),
    };
    let grant = host::Grant::new(permission, &bytes)?;
    let cancel = Arc::new(AtomicBool::new(false));
    // This single-use CLI owns the only child. Replace an inherited SIG_IGN
    // or SA_NOCLDWAIT before spawn so the OS retains the exit status and PID
    // until our own wait. The handler itself never reaps anything.
    flag::register(SIGCHLD, Arc::new(AtomicBool::new(false))).map_err(|_| Failure::Worker)?;
    for signal in [SIGINT, SIGTERM] {
        flag::register(signal, cancel.clone()).map_err(|_| Failure::Worker)?;
    }
    flag::register(SIGHUP, grant.revocation()).map_err(|_| Failure::Worker)?;
    host::run(&bytes, &grant, &cancel, || {
        if mode == "--empty-demo" {
            Outcomes {
                finished: 0,
                failed: 0,
            }
        } else {
            Outcomes {
                finished: 17,
                failed: 3,
            }
        }
    })
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let flag = args.next();
    if first.as_deref() == Some(CHILD.as_ref()) && flag.is_none() {
        return worker::main();
    }
    let permission = args.next();
    let result = match (
        first.as_deref(),
        flag.as_deref(),
        permission.as_deref(),
        args.next(),
    ) {
        (Some(mode), Some(option), Some(name), None) if option == "--grant" => trial(
            mode.to_str().unwrap_or_default(),
            name.to_str().unwrap_or_default(),
        ),
        _ => Err(Failure::Denied),
    };
    match result {
        Ok(Some(value)) => {
            println!("{{\"basisPoints\":{value}}}");
            ExitCode::SUCCESS
        }
        Ok(None) => {
            println!("{{\"basisPoints\":null}}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("{failure:?}");
            ExitCode::FAILURE
        }
    }
}
