//! The local descriptor supplies the live port. A saved binding identifies
//! only the bootstrap and publisher key, independent of the test process.
use crate::{storage, Client, Error, Result, Review, Saved, State, MAX_CONNECTION};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::Path;
use zerus_extension_contract::MAX_CATALOG_BYTES;

impl State {
    fn saved(&self) -> Result<Saved> {
        Ok(Saved {
            source: hex::encode(self.source),
            last_accepted: self.checkpoint().ok_or(Error::Storage)?.sequence,
        })
    }
}

impl Client {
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
        Ok(client)
    }

    fn check_live(&self, home: &Path) -> Result<()> {
        let current = Self::local(home)?;
        if self.source != current.source || self.port != current.port {
            return Err(Error::Changed);
        }
        Ok(())
    }

    /// Only previews can initialize the application store. Hold its writer
    /// during the entire request, including a review of an unsaved source.
    fn begin(
        home: &Path,
        store: &Path,
        expected: Option<(&str, bool)>,
    ) -> Result<(Self, File, Option<State>)> {
        let (writer, saved) = storage::binding(store, expected.is_none())?.ok_or(Error::Changed)?;
        let client = Self::local(home)?;
        if saved.as_ref().is_some_and(|s| s.source != client.source)
            || expected.is_some_and(|(source, pinned)| {
                source != hex::encode(client.source) || pinned != saved.is_some()
            })
        {
            return Err(Error::Changed);
        }
        Ok((client, writer, saved))
    }

    fn refresh_bound(home: &Path, store: &Path, expected: Option<(&str, bool)>) -> Result<Review> {
        let (client, writer, saved) = Self::begin(home, store, expected)?;
        let review = if let Some(mut state) = saved {
            let text = client.verify(&mut state, store)?;
            client.review(text, true, writer)
        } else {
            storage::private_directory(&client.cache).map_err(|_| Error::Unavailable)?;
            let mut review = client.refresh()?;
            review._store = Some(writer);
            review
        };
        client.check_live(home)?;
        Ok(review)
    }

    /// Preview only the local descriptor. No selection comes from the renderer.
    pub fn refresh_local(home: &Path, store: &Path) -> Result<Review> {
        Self::refresh_bound(home, store, None)
    }

    /// Check the exact preview's source and binding before issuing any request.
    pub fn refresh_reviewed(
        home: &Path,
        store: &Path,
        source: &str,
        saved: bool,
    ) -> Result<Review> {
        Self::refresh_bound(home, store, Some((source, saved)))
    }

    /// Inspect a saved source without opening the test descriptor or network.
    pub fn status(store: &Path) -> Result<Option<Saved>> {
        let Some((_writer, state)) = storage::binding(store, false)? else {
            return Ok(None);
        };
        state.as_ref().map(State::saved).transpose()
    }

    /// Require both the prior successful review and the same live target.
    /// Persist the complete verified history, never a renderer-supplied key.
    pub fn remember(home: &Path, store: &Path, source: &str, text: &str) -> Result<Saved> {
        if text.len() > MAX_CATALOG_BYTES {
            return Err(Error::Limits);
        }
        let (client, _store, _) = Self::begin(home, store, Some((source, false)))?;
        let (_writer, mut state) = State::writer(&client.cache, client.source)?;
        let previous = state.checkpoint().ok_or(Error::Changed)?;
        if previous.sha256 != <[u8; 32]>::from(Sha256::digest(text.as_bytes())) {
            return Err(Error::Changed);
        }
        if client.verify(&mut state, &client.cache)? != text {
            return Err(Error::Changed);
        }
        client.check_live(home)?;
        state.save(store)?;
        state.saved()
    }

    /// Forget the exact binding the person reviewed, without opening a mirror.
    pub fn forget(store: &Path, source: &str, last_accepted: u32) -> Result<()> {
        let Some((_writer, Some(state))) = storage::binding(store, false)? else {
            return Err(Error::Changed);
        };
        let saved = state.saved()?;
        if saved.source != source || saved.last_accepted != last_accepted {
            return Err(Error::Changed);
        }
        storage::clear(store)
    }
}
