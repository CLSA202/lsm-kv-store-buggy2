/*!
# LSM-Tree Key-Value Store

A high-performance embedded key-value store with:
- LSM-Tree storage engine (MemTable + SSTables)
- Write-Ahead Log (WAL) for crash recovery
- Concurrent readers via `Arc<RwLock>`
- Compaction (minor + major)
- C-compatible FFI for external test harnesses

## Usage

```rust
use lsmkv::Store;

let store = Store::open("./my_db").unwrap();
store.put(b"hello", b"world").unwrap();
let val = store.get(b"hello").unwrap();
assert_eq!(val, Some(b"world".to_vec()));
```
*/

pub mod error;
pub mod memtable;
pub mod wal;
pub mod sstable;
pub mod store;
pub mod ffi;
pub mod compaction;

pub use store::Store;
pub use error::StoreError;
