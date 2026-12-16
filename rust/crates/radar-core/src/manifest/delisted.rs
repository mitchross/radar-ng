//! Grace clocks for expired tiles. A cleanup deletes a frame or packed bucket only after it was
//! first seen de-listed at least [`DELETE_GRACE_SECS`] earlier, so a client holding the last
//! manifest still finds its tiles. Each cleanup keeps its own clock document.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use crate::fsutil;
use crate::state_pg::{read_doc_or_disk, write_or_mirror};

/// Time between first seeing an item de-listed and deleting it.
pub const DELETE_GRACE_SECS: f64 = 120.0;

/// First-seen-de-listed times (unix seconds) of one cleanup, by item id.
pub struct Delisted {
    key: String,
    path: PathBuf,
    now: f64,
    seen: BTreeMap<String, f64>,
    touched: BTreeSet<String>,
}

impl Delisted {
    /// Load the clocks of cleanup `scope` (`[a-z0-9-]`) as of `now`. A missing or corrupt
    /// document starts every clock again, which only delays deletion.
    pub fn load(state_dir: &Path, scope: &str, now: f64) -> io::Result<Self> {
        let key = format!("cleanup-delisted-{scope}.json");
        let path = state_dir.join(&key);
        let seen = read_doc_or_disk(&path, Some(&key))?
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Ok(Self {
            key,
            path,
            now,
            seen,
            touched: BTreeSet::new(),
        })
    }

    /// Start `id`'s clock if it has none; true once the grace period has run out.
    pub fn grace_over(&mut self, id: &str) -> bool {
        self.touched.insert(id.to_owned());
        let since = *self.seen.entry(id.to_owned()).or_insert(self.now);
        self.now - since >= DELETE_GRACE_SECS
    }

    /// Save the clocks of items seen in this run; items not seen are gone or were not swept.
    pub fn save(mut self) -> io::Result<()> {
        let touched = std::mem::take(&mut self.touched);
        self.seen.retain(|id, _| touched.contains(id));
        let bytes = serde_json::to_vec(&self.seen).map_err(io::Error::other)?;
        write_or_mirror(Some(&self.key), &bytes, || {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            fsutil::atomic_write(&self.path, &bytes, ".cleanup-delisted.", ".tmp")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletion_waits_for_the_grace_period_from_first_sighting() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Delisted::load(dir.path(), "t", 1000.0).unwrap();
        assert!(!d.grace_over("radar/a"), "first sighting starts the clock");
        assert!(!d.grace_over("radar/gone"));
        d.save().unwrap();

        let mut d = Delisted::load(dir.path(), "t", 1000.0 + DELETE_GRACE_SECS - 1.0).unwrap();
        assert!(!d.grace_over("radar/a"));
        d.save().unwrap();

        let mut d = Delisted::load(dir.path(), "t", 1000.0 + DELETE_GRACE_SECS).unwrap();
        assert!(d.grace_over("radar/a"));
        d.save().unwrap();
        // `radar/gone` was not seen in the last run, so its clock was dropped and starts again.
        let mut d = Delisted::load(dir.path(), "t", 5000.0).unwrap();
        assert!(!d.grace_over("radar/gone"));
        // Scopes keep separate clocks.
        let mut other = Delisted::load(dir.path(), "u", 5000.0).unwrap();
        assert!(!other.grace_over("radar/a"));
    }
}
