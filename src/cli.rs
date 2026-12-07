//! Bounded local input shared by the CLI and its contract tests.
pub mod comparison;
pub mod comparison_reads;
pub mod comparison_report;
pub mod research;
pub mod research_report;
mod research_text;
use crate::{application::error::Result, domain::error::DomainError};
use serde::de::DeserializeOwned;
use std::{fs::File, io::Read, path::Path};

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    // Inspect before open: opening a FIFO can otherwise wait for a writer before
    // the regular-file check is reached. Recheck the opened handle below as well.
    let metadata = std::fs::metadata(path)
        .map_err(|_| DomainError::invalid("file", "cannot open input file"))?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err(DomainError::invalid("file", "regular file of at most 8 MiB required").into());
    }
    let file =
        File::open(path).map_err(|_| DomainError::invalid("file", "cannot open input file"))?;
    let metadata = file
        .metadata()
        .map_err(|_| DomainError::invalid("file", "cannot inspect input file"))?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err(DomainError::invalid("file", "regular file of at most 8 MiB required").into());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| DomainError::invalid("file", "cannot read input file"))?;
    if bytes.len() as u64 > LIMIT {
        return Err(DomainError::invalid("file", "input exceeds 8 MiB").into());
    }
    serde_json::from_slice(&bytes).map_err(|_| {
        DomainError::invalid("file", "invalid JSON contract; consult input schema").into()
    })
}
