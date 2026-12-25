//! Export one selected, saved preference profile. The native picker owns the path.
use super::Store;
use serde_json::Value;
use std::sync::Mutex;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

const MAX_BYTES: usize = 8192;
static EXPORT: Mutex<()> = Mutex::new(());

fn selected_profile(list: &str, requested: &str) -> Result<Vec<u8>, String> {
    let invalid = "Review the saved extension profile again.";
    if list.len() > 128 * 1024 || requested.len() > MAX_BYTES {
        return Err(invalid.into());
    }
    let saved: Value = serde_json::from_str(list).map_err(|_| invalid)?;
    let selection: Value = serde_json::from_str(requested).map_err(|_| invalid)?;
    let profiles = saved["profiles"].as_array().ok_or(invalid)?;
    if saved["schema"] != 1
        || profiles.len() > 12
        || selection["schema"] != 1
        || !selection["name"].is_string()
        || !profiles.contains(&selection)
    {
        return Err(invalid.into());
    }
    let mut bytes = serde_json::to_vec_pretty(&selection).map_err(|_| invalid)?;
    bytes.push(b'\n');
    if bytes.len() > MAX_BYTES {
        return Err(invalid.into());
    }
    Ok(bytes)
}

#[tauri::command]
pub async fn save_extension_profile_file(
    app: AppHandle,
    store: State<'_, Store>,
    profile: String,
) -> Result<bool, String> {
    let window = crate::main_window(&app);
    let list = store.0.text("client/extensionProfiles");
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = EXPORT.try_lock().map_err(|_| "Profile export is busy.")?;
        let bytes = selected_profile(&list, &profile)?;
        let mut dialog = app
            .dialog()
            .file()
            .set_file_name("zerus-extension-profile.json")
            .add_filter("JSON", &["json"]);
        if let Some(window) = &window {
            dialog = dialog.set_parent(window);
        }
        let Some(file) = dialog.blocking_save_file() else {
            return Ok(false);
        };
        let path = file.into_path().map_err(|e| e.to_string())?;
        zerus_client_core::fsx::write_private_atomic(&path, &bytes, true)
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_selected_saved_profile_can_be_exported() {
        let chosen = json!({"schema":1,"name":"Focus","extensions":{"session.plan":true}});
        let list = json!({"schema":1,"profiles":[chosen,{"name":"Private"}]}).to_string();
        let data = selected_profile(&list, &chosen.to_string()).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&data).unwrap(), chosen);
        let mut changed = chosen;
        changed["extensions"]["session.plan"] = json!(false);
        assert!(selected_profile(&list, &changed.to_string()).is_err());
        assert!(selected_profile(&list, "null").is_err());
        assert!(selected_profile(&list, &"a".repeat(MAX_BYTES + 1)).is_err());
        assert!(selected_profile("", "{}").is_err());
    }
}
