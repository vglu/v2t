//! What the records keep on disk and how it is removed (card 165, design §5):
//! the size on view, "Delete all saved audio", "Delete records not in the list"
//! and the sweep of folders no record owns. Nothing here touches the result
//! files (`.txt`, `.vtt`): the store only ever removes its own folders.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::Value;

use super::{path_key, RecordStore, StoreError};

/// What the records take on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoreSizes {
    /// The sum of the files under `records/`.
    pub bytes: u64,
    /// Records in the database.
    pub records: u64,
    /// Records that keep a saved audio copy.
    pub with_audio: u64,
}

/// The queue rows of this moment: a record whose row is in the list is not
/// "left over".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Listed {
    ids: HashSet<String>,
    txt_keys: HashSet<String>,
}

impl Listed {
    /// From the stored queue rows (as `load_ui_queue_state` gives them).
    pub(crate) fn from_rows(rows: &[Value]) -> Listed {
        let mut listed = Listed::default();
        for row in rows {
            listed.add(row);
            for sub in row["subtasks"].as_array().into_iter().flatten() {
                listed.add(sub);
            }
        }
        listed
    }

    fn add(&mut self, row: &Value) {
        if let Some(id) = row["id"].as_str() {
            self.ids.insert(id.to_string());
        }
        // A row added again gets a new id; its text file still names the record.
        if let Some(txt) = row["transcriptPath"].as_str().filter(|p| !p.is_empty()) {
            if let Ok(plain) = crate::api_folders::plain_path(txt) {
                self.txt_keys.insert(path_key(&plain));
            }
        }
    }
}

/// What the start-up sweep did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SweepReport {
    /// Folders of `records/` that no record owns, removed.
    pub orphans_removed: u64,
    /// Records whose saved sound is gone from the disk: they stay, their text
    /// is intact, and they now say that they keep no audio.
    pub missing_audio: Vec<String>,
}

fn size_of_tree(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => size_of_tree(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

fn forget(path: &Path) -> Result<(), StoreError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(StoreError::Failed(format!("delete record files: {e}"))),
    }
}

impl RecordStore {
    /// The size of what the records keep. The files are counted, not the rows.
    pub(crate) fn sizes(&self) -> Result<StoreSizes, StoreError> {
        let (records, with_audio) = {
            let conn = self.conn();
            let records: i64 =
                conn.query_row("SELECT COUNT(*) FROM records", [], |row| row.get(0))?;
            let with_audio: i64 = conn.query_row(
                "SELECT COUNT(DISTINCT record_id) FROM media WHERE role = 'audio'",
                [],
                |row| row.get(0),
            )?;
            (records as u64, with_audio as u64)
        };
        Ok(StoreSizes {
            bytes: size_of_tree(&self.media_root),
            records,
            with_audio,
        })
    }

