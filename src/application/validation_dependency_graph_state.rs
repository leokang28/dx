//! Move the complete graph between owners without retaining temporary inventory borrows.
use super::*;
use crate::application::validation_registered_sources::RegistrationSourceCheck;

/// Complete original groups and fixed representatives. Restoring requires the same authentic
/// complete inventory; serialized claims cannot construct this continuation.
/// ```compile_fail
/// let _: dx::application::validation_dependency_graph::ValidationDependencyGraphState = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationDependencyGraphState {
    version: &'static str,
    inventory_hash: String,
    graph: ValidationDependencyGraph,
    scopes: ValidationDependencyScopes,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}

impl ValidationCompleteDependencyGraph<'_, '_> {
    /// Consumes the graph, retaining every original group, representative and work counter.
    /// `reserved` excludes this graph and its borrowed inventory, which remain charged here.
    pub fn into_state(
        self,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationDependencyGraphState> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        budget(
            maximum,
            &[reserved, self.retained, self.inventory_hash.len(), SCRATCH],
        )?;
        let retained = self
            .retained
            .checked_sub(self.inventory.retained_bytes())
            .ok_or_else(|| conflict("validation_dependency_state_workspace"))?;
        let result = ValidationDependencyGraphState {
            version: self.version,
            inventory_hash: self.inventory_hash.to_owned(),
            graph: self.graph,
            scopes: self.scopes,
            content_hash: self.content_hash,
            retained,
        };
        check()?;
        Ok(result)
    }
}

impl ValidationDependencyGraphState {
    /// Excludes the complete inventory, which the caller must retain separately.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// Rebinds to a complete original inventory without regrouping or choosing new representatives.
    /// `reserved` covers other live material, excluding this state and `inventory`.
    pub fn resume<'i, 'p>(
        self,
        inventory: &'i ValidationDependencyInventory<'p>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationCompleteDependencyGraph<'i, 'p>> {
        check()?;
        if self.inventory_hash != inventory.content_hash() {
            return Err(conflict("validation_dependency_state_inventory").into());
        }
        let retained = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[inventory.retained_bytes(), self.retained],
        )?;
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, retained, SCRATCH],
        )?;
        let result = ValidationCompleteDependencyGraph {
            version: self.version,
            inventory_hash: inventory.content_hash(),
            graph: self.graph,
            scopes: self.scopes,
            content_hash: self.content_hash,
            inventory,
            retained,
        };
        check()?;
        Ok(result)
    }
}
