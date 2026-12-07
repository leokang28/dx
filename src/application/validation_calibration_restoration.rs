//! Actual Calibration publication, kept separate from a self-consistent saved document.
use super::{
    validation_calibration_document::ValidationCalibrationDocument,
    validation_calibration_preparation::PreparedValidationCalibration,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// The original physical publication coordinates, never a current writing lease.
/// ```compile_fail
/// let _: dx::application::validation_calibration_restoration::ValidationCalibrationPublication = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct ValidationCalibrationPublication {
    pub(crate) protocol_id: Uuid,
    pub(crate) source_index: usize,
    pub(crate) unit_ordinal: usize,
    pub(crate) content_hash: String,
    pub(crate) generation: i64,
    pub(crate) saved_at: DateTime<Utc>,
    pub(crate) committed_at: DateTime<Utc>,
}
impl ValidationCalibrationPublication {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn generation(&self) -> i64 {
        self.generation
    }
    pub fn saved_at(&self) -> DateTime<Utc> {
        self.saved_at
    }
    pub fn committed_at(&self) -> DateTime<Utc> {
        self.committed_at
    }
}

/// All physical links and the full document have been read in the original input snapshot.
/// Actual observation membership is still checked by the complete source collector.
#[derive(Debug)]
pub struct StoredValidationCalibration {
    pub(crate) document: ValidationCalibrationDocument,
    pub(crate) publication: ValidationCalibrationPublication,
}
impl StoredValidationCalibration {
    pub fn document(&self) -> &ValidationCalibrationDocument {
        &self.document
    }
    pub fn publication(&self) -> &ValidationCalibrationPublication {
        &self.publication
    }
    pub fn retained_bytes(&self) -> usize {
        self.document.retained_bytes() + 1024
    }
}

/// Restored from complete original observations and the actual immutable publication.
/// ```compile_fail
/// let _: dx::application::validation_calibration_restoration::RestoredValidationCalibration = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct RestoredValidationCalibration {
    pub(crate) prepared: PreparedValidationCalibration,
    pub(crate) publication: ValidationCalibrationPublication,
}
impl RestoredValidationCalibration {
    pub fn prepared(&self) -> &PreparedValidationCalibration {
        &self.prepared
    }
    pub fn publication(&self) -> &ValidationCalibrationPublication {
        &self.publication
    }
    pub fn retained_bytes(&self) -> usize {
        self.prepared.retained_bytes() + 1024
    }
}
