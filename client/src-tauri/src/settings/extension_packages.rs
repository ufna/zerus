//! Reviewed, data-only local packages. The only installation input is the JSON
//! text reviewed by the person. Applying it never invokes a provider or task.
mod kit;
mod retained;
mod storage;
#[cfg(test)]
mod tests;

pub use retained::*;
use serde::{Deserialize, Serialize};
pub use storage::Packages;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Semaphore;
use zerus_extension_contract::{
    verify_signed_catalog, Catalog, CatalogEdition, Error as ContractError, Manifest, Preview,
    MAX_BYTES as LIMIT, MAX_CATALOG_BYTES, MAX_ID_BYTES,
};
use zerus_extension_repository::{Client as Repository, Error as RepositoryError, Review};

const MAX_PACKAGES: usize = 16;
const MAX_REVISION: u64 = (1 << 53) - 1;
static WORK: Semaphore = Semaphore::const_new(4);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Error {
    Invalid,
    Incompatible,
    Permissions,
    Publisher,
    Repository,
    Expired,
    Sequence,
    Stale,
    Version,
    Limit,
    Storage,
}
type Result<T> = std::result::Result<T, Error>;

impl From<ContractError> for Error {
    fn from(error: ContractError) -> Self {
        match error {
            ContractError::Invalid => Self::Invalid,
            ContractError::Incompatible => Self::Incompatible,
            ContractError::Permissions => Self::Permissions,
            ContractError::Version => Self::Version,
            ContractError::Limit => Self::Limit,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    revision: u64,
    packages: Vec<Installed>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Installed {
    source: Source,
    manifest: Manifest,
    digest: String,
    enabled: bool,
    previous: Option<Preview>,
    // Both versions share one update authority. Omit for byte-compatible
    // legacy stores and never put a signed envelope or credentials on disk.
    #[serde(rename = "publisherKey", skip_serializing_if = "Option::is_none")]
    publisher_key: Option<String>,
    #[serde(rename = "publisherSequence", skip_serializing_if = "Option::is_none")]
    publisher_sequence: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Source {
    Local,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    revision: u64,
    id: String,
    action: Action,
    current: Option<String>,
    digest: Option<String>,
    text: Option<String>,
    proof: Option<CatalogProof>,
    #[serde(rename = "acceptNextKey")]
    accept_next_key: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CatalogProof {
    text: String,
    public_key: String,
    #[serde(default)]
    repository: bool,
}

#[derive(Debug, Serialize)]
pub struct SignedPreview {
    #[serde(flatten)]
    catalog: Catalog,
    #[serde(skip_serializing_if = "Option::is_none")]
    edition: Option<CatalogEdition>,
}

struct Publisher {
    key: String,
    edition: Option<CatalogEdition>,
}

fn check_time(edition: Option<&CatalogEdition>) -> Result<()> {
    if let Some(edition) = edition {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Expired)?;
        if !edition.is_current(now.as_secs()) {
            return Err(Error::Expired);
        }
    }
    Ok(())
}

impl Change {
    // Keep the repository writer through the local commit. No package
    // writer is held while a mirror is slow or unavailable.
    fn recheck_repository(
        &self,
        refresh: impl FnOnce() -> std::result::Result<Review, RepositoryError>,
    ) -> Result<Option<Review>> {
        let Some(proof) = self.proof.as_ref().filter(|proof| proof.repository) else {
            return Ok(None);
        };
        let current = refresh().map_err(|_| Error::Repository)?;
        if current.text != proof.text || current.public_key != proof.public_key {
            return Err(Error::Repository);
        }
        Ok(Some(current))
    }

    // Preview has no authority to install anything. Recheck the envelope
    // against the candidate's exact ID and digest before taking the store lock.
    fn verified_publisher(&self) -> Result<Option<Publisher>> {
        let Some(proof) = &self.proof else {
            if self.accept_next_key.is_some() {
                return Err(Error::Publisher);
            }
            return Ok(None);
        };
        if !matches!(self.action, Action::Install | Action::Update) {
            return Err(Error::Publisher);
        }
        let SignedPreview { catalog, edition } = verify_catalog(&proof.text, &proof.public_key)?;
        let next = edition.as_ref().and_then(|e| e.next_key.as_ref());
        if next != self.accept_next_key.as_ref()
            || (next.is_some() && !matches!(self.action, Action::Update))
        {
            return Err(Error::Publisher);
        }
        if !catalog.packages.iter().any(|entry| {
            entry.manifest.id() == self.id && self.digest.as_ref() == Some(&entry.digest)
        }) {
            return Err(Error::Publisher);
        }
        Ok(Some(Publisher {
            key: proof.public_key.clone(),
            edition,
        }))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Install,
    Update,
    Enable,
    Disable,
    Rollback,
    Remove,
}

impl From<Preview> for Installed {
    fn from(package: Preview) -> Self {
        Self {
            source: Source::Local,
            manifest: package.manifest,
            digest: package.digest,
            enabled: false,
            previous: None,
            publisher_key: None,
            publisher_sequence: None,
        }
    }
}

impl Snapshot {
    fn apply(&mut self, change: Change, publisher: Option<Publisher>) -> Result<()> {
        if self.revision != change.revision {
            return Err(Error::Stale);
        }
        if self.revision >= MAX_REVISION {
            return Err(Error::Storage);
        }
        let index = self
            .packages
            .iter()
            .position(|p| p.manifest.id() == change.id);
        let candidate = match (&change.action, change.text, change.digest) {
            (Action::Install | Action::Update, Some(text), Some(digest)) => {
                let package = Preview::parse(&text)?;
                if package.manifest.id() != change.id || package.digest != digest {
                    return Err(Error::Stale);
                }
                Some(package)
            }
            (Action::Enable | Action::Disable | Action::Rollback | Action::Remove, None, None) => {
                None
            }
            _ => return Err(Error::Invalid),
        };
        // The file may expire between preview, verification and acquiring
        // the writer. Compare time and authority against the locked snapshot.
        let edition = publisher.as_ref().and_then(|p| p.edition.as_ref());
        check_time(edition)?;
        let sequence = edition.map(|e| e.sequence);
        match (change.action, index, change.current, candidate) {
            (Action::Install, None, None, Some(package)) => {
                if self.packages.len() >= MAX_PACKAGES {
                    return Err(Error::Limit);
                }
                let mut installed = Installed::from(package);
                installed.publisher_key = publisher.map(|p| p.key);
                installed.publisher_sequence = sequence;
                self.packages.push(installed);
            }
            (action, Some(i), Some(current), candidate) if self.packages[i].digest == current => {
                let package = &mut self.packages[i];
                match (action, candidate) {
                    (Action::Update, Some(next)) => {
                        if package.publisher_key.as_ref() != publisher.as_ref().map(|p| &p.key) {
                            return Err(Error::Publisher);
                        }
                        if package
                            .publisher_sequence
                            .is_some_and(|floor| sequence.is_none_or(|offered| offered <= floor))
                        {
                            return Err(Error::Sequence);
                        }
                        if next.manifest.version()? <= package.manifest.version()? {
                            return Err(Error::Version);
                        }
                        let old = std::mem::replace(package, next.into());
                        package.publisher_key = change.accept_next_key.or(old.publisher_key);
                        package.publisher_sequence = sequence;
                        package.previous = Some(Preview {
                            manifest: old.manifest,
                            digest: old.digest,
                        });
                    }
                    (Action::Enable, _) => package.enabled = true,
                    (Action::Disable, _) => package.enabled = false,
                    (Action::Rollback, _) => {
                        let mut restored =
                            Installed::from(package.previous.take().ok_or(Error::Stale)?);
                        restored.publisher_key = package.publisher_key.take();
                        restored.publisher_sequence = package.publisher_sequence;
                        *package = restored;
                    }
                    (Action::Remove, _) => {
                        self.packages.remove(i);
                    }
                    _ => return Err(Error::Invalid),
                }
            }
            _ => return Err(Error::Stale),
        }
        self.revision += 1;
        Ok(())
    }
}

async fn background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = WORK.try_acquire().map_err(|_| Error::Limit)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(|_| Error::Storage)?
}

#[tauri::command]
pub async fn extension_packages_list(packages: State<'_, Packages>) -> Result<Snapshot> {
    let packages = packages.inner().clone();
    background(move || packages.read()).await
}

#[tauri::command]
pub async fn extension_package_preview(text: String) -> Result<Preview> {
    if text.len() > LIMIT {
        return Err(Error::Limit);
    }
    background(move || Preview::parse(&text).map_err(Error::from)).await
}

#[tauri::command]
pub async fn extension_catalog_preview(text: String) -> Result<Catalog> {
    if text.len() > MAX_CATALOG_BYTES {
        return Err(Error::Limit);
    }
    background(move || Catalog::parse(&text).map_err(Error::from)).await
}

#[tauri::command]
pub async fn extension_signed_catalog_preview(
    text: String,
    public_key: String,
) -> Result<SignedPreview> {
    if text.len() > MAX_CATALOG_BYTES || public_key.len() > 64 {
        return Err(Error::Limit);
    }
    background(move || verify_catalog(&text, &public_key)).await
}

fn verify_catalog(text: &str, public_key: &str) -> Result<SignedPreview> {
    if text.len() > MAX_CATALOG_BYTES || public_key.len() > 64 {
        return Err(Error::Limit);
    }
    let (catalog, edition) =
        verify_signed_catalog(text, public_key).map_err(|_| Error::Publisher)?;
    check_time(edition.as_ref())?;
    Ok(SignedPreview { catalog, edition })
}

fn refresh_repository() -> std::result::Result<Review, RepositoryError> {
    let home = std::env::home_dir().ok_or(RepositoryError::Unavailable)?;
    Repository::refresh_local(&home)
}

// No host, port, path, key or trust configuration is accepted from IPC.
#[tauri::command]
pub async fn extension_repository_preview() -> std::result::Result<Review, RepositoryError> {
    let permit = WORK.try_acquire().map_err(|_| RepositoryError::Busy)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        refresh_repository()
    })
    .await
    .map_err(|_| RepositoryError::Storage)?
}

#[tauri::command]
pub async fn extension_package_change(
    app: AppHandle,
    packages: State<'_, Packages>,
    change: Change,
) -> Result<Snapshot> {
    if change.text.as_ref().is_some_and(|s| s.len() > LIMIT)
        || change
            .accept_next_key
            .as_ref()
            .is_some_and(|s| s.len() > 64)
        || change
            .proof
            .as_ref()
            .is_some_and(|p| p.text.len() > MAX_CATALOG_BYTES || p.public_key.len() > 64)
        || change.id.len() > MAX_ID_BYTES
        || change
            .digest
            .iter()
            .chain(&change.current)
            .any(|s| s.len() > 64)
    {
        return Err(Error::Limit);
    }
    let packages = packages.inner().clone();
    let snapshot = background(move || packages.change(change)).await?;
    // An event only invalidates a reader. Package data always comes from a
    // successful native command, including after a missed or repeated event.
    let _ = app.emit_to(crate::MAIN_WINDOW, "extension-packages-changed", ());
    Ok(snapshot)
}
