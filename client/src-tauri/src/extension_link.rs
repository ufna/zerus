//! OS activation accepts a bounded extension review or session visit.
//! Links can navigate only. They never reach a settings or input writer.
use crate::session_link::SessionLink;
use std::sync::Mutex;
use tauri::{Emitter, Manager};

const PREFIX: &str = "zerus://extension/install?id=";
const WASM: &str = "zerus://extension/wasm?id=";
const DIGEST: &str = "&digest=";
pub const LIMIT: usize = PREFIX.len() + zerus_extension_contract::MAX_ID_BYTES + DIGEST.len() + 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link(String);

impl Link {
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > LIMIT {
            return None;
        }
        if SessionLink::parse(raw).is_some() {
            return Some(Self(raw.to_owned()));
        }
        let (id, hash) = raw
            .strip_prefix(PREFIX)
            .or_else(|| raw.strip_prefix(WASM))?
            .split_once(DIGEST)?;
        if id.len() > zerus_extension_contract::MAX_ID_BYTES
            || !id.contains('.')
            || !id.split('.').all(|label| {
                (1..=40).contains(&label.len())
                    && label.as_bytes()[0].is_ascii_lowercase()
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
            || hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return None;
        }
        Some(Self(raw.to_owned()))
    }

    pub fn line(&self) -> Vec<u8> {
        format!("{}\n", self.0).into_bytes()
    }

    fn anchor(self) -> String {
        let (kind, rest) = self.0.strip_prefix(WASM).map_or_else(
            || ("install", &self.0[PREFIX.len()..]),
            |rest| ("wasm", rest),
        );
        format!("{kind}-{}", rest.replace(DIGEST, "@"))
    }
}

// One pending destination across cold start, WebView creation and a running
// window. A notification is only a wakeup, so racing reads consume it once.
pub struct Pending(pub Mutex<Option<Link>>);

impl Pending {
    fn take(&self) -> Option<String> {
        let mut pending = self.0.lock().ok()?;
        pending
            .take_if(|link| SessionLink::parse(&link.0).is_none())
            .map(Link::anchor)
    }

    fn session(&self) -> Option<String> {
        let mut pending = self.0.lock().ok()?;
        let token = SessionLink::parse(&pending.as_ref()?.0)?.to_owned();
        *pending = None;
        Some(token)
    }
}

#[tauri::command]
pub fn take_extension_review(state: tauri::State<'_, Pending>) -> Option<String> {
    state.take()
}

#[tauri::command]
pub fn take_session_link(state: tauri::State<'_, Pending>) -> Option<String> {
    state.session()
}

pub fn open(app: &tauri::AppHandle, link: Link) {
    let event = if SessionLink::parse(&link.0).is_some() {
        "session-link-requested"
    } else {
        "extension-review-requested"
    };
    if let Ok(mut pending) = app.state::<Pending>().0.lock() {
        *pending = Some(link);
    }
    let _ = crate::lifecycle::request_main(app);
    let _ = app.emit_to(crate::MAIN_WINDOW, event, ());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_visit_is_not_an_extension_review() {
        let token = concat!(
            "v1.",
            "11111111-2222-4333-8444-555555555555",
            ".427bef25a56bf7bcfc7a6fd051f512cb",
            ".42.acba25512100f80b",
        );
        let uri = format!("zerus://open/{token}");
        let link = Link::parse(&uri).unwrap();
        assert!(
            matches!(crate::cli::parse(&["--sessions".into(), uri.clone()]), Ok(crate::cli::Command::Run(opts))
            if opts.sessions && opts.extension_review.as_ref() == Some(&link))
        );
        assert!(crate::cli::parse(&["--sessions".into(), uri, "--new".into()]).is_err());
        let pending = Pending(Mutex::new(Some(link)));
        assert_eq!(pending.take(), None);
        assert_eq!(pending.session().as_deref(), Some(token));
        assert_eq!(pending.session(), None);
    }
    #[test]
    fn exact_link_survives_startup_and_forwarding_once() {
        let hash = "b3".repeat(32);
        let url = format!("{PREFIX}kiln.batch-watch{DIGEST}{hash}");
        let link = Link::parse(&url).unwrap();
        let pending = Pending(Mutex::new(Some(link.clone())));
        assert_eq!(
            pending.take(),
            Some(format!("install-kiln.batch-watch@{hash}"))
        );
        assert_eq!(pending.take(), None);
        let args = ["--sessions".to_owned(), url.clone()];
        assert!(
            matches!(crate::cli::parse(&args), Ok(crate::cli::Command::Run(opts))
            if opts.sessions && opts.extension_review.as_ref() == Some(&link))
        );
        assert!(crate::cli::parse(&[args[0].clone(), url, "--version".into()]).is_err());
    }
    #[test]
    fn metric_activation_cannot_carry_install_or_run_directives() {
        let hash = "c".repeat(64);
        let url = format!("{WASM}ember.phase-progress{DIGEST}{hash}");
        let link = Link::parse(&url).unwrap();
        assert!(
            matches!(crate::cli::parse(&["--extension-url".into(),url.clone()]), Ok(crate::cli::Command::Run(opts))
            if opts.sessions && opts.extension_review.as_ref() == Some(&link))
        );
        assert_eq!(link.anchor(), format!("wasm-ember.phase-progress@{hash}"));
        for suffix in ["&enable=1", "&run=1", "&file=x", "&id=x.y", "#fragment"] {
            assert!(Link::parse(&format!("{url}{suffix}")).is_none());
        }
    }
    #[test]
    fn rejects_authority_confusion_and_extras() {
        let hash = "ab".repeat(32);
        for id in [
            "",
            "single",
            "a..b",
            "a.b-",
            "a./b",
            "a.%2eb",
            "a.B",
            "a.b?url=evil",
            "a.b\n",
            &"ab.".repeat(80),
        ] {
            assert!(Link::parse(&format!("{PREFIX}{id}{DIGEST}{hash}")).is_none());
        }
        let url = format!("{PREFIX}a.b{DIGEST}{hash}");
        for invalid in [
            url.replace("extension/", "extension@other/"),
            url.replace("install", "enable"),
            url.replace("zerus:", "https:"),
            url.replace(&hash, &hash.to_uppercase()),
            url[..url.len() - 1].to_owned(),
            format!("{url}#f"),
            format!("{url}&enable=1"),
            format!("{url}{DIGEST}{hash}"),
            format!("{url}\n"),
        ] {
            assert!(Link::parse(&invalid).is_none());
        }
    }
}
