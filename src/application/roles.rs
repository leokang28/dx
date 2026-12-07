//! Bounded, read-only role evidence from a selected sealed member run.
use super::error::{AppError, Result};
use crate::domain::{
    role_inputs::RoleInputs,
    role_request::{RoleRequest, RoleRules},
    role_result::{RoleResult, identify_roles},
};
pub trait RoleRepository {
    fn role_inputs(&self, request: &RoleRequest)
    -> impl Future<Output = Result<RoleInputs>> + Send;
}
#[derive(serde::Serialize)]
pub struct RoleRulesView {
    pub rules: RoleRules,
    pub rule_hash: String,
    pub build_fingerprint: &'static str,
}
pub fn role_rules() -> Result<RoleRulesView> {
    let rules = RoleRules::baseline();
    Ok(RoleRulesView {
        rule_hash: rules.content_hash()?,
        rules,
        build_fingerprint: crate::BUILD_FINGERPRINT,
    })
}
pub async fn query_roles(store: &impl RoleRepository, request: &RoleRequest) -> Result<RoleResult> {
    request.validate()?;
    tokio::time::timeout(
        std::time::Duration::from_secs(RoleRules::baseline().timeout_seconds),
        async {
            let input = store.role_inputs(request).await?;
            Ok(identify_roles(request, &input, crate::BUILD_FINGERPRINT)?)
        },
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}
