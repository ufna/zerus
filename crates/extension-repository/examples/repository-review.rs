//! Isolated rehearsal driver. Receives the test anchors through stdin.
use serde_json::json;
use std::io::{self, Read};
use std::path::PathBuf;
use zerus_extension_repository::{Client, MAX_CONNECTION};

fn main() {
    let cache = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("private fixture directory"),
    );
    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .take(MAX_CONNECTION as u64 + 1)
        .read_to_end(&mut bytes)
        .unwrap();
    let client = Client::from_config(&cache, &bytes).expect("invalid fixture");
    let result = match client.refresh() {
        Ok(_) => json!("verified"),
        Err(e) => json!(e),
    };
    println!(
        "{}",
        json!({"result":result,"lastAccepted":client.last_accepted().unwrap_or(None).unwrap_or(0)})
    );
}
