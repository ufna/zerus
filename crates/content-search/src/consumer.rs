//! Owner-side consumer of projected Activity messages. The host verifies the
//! source, filters raw events and commits its input cursor together with index
//! receipts. A paused delivery always resumes with the same original message.
use super::{Index, Message, Part, DOCUMENT_BYTES};
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

pub const PART_BYTES: usize = 16 << 10;
const PART_OVERLAP: usize = 255;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Delivery {
    /// The consumer has stored the message or recognized an existing receipt.
    Complete,
    /// Keep the input cursor on this event. Earlier parts may be durable.
    Paused,
}

/// One allowance per worker slice. Charges are observable even when a later
/// write fails. The caller also bounds bytes, files and identity checks.
pub struct Allowance<'a> {
    limit: usize,
    used: usize,
    deadline: Instant,
    cancel: &'a AtomicBool,
}

impl<'a> Allowance<'a> {
    pub fn new(limit: usize, deadline: Instant, cancel: &'a AtomicBool) -> Self {
        Self {
            limit,
            used: 0,
            deadline,
            cancel,
        }
    }

    pub fn used(&self) -> usize {
        self.used
    }

    fn exhausted(&self) -> bool {
        self.used >= self.limit
            || self.cancel.load(Ordering::Relaxed)
            || Instant::now() >= self.deadline
    }
}

impl Index {
    /// Only typed public data crosses this boundary. A completed delivery
    /// says nothing about completeness of the surrounding source.
    pub fn consume(
        &mut self,
        key: &str,
        mut message: Message,
        allowance: &mut Allowance<'_>,
    ) -> Result<Delivery> {
        if allowance.exhausted() {
            return Ok(Delivery::Paused);
        }
        let snapshot = message.source == "snapshot";
        if message.text.len() <= DOCUMENT_BYTES {
            let inserted = self.ingest(key, &[message])?;
            // Snapshots recur on every visit. An unchanged prompt must never
            // starve the following reply under a one-record budget.
            if inserted > 0 || !snapshot {
                allowance.used += 1;
            }
            return Ok(Delivery::Complete);
        }
        // Keep v1 receipts compatible across a worker upgrade. Compute the
        // fingerprint before replacing the original with individual parts.
        let fingerprint = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(1, key, &message))?)
        );
        let text = std::mem::take(&mut message.text);
        let mut offset = self
            .part_offset(key, &message.id, &fingerprint, text.len())?
            .unwrap_or(0);
        ensure!(offset <= text.len(), "Invalid public-message continuation");
        if offset == text.len() && !snapshot {
            allowance.used += 1;
        }
        while offset < text.len() {
            if allowance.exhausted() {
                return Ok(Delivery::Paused);
            }
            let (end, next) = part_window(&text, offset)?;
            message.text.clear();
            message.text.push_str(&text[offset..end]);
            self.ingest_part(
                key,
                &message,
                Part {
                    fingerprint: &fingerprint,
                    start: offset,
                    next,
                    total: text.len(),
                },
            )?;
            allowance.used += 1;
            offset = next;
        }
        Ok(Delivery::Complete)
    }
}

/// Keep every supported 256-character search term within at least one part.
pub fn part_window(text: &str, start: usize) -> Result<(usize, usize)> {
    ensure!(
        start < text.len() && text.is_char_boundary(start),
        "Invalid public-message continuation"
    );
    let mut end = (start + PART_BYTES).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let next = if end == text.len() {
        end
    } else {
        text[start..end]
            .char_indices()
            .rev()
            .nth(PART_OVERLAP - 1)
            .map(|(offset, _)| start + offset)
            .ok_or_else(|| anyhow::anyhow!("Public-message window is too small"))?
    };
    Ok((end, next))
}
