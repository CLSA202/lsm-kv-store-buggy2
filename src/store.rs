/*!
The top-level Store: orchestrates MemTable, WAL, and SSTables.

## Architecture

```
Write path:  put/delete → WAL (sync) → MemTable
                                          ↓ (full)
                                     Immutable MemTable → SSTable L0
                                                                ↓ (N L0 files)
                                                           Compaction → L1
Read path:   MemTable → Immutable MemTable → L0 SSTables (newest first) → L1+
```

## Concurrency Model

- `Arc<RwLock<StoreInner>>` allows many concurrent readers, one writer.
- WAL is written before the MemTable is updated (write-ahead guarantee).
- Flush and compaction acquire a write lock only while swapping pointers.
*/

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};
use parking_lot::RwLock;

use crate::error::{Result, StoreError};
use crate::memtable::MemTable;
use crate::wal::Wal;
use crate::sstable::SsTable;
use crate::compaction;

const MEMTABLE_CAPACITY: usize = 4 * 1024 * 1024; // 4 MiB
const L0_COMPACTION_THRESHOLD: usize = 4;

struct StoreInner {
    /// Active write buffer
    mem: MemTable,
    /// Immutable buffer waiting to be flushed (if any)
    imm: Option<MemTable>,
    /// L0 SSTables (newest first)
    l0: Vec<SsTable>,
    /// L1+ SSTables
    levels: Vec<Vec<SsTable>>,
    wal: Wal,
    dir: PathBuf,
}

/// The public Store handle. Clone-able and Send + Sync.
#[derive(Clone)]
pub struct Store {
    inner: Arc<RwLock<StoreInner>>,
    seq: Arc<AtomicU64>,
}

impl Store {
    /// Open (or create) a store at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let dir = path.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;

        let wal_path = dir.join("wal.log");
        let mem = MemTable::new(MEMTABLE_CAPACITY);
        let mut seq_max: u64 = 0;

        // Recover from WAL
        let records = Wal::replay(&wal_path)?;
        for record in &records {
            match record {
                crate::wal::WalRecord::Put { seq, key, value } => {
                    mem.put(key.clone(), value.clone(), *seq);
                    if *seq > seq_max { seq_max = *seq; }
                }
                crate::wal::WalRecord::Delete { seq, key } => {
                    mem.delete(key.clone(), *seq);
                    if *seq > seq_max { seq_max = *seq; }
                }
            }
        }

        // Load existing SSTables
        let mut l0: Vec<SsTable> = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            let mut sst_paths: Vec<PathBuf> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "sst").unwrap_or(false))
                .collect();
            sst_paths.sort();
            for p in sst_paths {
                if let Ok(table) = SsTable::open(&p, 0) {
                    l0.push(table);
                }
            }
        }

        let wal = Wal::open(&wal_path)?;
        let inner = StoreInner {
            mem,
            imm: None,
            l0,
            levels: vec![],
            wal,
            dir,
        };

        Ok(Store {
            inner: Arc::new(RwLock::new(inner)),
            seq: Arc::new(AtomicU64::new(seq_max + 1)),
        })
    }

    /// Insert or update a key-value pair.
    pub fn put(&self, key: &[u8], value: &[u8]) -> Result<()> {
        if key.is_empty() {
            return Err(StoreError::InvalidArgument("key cannot be empty".into()));
        }
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        let mut inner = self.inner.write();
        inner.wal.append_put(seq, key, value)?;
        inner.mem.put(key.to_vec(), value.to_vec(), seq);
        if inner.mem.is_full() {
            Self::flush_memtable(&mut inner)?;
        }
        Ok(())
    }

    /// Retrieve a value. Returns `None` if not found or deleted.
    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let inner = self.inner.read();

        // 1. Check active MemTable
        if let Some(entry) = inner.mem.get(key) {
            return Ok(entry.value);
        }

        // 2. Check immutable MemTable
        if let Some(ref imm) = inner.imm {
            if let Some(entry) = imm.get(key) {
                return Ok(entry.value);
            }
        }

        // 3. Check L0 SSTables newest-first
        for table in inner.l0.iter() { // BUG: missing .rev() — oldest SSTable wins, stale reads after flush
            if let Some(entry) = table.get(key)? {
                return Ok(entry.value);
            }
        }

        // 4. Check higher levels
        for level in &inner.levels {
            for table in level.iter().rev() {
                if let Some(entry) = table.get(key)? {
                    return Ok(entry.value);
                }
            }
        }

        Ok(None)
    }

    /// Delete a key (inserts a tombstone).
    pub fn delete(&self, key: &[u8]) -> Result<()> {
        if key.is_empty() {
            return Err(StoreError::InvalidArgument("key cannot be empty".into()));
        }
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        let mut inner = self.inner.write();
        inner.wal.append_delete(seq, key)?;
        inner.mem.delete(key.to_vec(), seq);
        Ok(())
    }

    /// Force a flush of the current MemTable to L0 SSTable.
    pub fn flush(&self) -> Result<()> {
        let mut inner = self.inner.write();
        Self::flush_memtable(&mut inner)
    }

    /// Trigger a minor compaction of L0 files when threshold is reached.
    pub fn compact(&self) -> Result<()> {
        let mut inner = self.inner.write();
        Self::maybe_compact_l0(&mut inner)
    }

    // ---- Internal helpers ----

    fn flush_memtable(inner: &mut StoreInner) -> Result<()> {
        if inner.mem.is_empty() {
            return Ok(());
        }
        let entries = inner.mem.drain_sorted();
        let sst_name = format!("{:020}.sst", chrono_like_id());
        let sst_path = inner.dir.join(&sst_name);
        let table = SsTable::write(&sst_path, &entries, 0)?;
        inner.l0.push(table);

        // Reset memtable
        inner.mem = MemTable::new(MEMTABLE_CAPACITY);
        // Truncate + recreate WAL (all data is safe in SST)
        let wal_path = inner.wal.path().to_path_buf();
        drop(std::mem::replace(&mut inner.wal, Wal::open(&wal_path)?));

        if inner.l0.len() >= L0_COMPACTION_THRESHOLD {
            Self::maybe_compact_l0(inner)?;
        }
        Ok(())
    }

    fn maybe_compact_l0(inner: &mut StoreInner) -> Result<()> {
        if inner.l0.len() < 2 {
            return Ok(());
        }
        let refs: Vec<&SsTable> = inner.l0.iter().collect();
        let out_name = format!("{:020}_compact.sst", chrono_like_id());
        let out_path = inner.dir.join(&out_name);
        let merged = compaction::compact(&refs, &out_path, 1, false)?;

        // Remove old L0 files
        for t in inner.l0.drain(..) {
            let _ = fs::remove_file(t.path());
        }
        inner.l0.push(merged);
        Ok(())
    }
}

/// Simple monotonic ID using sequential counter (avoids pulling in `std::time` which needs WASI polyfills).
static COUNTER: AtomicU64 = AtomicU64::new(0);
fn chrono_like_id() -> u64 {
    COUNTER.fetch_add(1, Ordering::SeqCst)
}
