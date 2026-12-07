//! Complete frozen document integrity, not physical source or registration authority.
use super::{
    comparison_samples::size, comparison_summary_preparation::budget, error::Result,
    history_inputs::capacity, validation_parent_plan::ValidationParentPlan,
    validation_preparation_encoding::VALIDATION_PREPARATION_STORAGE_VERSION,
    validation_protocol::ValidationProtocolRequest,
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::domain::{
    episode_contract::digest, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::{Serialize, ser::SerializeMap};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Write;

#[path = "validation_preparation_document_decode.rs"]
pub(crate) mod decode;
#[path = "validation_preparation_document_sources.rs"]
mod sources;
const SCRATCH: usize = 64 * 1024;
// Rust 1.97.1's BTree nodes have 11 key/value slots and 12 child pointers;
// non-root nodes hold at least five entries. String/Value nodes measure 632/728
// bytes on the pinned target. Keep headroom and re-audit on toolchain/map changes.
const OBJECT_NODE_BYTES: usize = 1024;
const OBJECT_NODE_MIN_ENTRIES: usize = 5;
const _: () = {
    assert!(
        std::mem::size_of::<serde_json::Map<String, Value>>()
            == std::mem::size_of::<std::collections::BTreeMap<String, Value>>()
    );
    assert!(std::mem::align_of::<String>() <= std::mem::align_of::<usize>());
    assert!(std::mem::align_of::<Value>() <= std::mem::align_of::<usize>());
    // Four pointer-widths cover the parent pointer, indexes and header padding.
    assert!(
        4 * std::mem::size_of::<usize>()
            + 11 * (std::mem::size_of::<String>() + std::mem::size_of::<Value>())
            + 12 * std::mem::size_of::<usize>()
            <= OBJECT_NODE_BYTES
    );
};

/// Claims supplied by storage. These acquire physical meaning only after the repository
/// verifies the original job, complete relational inventory and database clocks.
pub struct ValidationPreparationDocumentIdentity<'a> {
    pub storage_version: &'a str,
    pub source_mode: &'a str,
    pub content_hash: &'a str,
    pub canonical_bytes: usize,
    pub protocol_hash: &'a str,
    pub plan_hash: &'a str,
    pub build_fingerprint: &'a str,
}

/// Checked complete data, never interchangeable with an actual preparation or receipt.
/// ```compile_fail
/// let _: dx::application::validation_preparation_document::ValidationPreparationDocument = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(p: &mut dx::application::validation_preparation_document::ValidationPreparationDocument) {
///     p.content()["sources"] = serde_json::json!([]);
/// }
/// ```
/// ```compile_fail
/// fn grant(p: dx::application::validation_preparation_document::ValidationPreparationDocument) -> dx::application::validation_registered_sources::ValidationRegisteredSources { p }
/// ```
#[derive(Debug)]
pub struct ValidationPreparationDocument {
    content: Value,
    request: Box<ValidationProtocolRequest>,
    parent: Box<ValidationParentPlan>,
    retained: usize,
}
impl Serialize for ValidationPreparationDocument {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.content.serialize(serializer)
    }
}
impl ValidationPreparationDocument {
    /// Admit the complete database text before fetching it. The caller also reserves its
    /// other live values; this allowance includes the driver buffer and JSON string scratch.
    pub fn admit_text(bytes: usize, reserved: usize) -> Result<()> {
        space(&[reserved, bytes, bytes, bytes, SCRATCH]).map(|_| ())
    }

    /// Decode original text only after a non-allocating tree-size pass admits all live
    /// decode/verification workspace. The owned text is released before typed verification.
    /// This remains data validation, not proof of physical registration.
    pub fn decode(
        content: String,
        identity: ValidationPreparationDocumentIdentity<'_>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        let value = decode::decode(&content, reserved, check)?;
        drop(content);
        Self::verify(value, identity, reserved, check)
    }

