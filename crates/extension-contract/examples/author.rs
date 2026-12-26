//! Offline entry point for the same author commands as `hgs extension`.
#[path = "../src/tools/author.rs"]
mod author;

#[path = "../src/tools/input.rs"]
mod input;

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).take(4).collect();
    author::run(&args)
}
