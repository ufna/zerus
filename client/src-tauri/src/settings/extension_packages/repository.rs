//! Managed HTTPS and local test sources. Paths come from the native profile and the OS.
//! The renderer supplies only the exact identity and catalog it reviewed.
use super::{Change, Error, Packages, MAX_CATALOG_BYTES, WORK};
use std::path::{Path, PathBuf};
use tauri::State;
use zerus_extension_repository::{
    managed, Client, Details, Error as RepositoryError, Replacement, Result, Review, Saved,
};

fn home() -> Result<PathBuf> {
    std::env::home_dir().ok_or(RepositoryError::Unavailable)
}

fn source_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

async fn background<T: Send + 'static>(
    packages: &Packages,
    operation: impl FnOnce(&Path) -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = WORK.try_acquire().map_err(|_| RepositoryError::Busy)?;
    let packages = packages.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        operation(packages.repository_store()?)
    })
    .await
    .map_err(|_| RepositoryError::Storage)?
}

#[tauri::command]
pub async fn extension_repository_status(packages: State<'_, Packages>) -> Result<Option<Saved>> {
    background(&packages, Client::status).await
}

#[tauri::command]
pub async fn extension_repository_details(packages: State<'_, Packages>) -> Result<Details> {
    background(&packages, |store| {
        Client::details(std::env::home_dir().as_deref(), store)
    })
    .await
}

#[tauri::command]
pub async fn extension_repository_preview(packages: State<'_, Packages>) -> Result<Review> {
    background(&packages, |store| Client::refresh_local(&home()?, store)).await
}

#[tauri::command]
pub async fn extension_repository_remember(
    packages: State<'_, Packages>,
    source: String,
    text: String,
) -> Result<Saved> {
    if !source_id(&source) || text.is_empty() || text.len() > MAX_CATALOG_BYTES {
        return Err(RepositoryError::Limits);
    }
    background(&packages, move |store| {
        Client::remember(&home()?, store, &source, &text)
    })
    .await
}

fn reviewed(source: String, last_accepted: u32, revision: String) -> Result<Saved> {
    if !source_id(&source) || !source_id(&revision) || last_accepted == 0 {
        return Err(RepositoryError::Limits);
    }
    Ok(Saved {
        source,
        last_accepted,
        revision,
    })
}

#[tauri::command]
pub async fn extension_repository_forget(
    packages: State<'_, Packages>,
    source: String,
    last_accepted: u32,
    revision: String,
) -> Result<()> {
    let current = reviewed(source, last_accepted, revision)?;
    background(&packages, move |store| Client::forget(store, &current)).await
}

#[tauri::command]
pub async fn extension_repository_recovery_preview(
    packages: State<'_, Packages>,
    source: String,
    last_accepted: u32,
    revision: String,
    replacement: String,
) -> Result<Replacement> {
    let current = reviewed(source, last_accepted, revision)?;
    if !source_id(&replacement) {
        return Err(RepositoryError::Limits);
    }
    background(&packages, move |store| {
        Client::recovery_preview(&home()?, store, &current, &replacement)
    })
    .await
}

#[tauri::command]
pub async fn extension_repository_recover(
    packages: State<'_, Packages>,
    source: String,
    last_accepted: u32,
    revision: String,
    replacement: String,
    edition: u32,
    digest: String,
) -> Result<Saved> {
    let current = reviewed(source, last_accepted, revision)?;
    if !source_id(&replacement) || !source_id(&digest) || edition == 0 {
        return Err(RepositoryError::Limits);
    }
    background(&packages, move |store| {
        Client::recover(&home()?, store, &current, &replacement, edition, &digest)
    })
    .await
}

// Keep the lab and HTTPS ledgers independent, including in replay profiles.
fn source_store(lab: &Path) -> Result<PathBuf> {
    let mut name = lab.file_name().ok_or(RepositoryError::Storage)?.to_owned();
    name.push("-https");
    Ok(lab.with_file_name(name))
}

fn selection(current: Option<&Saved>, mirror: &str) -> Result<()> {
    if !source_id(mirror)
        || current.is_some_and(|s| {
            !source_id(&s.source) || !source_id(&s.revision) || s.last_accepted == 0
        })
    {
        return Err(RepositoryError::Limits);
    }
    Ok(())
}

#[tauri::command]
pub async fn extension_source_status(packages: State<'_, Packages>) -> Result<managed::Status> {
    background(&packages, |lab| {
        managed::status(&home()?, &source_store(lab)?)
    })
    .await
}

