//! Infrastructure deployment topology & 11-capability binding configuration (`dx-deploy.toml`),
//! physically isolated from domain strategy policy (`dx-policy.toml`) per RFC-0006 & RFC-0007.
use crate::{
    application::error::{AppError, Result},
    domain::error::DomainError,
    infrastructure::{
        http_client::{OutboundAuth, OutboundRetryPolicy},
        ports::{CapabilityId, CapabilityProvider},
    },
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path, time::Duration};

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
    pub const ALL: [DeployProfile; 4] = [Self::L0, Self::L1, Self::L2, Self::Custom];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::L0 => "L0",
            Self::L1 => "L1",
            Self::L2 => "L2",
            Self::Custom => "custom",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::L0 => "最小核心闭环：仅启用盘后日线与本地概念目录，关闭新闻/RAG/L2/推送",
            Self::L1 => "标准复盘模式：启用日线 + 盘后分钟微结构 + 概念目录 + 新闻流",
            Self::L2 => {
                "全功能语义模式（默认）：在 L1 基础上启用概念语义镜像、历史相似 RAG 与 L2 抽取"
            }
            Self::Custom => "自定义拓扑：完全按 capabilities 显式绑定各项能力",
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
    pub const ALL: [CapabilityMode; 3] = [Self::Disabled, Self::Managed, Self::External];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Managed => "managed",
            Self::External => "external",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Disabled => "显式关闭该能力（不发外部请求，前端与状态矩阵显示已禁用）",
            Self::Managed => "由本套 DX 编排托管的配套本地服务或本地库提供",
            Self::External => "由用户或第三方独立部署的外部数据库 / HTTP 服务提供（BYO）",
        }
    }
}

/// Centrally declared notification channel kinds (RFC-0010).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum NotificationChannelKind {
    #[serde(rename = "feishu")]
    Feishu,
    #[serde(rename = "wecom")]
    WeCom,
    #[default]
    #[serde(rename = "webhook")]
    Webhook,
}

impl NotificationChannelKind {
    pub const ALL: [NotificationChannelKind; 3] = [Self::Feishu, Self::WeCom, Self::Webhook];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Feishu => "feishu",
            Self::WeCom => "wecom",
            Self::Webhook => "webhook",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Feishu => "飞书群机器人交互卡片（支持 secret_env HMAC-SHA256 签名）",
            Self::WeCom => "企业微信群机器人 Markdown 消息（UTF-8 4096 字节安全截断）",
            Self::Webhook => "通用 HTTP JSON Webhook 事件推送（支持 X-DX-Signature 签名）",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CapabilityBinding {
    pub mode: CapabilityMode,
    pub provider: CapabilityProvider,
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
            provider: CapabilityProvider::None,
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

    /// Single source of truth converting `CapabilityBinding` auth settings into `OutboundAuth`.
    pub fn to_outbound_auth(&self) -> OutboundAuth {
        let Some(token) = self.resolved_token() else {
            return OutboundAuth::None;
        };
        let hdr = self
            .auth_header
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Authorization");
        if hdr.eq_ignore_ascii_case("Authorization") {
            OutboundAuth::Bearer(token)
        } else {
            OutboundAuth::ApiKey {
                header: hdr.to_string(),
                value: token,
            }
        }
    }

    /// Single source of truth converting `CapabilityBinding` resilience settings into `OutboundRetryPolicy`.
    pub fn to_retry_policy(&self) -> OutboundRetryPolicy {
        OutboundRetryPolicy {
            timeout: Duration::from_secs(self.timeout_secs.clamp(1, 120)),
            max_retries: self.max_retries.min(5),
            base_backoff: Duration::from_millis(200),
            cb_threshold: self.circuit_breaker_threshold.clamp(1, 50),
            cb_cooldown: Duration::from_secs(self.circuit_breaker_cooldown_secs.clamp(5, 600)),
        }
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
    pub kind: NotificationChannelKind,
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
            kind: NotificationChannelKind::Webhook,
            name: "default".into(),
            enabled: false,
            url_env: None,
            url: None,
            secret_env: None,
            cooldown_secs: 1800,
        }
    }
}

