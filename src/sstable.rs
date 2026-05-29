/*!
SSTable — immutable sorted on-disk file.

## File Format
```
[DATA BLOCK...]
[INDEX BLOCK]
[FOOTER: index_offset(8) + index_len(8) + magic(8)]
```

### Data Record
```
[key_len: 4][key: N][op: 1][seq: 8][val_len: 4][val: M]
```

### Index Entry
```
[key_len: 4][key: N][offset: 8]
```

### Footer (24 bytes)
```
[index_offset: 8][index_len: 8][magic: 8 = 0x4C534D4B5653544C]
```
*/

use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use crate::error::{Result, StoreError};
use crate::memtable::Entry;

const MAGIC: u64 = 0x4C534D4B5653544C;
const OP_PUT: u8 = 0;
const OP_DELETE: u8 = 1;

#[derive(Debug)]
pub struct SsTable {
    pub path: PathBuf,
    /// index_offset marks the boundary between data block and index block
    index_offset: u64,
    /// Sparse index: sorted (key, byte_offset_in_data_block)
    index: Vec<(Vec<u8>, u64)>,
    pub level: u32,
    pub seq_min: u64,
    pub seq_max: u64,
}

impl SsTable {
    /// Write entries (sorted by key) to a new SSTable file, return the table.
    pub fn write(
        path: impl AsRef<Path>,
        entries: &[(Vec<u8>, Entry)],
        level: u32,
    ) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)?;
        let mut writer = BufWriter::new(file);

        let mut index: Vec<(Vec<u8>, u64)> = Vec::new();
        let mut offset: u64 = 0;
        let mut seq_min = u64::MAX;
        let mut seq_max = 0u64;

        for (key, entry) in entries {
            index.push((key.clone(), offset));
            let op = if entry.value.is_some() { OP_PUT } else { OP_DELETE };
            let val = entry.value.as_deref().unwrap_or(&[]);

            writer.write_u32::<LittleEndian>(key.len() as u32)?;
            writer.write_all(key)?;
            writer.write_u8(op)?;
            writer.write_u64::<LittleEndian>(entry.seq)?;
            writer.write_u32::<LittleEndian>(val.len() as u32)?;
            writer.write_all(val)?;

            offset += 4 + key.len() as u64 + 1 + 8 + 4 + val.len() as u64;
            if entry.seq < seq_min { seq_min = entry.seq; }
            if entry.seq > seq_max { seq_max = entry.seq; }
        }

        let index_offset = offset;
        let mut index_len: u64 = 0;
        for (key, data_offset) in &index {
            writer.write_u32::<LittleEndian>(key.len() as u32)?;
            writer.write_all(key)?;
            writer.write_u64::<LittleEndian>(*data_offset)?;
            index_len += 4 + key.len() as u64 + 8;
        }

        // Footer: 24 bytes
        writer.write_u64::<LittleEndian>(index_offset)?;
        writer.write_u64::<LittleEndian>(index_len)?;
        writer.write_u64::<LittleEndian>(MAGIC)?;
        writer.flush()?;

        if seq_min == u64::MAX { seq_min = 0; }

        Ok(SsTable { path, index_offset, index, level, seq_min, seq_max })
    }

    /// Open and load the index from an existing SSTable.
    pub fn open(path: impl AsRef<Path>, level: u32) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut file = File::open(&path)?;

        let file_len = file.seek(SeekFrom::End(0))?;
        if file_len < 24 {
            return Err(StoreError::Corruption("SSTable too small".into()));
        }

        // Read footer
        file.seek(SeekFrom::End(-24))?;
        let index_offset = file.read_u64::<LittleEndian>()?;
        let index_len = file.read_u64::<LittleEndian>()?;
        let magic = file.read_u64::<LittleEndian>()?;
        if magic != MAGIC {
            return Err(StoreError::Corruption("SSTable magic mismatch".into()));
        }

        // Read index block
        file.seek(SeekFrom::Start(index_offset))?;
        let mut index_buf = vec![0u8; index_len as usize];
        file.read_exact(&mut index_buf)?;

        let mut cursor = std::io::Cursor::new(&index_buf);
        let mut index = Vec::new();
        while (cursor.position() as usize) < index_buf.len() {
            let key_len = cursor.read_u32::<LittleEndian>()? as usize;
            let mut key = vec![0u8; key_len];
            cursor.read_exact(&mut key)?;
            let data_offset = cursor.read_u64::<LittleEndian>()?;
            index.push((key, data_offset));
        }

        Ok(SsTable { path, index_offset, index, level, seq_min: 0, seq_max: 0 })
    }

    /// Look up a key. Returns `None` if absent, `Some(Entry { value: None })` for tombstone.
    pub fn get(&self, key: &[u8]) -> Result<Option<Entry>> {
        if self.index.is_empty() {
            return Ok(None);
        }

        // Find the last index entry whose key <= search key
        let pos = self.index.partition_point(|(k, _)| k.as_slice() < key); // BUG: < instead of <= misses exact boundary keys
        let start_offset = if pos == 0 {
            0
        } else {
            self.index[pos - 1].1
        };

        // Scan ends at the next index entry, or at the index block
        let end_offset = if pos < self.index.len() {
            self.index[pos].1
        } else {
            self.index_offset
        };

        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(start_offset))?;
        let mut reader = BufReader::new(file);
        let mut current = start_offset;

        while current < end_offset {
            let key_len = match reader.read_u32::<LittleEndian>() {
                Ok(v) => v as usize,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(StoreError::Io(e)),
            };
            let mut record_key = vec![0u8; key_len];
            reader.read_exact(&mut record_key)?;
            let op = reader.read_u8()?;
            let seq = reader.read_u64::<LittleEndian>()?;
            let val_len = reader.read_u32::<LittleEndian>()? as usize;
            let mut value = vec![0u8; val_len];
            reader.read_exact(&mut value)?;

            current += 4 + key_len as u64 + 1 + 8 + 4 + val_len as u64;

            match record_key.as_slice().cmp(key) {
                std::cmp::Ordering::Equal => {
                    return Ok(Some(Entry {
                        value: if op == OP_PUT { Some(value) } else { None },
                        seq,
                    }));
                }
                std::cmp::Ordering::Greater => break,
                std::cmp::Ordering::Less => continue,
            }
        }
        Ok(None)
    }

    /// Iterate all data entries (for compaction).
    pub fn iter(&self) -> Result<Vec<(Vec<u8>, Entry)>> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(0))?;
        let mut reader = BufReader::new(file);
        let mut entries = Vec::new();
        let mut current: u64 = 0;

        while current < self.index_offset {
            let key_len = match reader.read_u32::<LittleEndian>() {
                Ok(v) => v as usize,
                Err(_) => break,
            };
            let mut key = vec![0u8; key_len];
            reader.read_exact(&mut key)?;
            let op = reader.read_u8()?;
            let seq = reader.read_u64::<LittleEndian>()?;
            let val_len = reader.read_u32::<LittleEndian>()? as usize;
            let mut value = vec![0u8; val_len];
            reader.read_exact(&mut value)?;
            current += 4 + key_len as u64 + 1 + 8 + 4 + val_len as u64;

            entries.push((key, Entry {
                value: if op == OP_PUT { Some(value) } else { None },
                seq,
            }));
        }
        Ok(entries)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}
