/*!
Write-Ahead Log for crash recovery.

## Record Format
```
[CRC32: 4 bytes][seq: 8 bytes][op: 1 byte][key_len: 4 bytes][key: N bytes][val_len: 4 bytes][val: M bytes]
```
op: 0 = Put, 1 = Delete
*/

use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use crc32fast::Hasher;

use crate::error::{Result, StoreError};

const OP_PUT: u8 = 0;
const OP_DELETE: u8 = 1;

pub struct Wal {
    writer: BufWriter<File>,
    path: PathBuf,
}

#[derive(Debug, Clone)]
pub enum WalRecord {
    Put { seq: u64, key: Vec<u8>, value: Vec<u8> },
    Delete { seq: u64, key: Vec<u8> },
}

impl WalRecord {
    pub fn seq(&self) -> u64 {
        match self {
            WalRecord::Put { seq, .. } => *seq,
            WalRecord::Delete { seq, .. } => *seq,
        }
    }
}

impl Wal {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        Ok(Wal {
            writer: BufWriter::new(file),
            path,
        })
    }

    pub fn append_put(&mut self, seq: u64, key: &[u8], value: &[u8]) -> Result<()> {
        let record = Self::encode_record(OP_PUT, seq, key, Some(value));
        self.writer.write_all(&record)?;
        self.writer.flush()?;
        Ok(())
    }

    pub fn append_delete(&mut self, seq: u64, key: &[u8]) -> Result<()> {
        let record = Self::encode_record(OP_DELETE, seq, key, None);
        self.writer.write_all(&record)?;
        self.writer.flush()?;
        Ok(())
    }

    pub fn sync(&mut self) -> Result<()> {
        self.writer.flush()?;
        self.writer.get_ref().sync_all()?;
        Ok(())
    }

    fn encode_record(op: u8, seq: u64, key: &[u8], value: Option<&[u8]>) -> Vec<u8> {
        let val_bytes = value.unwrap_or(&[]);
        let mut payload = Vec::with_capacity(13 + key.len() + val_bytes.len());
        payload.write_u64::<LittleEndian>(seq).unwrap();
        payload.write_u8(op).unwrap();
        payload.write_u32::<LittleEndian>(key.len() as u32).unwrap();
        payload.extend_from_slice(key);
        payload.write_u32::<LittleEndian>(val_bytes.len() as u32).unwrap();
        payload.extend_from_slice(val_bytes);

        let mut hasher = Hasher::new();
        hasher.update(&payload);
        let crc = hasher.finalize();

        let mut record = Vec::with_capacity(4 + payload.len());
        record.write_u32::<LittleEndian>(crc).unwrap();
        record.extend(payload);
        record
    }

    /// Replay the WAL from disk, returning all valid records.
    pub fn replay(path: impl AsRef<Path>) -> Result<Vec<WalRecord>> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(vec![]);
        }
        let file = File::open(path)?;
        let mut reader = BufReader::new(file);
        let mut records = Vec::new();

        loop {
            let crc = match reader.read_u32::<LittleEndian>() {
                Ok(v) => v,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(StoreError::Io(e)),
            };
            let seq = reader.read_u64::<LittleEndian>()?;
            let op = reader.read_u8()?;
            let key_len = reader.read_u32::<LittleEndian>()? as usize;
            let mut key = vec![0u8; key_len];
            reader.read_exact(&mut key)?;
            let val_len = reader.read_u32::<LittleEndian>()? as usize;
            let mut value = vec![0u8; val_len];
            reader.read_exact(&mut value)?;

            // Verify CRC
            let mut payload = Vec::with_capacity(13 + key_len + val_len);
            payload.write_u64::<LittleEndian>(seq).unwrap();
            payload.write_u8(op).unwrap();
            payload.write_u32::<LittleEndian>(key_len as u32).unwrap();
            payload.extend_from_slice(&key);
            payload.write_u32::<LittleEndian>(val_len as u32).unwrap();
            payload.extend_from_slice(&value);
            let mut hasher = Hasher::new();
            hasher.update(&payload);
            if hasher.finalize() == crc { // BUG: inverted — accepts corrupt records, truncates valid ones
                log::warn!("WAL: CRC mismatch, truncating at corrupt record");
                break;
            }

            let record = if op == OP_PUT {
                WalRecord::Put { seq, key, value }
            } else {
                WalRecord::Delete { seq, key }
            };
            records.push(record);
        }
        Ok(records)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}
