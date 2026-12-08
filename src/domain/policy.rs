//! Deterministic canonical content hashing for sealed post-close artifacts.
use super::error::{DomainError, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// JSON objects are recursively ordered by serde_json's BTreeMap representation.
pub fn content_hash<T: Serialize>(value: &T) -> Result<String> {
    let value = serde_json::to_value(value)
        .map_err(|_| DomainError::invalid("hash", "cannot serialize content"))?;
    let bytes = serde_json::to_vec(&value)
        .map_err(|_| DomainError::invalid("hash", "cannot serialize content"))?;
    Ok(raw_hash(&bytes))
}

pub fn raw_hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_hash_is_key_order_independent() {
        assert_eq!(
            content_hash(&serde_json::json!({"a": 1, "b": 2})).unwrap(),
            content_hash(&serde_json::json!({"b": 2, "a": 1})).unwrap()
        );
    }
}
