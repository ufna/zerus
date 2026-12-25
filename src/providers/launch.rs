//! Native scalar arguments. Each host chooses which settings take precedence
//! and which agents may use them. The codec has no account or process access.

pub(crate) struct Options {
    pub(super) account_efforts: &'static [&'static str],
    pub(super) encode: fn(&str) -> [String; 2],
    pub(super) claims: fn(&str, Option<&str>) -> bool,
}

pub(crate) fn get(agent: &str) -> Option<&'static Options> {
    super::adapter(agent)?.launch.as_ref()
}

pub(crate) fn model(value: &str) -> [String; 2] {
    ["--model".into(), value.into()]
}

impl Options {
    pub(super) const fn flag(account_efforts: &'static [&'static str]) -> Self {
        Self {
            account_efforts,
            encode: |value| ["--effort".into(), value.into()],
            claims: |key, _| key == "--effort",
        }
    }

    pub(crate) fn valid_account_effort(&self, value: &str) -> bool {
        self.account_efforts.contains(&value)
    }

    pub(crate) fn effort(&self, value: &str) -> [String; 2] {
        (self.encode)(value)
    }

    pub(crate) fn owns_override(&self, key: &str, value: Option<&str>) -> bool {
        (self.claims)(key, value)
    }
}