impl NotificationChannelDeploy {
    /// Single source of truth resolving a notification channel's webhook URL (`url` or `url_env`).
    pub fn resolved_url(&self) -> Option<String> {
        self.url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                self.url_env
                    .as_deref()
                    .and_then(|k| std::env::var(k).ok())
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            })
    }

    /// Single source of truth resolving a notification channel's optional signing secret from `secret_env`.
    pub fn resolved_secret(&self) -> Option<String> {
        self.secret_env
            .as_deref()
            .and_then(|k| std::env::var(k).ok())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct StorageDeployConfig {
    /// Store `daily_brief.brief_json` in deduplicated `NormalizedBriefEnvelope` (`boards_by_code`) format.
    pub normalized_brief_storage: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AiAssistantDeployConfig {
    pub base_url: Option<String>,
    /// Environment variable name holding the Bearer API key (never store raw secret in TOML).
    pub api_key_env: Option<String>,
    pub model: String,
    pub heartbeat_secs: u64,
    pub timeout_secs: u64,
}

impl Default for AiAssistantDeployConfig {
    fn default() -> Self {
        Self {
            base_url: None,
            api_key_env: None,
            model: "gpt-4o-mini".into(),
            heartbeat_secs: 15,
            timeout_secs: 120,
        }
    }
}

impl AiAssistantDeployConfig {
    pub fn resolved_api_key(&self) -> Option<String> {
        let env_name = self.api_key_env.as_deref()?.trim();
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
pub struct DxDeployConfig {
    pub deploy_profile: DeployProfile,
    pub capabilities: BTreeMap<String, CapabilityBinding>,
    pub open_api: OpenApiDeployConfig,
    pub storage: StorageDeployConfig,
    pub ai: AiAssistantDeployConfig,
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

/// Machine-readable & human-readable single-source-of-truth catalog of ALL enumerable DX configs
/// (`dx policy-check --describe` and `GET /api/v2/system/config-schema`).
pub fn build_config_enum_catalog() -> serde_json::Value {
    let deploy_profiles: Vec<serde_json::Value> = DeployProfile::ALL
        .iter()
        .map(|p| {
            serde_json::json!({
                "value": p.as_str(),
                "description": p.description(),
            })
        })
        .collect();
    let capability_modes: Vec<serde_json::Value> = CapabilityMode::ALL
        .iter()
        .map(|m| {
            serde_json::json!({
                "value": m.as_str(),
                "description": m.description(),
            })
        })
        .collect();
    let capability_providers: Vec<serde_json::Value> = CapabilityProvider::ALL
        .iter()
        .map(|p| {
            serde_json::json!({
                "value": p.as_str(),
                "description": p.description(),
            })
        })
        .collect();
    let capabilities: Vec<serde_json::Value> = CapabilityId::ALL
        .iter()
        .map(|c| {
            let allowed: Vec<&str> = c.allowed_providers().iter().map(|p| p.as_str()).collect();
            serde_json::json!({
                "id": c.as_str(),
                "layer": c.layer(),
                "label": c.label(),
                "required": c.required(),
                "allowed_providers": allowed,
            })
        })
        .collect();
    let notification_channel_kinds: Vec<serde_json::Value> = NotificationChannelKind::ALL
        .iter()
        .map(|k| {
            serde_json::json!({
                "value": k.as_str(),
                "description": k.description(),
            })
        })
        .collect();
    let open_api_scopes = serde_json::json!([
        {
            "value": crate::api::open_gateway::SCOPE_READ_BRIEF,
            "mcp_allowed": true,
            "description": "只读复盘简报（compact/latest/markdown/rotation/scorecard）、系统能力与策略查询及 AI 复盘简评"
        },
        {
            "value": crate::api::open_gateway::SCOPE_READ_MARKET,
            "mcp_allowed": true,
            "description": "只读个股搜索与个股透视 X-Ray"
        },
        {
            "value": crate::api::open_gateway::SCOPE_READ_RAG,
            "mcp_allowed": true,
            "description": "只读严格 PIT 历史相似新闻检索"
        },
        {
            "value": crate::api::open_gateway::SCOPE_AUDIT_LEDGER,
            "mcp_allowed": false,
            "description": "纯内存交割单纪律审计与 HITL 确认教练（严禁授予 dxmcp_ 令牌）"
        }
    ]);
    let env_vars = serde_json::json!([
        { "name": "DX_POLICY_FILE", "layer": "policy", "description": "业务策略配置文件路径（dx-policy.toml）；留空使用内置默认策略" },
        { "name": "DX_DEPLOY_FILE", "layer": "deploy", "description": "部署拓扑与 11 项能力绑定配置文件路径（dx-deploy.toml）" },
        { "name": "DX_DEPLOY_PROFILE", "layer": "deploy", "values": ["L0", "L1", "L2", "custom"], "description": "未传 DX_DEPLOY_FILE 时的快速分级部署档位（默认 L2）" },
        { "name": "DX_MARKET_SQL_PROFILE", "layer": "market", "values": ["ifind_legacy", "dx_contract_v1"], "description": "快捷切换直连行情 SQL 方言（优先级高于 provider）" },
        { "name": "DX_NORMALIZED_BRIEF_STORAGE", "layer": "storage", "values": ["0", "1"], "description": "设为 1 时将 daily_brief 按 boards_by_code 去重归一化格式封存（向后兼容旧格式读取）" },
        { "name": "DX_SOURCE_ENV_FILE", "layer": "market", "description": "只读行情/新闻源数据库连接文件（默认 /run/dx/source.env 或 .env）" },
        { "name": "DX_NEWS_FEED_URL", "layer": "news", "description": "覆盖新闻流服务地址（默认 http://127.0.0.1:18040）" },
        { "name": "DX_KNOWLEDGE_URL", "layer": "rag", "description": "覆盖知识检索与 L2 抽取服务地址（默认 http://127.0.0.1:18090）" },
        { "name": "DX_L2_EXTRACT_ENABLED", "layer": "rag", "values": ["0", "1"], "description": "设为 0/false 显式关闭 L2 抽取（回退 L1 规则打分）" },
        { "name": "DX_OPEN_API_LOCAL_ONLY", "layer": "open_api", "values": ["0", "1"], "description": "默认 1：Bearer 开放 API 仅允许本机/内网来源访问（Gate 1 前置裁决）" },
        { "name": "DX_OPEN_API_TOKENS_FILE", "layer": "open_api", "description": "SHA-256 令牌文件路径（0600 权限，默认 .local/api_tokens.json）" },
        { "name": "DX_NOTIFY_FEISHU_WEBHOOK", "layer": "notify", "description": "飞书群机器人 Webhook 地址（可配 DX_NOTIFY_FEISHU_SECRET 启用签名）" },
        { "name": "DX_NOTIFY_WECOM_WEBHOOK", "layer": "notify", "description": "企业微信群机器人 Webhook 地址" },
        { "name": "DX_AI_BASE_URL", "layer": "ai", "description": "可选 OpenAI 兼容流式接口地址；留空时自动退回离线白盒确定性摘要" },
        { "name": "DX_AI_API_KEY", "layer": "ai", "description": "外部 AI 接口 Bearer 密钥（仅内存读取，日志脱敏）" },
        { "name": "DX_AI_MODEL", "layer": "ai", "description": "外部 AI 模型名（默认 gpt-4o-mini）" },
        { "name": "DX_AI_HEARTBEAT_SECS", "layer": "ai", "description": "NDJSON 流静默保活心跳间隔秒数（1-60，默认 15）" }
    ]);

    serde_json::json!({
        "schema_version": "dx-config-schema-v1",
        "templates": {
            "policy": "config/dx-policy.example.toml",
            "deploy": "config/dx-deploy.example.toml"
        },
        "deploy_profiles": deploy_profiles,
        "capability_modes": capability_modes,
        "capability_providers": capability_providers,
        "capabilities": capabilities,
        "notification_channel_kinds": notification_channel_kinds,
        "open_api_scopes": open_api_scopes,
        "environment_variables": env_vars,
    })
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
    fn deploy_smoke_validation_rejects_bad_url_unknown_capability_and_mismatched_provider() {
        let mut cfg = DxDeployConfig::from_profile(DeployProfile::L1);
        cfg.capabilities.insert(
            "invalid_cap".into(),
            CapabilityBinding {
                url: Some("ftp://bad.host".into()),
                timeout_secs: 0,
                ..CapabilityBinding::default()
            },
        );
        // MarketDaily MUST reject a news-only provider (`news_feed_v1`)!
        cfg.capabilities.insert(
            CapabilityId::MarketDaily.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::External,
                provider: CapabilityProvider::NewsFeedV1,
                ..CapabilityBinding::default()
            },
        );
        let errs = cfg.smoke_validate().unwrap_err();
        assert!(errs.len() >= 4, "got {errs:?}");
        assert!(
            errs.iter().any(|e| e.contains("not allowed")),
            "expected mismatched provider error, got {errs:?}"
        );

        // Unknown provider string in TOML MUST fail deserialization (no silent fallback!).
        let bad_toml = r#"
deploy_profile = "L0"
[capabilities.market_daily]
mode = "external"
provider = "dx_contract_v2_typo"
"#;
        assert!(toml::from_str::<DxDeployConfig>(bad_toml).is_err());

        // Centralized catalog lists all 9 providers, 11 capabilities, 4 profiles, 3 modes, 3 notify kinds.
        let catalog = build_config_enum_catalog();
        assert_eq!(catalog["capabilities"].as_array().unwrap().len(), 11);
        assert_eq!(catalog["capability_providers"].as_array().unwrap().len(), 9);
        assert_eq!(catalog["deploy_profiles"].as_array().unwrap().len(), 4);
        assert_eq!(catalog["capability_modes"].as_array().unwrap().len(), 3);
        assert_eq!(
            catalog["notification_channel_kinds"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn no_scattered_env_var_reads_outside_config_layer() {
        let allowed_files = [
            "src/infrastructure/deploy_config.rs",
            "src/domain/policy_config.rs",
            "src/infrastructure/source_database.rs",
        ];
        fn walk_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    walk_rs(&p, out);
                } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk_rs(std::path::Path::new("src"), &mut files);
        let mut violations = Vec::new();
        for f in files {
            let norm = f.to_string_lossy().replace('\\', "/");
            if allowed_files.iter().any(|a| norm.ends_with(a)) {
                continue;
            }
            let raw = std::fs::read_to_string(&f).unwrap_or_default();
            for (idx, line) in raw.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("//") {
                    continue;
                }
                if trimmed.contains("std::env::var") || trimmed.contains("env::var(") {
                    violations.push(format!("{}:{}: {}", norm, idx + 1, trimmed));
                }
            }
        }
        assert!(
            violations.is_empty(),
            "All runtime env vars MUST be resolved centrally inside deploy_config.rs, policy_config.rs, or source_database.rs; found scattered env reads:\n{}",
            violations.join("\n")
        );
    }
}
