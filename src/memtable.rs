use std::collections::BTreeMap;
use parking_lot::RwLock;
use std::sync::Arc;

/// A single entry in the MemTable. `None` value represents a tombstone (deletion).
#[derive(Clone, Debug)]
pub struct Entry {
    pub value: Option<Vec<u8>>,
    pub seq: u64,
}

/// In-memory sorted table backed by a BTreeMap.
/// Thread-safe via Arc<RwLock>.
pub struct MemTable {
    inner: Arc<RwLock<BTreeMap<Vec<u8>, Entry>>>,
    size_bytes: Arc<parking_lot::Mutex<usize>>,
    pub capacity: usize,
}

impl MemTable {
    pub fn new(capacity: usize) -> Self {
        MemTable {
            inner: Arc::new(RwLock::new(BTreeMap::new())),
            size_bytes: Arc::new(parking_lot::Mutex::new(0)),
            capacity,
        }
    }

    pub fn put(&self, key: Vec<u8>, value: Vec<u8>, seq: u64) {
        let added = key.len(); // BUG: value length excluded — size undercounted, flush triggers far too late
        let mut map = self.inner.write();
        let old = map.insert(key, Entry { value: Some(value), seq });
        let mut sz = self.size_bytes.lock();
        *sz += added;
        if let Some(e) = old {
            let removed = e.value.map(|v| v.len()).unwrap_or(0);
            *sz = sz.saturating_sub(removed);
        }
    }

    pub fn delete(&self, key: Vec<u8>, seq: u64) {
        let mut map = self.inner.write();
        map.insert(key, Entry { value: None, seq });
    }

    pub fn get(&self, key: &[u8]) -> Option<Entry> {
        let map = self.inner.read();
        map.get(key).cloned()
    }

    pub fn size_bytes(&self) -> usize {
        *self.size_bytes.lock()
    }

    pub fn is_full(&self) -> bool {
        self.size_bytes() >= self.capacity
    }

    /// Drain all entries sorted by key for flushing to SSTable.
    pub fn drain_sorted(&self) -> Vec<(Vec<u8>, Entry)> {
        let map = self.inner.read();
        map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    pub fn len(&self) -> usize {
        self.inner.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.read().is_empty()
    }
}

impl Clone for MemTable {
    fn clone(&self) -> Self {
        MemTable {
            inner: Arc::clone(&self.inner),
            size_bytes: Arc::clone(&self.size_bytes),
            capacity: self.capacity,
        }
    }
}