    /// Removes the saved audio and the playback copies of every record; the
    /// texts stay. How many records lost a sound.
    pub(crate) fn delete_all_audio(&self) -> Result<(Vec<PathBuf>, u64), StoreError> {
        let ids: Vec<String> = {
            let conn = self.conn();
            let mut statement = conn.prepare(
                "SELECT DISTINCT record_id FROM media WHERE role IN ('audio', 'playback')",
            )?;
            let ids = statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            ids
        };
        let mut files = Vec::new();
        let mut count = 0;
        for id in ids {
            match self.delete_audio(&id) {
                Ok(mut removed) => {
                    files.append(&mut removed);
                    count += 1;
                }
                // Deleted meanwhile.
                Err(StoreError::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        Ok((files, count))
    }

    /// The records whose queue row is gone: the id of no row is theirs and the
    /// text file of no row is theirs.
    fn unlisted(&self, listed: &Listed) -> Result<Vec<String>, StoreError> {
        let rows: Vec<(String, Option<String>, Option<String>)> = {
            let conn = self.conn();
            let mut statement =
                conn.prepare("SELECT id, queue_item_id, txt_path FROM records")?;
            let rows = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<Result<_, _>>()?;
            rows
        };
        Ok(rows
            .into_iter()
            .filter(|(_, item, txt)| {
                let by_row = item.as_ref().is_some_and(|id| listed.ids.contains(id));
                let by_text = txt.as_ref().is_some_and(|key| listed.txt_keys.contains(key));
                !by_row && !by_text
            })
            .map(|(id, _, _)| id)
            .collect())
    }

    /// How many records "Delete records not in the list" would remove.
    pub(crate) fn count_unlisted(&self, listed: &Listed) -> Result<u64, StoreError> {
        Ok(self.unlisted(listed)?.len() as u64)
    }

    /// Removes the records whose queue row is gone. The media files removed, and
    /// how many records went.
    pub(crate) fn delete_unlisted(
        &self,
        listed: &Listed,
    ) -> Result<(Vec<PathBuf>, u64), StoreError> {
        let mut files = Vec::new();
        let mut count = 0;
        for id in self.unlisted(listed)? {
            match self.delete_record(&id) {
                Ok(mut removed) => {
                    files.append(&mut removed);
                    count += 1;
                }
                Err(StoreError::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        Ok((files, count))
    }

    /// At start: a folder of `records/` that no record owns is removed, and a
    /// record whose sound is gone is told so but never removed.
    pub(crate) fn sweep(&self) -> Result<SweepReport, StoreError> {
        let mut report = SweepReport::default();
        // The folders first, the owners after: a record made meanwhile has its row
        // before its folder, so a folder seen here has its row in the read below.
        let folders: Vec<(String, PathBuf)> = fs::read_dir(&self.media_root)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    // A real folder only: a link elsewhere is never followed.
                    .filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()))
                    .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
                    .collect()
            })
            .unwrap_or_default();
        let owners: HashSet<String> = {
            let conn = self.conn();
            let mut statement = conn.prepare("SELECT id FROM records")?;
            let ids = statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<HashSet<String>, _>>()?;
            ids
        };
        for (name, path) in folders {
            if !owners.contains(&name) {
                forget(&path)?;
                report.orphans_removed += 1;
            }
        }
        let stored: Vec<(String, String, String)> = {
            let conn = self.conn();
            let mut statement = conn.prepare(
                "SELECT record_id, role, rel_path FROM media WHERE role IN ('audio', 'playback')",
            )?;
            let rows = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<Result<_, _>>()?;
            rows
        };
        for (id, role, name) in stored {
            if self.media_root.join(&id).join(&name).is_file() {
                continue;
            }
            let conn = self.conn();
            conn.execute(
                "DELETE FROM media WHERE record_id = ?1 AND role = ?2 AND rel_path = ?3",
                [&id, &role, &name],
            )?;
            if role == "audio" && !report.missing_audio.contains(&id) {
                report.missing_audio.push(id);
            }
        }
        Ok(report)
    }

    /// The files a record keeps to be heard, by their paths.
    pub(super) fn kept_sound_paths(&self, id: &str) -> Result<Vec<PathBuf>, StoreError> {
        let folder = self.media_root.join(id);
        let conn = self.conn();
        let names: Vec<String> = conn
            .prepare("SELECT rel_path FROM media WHERE record_id = ?1 AND role IN ('audio', 'playback')")?
            .query_map([id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(names.into_iter().map(|name| folder.join(name)).collect())
    }

    /// The source link of a record whose sound can be fetched again: one made
    /// from a link, that keeps no audio.
    pub(crate) fn link_without_audio(&self, id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn();
        let source: Option<String> = conn
            .query_row(
                "SELECT source FROM records WHERE id = ?1 AND source_kind = 'link'
                 AND NOT EXISTS (SELECT 1 FROM media WHERE record_id = ?1 AND role = 'audio')",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        drop(conn);
        match source {
            Some(source) => Ok(Some(source)),
            None => self.exists(id).map(|()| None),
        }
    }
}

#[cfg(test)]
#[path = "record_retention_tests.rs"]
mod tests;
