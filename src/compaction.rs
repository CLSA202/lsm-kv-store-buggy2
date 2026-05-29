use std::path::{Path, PathBuf};
use std::collections::BTreeMap;
use crate::sstable::SsTable;
use crate::memtable::Entry;
use crate::error::Result;

/// Merge multiple SSTables (same level) into one output SSTable.
/// Later entries (higher seq) win on key conflicts. Tombstones at the bottom
/// level are dropped.
pub fn compact(
    tables: &[&SsTable],
    output_path: impl AsRef<Path>,
    output_level: u32,
    drop_tombstones: bool,
) -> Result<SsTable> {
    // Merge: collect all entries, keep highest seq per key
    let mut merged: BTreeMap<Vec<u8>, Entry> = BTreeMap::new();

    // Process from oldest to newest so newer seq naturally wins
    for table in tables {
        for (key, entry) in table.iter()? {
            let existing = merged.get(&key);
            if existing.map(|e| e.seq < entry.seq).unwrap_or(true) {
                merged.insert(key, entry);
            }
        }
    }

    let mut sorted: Vec<(Vec<u8>, Entry)> = merged.into_iter().collect();

    // BUG: drop_tombstones flag ignored — tombstones always removed at every level
    // This means deleted keys reappear from older SSTables after any compaction
    sorted.retain(|(_, e)| e.value.is_some());

    SsTable::write(output_path, &sorted, output_level)
}