#[tauri::command]
pub async fn extension_source_check(
    packages: State<'_, Packages>,
    current: Option<Saved>,
    mirror_id: String,
    fingerprint: String,
) -> Result<managed::Offer> {
    selection(current.as_ref(), &mirror_id)?;
    if !source_id(&fingerprint) {
        return Err(RepositoryError::Limits);
    }
    background(&packages, move |lab| {
        managed::check(
            &home()?,
            &source_store(lab)?,
            current.as_ref(),
            &fingerprint,
            &mirror_id,
        )
    })
    .await
}

#[tauri::command]
pub async fn extension_source_apply(
    packages: State<'_, Packages>,
    current: Option<Saved>,
    mirror_id: String,
    fingerprint: String,
    edition: u32,
    digest: String,
    review_id: String,
) -> Result<Saved> {
    selection(current.as_ref(), &mirror_id)?;
    if !source_id(&fingerprint) || !source_id(&digest) || !source_id(&review_id) || edition == 0 {
        return Err(RepositoryError::Limits);
    }
    background(&packages, move |lab| {
        managed::apply(
            &home()?,
            &source_store(lab)?,
            current.as_ref(),
            &fingerprint,
            &mirror_id,
            managed::Approval {
                edition,
                digest: &digest,
                review_id: &review_id,
            },
        )
    })
    .await
}

#[tauri::command]
pub async fn extension_source_open(
    packages: State<'_, Packages>,
    current: Saved,
    mirror_id: String,
) -> Result<Review> {
    selection(Some(&current), &mirror_id)?;
    background(&packages, move |lab| {
        managed::open(&home()?, &source_store(lab)?, &current, &mirror_id)
    })
    .await
}

#[tauri::command]
pub async fn extension_source_forget(packages: State<'_, Packages>, current: Saved) -> Result<()> {
    let expected = reviewed(current.source, current.last_accepted, current.revision)?;
    background(&packages, move |lab| {
        managed::forget(&source_store(lab)?, &expected)
    })
    .await
}

pub(super) fn recheck(
    packages: &Packages,
    source: &str,
    saved: bool,
    web: Option<(&str, &str)>,
) -> Result<Review> {
    let lab = packages.repository_store()?;
    match web {
        Some((mirror, revision)) => {
            managed::recheck(&home()?, &source_store(lab)?, source, mirror, revision)
        }
        None => Client::refresh_reviewed(&home()?, lab, source, saved),
    }
}

impl Change {
    // Keep the repository writer through the local commit. No package
    // writer is held while a mirror is slow or unavailable.
    pub(super) fn recheck_repository(
        &self,
        refresh: impl FnOnce(&str, bool, Option<(&str, &str)>) -> Result<Review>,
    ) -> super::Result<Option<Review>> {
        let Some(proof) = self.proof.as_ref() else {
            return Ok(None);
        };
        let web = match (
            proof.repository_mirror.as_deref(),
            proof.repository_revision.as_deref(),
        ) {
            (None, None) => None,
            (Some(mirror), Some(revision))
                if proof.repository
                    && proof.repository_saved == Some(true)
                    && source_id(mirror)
                    && source_id(revision) =>
            {
                Some((mirror, revision))
            }
            _ => return Err(Error::Repository),
        };
        let (source, saved) = match (
            proof.repository,
            proof.repository_source.as_deref(),
            proof.repository_saved,
        ) {
            (false, None, None) => return Ok(None),
            (true, Some(source), Some(saved)) if source_id(source) => (source, saved),
            _ => return Err(Error::Repository),
        };
        let current = refresh(source, saved, web).map_err(|_| Error::Repository)?;
        if current.text != proof.text
            || current.public_key != proof.public_key
            || current.source != source
            || current.saved != saved
        {
            return Err(Error::Repository);
        }
        Ok(Some(current))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::settings::extension_packages::tests::ProfileDir;
    use std::fs;

    #[test]
    fn status_is_profile_local_offline_and_does_not_create_an_enrollment() {
        let dir = ProfileDir::new();
        let live = Packages::new(dir.path(), false);
        let replay = Packages::new(dir.path(), true);
        let left = live.repository_store().unwrap();
        let right = replay.repository_store().unwrap();
        assert_ne!(left, right);
        for path in [left, right] {
            let https = source_store(path).unwrap();
            assert_ne!(https, path);
            assert!(managed::status(dir.path(), &https).unwrap().saved.is_none());
            assert!(Client::status(path).unwrap().is_none());
            assert!(Client::details(Some(dir.path()), path)
                .unwrap()
                .saved
                .is_none());
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
