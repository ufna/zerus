//! One explicitly requested, immutable copy of the bundled catalog.
//! The application release pins both location and bytes. A match grants
//! neither a publisher identity nor permission to install or enable.
use super::{storage::checksum, Catalog, CatalogView, Error, Result, MAX_CATALOG_BYTES};
use serde::Serialize;
use std::io::Read;
use std::time::Duration;
use tokio::sync::Semaphore;
use ureq::tls::{RootCerts, TlsConfig};

const COMMIT: &str = "a92240e65e7f8edc00ac06da7f16b3beaf368aae";
const DIGEST: &str = "c508e9b420f8cb6a7b625e7e85c69e29e4d199f4b0e317239322c9ad6d6c3ef1";
const FILE: &str = "client/src/extensions/examples/catalogs/kiln.json";
const DEADLINE: Duration = Duration::from_secs(10);
const HEADER_LIMIT: usize = 16 << 10;
static FETCH: Semaphore = Semaphore::const_new(1);

#[derive(Serialize)]
pub struct ReleasePreview {
    commit: &'static str,
    digest: &'static str,
    catalog: CatalogView,
}

fn url() -> String {
    format!("https://raw.githubusercontent.com/ufna/zerus/{COMMIT}/{FILE}")
}

fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(DEADLINE))
        .max_response_header_size(HEADER_LIMIT)
        .accept_encoding("identity")
        .user_agent("Zerus")
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent()
}

fn validate(status: u16, encoded: bool, body: impl Read) -> Result<ReleasePreview> {
    if status != 200 || encoded {
        return Err(Error::Repository);
    }
    let mut bytes = Vec::new();
    body.take(MAX_CATALOG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Repository)?;
    if bytes.len() > MAX_CATALOG_BYTES {
        return Err(Error::Limit);
    }
    if checksum(&bytes) != DIGEST {
        return Err(Error::Repository);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| Error::Invalid)?;
    Ok(ReleasePreview {
        commit: COMMIT,
        digest: DIGEST,
        catalog: Catalog::parse(text)?.try_into()?,
    })
}

fn fetch() -> Result<ReleasePreview> {
    let mut response = client().get(url()).call().map_err(|_| Error::Repository)?;
    let status = response.status().as_u16();
    let encoded = response.headers().contains_key("content-encoding");
    validate(status, encoded, response.body_mut().as_reader())
}

// A stalled request cannot occupy the ordinary package read/write pool.
// Dropping an IPC future does not release the permit while I/O is in flight.
#[tauri::command]
pub async fn extension_release_catalog_preview() -> Result<ReleasePreview> {
    let permit = FETCH.try_acquire().map_err(|_| Error::Limit)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        fetch()
    })
    .await
    .map_err(|_| Error::Repository)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor};

    const EXAMPLE: &[u8] = include_bytes!("../../../../src/extensions/examples/catalogs/kiln.json");

    #[test]
    fn only_the_reviewed_build_snapshot_is_accepted() {
        let preview = validate(200, false, EXAMPLE).unwrap();
        assert_eq!(preview.catalog.packages.len(), 1);
        assert_eq!(
            preview.catalog.packages[0].manifest.id(),
            "kiln.batch-watch"
        );
        let value = serde_json::to_value(preview).unwrap();
        assert_eq!(
            value["catalog"],
            serde_json::from_slice::<serde_json::Value>(EXAMPLE).unwrap()
        );
        assert_eq!(value["commit"], COMMIT);
        assert_eq!(value["digest"], DIGEST);
        assert_eq!(COMMIT.len(), 40);
        assert!(COMMIT
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(url(), format!("https://raw.githubusercontent.com/ufna/zerus/{COMMIT}/client/src/extensions/examples/catalogs/kiln.json"));
        let agent = client();
        assert!(agent.config().https_only());
        assert_eq!(agent.config().max_redirects(), 0);
        assert_eq!(agent.config().max_response_header_size(), HEADER_LIMIT);
        assert!(agent.config().proxy().is_none());
    }

    #[test]
    fn incomplete_altered_and_oversized_downloads_yield_no_offers() {
        for status in [204, 206, 301, 302, 307, 308, 404, 500] {
            let mut reader = Cursor::new(EXAMPLE);
            assert!(validate(status, false, &mut reader).is_err());
            assert_eq!(reader.position(), 0);
        }
        assert!(validate(200, true, EXAMPLE).is_err());
        assert!(validate(200, false, &EXAMPLE[..EXAMPLE.len() - 1]).is_err());
        assert!(validate(200, false, EXAMPLE.chain(&b" "[..])).is_err());
        let mut bytes = EXAMPLE.to_vec();
        bytes[0] ^= 1;
        assert!(validate(200, false, &bytes[..]).is_err());
        assert!(matches!(
            validate(200, false, io::repeat(0)),
            Err(Error::Limit)
        ));
    }

    #[test]
    fn concurrent_requests_are_refused_before_any_connection() {
        let _guard = FETCH.try_acquire().unwrap();
        assert!(matches!(
            tauri::async_runtime::block_on(extension_release_catalog_preview()),
            Err(Error::Limit)
        ));
    }

    #[test]
    #[ignore = "manual HTTPS request to the immutable reviewed GitHub file"]
    fn check_live_release_catalog() {
        assert_eq!(fetch().unwrap().digest, DIGEST);
    }
}
