//! Infrastructure deployment topology & 11-capability binding configuration (`dx-deploy.toml`),
//! physically isolated from domain strategy policy (`dx-policy.toml`) per RFC-0006 & RFC-0007.
use crate::{
    application::error::{AppError, Result},
    domain::error::DomainError,
    infrastructure::ports::CapabilityId,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DeployProfile {
    L0,
    L1,
    #[default]
    L2,
    #[serde(rename = "custom")]
    Custom,
}

impl DeployProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::L0 => "L0",
            Self::L1 => "L1",
            Self::L2 => "L2",
            Self::Custom => "custom",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "l0" => Some(Self::L0),
            "l1" => Some(Self::L1),
            "l2" => Some(Self::L2),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityMode {
    #[default]
    Disabled,
    Managed,
    External,
}

impl CapabilityMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Managed => "managed",
            Self::External => "external",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CapabilityBinding {
    pub mode: CapabilityMode,
    pub provider: String,
    pub url: Option<String>,
    pub auth_header: Option<String>,
    /// Environment variable name holding the secret token (never store raw secret in TOML).
    pub token_env: Option<String>,
    pub timeout_secs: u64,
    pub max_retries: u8,
    pub circuit_breaker_threshold: u32,
    pub circuit_breaker_cooldown_secs: u64,
    pub stale_after_hours: Option<u64>,
    pub fallback_news_db: bool,
    pub env_file: Option<String>,
    /// Optional explicit toggle for legacy `$$ -> $` source password decoding (opt-in only).
    pub legacy_dollar_escape: bool,
}

impl Default for CapabilityBinding {
    fn default() -> Self {
        Self {
            mode: CapabilityMode::Disabled,
            provider: "none".into(),
            url: None,
            auth_header: Some("Authorization".into()),
            token_env: None,
            timeout_secs: 20,
            max_retries: 2,
            circuit_breaker_threshold: 5,
            circuit_breaker_cooldown_secs: 30,
            stale_after_hours: None,
            fallback_news_db: false,
            env_file: None,
            legacy_dollar_escape: true,
        }
    }
}

impl CapabilityBinding {
    pub fn resolved_token(&self) -> Option<String> {
        let env_name = self.token_env.as_deref()?.trim();
        if env_name.is_empty() {
            return None;
        }
        std::env::var(env_name)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OpenApiDeployConfig {
    pub local_only: bool,
    pub tokens_file: Option<String>,
    pub rate_limit_per_min: u32,
}

impl Default for OpenApiDeployConfig {
    fn default() -> Self {
        Self {
            local_only: true,
            tokens_file: None,
            rate_limit_per_min: 120,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NotificationChannelDeploy {
    pub kind: String, // "feishu" | "wecom" | "webhook"
    pub name: String,
    pub enabled: bool,
    pub url_env: Option<String>,
    pub url: Option<String>,
    pub secret_env: Option<String>,
    pub cooldown_secs: u64,
}

impl Default for NotificationChannelDeploy {
    fn default() -> Self {
        Self {
            kind: "webhook".into(),
            name: "default".into(),
            enabled: false,
            url_env: None,
            url: None,
            secret_env: None,
            cooldown_secs: 1800,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DxDeployConfig {
    pub deploy_profile: DeployProfile,
    pub capabilities: BTreeMap<String, CapabilityBinding>,
    pub open_api: OpenApiDeployConfig,
    pub notifications: Vec<NotificationChannelDeploy>,
}

impl Default for DxDeployConfig {
    fn default() -> Self {
        Self::from_profile(DeployProfile::L2)
    }
}

impl DxDeployConfig {
    pub fn from_profile(profile: DeployProfile) -> Self {
        let mut caps = BTreeMap::new();
        let enable_l1 = matches!(profile, DeployProfile::L1 | DeployProfile::L2);
        let enable_l2 = matches!(profile, DeployProfile::L2);

        caps.insert(
            CapabilityId::MarketDaily.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::External,
                provider: "sql_view".into(),
                timeout_secs: 15,
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::PostCloseMinute.as_str().into(),
            CapabilityBinding {
                mode: if enable_l1 {
                    CapabilityMode::External
                } else {
                    CapabilityMode::Disabled
                },
                provider: "sql_view".into(),
                timeout_secs: 20,
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::AuxShortTerm.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::Disabled,
                provider: "none".into(),
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::ConceptCatalog.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::Managed,
                provider: "local_catalog".into(),
                stale_after_hours: Some(96),
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::ConceptKpMirror.as_str().into(),
            CapabilityBinding {
                mode: if enable_l2 {
                    CapabilityMode::Managed
                } else {
                    CapabilityMode::Disabled
                },
                provider: "knowledge_platform_v2".into(),
                url: enable_l2.then(|| "http://127.0.0.1:18090".into()),
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::NewsFeedWindow.as_str().into(),
            CapabilityBinding {
                mode: if enable_l1 {
                    CapabilityMode::Managed
                } else {
                    CapabilityMode::Disabled
                },
                provider: "news_feed_v1".into(),
                url: enable_l1.then(|| "http://127.0.0.1:18040".into()),
                fallback_news_db: enable_l1,
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::NewsCdcStream.as_str().into(),
            CapabilityBinding {
                mode: if enable_l1 {
                    CapabilityMode::Managed
                } else {
                    CapabilityMode::Disabled
                },
                provider: "news_feed_v1".into(),
                url: enable_l1.then(|| "http://127.0.0.1:18040".into()),
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::RagThemeMemberSearch.as_str().into(),
            CapabilityBinding {
                mode: if enable_l2 {
                    CapabilityMode::Managed
                } else {
                    CapabilityMode::Disabled
                },
                provider: "knowledge_platform_v2".into(),
                url: enable_l2.then(|| "http://127.0.0.1:18090".into()),
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::RagSimilarNews.as_str().into(),
            CapabilityBinding {
                mode: if enable_l2 {
                    CapabilityMode::Managed
                } else {
                    CapabilityMode::Disabled
                },
                provider: "knowledge_platform_v2".into(),
                url: enable_l2.then(|| "http://127.0.0.1:18090".into()),
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::LlmL2Extract.as_str().into(),
            CapabilityBinding {
                mode: if enable_l2 {
                    CapabilityMode::Managed
                } else {
                    CapabilityMode::Disabled
                },
                provider: "knowledge_platform_v2".into(),
                url: enable_l2.then(|| "http://127.0.0.1:18090".into()),
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::NotifyDispatch.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::Disabled,
                provider: "webhook".into(),
                ..CapabilityBinding::default()
            },
        );

        Self {
            deploy_profile: profile,
            capabilities: caps,
            open_api: OpenApiDeployConfig::default(),
            notifications: Vec::new(),
        }
    }

    pub fn binding(&self, id: CapabilityId) -> CapabilityBinding {
        self.capabilities
            .get(id.as_str())
            .cloned()
            .unwrap_or_default()
    }

    pub fn smoke_validate(&self) -> std::result::Result<(), Vec<String>> {
        let mut errs = Vec::new();
        for (id, b) in &self.capabilities {
            if CapabilityId::from_str_id(id).is_none() {
                errs.push(format!("unknown capability id {id:?}"));
            }
            if !(1..=120).contains(&b.timeout_secs) {
                errs.push(format!("capability {id}: timeout_secs must be in 1..=120"));
            }
            if b.max_retries > 5 {
                errs.push(format!("capability {id}: max_retries must be <= 5"));
            }
            if !(1..=50).contains(&b.circuit_breaker_threshold) {
                errs.push(format!(
                    "capability {id}: circuit_breaker_threshold must be in 1..=50"
                ));
            }
            if !(5..=600).contains(&b.circuit_breaker_cooldown_secs) {
                errs.push(format!(
                    "capability {id}: circuit_breaker_cooldown_secs must be in 5..=600"
                ));
            }
            if let Some(ref url) = b.url {
                let t = url.trim();
                if !t.is_empty() && !t.starts_with("http://") && !t.starts_with("https://") {
                    errs.push(format!(
                        "capability {id}: url must start with http:// or https://"
                    ));
                }
            }
        }
        if self.open_api.rate_limit_per_min == 0 {
            errs.push("open_api.rate_limit_per_min must be >= 1".into());
        }
        for n in &self.notifications {
            if !matches!(n.kind.as_str(), "feishu" | "wecom" | "webhook") {
                errs.push(format!(
                    "notification {:?}: unsupported kind {:?}",
                    n.name, n.kind
                ));
            }
        }
        if errs.is_empty() { Ok(()) } else { Err(errs) }
    }

    /// Apply explicit environment overrides on top of file/profile defaults.
    pub fn apply_env_overrides(&mut self) {
        if let Ok(raw) = std::env::var("DX_NEWS_FEED_URL") {
            let url = raw.trim().to_string();
            if !url.is_empty() {
                for id in [CapabilityId::NewsFeedWindow, CapabilityId::NewsCdcStream] {
                    if let Some(b) = self.capabilities.get_mut(id.as_str())
                        && b.mode != CapabilityMode::Disabled
                    {
                        b.url = Some(url.clone());
                    }
                }
            }
        }
        if let Ok(raw) = std::env::var("DX_KNOWLEDGE_URL") {
            let url = raw.trim().to_string();
            if !url.is_empty() {
                for id in [
                    CapabilityId::ConceptKpMirror,
                    CapabilityId::RagThemeMemberSearch,
                    CapabilityId::RagSimilarNews,
                    CapabilityId::LlmL2Extract,
                ] {
                    if let Some(b) = self.capabilities.get_mut(id.as_str())
                        && b.mode != CapabilityMode::Disabled
                    {
                        b.url = Some(url.clone());
                    }
                }
            }
        }
        if let Ok(raw) = std::env::var("DX_L2_EXTRACT_ENABLED") {
            let disabled = matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off"
            );
            if disabled
                && let Some(b) = self
                    .capabilities
                    .get_mut(CapabilityId::LlmL2Extract.as_str())
            {
                b.mode = CapabilityMode::Disabled;
            }
        }
        if let Ok(raw) = std::env::var("DX_OPEN_API_TOKENS_FILE")
            && !raw.trim().is_empty()
        {
            self.open_api.tokens_file = Some(raw.trim().to_string());
        }
        if let Ok(raw) = std::env::var("DX_OPEN_API_LOCAL_ONLY") {
            self.open_api.local_only = !matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off"
            );
        }
        if let Ok(raw) = std::env::var("DX_NOTIFY_FEISHU_WEBHOOK")
            && !raw.trim().is_empty()
            && !self.notifications.iter().any(|n| n.kind == "feishu")
        {
            self.notifications.push(NotificationChannelDeploy {
                kind: "feishu".into(),
                name: "env-feishu".into(),
                enabled: true,
                url_env: Some("DX_NOTIFY_FEISHU_WEBHOOK".into()),
                url: None,
                secret_env: std::env::var("DX_NOTIFY_FEISHU_SECRET")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(|_| "DX_NOTIFY_FEISHU_SECRET".into()),
                cooldown_secs: 1800,
            });
            if let Some(b) = self
                .capabilities
                .get_mut(CapabilityId::NotifyDispatch.as_str())
            {
                b.mode = CapabilityMode::External;
            }
        }
        if let Ok(raw) = std::env::var("DX_NOTIFY_WECOM_WEBHOOK")
            && !raw.trim().is_empty()
            && !self.notifications.iter().any(|n| n.kind == "wecom")
        {
            self.notifications.push(NotificationChannelDeploy {
                kind: "wecom".into(),
                name: "env-wecom".into(),
                enabled: true,
                url_env: Some("DX_NOTIFY_WECOM_WEBHOOK".into()),
                url: None,
                secret_env: None,
                cooldown_secs: 1800,
            });
            if let Some(b) = self
                .capabilities
                .get_mut(CapabilityId::NotifyDispatch.as_str())
            {
                b.mode = CapabilityMode::External;
            }
        }
    }

    /// Load deploy configuration from explicit path or `DX_DEPLOY_FILE` (fail-closed on error),
    /// or initialize from `DX_DEPLOY_PROFILE` (`L0` | `L1` | `L2`, default `L2`).
    pub fn load(explicit_path: Option<&Path>) -> Result<Self> {
        let env_file = std::env::var("DX_DEPLOY_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let chosen = explicit_path
            .map(Path::to_path_buf)
            .or_else(|| env_file.map(std::path::PathBuf::from));

        let mut cfg = if let Some(path) = chosen {
            let raw = std::fs::read_to_string(&path).map_err(|e| {
                AppError::from(DomainError::invalid(
                    "deploy_file",
                    &format!("cannot read deploy file {:?}: {e}", path.file_name()),
                ))
            })?;
            let parsed: DxDeployConfig = toml::from_str(&raw).map_err(|e| {
                AppError::from(DomainError::invalid(
                    "deploy_file",
                    &format!("invalid deploy TOML: {e}"),
                ))
            })?;
            let mut merged = Self::from_profile(parsed.deploy_profile);
            for (k, v) in parsed.capabilities {
                merged.capabilities.insert(k, v);
            }
            merged.open_api = parsed.open_api;
            merged.notifications = parsed.notifications;
            merged
        } else {
            let profile = std::env::var("DX_DEPLOY_PROFILE")
                .ok()
                .and_then(|s| DeployProfile::parse(&s))
                .unwrap_or(DeployProfile::L2);
            Self::from_profile(profile)
        };

        cfg.apply_env_overrides();
        if let Err(violations) = cfg.smoke_validate() {
            return Err(DomainError::invalid(
                "deploy_smoke",
                &format!("deploy config validation failed: {}", violations.join("; ")),
            )
            .into());
        }
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l0_profile_disables_all_optional_news_rag_and_notify_capabilities() {
        let cfg = DxDeployConfig::from_profile(DeployProfile::L0);
        assert!(cfg.smoke_validate().is_ok());
        assert_eq!(
            cfg.binding(CapabilityId::MarketDaily).mode,
            CapabilityMode::External
        );
        assert_eq!(
            cfg.binding(CapabilityId::ConceptCatalog).mode,
            CapabilityMode::Managed
        );
        for opt in [
            CapabilityId::PostCloseMinute,
            CapabilityId::AuxShortTerm,
            CapabilityId::ConceptKpMirror,
            CapabilityId::NewsFeedWindow,
            CapabilityId::NewsCdcStream,
            CapabilityId::RagThemeMemberSearch,
            CapabilityId::RagSimilarNews,
            CapabilityId::LlmL2Extract,
            CapabilityId::NotifyDispatch,
        ] {
            assert_eq!(
                cfg.binding(opt).mode,
                CapabilityMode::Disabled,
                "expected {:?} disabled in L0",
                opt
            );
        }
    }

    #[test]
    fn deploy_smoke_validation_rejects_bad_url_and_unknown_capability() {
        let mut cfg = DxDeployConfig::from_profile(DeployProfile::L1);
        cfg.capabilities.insert(
            "invalid_cap".into(),
            CapabilityBinding {
                url: Some("ftp://bad.host".into()),
                timeout_secs: 0,
                ..CapabilityBinding::default()
            },
        );
        let errs = cfg.smoke_validate().unwrap_err();
        assert!(errs.len() >= 3, "got {errs:?}");
    }
}
