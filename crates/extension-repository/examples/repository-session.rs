//! One isolated desktop repository operation per process for the lab.
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, Read};
use std::path::PathBuf;
use zerus_extension_contract::MAX_CATALOG_BYTES;
use zerus_extension_repository::{Client, Result};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Preview,
    Status,
    Remember { source: String, text: String },
    Recheck { source: String, saved: bool },
    Forget { source: String, edition: u32 },
}

fn perform(request: Request) -> Result<Value> {
    let home = PathBuf::from(std::env::args_os().nth(1).expect("fixture home"));
    let store = home.join("test-repository");
    Ok(match request {
        Request::Preview => json!(Client::refresh_local(&home, &store)?),
        Request::Status => json!(Client::status(&store)?),
        Request::Remember { source, text } => {
            json!(Client::remember(&home, &store, &source, &text)?)
        }
        Request::Recheck { source, saved } => {
            json!(Client::refresh_reviewed(&home, &store, &source, saved)?)
        }
        Request::Forget { source, edition } => {
            Client::forget(&store, &source, edition)?;
            Value::Null
        }
    })
}

fn main() {
    let mut buffer = vec![];
    io::stdin()
        .lock()
        .take((6 * MAX_CATALOG_BYTES + 512) as u64)
        .read_to_end(&mut buffer)
        .unwrap();
    let reply = perform(serde_json::from_slice(&buffer).expect("invalid request"));
    println!("{}", reply.unwrap_or_else(|error| json!({"error": error})));
}
