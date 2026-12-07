//! Named fixed-read requests shared by command and HTTP transports.
use super::{
    comparison_pages::{ComparisonExclusionFilter, ComparisonPageRequest},
    comparison_queries::ComparisonReadContext,
    error::Result,
};
use crate::domain::research_capabilities::ResearchBaseline;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonModelReadRequest {
    pub context: ComparisonReadContext,
    pub baseline: ResearchBaseline,
}
impl ComparisonModelReadRequest {
    pub fn validate(&self) -> Result<()> {
        self.context.validate()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonExclusionReadRequest {
    pub context: ComparisonReadContext,
    pub input_page: usize,
    #[serde(default)]
    pub filter: ComparisonExclusionFilter,
}
impl ComparisonExclusionReadRequest {
    pub fn validate(&self) -> Result<()> {
        ComparisonPageRequest {
            context: self.context.clone(),
            input_page: self.input_page,
        }
        .validate()
    }
}
