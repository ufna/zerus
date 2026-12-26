//! One isolated desktop repository operation per process for the lab.
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, Read};
use std::path::PathBuf;
use zerus_extension_contract::MAX_CATALOG_BYTES;
use zerus_extension_repository::{Client, Result, Saved};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Preview,
    Status,
    Remember {
        source: String,
        text: String,
    },
    Recheck {
        source: String,
        saved: bool,
    },
    Forget {
        current: Saved,
    },
    Candidate {
        current: Saved,
        replacement: String,
    },
    Recover {
        current: Saved,
        replacement: String,
        edition: u32,
        digest: String,
    },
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
        Request::Candidate {
            current,
            replacement,
        } => json!(Client::recovery_preview(
            &home,
            &store,
            &current,
            &replacement
        )?),
        Request::Recover {
            current,
            replacement,
            edition,
            digest,
        } => json!(Client::recover(
            &home,
            &store,
            &current,
            &replacement,
            edition,
            &digest
        )?),
        Request::Forget { current } => {
            Client::forget(&store, &current)?;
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
