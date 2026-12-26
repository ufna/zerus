#[path = "../src/tools/catalog.rs"]
mod catalog;

#[path = "../src/tools/input.rs"]
mod input;

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .take(catalog::MAX_ARGS + 1)
        .collect();
    catalog::dispatch(&args)
}
