use thiserror::Error;
use std::io;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("Corruption detected: {0}")]
    Corruption(String),

    #[error("Key not found")]
    NotFound,

    #[error("Store is closed")]
    Closed,

    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error("Compaction error: {0}")]
    Compaction(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;
