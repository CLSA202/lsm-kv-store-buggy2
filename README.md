# LSM-Tree Key-Value Store

A high-performance embedded key-value database with an LSM-tree storage engine, write-ahead logging, crash recovery, and concurrent readers/writers — built in Rust.

## Architecture

```
Write path:
  put/delete → WAL (fsync) → MemTable (BTreeMap, 4 MiB)
                                     │ full
                                     ▼
                              Immutable MemTable → SSTable (L0)
                                                        │ ≥4 L0 files
                                                        ▼
                                                   Compaction → L1

Read path:
  MemTable → Immutable MemTable → L0 SSTables (newest→oldest) → L1+
```

### Components

| Component | Description |
|-----------|-------------|
| **MemTable** | In-memory sorted write buffer (`BTreeMap`), 4 MiB capacity |
| **WAL** | Append-only write-ahead log with CRC32 checksums per record |
| **SSTable** | Immutable sorted on-disk files with sparse index + footer |
| **Compaction** | Minor (L0→L1 merge) with tombstone elision at bottom level |
| **FFI** | C-compatible `lsmkv_open/put/get/delete/close` for external harnesses |

## Requirements

- Rust 1.70+ (stable)
- No external system dependencies

## Build

```bash
cargo build --release
```

## Run Tests

```bash
cargo test
```

## CLI Usage

```bash
cargo run --bin lsm-cli -- ./mydb put hello world
cargo run --bin lsm-cli -- ./mydb get hello
cargo run --bin lsm-cli -- ./mydb del hello
```

## Public Rust API

```rust
use lsmkv::Store;

// Open or create a store
let store = Store::open("./my_db")?;

// Write
store.put(b"key", b"value")?;

// Read
let val = store.get(b"key")?;  // Option<Vec<u8>>

// Delete (tombstone)
store.delete(b"key")?;

// Force flush MemTable → SSTable
store.flush()?;

// Trigger compaction
store.compact()?;
```

## C FFI API

```c
#include <stddef.h>

void*  lsmkv_open(const uint8_t* path, size_t path_len);
int    lsmkv_put(void* handle, const uint8_t* key, size_t key_len,
                               const uint8_t* val, size_t val_len);
int    lsmkv_get(void* handle, const uint8_t* key, size_t key_len,
                               uint8_t* out_buf, size_t* out_len);
int    lsmkv_delete(void* handle, const uint8_t* key, size_t key_len);
void   lsmkv_close(void* handle);
```

Returns: `0` = success, `1` = not found (get only), `-1` = error.

## SSTable File Format

```
┌─────────────────────────────────────────────┐
│  DATA BLOCK                                  │
│  [key_len:4][key:N][op:1][seq:8][val_len:4]  │  (repeated)
│  [val:M]                                     │
├─────────────────────────────────────────────┤
│  INDEX BLOCK                                 │
│  [key_len:4][key:N][data_offset:8]           │  (sparse index)
├─────────────────────────────────────────────┤
│  FOOTER (24 bytes)                           │
│  [index_offset:8][index_len:8][magic:8]      │
└─────────────────────────────────────────────┘
Magic = 0x4C534D4B5653544C ("LSMKVSLT")
```

## WAL Record Format

```
[CRC32:4][seq:8][op:1][key_len:4][key:N][val_len:4][val:M]
op: 0 = Put, 1 = Delete
```

## Design Decisions

- **Ownership-safe concurrency**: `Arc<RwLock<StoreInner>>` gives many concurrent readers, one writer — leveraging Rust's borrow checker to prevent data races at compile time.
- **WAL before MemTable**: Every write is durable to disk before the in-memory structure is updated, ensuring crash recovery is complete.
- **Sparse index**: Full per-key index in memory for prototype correctness; a production version would use one entry per 4 KiB block.
- **CRC32 checksums**: Each WAL record includes a checksum. Corrupt trailing records (from a crash mid-write) are silently truncated rather than rejecting the entire log.
- **Tombstones**: Deletions write a sentinel `None` entry. Tombstones are kept through L0 compaction and only dropped at the bottom level to ensure deletes are not "un-deleted" by an older SSTable.

## Configuration (Environment Variables)

| Variable | Default | Description |
|----------|---------|-------------|
| `RUST_LOG` | `warn` | Log verbosity (`error`, `warn`, `info`, `debug`, `trace`) |

## What I Would Change for Production

1. **Block-level sparse index** (every 4 KiB block) instead of per-key
2. **Bloom filters** per SSTable to skip disk reads for missing keys
3. **Block compression** (LZ4/Snappy) in SSTable data blocks
4. **Levelled compaction policy** (LevelDB/RocksDB style L0→L1→…)
5. **Async I/O** with `tokio::fs` for non-blocking flushes
6. **Configurable WAL sync policy** (fsync per write vs. group commit)
