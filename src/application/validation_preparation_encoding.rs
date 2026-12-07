//! Encode complete actual preparation before acquiring any registration write locks.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_parent_plan::ValidationParentPlan,
    validation_protocol::ValidationProtocolRequest,
    validation_registered_sources::{RegistrationSourceCheck, ValidationRegisteredSources},
    validation_retrospective_sources::ValidationRetrospectiveSources,
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};
use serde::Serialize;
use uuid::Uuid;

pub const VALIDATION_PREPARATION_STORAGE_VERSION: &str = "m4-validation-preparation-storage-v1";
const SCRATCH: usize = 64 * 1024;

/// Borrowed actual proofs. This does not accept decoded caller claims.
#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
pub enum ValidationPreparedSources<'a> {
    Registered(&'a ValidationRegisteredSources),
    Retrospective(&'a ValidationRetrospectiveSources),
}
impl ValidationPreparedSources<'_> {
    pub fn request(&self) -> &ValidationProtocolRequest {
        match self {
            Self::Registered(p) => p.request(),
            Self::Retrospective(p) => p.request(),
        }
    }
    pub fn parent(&self) -> &ValidationParentPlan {
        match self {
            Self::Registered(p) => p.parent(),
            Self::Retrospective(p) => p.parent(),
        }
    }
    fn retained(&self) -> usize {
        match self {
            Self::Registered(p) => p.retained_bytes(),
            Self::Retrospective(p) => p.retained_bytes(),
        }
    }
    fn hash(&self) -> &str {
        match self {
            Self::Registered(p) => p.content_hash(),
            Self::Retrospective(p) => p.content_hash(),
        }
    }
    fn mode(&self) -> &'static str {
        match self {
            Self::Registered(_) => "registered_run",
            Self::Retrospective(_) => "retrospective_review",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationPreparationAnchor {
    ordinal: usize,
    first_manifest_id: Uuid,
    source_index_hash: String,
}
impl ValidationPreparationAnchor {
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn first_manifest_id(&self) -> Uuid {
        self.first_manifest_id
    }
    pub fn source_index_hash(&self) -> &str {
        &self.source_index_hash
    }
}

/// Complete immutable write input, not a committed registration or a preregistration receipt.
/// ```compile_fail
/// let _: dx::application::validation_preparation_encoding::ValidationPreparationEncoding = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(p: &mut dx::application::validation_preparation_encoding::ValidationPreparationEncoding) {
///     p.anchors().clear();
/// }
/// ```
#[derive(Debug)]
pub struct ValidationPreparationEncoding {
    mode: &'static str,
    content: String,
    content_hash: String,
    payload: String,
    parent_plan: String,
    protocol_hash: String,
    plan_hash: String,
    anchors: Vec<ValidationPreparationAnchor>,
    retained: usize,
}
impl ValidationPreparationEncoding {
    pub fn mode(&self) -> &str {
        self.mode
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn payload(&self) -> &str {
        &self.payload
    }
    pub fn parent_plan(&self) -> &str {
        &self.parent_plan
    }
    pub fn protocol_hash(&self) -> &str {
        &self.protocol_hash
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn anchors(&self) -> &[ValidationPreparationAnchor] {
        &self.anchors
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    /// `reserved` includes other live values, excluding the borrowed complete preparation.
    pub fn new(
        prepared: ValidationPreparedSources<'_>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let body = size(&prepared, maximum)?;
        let payload = size(prepared.request(), maximum)?;
        let parent = size(prepared.parent(), maximum)?;
        let output = budget(maximum, &[body, payload, parent, SCRATCH])?;
        // Full original, all encoded strings, encoding workspace and the largest SQLx bind
        // buffer coexist. A later repository must carry this reservation into its own writes.
        encoding_budget(prepared.retained(), output, reserved)?;
        let mut anchors = Vec::new();
        let mut push = |ordinal, first_manifest_id, source_index_hash: &str| -> Result<()> {
            check()?;
            if ordinal != anchors.len() || ordinal + 1 >= prepared.parent().total_stages() {
                return Err(conflict("validation_preparation_source_order").into());
            }
            anchors.push(ValidationPreparationAnchor {
                ordinal,
                first_manifest_id,
                source_index_hash: source_index_hash.into(),
            });
            Ok(())
        };
        match prepared {
            ValidationPreparedSources::Registered(p) => {
                for source in p.sources() {
                    push(
                        source.source_index(),
                        source.first_manifest_id(),
                        source.source_index_hash(),
                    )?;
                }
            }
            ValidationPreparedSources::Retrospective(p) => {
                for source in p.sources() {
                    push(
                        source.source_index(),
                        source.first_manifest_id(),
                        source.source_index_hash(),
                    )?;
                }
            }
        }
        if anchors.len() + 1 != prepared.parent().total_stages() {
            return Err(conflict("validation_preparation_incomplete_sources").into());
        }
        let result = Self {
            mode: prepared.mode(),
            content: encode(&prepared, body, check)?,
            content_hash: prepared.hash().into(),
            payload: encode(prepared.request(), payload, check)?,
            parent_plan: encode(prepared.parent(), parent, check)?,
            protocol_hash: prepared.parent().protocol_hash().into(),
            plan_hash: prepared.parent().content_hash().into(),
            anchors,
            retained: output,
        };
        check()?;
        Ok(result)
    }
}
fn encoding_budget(original: usize, output: usize, reserved: usize) -> Result<usize> {
    budget(
        ValidationRules::baseline().maximum_frozen_bytes,
        &[original, output, output, output, reserved],
    )
}
pub(crate) fn encode(
    value: &impl Serialize,
    expected: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<String> {
    check()?;
    // A growable serialization buffer can retain nearly twice its measured length.
    // Write into the admitted fixed slice so even a size mismatch cannot grow it.
    let mut bytes = vec![0; expected];
    let mut remaining = bytes.as_mut_slice();
    serde_json::to_writer(&mut remaining, value)
        .map_err(|_| conflict("validation_preparation_encoding"))?;
    if !remaining.is_empty() {
        return Err(conflict("validation_preparation_encoding_size").into());
    }
    let output =
        String::from_utf8(bytes).map_err(|_| conflict("validation_preparation_encoding"))?;
    check()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::error::AppError;

    #[test]
    fn encoding_does_not_own_unadmitted_growth_capacity() {
        let value = "x".repeat(1024 * 1024);
        let admitted = size(&value, ValidationRules::baseline().maximum_frozen_bytes).unwrap();
        let encoded = encode(&value, admitted, &|| Ok(())).unwrap();
        assert_eq!(encoded.len(), admitted);
        assert!(
            encoded.capacity() <= admitted,
            "encoding owns {} bytes but admitted only {admitted}",
            encoded.capacity()
        );
    }

    #[test]
    fn one_budget_holds_original_encoded_strings_working_and_driver_buffers() {
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let original = 1000;
        let output = 2000;
        assert_eq!(
            encoding_budget(original, output, maximum - 7000).unwrap(),
            maximum
        );
        assert_eq!(
            encoding_budget(original, output, maximum - 6999)
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        for (original, output, caller) in
            [(usize::MAX, 0, 0), (0, usize::MAX, 0), (0, 0, usize::MAX)]
        {
            assert_eq!(
                encoding_budget(original, output, caller)
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
        }
    }
    #[test]
    fn encoding_keeps_exact_values_unicode_and_missing_distinct_from_zero() {
        let value = serde_json::json!({"price":"1.0000000000000000000000000001","missing":null,"zero":0,"text":"来源\n\""});
        let expected = "{\"missing\":null,\"price\":\"1.0000000000000000000000000001\",\"text\":\"来源\\n\\\"\",\"zero\":0}";
        let count = size(&value, 1024).unwrap();
        assert_eq!(count, expected.len());
        assert_eq!(encode(&value, count, &|| Ok(())).unwrap(), expected);
        assert!(encode(&value, count - 1, &|| Ok(())).is_err());
        assert_eq!(
            encode(&value, count, &|| Err(AppError::WorkTimeout))
                .unwrap_err()
                .code(),
            "work_timeout"
        );
    }
}
