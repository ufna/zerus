//! A Codex fork can choose its cwd from the latest thread settings even
//! when the launch directory and the session header agree. Rebase only the
//! imported workspace metadata. Historical messages, tool outputs, policy
//! and trust settings are never searched or substituted.
use super::*;

fn relocate(row: &mut Value, path: &str) -> bool {
    let settings = match string(row, "type") {
        "session_meta" | "turn_context" => &mut row["payload"],
        "event_msg" if row["payload"]["type"] == "thread_settings_applied" => {
            &mut row["payload"]["thread_settings"]
        }
        _ => return false,
    };
    if settings["cwd"].as_str().is_none() {
        return false;
    }
    settings["cwd"] = json!(path);
    if settings["runtime_workspace_roots"].is_array() {
        settings["runtime_workspace_roots"] = json!([path]);
    }
    true
}

pub(super) fn relocate_copy(file: &Path, path: &str, parent: &str) -> Result<PathBuf> {
    let outdir = file.parent().ok_or("Missing staging folder")?.join("codex");
    std::fs::create_dir(&outdir).map_err(msg)?;
    let dest = outdir.join(file.file_name().ok_or("Missing history filename")?);
    let mut input = io::BufReader::new(File::open(file).map_err(msg)?);
    let mut out = io::BufWriter::new(File::create_new(&dest).map_err(msg)?);
    let mut buf = Vec::new();
    let mut written = 0u64;
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        buf.clear();
        // Keep even image-heavy conversations bounded to a single record.
        const RECORD: u64 = 32 << 20;
        let size = input
            .by_ref()
            .take(RECORD + 1)
            .read_until(b'\n', &mut buf)
            .map_err(msg)?;
        if size == 0 {
            break;
        }
        if size as u64 > RECORD || Instant::now() >= until {
            return Err(
                "Preparing the Codex history exceeded the time or record size limit".into(),
            );
        }
        if !buf.iter().all(u8::is_ascii_whitespace) {
            let mut row: Value =
                serde_json::from_slice(&buf).map_err(|_| "Invalid Codex history entry")?;
            if row["type"] == "session_meta" && row["payload"]["id"] != parent {
                return Err("Codex history belongs to a different conversation".into());
            }
            if relocate(&mut row, path) {
                buf.clear();
                serde_json::to_writer(&mut buf, &row).map_err(msg)?;
                buf.push(b'\n');
            }
        }
        written += buf.len() as u64;
        if written > HISTORY {
            return Err("The imported Codex history exceeds 256 MiB".into());
        }
        out.write_all(&buf).map_err(msg)?;
    }
    out.flush().map_err(msg)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_native_workspace_fields_move() {
        let mut row = json!({"type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":{
            "cwd":"/old","runtime_workspace_roots":["/old"],"approval_policy":"on-request","sandbox_policy":{"type":"read-only"}}}});
        assert!(relocate(&mut row, "/new"));
        let settings = &row["payload"]["thread_settings"];
        assert_eq!(settings["cwd"], "/new");
        assert_eq!(settings["runtime_workspace_roots"], json!(["/new"]));
        assert_eq!(settings["approval_policy"], "on-request");
        assert_eq!(settings["sandbox_policy"]["type"], "read-only");
        let mut tool = json!({"type":"event_msg","payload":{"type":"exec_command_end","cwd":"/old","output":"/old"}});
        assert!(!relocate(&mut tool, "/new"));
        assert_eq!(tool["payload"]["cwd"], "/old");
    }
}
