//! Compact, inert navigation address. The site receives only /?open. A
//! reference grants no access and never supplies a host, name or command.
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const PREFIX: &str = "zerus://open/";
pub const LIMIT: usize = 128;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionLink(String);

fn fingerprint(parts: &[&str], length: usize) -> String {
    format!("{:x}", Sha256::digest(parts.join("\0")))[..length].to_owned()
}

fn uuid(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|id| !id.is_nil() && id.to_string() == s)
}

impl SessionLink {
    pub fn new(
        machine: &str,
        session: &str,
        conversation: &str,
        position: Option<(&str, i64)>,
    ) -> Option<Self> {
        if !uuid(machine)
            || !uuid(session)
            || conversation.is_empty()
            || conversation.contains('\0')
        {
            return None;
        }
        let mut token = format!(
            "v1.{session}.{}",
            fingerprint(&[machine, session, conversation], 32)
        );
        if let Some((run, seq)) = position
            .filter(|(run, seq)| !run.is_empty() && (1..=9_007_199_254_740_991).contains(seq))
        {
            token.push_str(&format!(".{seq}.{}", fingerprint(&[run], 16)));
        }
        Some(Self(token))
    }

    pub fn url(&self) -> String {
        format!("https://zerus.dev/?open#{}", self.0)
    }

    pub fn parse(raw: &str) -> Option<&str> {
        if raw.len() > LIMIT {
            return None;
        }
        let token = raw.strip_prefix(PREFIX)?;
        let mut fields = token.split('.');
        let hex = |s: &str, n| {
            s.len() == n
                && s.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        };
        if fields.next()? != "v1" || !uuid(fields.next()?) || !hex(fields.next()?, 32) {
            return None;
        }
        if let Some(seq) = fields.next() {
            if !seq.bytes().all(|v| v.is_ascii_digit())
                || seq.starts_with('0')
                || seq.parse::<u64>().ok()? > 9_007_199_254_740_991
                || !hex(fields.next()?, 16)
                || fields.next().is_some()
            {
                return None;
            }
        }
        Some(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_cross_client_token_and_minimal_launch_grammar() {
        let session = "11111111-2222-4333-8444-555555555555";
        let machine = "22222222-2222-4333-8444-555555555555";
        let link = SessionLink::new(machine, session, "conversation", Some(("run", 42))).unwrap();
        let uri = format!("{PREFIX}{}", link.0);
        assert_eq!(SessionLink::parse(&uri), Some(link.0.as_str()));
        assert_eq!(link.url(),"https://zerus.dev/?open#v1.11111111-2222-4333-8444-555555555555.427bef25a56bf7bcfc7a6fd051f512cb.42.acba25512100f80b");
        assert!(!link.url().contains(machine));
        for suffix in ["/", "&run=x", "?a=1", "%0a", "\n", "#extra", ".1"] {
            assert!(SessionLink::parse(&format!("{uri}{suffix}")).is_none());
        }
        for bad in ["0", "-1", "1.2", "01", "9007199254740992", ""] {
            assert!(SessionLink::parse(&uri.replace(".42.", &format!(".{bad}."))).is_none());
        }
        assert!(SessionLink::new(machine, session, "", None).is_none());
    }
}
