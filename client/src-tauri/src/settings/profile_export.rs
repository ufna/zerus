//! Export one saved preference profile, optionally with its exact packages.
//! The native picker owns the path and both exports share the same guard.
use super::{extension_packages::Packages, Store};
use std::sync::Mutex;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

static EXPORT: Mutex<()> = Mutex::new(());

#[tauri::command]
pub async fn save_extension_profile_file(
    app: AppHandle,
    store: State<'_, Store>,
    profile: String,
) -> Result<bool, String> {
    let settings = store.0.clone();
    save(app, "zerus-extension-profile.json", move || {
        settings
            .extension_profile_for_export(&profile)
            .ok_or("Review the saved extension profile again.")
    })
    .await
}

#[tauri::command]
pub async fn save_extension_kit_file(
    app: AppHandle,
    store: State<'_, Store>,
    packages: State<'_, Packages>,
    profile: String,
    revision: u64,
) -> Result<bool, String> {
    let settings = store.0.clone();
    let packages = packages.inner().clone();
    save(app, "zerus-extension-kit.json", move || {
        packages
            .kit_for_export(&settings, &profile, revision)
            .map_err(|_| "Review the saved extension profile and its packages again.")
    })
    .await
}

async fn save(
    app: AppHandle,
    filename: &'static str,
    prepare: impl Fn() -> Result<Vec<u8>, &'static str> + Send + 'static,
) -> Result<bool, String> {
    let window = crate::main_window(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = EXPORT.try_lock().map_err(|_| "Profile export is busy.")?;
        let bytes = prepare()?;
        let mut dialog = app
            .dialog()
            .file()
            .set_file_name(filename)
            .add_filter("JSON", &["json"]);
        if let Some(window) = &window {
            dialog = dialog.set_parent(window);
        }
        let Some(file) = dialog.blocking_save_file() else {
            return Ok(false);
        };
        let path = file.into_path().map_err(|e| e.to_string())?;
        // A picker can stay open while another window changes the selection.
        // Recheck with the original profile and package revision before saving.
        if prepare()? != bytes {
            return Err("The selected export changed. Review it again.".into());
        }
        zerus_client_core::fsx::write_private_atomic(&path, &bytes, true)
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use zerus_client_core::settings::Settings;
    use zerus_extension_contract::Preview;

    fn saved(temp: &tempfile::TempDir, values: Value) -> Settings {
        let path = temp.path().join("settings.json");
        std::fs::write(&path, json!({"version":1,"values":values}).to_string()).unwrap();
        Settings::open(path, None)
    }

    #[test]
    fn only_a_selected_saved_profile_can_be_exported() {
        let chosen = json!({"schema":1,"name":"Focus","extensions":{"session.plan":true}});
        let list = json!({"schema":1,"profiles":[chosen,{"name":"Private"}]}).to_string();
        let temp = tempfile::tempdir().unwrap();
        let settings = saved(&temp, json!({"client/extensionProfiles":list}));
        let data = settings
            .extension_profile_for_export(&chosen.to_string())
            .unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&data).unwrap(), chosen);
        let mut changed = chosen;
        changed["extensions"]["session.plan"] = json!(false);
        assert!(settings
            .extension_profile_for_export(&changed.to_string())
            .is_none());
        assert!(settings.extension_profile_for_export("null").is_none());
        assert!(settings
            .extension_profile_for_export(&"a".repeat(8193))
            .is_none());
        assert!(settings.extension_profile_for_export("{}").is_none());
    }

    #[test]
    fn studio_profile_exports_the_exact_native_pins_of_its_two_examples() {
        let text = include_str!("../../../src/extensions/examples/profiles/studio.json");
        let studio: Value = serde_json::from_str(text).unwrap();
        let pins = [
            include_str!("../../../src/extensions/examples/activity-groups.json"),
            include_str!("../../../src/extensions/examples/inspector.json"),
        ]
        .map(|source| {
            let preview = Preview::parse(source).unwrap();
            let manifest = json!(preview.manifest);
            json!({
                "id": manifest["id"], "version": manifest["version"],
                "digest": preview.digest, "permissions": manifest["permissions"]
            })
        });
        assert_eq!(studio["packages"], json!(pins));
        let list = json!({"schema": 2, "profiles": [studio]}).to_string();
        let temp = tempfile::tempdir().unwrap();
        let settings = saved(&temp, json!({"client/extensionProfilesWithPackages": list}));
        let bytes = settings.extension_profile_for_export(text).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), studio);
    }

    #[test]
    fn real_package_grants_export_as_references_without_manifests() {
        let fleet: Value = serde_json::from_str(include_str!(
            "../../../src/extensions/examples/fleet-review.json"
        ))
        .unwrap();
        let extra = fleet
            .to_string()
            .replace("studio.fleet-review", "studio.additional")
            .replace("overview.attention", "overview.active")
            .replace("overview.offline", "overview.all");
        let references: Vec<_> = [
            include_str!("../../../src/extensions/examples/fleet-review.json"),
            include_str!("../../../src/extensions/examples/background.json"),
            include_str!("../../../src/extensions/examples/inspector.json"),
            include_str!("../../../src/extensions/examples/activity.json"),
            include_str!("../../../src/extensions/examples/activity-groups.json"),
            extra.as_str(),
        ]
        .iter()
        .map(|text| {
            let checked = Preview::parse(text).unwrap();
            let manifest = json!(checked.manifest);
            json!({"id": manifest["id"], "version": manifest["version"],
                "digest":checked.digest, "permissions":manifest["permissions"]})
        })
        .collect();
        let selected = json!({"schema":2, "name":"Focus", "packages":references,
            "extensions":{}, "launchers":{}, "options":{}, "launcherOrder":null, "planOrder":[],
            "overview":{"order":[], "wide":{}, "hidden":{}}});
        let list = json!({"schema":2,"profiles":[selected]}).to_string();
        let temp = tempfile::tempdir().unwrap();
        let settings = saved(&temp, json!({"client/extensionProfilesWithPackages":list}));
        let bytes = settings
            .extension_profile_for_export(&selected.to_string())
            .unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), selected);
        assert_eq!(bytes.last(), Some(&b'\n'));
        let mut changed = selected;
        changed["packages"][0]["digest"] = json!("a".repeat(64));
        assert!(settings
            .extension_profile_for_export(&changed.to_string())
            .is_none());
    }
}
