//! Deployment topology types, profiles, capability bindings, and service config structs.
use crate::infrastructure::{
    http_client::{OutboundAuth, OutboundRetryPolicy},
    ports::CapabilityProvider,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};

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