    pub fn content(&self) -> &Value {
        &self.content
    }
    pub fn request(&self) -> &ValidationProtocolRequest {
        &self.request
    }
    pub fn parent(&self) -> &ValidationParentPlan {
        &self.parent
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    /// The caller admits input read/decode space before supplying the owned JSON tree.
    /// `reserved` excludes this tree but includes all other still-live caller data.
    pub fn verify(
        content: Value,
        identity: ValidationPreparationDocumentIdentity<'_>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let held = tree_space(&content, check)?;
        let encoded = size(&content, maximum)?;
        // Original tree, one current decoded source, normalization and canonical hash workspace.
        space(&[reserved, held, held, held, encoded, encoded, SCRATCH])?;
        if identity.storage_version != VALIDATION_PREPARATION_STORAGE_VERSION
            || encoded != identity.canonical_bytes
            || !digest(identity.content_hash)
            || !digest(identity.protocol_hash)
            || !digest(identity.plan_hash)
            || !digest(identity.build_fingerprint)
        {
            return Err(conflict("validation_preparation_document_identity").into());
        }
        let version = match identity.source_mode {
            "registered_run" => {
                keys(
                    &content,
                    &[
                        "version",
                        "request",
                        "parent",
                        "sources",
                        "observed_physical_candidates",
                        "observed_scenario_candidates",
                        "content_hash",
                    ],
                )?;
                "m4-validation-registered-sources-v1"
            }
            "retrospective_review" => {
                keys(
                    &content,
                    &[
                        "version",
                        "request",
                        "parent",
                        "sources",
                        "scenarios",
                        "coverage",
                        "planning_inventory_hash",
                        "content_hash",
                    ],
                )?;
                "m4-validation-retrospective-sources-v1"
            }
            _ => return Err(conflict("validation_preparation_document_mode").into()),
        };
        root(&content, version, check)?;
        if string(&content["content_hash"])? != identity.content_hash {
            return Err(conflict("validation_preparation_document_root").into());
        }
        let request: Box<ValidationProtocolRequest> = Box::new(typed(&content["request"])?);
        if json(&request.normalized()?)? != content["request"] {
            return Err(conflict("validation_preparation_document_normalization").into());
        }
        let parent = Box::new(ValidationParentPlan::new(
            &request,
            identity.build_fingerprint,
            0,
            space(&[reserved, held, held, encoded, SCRATCH])?,
            check,
        )?);
        if parent.protocol_hash() != identity.protocol_hash
            || parent.content_hash() != identity.plan_hash
            || json(parent.as_ref())? != content["parent"]
        {
            return Err(conflict("validation_preparation_document_parent").into());
        }
        sources::verify(&content, &request, &parent, identity.source_mode, check)?;
        let retained = space(&[
            held,
            size(request.as_ref(), maximum)? * 4,
            parent.retained_bytes(),
            SCRATCH,
        ])?;
        space(&[reserved, retained])?;
        check()?;
        Ok(Self {
            content,
            request,
            parent,
            retained,
        })
    }
}

fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn typed<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T> {
    T::deserialize(value).map_err(|_| conflict("validation_preparation_document_shape").into())
}
fn complete<T: serde::de::DeserializeOwned + Serialize>(value: &Value) -> Result<T> {
    let decoded: T = typed(value)?;
    if json(&decoded)? != *value {
        return Err(conflict("validation_preparation_document_shape").into());
    }
    Ok(decoded)
}
fn json(value: &impl Serialize) -> Result<Value> {
    serde_json::to_value(value)
        .map_err(|_| conflict("validation_preparation_document_shape").into())
}
pub(crate) fn string(value: &Value) -> Result<&str> {
    value
        .as_str()
        .ok_or_else(|| conflict("validation_preparation_document_string").into())
}
pub(crate) fn number(value: &Value) -> Result<usize> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| conflict("validation_preparation_document_number").into())
}
pub(crate) fn array(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| conflict("validation_preparation_document_array").into())
}
pub(crate) fn keys(value: &Value, names: &[&str]) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| conflict("validation_preparation_document_object"))?;
    if object.len() != names.len() || names.iter().any(|n| !object.contains_key(*n)) {
        return Err(conflict("validation_preparation_document_fields").into());
    }
    Ok(())
}
pub(crate) fn root(value: &Value, version: &str, check: RegistrationSourceCheck<'_>) -> Result<()> {
    if value["version"] != version
        || !digest(string(&value["content_hash"])?)
        || hash(&(version, EmptyRoot(value)), check)? != value["content_hash"]
    {
        return Err(conflict("validation_preparation_document_nested_root").into());
    }
    Ok(())
}

