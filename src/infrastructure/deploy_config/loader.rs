//! Profile presets, `dx-deploy.toml` loading, environment overrides, and smoke validation.
use super::types::{
    AiAssistantDeployConfig, CapabilityBinding, CapabilityMode, DeployProfile, DxDeployConfig,
    NotificationChannelDeploy, NotificationChannelKind, OpenApiDeployConfig, StorageDeployConfig,
};
use crate::{
    application::error::{AppError, Result},
    domain::error::DomainError,
    infrastructure::ports::{CapabilityId, CapabilityProvider},
};
use std::{collections::BTreeMap, path::Path};

impl DxDeployConfig {
    pub fn from_profile(profile: DeployProfile) -> Self {
        let mut caps = BTreeMap::new();
        let enable_l1 = matches!(profile, DeployProfile::L1 | DeployProfile::L2);
        let enable_l2 = matches!(profile, DeployProfile::L2);

        caps.insert(
            CapabilityId::MarketDaily.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::External,
                provider: CapabilityProvider::SqlView,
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
                provider: CapabilityProvider::SqlView,
                timeout_secs: 20,
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::AuxShortTerm.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::Disabled,
                provider: CapabilityProvider::None,
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::ConceptCatalog.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::Managed,
                provider: CapabilityProvider::LocalCatalog,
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
                provider: CapabilityProvider::KnowledgePlatformV2,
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
                provider: CapabilityProvider::NewsFeedV1,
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
                provider: CapabilityProvider::NewsFeedV1,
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
                provider: CapabilityProvider::KnowledgePlatformV2,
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
                provider: CapabilityProvider::KnowledgePlatformV2,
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
                provider: CapabilityProvider::KnowledgePlatformV2,
                url: enable_l2.then(|| "http://127.0.0.1:18090".into()),
                ..CapabilityBinding::default()
            },
        );
        caps.insert(
            CapabilityId::NotifyDispatch.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::Disabled,
                provider: CapabilityProvider::Webhook,
                ..CapabilityBinding::default()
            },
        );

        Self {
            deploy_profile: profile,
            capabilities: caps,
            open_api: OpenApiDeployConfig::default(),
            storage: StorageDeployConfig::default(),
            ai: AiAssistantDeployConfig::default(),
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
            if let Some(cap_id) = CapabilityId::from_str_id(id) {
                let allowed = cap_id.allowed_providers();
                if !allowed.contains(&b.provider) {
                    let allowed_list: Vec<&str> = allowed.iter().map(|p| p.as_str()).collect();
                    errs.push(format!(
                        "capability {id}: provider {:?} is not allowed (valid: {:?})",
                        b.provider.as_str(),
                        allowed_list
                    ));
                }
            } else {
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
        if let Some(ref url) = self.ai.base_url {
            let t = url.trim();
            if !t.is_empty() && !t.starts_with("http://") && !t.starts_with("https://") {
                errs.push("ai.base_url must start with http:// or https://".into());
            }
        }
        if !(1..=60).contains(&self.ai.heartbeat_secs) {
            errs.push("ai.heartbeat_secs must be in 1..=60".into());
        }
        if !(5..=300).contains(&self.ai.timeout_secs) {
            errs.push("ai.timeout_secs must be in 5..=300".into());
        }
        for n in &self.notifications {
            if n.name.trim().is_empty() {
                errs.push("notification channel name cannot be empty".into());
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
        } else if let Ok(raw) = std::env::var("DX_API_TOKENS_FILE")
            && !raw.trim().is_empty()
        {
            // Deprecated alias kept strictly inside deploy_config for backward compatibility.
            self.open_api.tokens_file = Some(raw.trim().to_string());
        }
        if let Ok(raw) = std::env::var("DX_OPEN_API_LOCAL_ONLY") {
            self.open_api.local_only = !matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off"
            );
        }
        if let Ok(raw) = std::env::var("DX_MARKET_SQL_PROFILE") {
            let low = raw.trim().to_ascii_lowercase();
            let target = match low.as_str() {
                "dx_contract_v1" | "v_dx" | "contract_v1" => Some(CapabilityProvider::DxContractV1),
                "ifind_legacy" | "sql_view" => Some(CapabilityProvider::SqlView),
                _ => None,
            };
            if let Some(prov) = target {
                for id in [CapabilityId::MarketDaily, CapabilityId::PostCloseMinute] {
                    if let Some(b) = self.capabilities.get_mut(id.as_str())
                        && b.mode != CapabilityMode::Disabled
                    {
                        b.provider = prov;
                    }
                }
            }
        }
        if let Ok(raw) = std::env::var("DX_NORMALIZED_BRIEF_STORAGE") {
            self.storage.normalized_brief_storage = matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            );
        }
        if let Ok(raw) = std::env::var("DX_AI_BASE_URL")
            && !raw.trim().is_empty()
        {
            self.ai.base_url = Some(raw.trim().to_string());
        }
        if let Ok(raw) = std::env::var("DX_AI_API_KEY")
            && !raw.trim().is_empty()
            && self.ai.api_key_env.is_none()
        {
            self.ai.api_key_env = Some("DX_AI_API_KEY".into());
        }
        if let Ok(raw) = std::env::var("DX_AI_MODEL")
            && !raw.trim().is_empty()
        {
            self.ai.model = raw.trim().to_string();
        }
        if let Ok(raw) = std::env::var("DX_AI_HEARTBEAT_SECS")
            && let Ok(v) = raw.trim().parse::<u64>()
        {
            self.ai.heartbeat_secs = v.clamp(1, 60);
        }
        if let Ok(raw) = std::env::var("DX_AI_TIMEOUT_SECS")
            && let Ok(v) = raw.trim().parse::<u64>()
        {
            self.ai.timeout_secs = v.clamp(5, 300);
        }
        if let Ok(raw) = std::env::var("DX_NOTIFY_FEISHU_WEBHOOK")
            && !raw.trim().is_empty()
            && !self
                .notifications
                .iter()
                .any(|n| n.kind == NotificationChannelKind::Feishu)
        {
            self.notifications.push(NotificationChannelDeploy {
                kind: NotificationChannelKind::Feishu,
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
            && !self
                .notifications
                .iter()
                .any(|n| n.kind == NotificationChannelKind::WeCom)
        {
            self.notifications.push(NotificationChannelDeploy {
                kind: NotificationChannelKind::WeCom,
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
            merged.storage = parsed.storage;
            merged.ai = parsed.ai;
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
