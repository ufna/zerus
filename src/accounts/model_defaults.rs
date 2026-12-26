//! Per-account launch choices. Native configuration and running sessions stay owned by the agent.
use super::*;
use crate::providers::{defaults, launch, safe_scalar};
use std::io::Read;
use zerus_client_core::agent_options::{self, AgentOptions};
use serde_json::value::RawValue;

/// Read entries leniently and keep each untouched JSON value verbatim. A
/// future shape for the whole field is also retained, but cannot be edited.
#[derive(Default)]
pub(super) struct Stored {
    entries: BTreeMap<String, Box<RawValue>>,
    opaque: Option<Box<RawValue>>,
}
impl Stored {
    pub(super) fn is_empty(&self) -> bool {
        self.opaque.is_none() && self.entries.is_empty()
    }
    fn editable(&mut self) -> Result<&mut BTreeMap<String, Box<RawValue>>> {
        if self.opaque.is_some() {
            return Err(Error::new(1, "This build cannot edit the saved model defaults format."));
        }
        Ok(&mut self.entries)
    }
}
impl Serialize for Stored {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match &self.opaque {
            Some(raw) => raw.serialize(serializer),
            None => self.entries.serialize(serializer),
        }
    }
}
impl<'de> Deserialize<'de> for Stored {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let raw = Box::<RawValue>::deserialize(deserializer)?;
        Ok(match serde_json::from_str(raw.get()) {
            Ok(entries) => Self { entries, opaque: None },
            Err(_) => Self { entries: BTreeMap::new(), opaque: Some(raw) },
        })
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Defaults {
    #[serde(default)]
    model: String,
    #[serde(default)]
    effort: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    speed: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    native_arguments: Vec<String>,
}
fn supported(provider: &str) -> bool {
    ["codex", "claude", "kimi", "dsh", "agy", "cursor"].contains(&provider)
}
/// DeepSeek's native reasoning efforts. Saving narrows them to the chosen
/// model's catalog entry; an unknown stored value fails closed.
const DSH_EFFORTS: [&str; 4] = ["off", "low", "high", "max"];
fn valid_effort(provider: &str, effort: &str) -> bool {
    effort.is_empty()
        || match provider {
            "dsh" => DSH_EFFORTS.contains(&effort),
            _ => launch::get(provider).is_some_and(|options| options.valid_account_effort(effort)),
        }
}
/// DeepSeek selects a native route as `provider/model`, with exactly one slash.
fn valid_model(provider: &str, model: &str) -> bool {
    safe_scalar(model)
        && (provider != "dsh"
            || model.split_once('/').is_some_and(|(route, id)| {
                !route.is_empty() && !id.is_empty() && !id.contains('/')
            }))
}
fn provider_for<'a>(catalog: &'a Catalog, id: &'a str) -> Option<&'a str> {
    if id == crate::cursor::GROK { return Some("cursor"); }
    if native_id(id) {
        id.strip_prefix("native-")
    } else {
        catalog.profiles.get(id).map(|p| p.provider.as_str())
    }
}
fn validate(provider: &str, value: &Defaults) -> Result<()> {
    if !supported(provider)
        || (!valid_model(provider, &value.model)
            && !(value.model.is_empty() && value.effort.is_empty() && value.speed.is_empty()
                && !value.native_arguments.is_empty()))
        || (!value.speed.is_empty() && (provider != "codex" || !agent_options::speed(&value.speed)))
        || !agent_options::valid_switches(provider, &value.native_arguments)
        || !valid_effort(provider, &value.effort)
    {
        return Err(Error::new(1, "Invalid account model defaults."));
    }
    Ok(())
}
struct Choice {
    defaults: Defaults,
    status: &'static str,
    reason: Option<&'static str>,
}
fn saved(catalog: &Catalog, id: &str) -> Choice {
    let inherited = || Choice { defaults: Defaults::default(), status: "inherited", reason: None };
    let ignored = |reason| Choice { defaults: Defaults::default(), status: "ignored", reason: Some(reason) };
    if catalog.model_defaults.opaque.is_some() {
        return ignored("This build does not support the saved model defaults format; it was kept unchanged.");
    }
    let Some(raw) = catalog.model_defaults.entries.get(id) else { return inherited(); };
    let provider = provider_for(catalog, id).unwrap_or("");
    if !supported(provider) {
        return ignored("This build does not support model defaults for this agent; the entry was kept unchanged.");
    }
    let Ok(defaults) = serde_json::from_str::<Defaults>(raw.get()) else {
        return ignored("This build does not support the saved model defaults fields; the entry was kept unchanged.");
    };
    if validate(provider, &defaults).is_err() {
        return ignored("This build cannot validate the saved model or effort; the entry was kept unchanged.");
    }
    Choice { defaults, status: "saved", reason: None }
}
fn project(row: &mut Value, catalog: &Catalog, id: &str, key: &str) {
    let choice = saved(catalog, id);
    row[key] = json!(choice.defaults);
    row["model_defaults_status"] = json!(choice.status);
    if let Some(reason) = choice.reason { row["model_defaults_reason"] = json!(reason); }
}
pub(super) fn describe(row: &mut Value, catalog: &Catalog) {
    let id = row["id"].as_str().unwrap_or("").to_owned();
    let provider = row["provider"].as_str().unwrap_or("");
    row["model_defaults_supported"] = json!(supported(provider));
    project(row, catalog, &id, "model_defaults");
}
fn native(provider: &str, home: &Path) -> Defaults {
    let Some(reader) = defaults::get(provider) else {
        return Defaults::default();
    };
    let mut text = String::new();
    if fs::File::open(home.join(reader.file))
        .and_then(|f| f.take(1024 * 1024 + 1).read_to_string(&mut text))
        .is_err()
        || text.len() > 1024 * 1024
    {
        return Defaults::default();
    }
    let native = (reader.decode)(&text);
    Defaults {
        model: native.model,
        effort: native.effort,
        ..Default::default()
    }
}
pub(super) fn inspect(config: &Config, id: &str) -> Result<Value> {
    let bytes = read(config)?;
    let catalog = decode(&bytes)?;
    let (profile, home, _) = lookup(config, id)?;
    if !supported(&profile.provider) {
        return Err(Error::new(
            1,
            "This agent manages model defaults in its native settings.",
        ));
    }
    let mut result = if profile.provider == "cursor" {
        crate::state::cursor_account_models(&config.state, id)
    } else if profile.provider == "agy" {
        super::agy_catalog::models(config)
    } else {
        models(&profile.provider, &home)
    };
    // DeepSeek reports its native default (agent-default-model) with its catalog.
    let provider_defaults = if profile.provider == "cursor" {
        json!(Defaults::default())
    } else if profile.provider == "dsh" {
        result["provider_defaults"].take()
    } else {
        json!(native(&profile.provider, &home))
    };
    result["account_id"] = json!(id);
    result["provider"] = json!(profile.provider);
    result["revision"] = json!(revision(&bytes));
    project(&mut result, &catalog, id, "defaults");
    result["provider_defaults"] = provider_defaults;
    let switches = agent_options::switches(&profile.provider);
    if !switches.is_empty() { result["native_argument_options"] = json!(switches); }
    result["effort_supported"] = json!(effort_supported(&profile.provider));
    Ok(result)
}
pub(super) fn set(config: &Config, args: &[String], dry: bool) -> Result<Value> {
    let id = args.get(1).map(String::as_str).unwrap_or("");
    let model = arg(args, "--model").ok_or_else(|| {
        Error::new(
            1,
            "Choose --model MODEL, or an empty value to inherit provider settings.",
        )
    })?;
    let effort = arg(args, "--effort").unwrap_or("");
    let _lock = locked(config)?;
    let bytes = read(config)?;
    check_revision(&bytes, args)?;
    let mut catalog = decode(&bytes)?;
    let (profile, home, native_account) = lookup(config, id)?;
    if !supported(&profile.provider) || catalog.hidden_profiles.contains(id) {
        return Err(Error::new(
            1,
            "Choose an available account with model defaults.",
        ));
    }
    let speed = arg(args, "--speed").unwrap_or("");
    let native_arguments: Vec<String> = serde_json::from_str(arg(args, "--native-arguments").unwrap_or("[]"))
        .map_err(|_| Error::new(1, "Expected a JSON array of native switches."))?;
    let defaults = Defaults { model: model.into(), effort: effort.into(), speed: speed.into(), native_arguments };
    if model.is_empty() {
        if !speed.is_empty() {
            return Err(Error::new(1, "Choose a model before setting speed."));
        }
        if !effort.is_empty() {
            return Err(Error::new(1, "Choose a model before setting effort."));
        }
        if defaults.native_arguments.is_empty() {
            catalog.model_defaults.editable()?.remove(id);
        } else {
            validate(&profile.provider, &defaults)?;
            let raw = serde_json::value::to_raw_value(&defaults).map_err(|e| Error::new(1, e.to_string()))?;
            catalog.model_defaults.editable()?.insert(id.into(), raw);
        }
    } else {
        validate(&profile.provider, &defaults)?;
        // Reject an uneditable catalog before starting an on-demand native refresh.
        let entries = catalog.model_defaults.editable()?;
        let mut models = if profile.provider == "cursor" {
            crate::state::cursor_account_models(&config.state, id)
        } else if profile.provider == "agy" {
            super::agy_catalog::models(config)
        } else {
            models(&profile.provider, &home)
        };
        if profile.provider == "codex" && !has_model(&models, model)
            && super::CodexProvider::load(&home).is_none()
        {
            models = codex_catalog::refresh_missing(config, id, &profile, &home, native_account, model, dry)?;
        }
        let selected=selected_model(&models, model)
            .ok_or_else(||Error::new(1,if profile.provider=="dsh" {
                "The model is unavailable in the running DeepSeek host's catalog. Start or resume a DeepSeek session and refresh."
            } else if profile.provider == "claude" && models["catalog_unavailable"] == true {
                "The Claude model list is unavailable. Open Terminal, run /model in Claude, then refresh."
            } else {
                "The model is unavailable in this account's native catalog. Open the agent once and refresh."
            }))?;
        check_speed(selected, speed)?;
        if !effort.is_empty()
            && (!effort_supported(&profile.provider)
                || !selected["effort_options"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|v| v == effort)))
        {
            return Err(Error::new(
                1,
                "Effort is unavailable for the selected model.",
            ));
        }
        let raw = serde_json::value::to_raw_value(&defaults).map_err(|e| Error::new(1, e.to_string()))?;
        entries.insert(id.into(), raw);
    }
    if !dry {
        save(config, &catalog)?;
    }
    list(config)
}
fn check_speed(selected: &Value, speed: &str) -> Result<()> {
    if !speed.is_empty() && !selected["speed_options"].as_array()
        .is_some_and(|options| options.iter().any(|s| s == speed))
    {
        return Err(Error::new(1, "Speed is unavailable for the selected model."));
    }
    Ok(())
}
fn effort_supported(provider: &str) -> bool {
    provider == "dsh" || launch::get(provider).is_some()
}
/// The account's model catalog. DeepSeek's comes from the resident host's
/// read-only catalog method; reading Accounts never starts a host.
pub(super) fn models(provider: &str, home: &Path) -> Value {
    if provider == "dsh" {
        crate::state::dsh_account_models(home)
    } else {
        crate::state::account_models(provider, home)
    }
}
pub(super) fn has_model(catalog: &Value, model: &str) -> bool {
    selected_model(catalog, model).is_some()
}
fn selected_model<'a>(catalog: &'a Value, model: &str) -> Option<&'a Value> {
    catalog["models"].as_array()?.iter().find(|entry| entry["id"] == model)
}
/// The saved DeepSeek launch selection as (provider/model, effort). The launch
/// applies it to a new session through the host's scoped settings method.
pub(super) fn launch_selection(config: &Config, provider: &str) -> Result<Option<(String, String)>> {
    if provider != "dsh" {
        return Ok(None);
    }
    let catalog = decode(&read(config)?)?;
    let choice = saved(&catalog, "native-dsh");
    Ok((choice.status == "saved").then_some((choice.defaults.model, choice.defaults.effort)))
}
pub(super) fn apply(
    config: &Config,
    account: &str,
    provider: &str,
    argv: &mut Vec<String>,
    launch: Option<&AgentOptions>,
) -> Result<()> {
    let id = if account.is_empty() {
        format!("native-{provider}")
    } else {
        account.into()
    };
    let catalog = decode(&read(config)?)?;
    let mut choice = saved(&catalog, &id);
    if let Some(options) = launch {
        if !options.valid(provider) {
            return Err(Error::new(1, "Unsupported agent launch options."));
        }
        if let Some(args) = &options.native_arguments {
            choice.defaults.native_arguments.clone_from(args);
        }
        if !options.model.is_empty() {
            choice.defaults.model.clone_from(&options.model);
            choice.defaults.effort.clone_from(&options.effort);
            choice.defaults.speed.clone_from(&options.speed);
        }
    }
    if choice.status != "saved" && launch.is_none() {
        return Ok(());
    }
    if provider_for(&catalog, &id) != Some(provider) {
        return Err(Error::new(1, "The account belongs to another provider."));
    }
    if launch.is_some_and(|v| !v.model.is_empty()) || !choice.defaults.speed.is_empty() {
        let (_, home, _) = lookup(config, &id)?;
        let models = models(provider, &home);
        let selected = selected_model(&models, &choice.defaults.model)
            .ok_or_else(|| Error::new(1, "Refresh the account and choose an available model."))?;
        check_speed(selected, &choice.defaults.speed)?;
        if !choice.defaults.effort.is_empty() && !selected["effort_options"].as_array()
            .is_some_and(|levels| levels.iter().any(|v| v == &choice.defaults.effort)) {
            return Err(Error::new(1, "Effort is unavailable for the selected model."));
        }
    }
    if provider == "agy" {
        let agy_models = super::agy_catalog::models(config);
        let resolved = super::agy_catalog::resolve_cli_model(
            &choice.defaults.model,
            &choice.defaults.effort,
            Some(&agy_models),
        );
        let resolved_defaults = Defaults {
            model: resolved,
            effort: choice.defaults.effort,
            ..Default::default()
        };
        apply_argv(provider, &resolved_defaults, argv);
        return Ok(());
    }
    apply_argv(provider, &choice.defaults, argv);
    Ok(())
}
fn apply_argv(provider: &str, defaults: &Defaults, argv: &mut Vec<String>) {
    let at = argv.iter().position(|v| v == "--").unwrap_or(argv.len());
    if at == 0 {
        return;
    }
    let args = &argv[1..at];
    let config_value = |i: usize, value: &str| -> Option<String> {
        let raw = if value == "-c" || value == "--config" {
            args.get(i + 1).map(String::as_str)
        } else if let Some(v) = value.strip_prefix("--config=") {
            Some(v)
        } else {
            value.strip_prefix("-c").filter(|v| !v.is_empty())
        };
        raw.and_then(|v| v.split_once('='))
            .map(|(key, _)| key.trim().to_owned())
    };
    let explicit_model = args.iter().any(|v| {
        ["--model", "-m", "--profile", "-P"].contains(&v.split('=').next().unwrap_or(""))
            || (v.starts_with("-m") && v.len() > 2)
            || (v.starts_with("-P") && v.len() > 2)
    }) || args
        .iter()
        .enumerate()
        .any(|(i, v)| config_value(i, v).as_deref() == Some("model"));
    let switches: Vec<_> = defaults.native_arguments.iter().filter(|v| !args.contains(v)).cloned().collect();
    if explicit_model || defaults.model.is_empty() {
        argv.splice(at..at, switches);
        return;
    }
    let explicit_speed = args.iter().enumerate()
        .any(|(i, v)| config_value(i, v).as_deref() == Some("service_tier"));
    let explicit_effort = args.iter().enumerate().any(|(i, v)| {
        v.split('=').next() == Some("--effort")
            || config_value(i, v).as_deref() == Some("model_reasoning_effort")
    });
    let mut values = Vec::from(launch::model(&defaults.model));
    if let Some(options) =
        launch::get(provider).filter(|_| !defaults.effort.is_empty() && !explicit_effort)
    {
        values.extend(options.effort(&defaults.effort));
    }
    if !defaults.speed.is_empty() && !explicit_speed {
        values.extend(["-c".into(), format!("service_tier=\"{}\"", defaults.speed)]);
    }
    values.extend(switches);
    argv.splice(at..at, values);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_defaults_select_the_exact_file_and_profile_before_validation() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("config.toml");
        let settings = home.path().join("settings.json");
        fs::write(&config, r#"
model = "root"
model_reasoning_effort = "high"
default_model = "kimi-root"
default_reasoning_effort = "low"
profile = "chosen"
[profiles.other]
model = "other"
[profiles.chosen]
model = "chosen-model"
model_reasoning_effort = true
default_model = "ignored"
"#).unwrap();
        fs::write(&settings, r#"{"model":"json-model","effortLevel":"max","env":{"model":"ignored"}}"#).unwrap();
        let read = |provider| {
            let value = native(provider, home.path());
            (value.model, value.effort)
        };
        assert_eq!(read("codex"), ("chosen-model".into(), "high".into()));
        assert_eq!(read("kimi"), ("kimi-root".into(), "low".into()));
        for provider in ["claude", "agy"] {
            assert_eq!(read(provider), ("json-model".into(), "max".into()));
        }
        assert_eq!(read("unknown"), Default::default());
        fs::write(config, "model='root'\nprofile='p'\n[profiles.p]\nmodel='--unsafe'\nmodel_reasoning_effort='high'").unwrap();
        assert_eq!(read("codex"), (String::new(), "high".into()));
        fs::write(&settings, format!(r#"{{"model":"oversize"}}{}"#, " ".repeat(1024 * 1024))).unwrap();
        assert_eq!(read("claude"), Default::default());
        fs::write(settings, "{").unwrap();
        assert_eq!(read("claude"), Default::default());
    }

    #[test]
    fn persistent_is_a_codex_only_default() {
        assert!(valid_effort("codex", "persistent"));
        assert!(!valid_effort("claude", "persistent"));
        assert!(!valid_effort("kimi", "persistent"));
    }
    #[test]
    fn deepseek_defaults_are_one_native_route_and_a_native_effort() {
        let accepted = |id: &str, model: &str, effort: &str| {
            let defaults = Defaults { model: model.into(), effort: effort.into(), ..Default::default() };
            let bytes = serde_json::to_vec(&json!({"model_defaults":{(id):&defaults}})).unwrap();
            let catalog = decode(&bytes).unwrap();
            let allowed = validate(provider_for(&catalog, id).unwrap_or(""), &defaults).is_ok();
            let choice = saved(&catalog, id);
            assert_eq!(choice.status, if allowed { "saved" } else { "ignored" });
            if allowed {
                assert_eq!((choice.defaults.model.as_str(), choice.defaults.effort.as_str()), (model, effort));
            }
            allowed
        };
        let route = "deepseek-official/deepseek-flash";
        assert!(accepted("native-dsh", route, ""));
        for effort in DSH_EFFORTS {
            assert!(accepted("native-dsh", route, effort));
        }
        for model in ["deepseek-flash", "/deepseek-flash", "deepseek-official/", "a/b/c", "-a/b", ""] {
            assert!(!accepted("native-dsh", model, "max"), "{model}");
        }
        for effort in ["medium", "xhigh", "ultra", "none", "MAX", " max"] {
            assert!(!accepted("native-dsh", route, effort), "{effort}");
        }
        // Other providers keep their own effort vocabularies.
        assert!(accepted("native-codex", "fixture-model", "high"));
        assert!(!accepted("native-codex", "fixture-model", "off"));
        assert!(!accepted("native-kimi", "fixture-model", "high"));
        assert!(!accepted("native-opencode", route, ""));
        assert!(effort_supported("dsh") && supported("dsh"));
    }
    #[test]
    fn reads_ignore_unusable_entries_and_round_trip_their_original_json() {
        let future = r#"{ "route": ["future", 1.00, 1e+02], "effort": {"level":"new"} }"#;
        let newer = r#"{ "model": "fixture-model", "effort": "future-effort" }"#;
        let raw = format!(r#"{{"model_defaults":{{"native-future":{future},"native-kimi":{newer},
            "native-codex":{{"model":"fixture-code","effort":"high"}},
            "native-claude":{{"model":"fixture-claude","effort":"max"}}}}}}"#);
        let catalog = decode(raw.as_bytes()).unwrap();
        for id in ["native-future", "native-kimi"] {
            let choice = saved(&catalog, id);
            assert_eq!(choice.status, "ignored");
            assert!(choice.reason.is_some());
            assert!(choice.defaults.model.is_empty());
        }
        for (id, provider, model) in [("native-codex", "codex", "fixture-code"), ("native-claude", "claude", "fixture-claude")] {
            let choice = saved(&catalog, id);
            assert_eq!(choice.status, "saved");
            let mut argv = vec![provider.into()];
            apply_argv(provider, &choice.defaults, &mut argv);
            assert!(argv.contains(&model.to_owned()));
        }
        let output = serde_json::to_string_pretty(&catalog).unwrap();
        assert!(output.contains(future));
        assert!(output.contains(newer));
    }

    #[test]
    fn every_entry_shape_is_lenient_on_read_but_known_writes_are_strict() {
        for value in [r#"{"model":"fixture","extra":true}"#, r#"{"model":42}"#,
            r#"{"model":"fixture","effort":"future"}"#, r#"{"model":"-unsafe"}"#,
            r#"{"model":"fixture","effort":null}"#, "null", "[]", "false", "42", r#""future-format""#] {
            let raw = format!(r#"{{"model_defaults":{{"native-codex":{value}}}}}"#);
            let catalog = decode(raw.as_bytes()).unwrap();
            assert_eq!(saved(&catalog, "native-codex").status, "ignored", "{value}");
            assert!(serde_json::to_string(&catalog).unwrap().contains(value));
        }
        for value in ["null", "[]", "42", r#""future-format""#] {
            let raw = format!(r#"{{"model_defaults":{value}}}"#);
            let mut catalog = decode(raw.as_bytes()).unwrap();
            assert_eq!(saved(&catalog, "native-codex").status, "ignored");
            assert!(catalog.model_defaults.editable().is_err());
            assert!(serde_json::to_string(&catalog).unwrap().contains(value));
        }
        for (provider, model, effort) in [("codex", "-unsafe", ""), ("codex", "fixture", "future"),
            ("kimi", "fixture", "high"), ("unknown", "fixture", ""), ("claude", "", "")] {
            assert!(validate(provider, &Defaults { model: model.into(), effort: effort.into(), ..Default::default() }).is_err());
        }
        assert!(decode(br#"{"model_defaults":{"native-codex":broken}}"#).is_err());
    }

    #[test]
    fn native_choices_and_prompt_text_keep_their_meaning() {
        let defaults = Defaults {
            model: "fixture-model".into(),
            effort: "high".into(),
            ..Default::default()
        };
        for provider in ["codex", "claude"] {
            let mut argv = vec![
                provider.into(),
                "--".into(),
                "--model".into(),
                "prompt-only".into(),
            ];
            apply_argv(provider, &defaults, &mut argv);
            assert_eq!(&argv[1..3], ["--model", "fixture-model"]);
            assert_eq!(&argv[argv.len() - 3..], ["--", "--model", "prompt-only"]);
            let expected = if provider == "codex" {
                ["-c", r#"model_reasoning_effort="high""#]
            } else {
                ["--effort", "high"]
            };
            assert_eq!(&argv[3..5], expected);
            for flag in ["--effort=low", "-cmodel_reasoning_effort=low", "--config=model_reasoning_effort=low"] {
                let mut argv = vec![provider.into(), flag.into()];
                apply_argv(provider, &defaults, &mut argv);
                assert_eq!(argv, [provider, flag, "--model", "fixture-model"]);
            }
            for explicit in [
                vec!["--model", "explicit"],
                vec!["-m=explicit"],
                vec!["-c", "model = 'explicit'"],
                vec!["--profile", "explicit"],
            ] {
                let mut argv = vec![provider.into()];
                argv.extend(explicit.iter().map(|v| v.to_string()));
                let before = argv.clone();
                apply_argv(provider, &defaults, &mut argv);
                assert_eq!(argv, before);
            }
        }
        let mut argv = vec![
            "codex".into(),
            "-c".into(),
            "model_reasoning_effort=low".into(),
        ];
        apply_argv("codex", &defaults, &mut argv);
        assert!(argv.contains(&"fixture-model".into()));
        assert_eq!(
            argv.iter()
                .filter(|v| v.contains("model_reasoning_effort"))
                .count(),
            1
        );
    }
}
