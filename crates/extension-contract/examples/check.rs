#[path = "../src/tools/check.rs"]
mod check;

#[path = "../src/tools/input.rs"]
mod input;

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).take(4).collect();
    check::dispatch(&args)
}
