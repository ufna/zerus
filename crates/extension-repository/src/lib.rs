//! Fixed-source repository verification. No package installation authority.
mod metadata;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Error {
    Unavailable,
    Metadata,
    Delegation,
    Limits,
    Publisher,
    Download,
    Storage,
    Busy,
}

pub type Result<T> = std::result::Result<T, Error>;

mod storage;
mod transport;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::{Path, PathBuf};
use storage::State;
use transport::{Session, MAX_METADATA};
use zerus_extension_contract::{valid_publisher_key, verify_catalog_target, MAX_CATALOG_BYTES};

pub const MAX_CONNECTION: usize = 2 * MAX_METADATA + 512;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Connection {
    schema: u32,
    port: u16,
    bootstrap: String,
    publisher_key: String,
}

pub struct Client {
    cache: PathBuf,
    port: u16,
    bootstrap: Vec<u8>,
    publisher_key: String,
    source: [u8; 32],
}

/// Keep the repository writer until the caller finishes checking the
/// reviewed file and committing any separately confirmed package change.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub text: String,
    pub public_key: String,
    #[serde(skip)]
    _writer: File,
}

impl Client {
    /// Desktop entry point. No connection parameters come from the renderer.
    pub fn refresh_local(home: &Path) -> Result<Review> {
        let start = Self::local(home)?;
        let review = start.refresh()?;
        let current = Self::local(home)?;
        if current.source != start.source || current.port != start.port {
            return Err(Error::Unavailable);
        }
        Ok(review)
    }

    fn local(home: &Path) -> Result<Self> {
        let dir = home.join(".zerus-extension-lab");
        storage::private_directory(&dir).map_err(|_| Error::Unavailable)?;
        let bytes = storage::read(&dir.join("connection.json"), MAX_CONNECTION)
            .map_err(|_| Error::Unavailable)?;
        let mut client = Self::from_config(&dir, &bytes)?;
        client.cache = dir.join(format!(
            "session-{}",
            hex::encode(Sha256::digest(&client.bootstrap))
        ));
        storage::private_directory(&client.cache).map_err(|_| Error::Unavailable)?;
        Ok(client)
    }

    /// The caller provides a private directory and independent trust anchors.
    pub fn from_config(cache: &Path, bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_CONNECTION
            || bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{')
        {
            return Err(Error::Unavailable);
        }
        let conn: Connection = serde_json::from_slice(bytes).map_err(|_| Error::Unavailable)?;
        if conn.schema != 1
            || conn.port < 1024
            || !valid_publisher_key(&conn.publisher_key)
            || conn.bootstrap.is_empty()
            || conn.bootstrap.len() > 2 * MAX_METADATA
        {
            return Err(Error::Unavailable);
        }
        let bootstrap = hex::decode(conn.bootstrap).map_err(|_| Error::Unavailable)?;
        let source = Sha256::new()
            .chain_update(&bootstrap)
            .chain_update(conn.publisher_key.as_bytes())
            .finalize()
            .into();
        Ok(Self {
            cache: cache.to_owned(),
            port: conn.port,
            bootstrap,
            publisher_key: conn.publisher_key,
            source,
        })
    }

    pub fn last_accepted(&self) -> Result<Option<u32>> {
        Ok(State::load(&self.cache, self.source)?
            .checkpoint()
            .map(|p| p.sequence))
    }

    /// Run on a worker thread. Cache metadata independently of the result:
    /// failing a target check must not make an older timestamp admissible.
    pub fn refresh(&self) -> Result<Review> {
        let (writer, mut state) = State::writer(&self.cache, self.source)?;
        let mut session = Session::new(self.port)?;
        let previous = state.history.clone();
        let result = metadata::resolve(&mut state.history, &self.bootstrap, &mut |path| {
            session.get(path, MAX_METADATA).map_err(|err| {
                if err == Error::Download {
                    Error::Metadata
                } else {
                    err
                }
            })
        });
        if state.history != previous {
            state.save(&self.cache)?;
        }
        let target = result?;
        if target.length == 0 || target.length > MAX_CATALOG_BYTES {
            return Err(Error::Limits);
        }
        let path = format!("/targets/orbit/{}.catalog.json", hex::encode(target.sha256));
        let payload = session.get(&path, target.length)?.ok_or(Error::Download)?;
        if payload.len() != target.length
            || <[u8; 32]>::from(Sha256::digest(&payload)) != target.sha256
        {
            return Err(Error::Download);
        }
        let text = String::from_utf8(payload).map_err(|_| Error::Publisher)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Publisher)?
            .as_secs();
        let (_, edition) =
            verify_catalog_target(&text, "orbit", &self.publisher_key, now, state.checkpoint())
                .map_err(|_| Error::Publisher)?;
        if state
            .checkpoint()
            .is_none_or(|p| p.sequence != edition.sequence)
        {
            state.accept(edition.sequence, target.sha256);
            state.save(&self.cache)?;
        }
        Ok(Review {
            text,
            public_key: self.publisher_key.clone(),
            _writer: writer,
        })
    }
}
