//! Infrastructure deployment topology & 11-capability binding configuration (`dx-deploy.toml`),
//! physically isolated from domain strategy policy (`dx-policy.toml`) per RFC-0006 & RFC-0007.
mod loader;
mod schema;
#[cfg(test)]
mod tests;
mod types;

pub use schema::build_config_enum_catalog;
pub use types::{
    AiAssistantDeployConfig, CapabilityBinding, CapabilityMode, DeployProfile, DxDeployConfig,
    NotificationChannelDeploy, NotificationChannelKind, OpenApiDeployConfig, StorageDeployConfig,
};
