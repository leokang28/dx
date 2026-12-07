//! A bounded read of explicitly selected, immutable local inputs. No jobs or source calls.
use super::error::{AppError, Result};
use crate::domain::{
    explanation_inputs::ExplanationInputs,
    explanation_request::{ExplanationRequest, ExplanationRules},
    explanation_result::{ExplanationResult, explain},
};
pub trait ExplanationRepository {
    fn explanation_inputs(
        &self,
        request: &ExplanationRequest,
    ) -> impl Future<Output = Result<ExplanationInputs>> + Send;
}
#[derive(serde::Serialize)]
pub struct ExplanationRulesView {
    pub rules: ExplanationRules,
    pub rule_hash: String,
    pub build_fingerprint: &'static str,
}
pub fn explanation_rules() -> Result<ExplanationRulesView> {
    let rules = ExplanationRules::baseline();
    Ok(ExplanationRulesView {
        rule_hash: rules.content_hash()?,
        rules,
        build_fingerprint: crate::BUILD_FINGERPRINT,
    })
}
pub async fn explain_security(
    store: &impl ExplanationRepository,
    request: &ExplanationRequest,
) -> Result<ExplanationResult> {
    let request = request.normalized()?;
    tokio::time::timeout(
        std::time::Duration::from_secs(ExplanationRules::baseline().timeout_seconds),
        async {
            let input = store.explanation_inputs(&request).await?;
            Ok(explain(&request, &input, crate::BUILD_FINGERPRINT)?)
        },
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}