/// The input is already a sorted JSON object; override only the original blank-root field.
struct EmptyRoot<'a>(&'a Value);
impl Serialize for EmptyRoot<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let object = self
            .0
            .as_object()
            .ok_or_else(|| serde::ser::Error::custom("object required"))?;
        let mut map = serializer.serialize_map(Some(object.len()))?;
        for (key, value) in object {
            if key == "content_hash" {
                map.serialize_entry(key, "")?;
            } else {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

/// Used only for already canonical JSON and explicitly sorted projections, not arbitrary structs.
pub(crate) fn hash(value: &impl Serialize, check: RegistrationSourceCheck<'_>) -> Result<String> {
    struct Writer<'a> {
        hash: Sha256,
        bytes: usize,
        maximum: usize,
        check: RegistrationSourceCheck<'a>,
        error: Option<super::error::AppError>,
    }
    impl Write for Writer<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let result = (self.check)().and_then(|()| {
                self.bytes = self
                    .bytes
                    .checked_add(bytes.len())
                    .filter(|n| *n <= self.maximum)
                    .ok_or_else(|| capacity("validation_preparation_hash_workspace"))?;
                Ok(())
            });
            if let Err(e) = result {
                self.error = Some(e);
                return Err(std::io::Error::other("validation preparation interrupted"));
            }
            self.hash.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Writer {
        hash: Sha256::new(),
        bytes: 0,
        maximum: ValidationRules::baseline().maximum_frozen_bytes,
        check,
        error: None,
    };
    let result = serde_json::to_writer(&mut writer, value);
    if let Some(e) = writer.error {
        return Err(e);
    }
    result.map_err(|_| conflict("validation_preparation_document_hash"))?;
    check()?;
    Ok(hex::encode(writer.hash.finalize()))
}

/// Conservative live JSON allocation accounting. BTree node headroom is charged separately
/// from key/string capacities; array spare capacity is included. No whole-tree clone is needed.
pub(crate) fn tree_space(value: &Value, check: RegistrationSourceCheck<'_>) -> Result<usize> {
    tree_space_at(value, 0, check)
}
fn tree_space_at(value: &Value, depth: usize, check: RegistrationSourceCheck<'_>) -> Result<usize> {
    check()?;
    if depth > 128 {
        return Err(capacity("validation_preparation_tree_depth").into());
    }
    let mut total = std::mem::size_of::<Value>();
    match value {
        Value::String(s) => total = space(&[total, s.capacity()])?,
        Value::Array(a) => {
            total = space(&[
                total,
                a.capacity()
                    .checked_mul(std::mem::size_of::<Value>())
                    .ok_or_else(|| capacity("validation_preparation_tree"))?,
            ])?;
            for v in a {
                total = space(&[total, tree_space_at(v, depth + 1, check)?])?;
            }
        }
        Value::Object(m) => {
            // Same node bound as the decoder's allocation-free measurement pass.
            total = space(&[
                total,
                (1 + m.len() / OBJECT_NODE_MIN_ENTRIES)
                    .checked_mul(OBJECT_NODE_BYTES)
                    .ok_or_else(|| capacity("validation_preparation_tree"))?,
            ])?;
            for (key, v) in m {
                total = space(&[total, key.capacity(), tree_space_at(v, depth + 1, check)?])?;
            }
        }
        Value::Number(n) if !n.is_i64() && !n.is_u64() => {
            return Err(conflict("validation_preparation_document_float").into());
        }
        _ => {}
    }
    Ok(total)
}

#[cfg(test)]
#[path = "validation_preparation_document_tests.rs"]
mod tests;
