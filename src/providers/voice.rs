//! Optional provider.voice 1.0. Legacy providers retain their speech path.
//! Only the conversation host may qualify a live transport for this slot.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[path = "codex_voice.rs"]
pub(crate) mod codex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Input {
    Transcript,
    Codex,
}

pub(crate) fn get(agent: &str) -> Option<Input> {
    super::adapter(agent)?.voice
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_registered_adapters_can_supply_voice() {
        assert_eq!(get("codex"), Some(Input::Codex));
        assert_eq!(get("claude"), Some(Input::Transcript));
        assert_eq!(get("opencode"), None);
        assert!(
            super::super::registered()
                .filter(|(_, slot)| *slot == "voice")
                .count()
                == 2
        );
    }
}
