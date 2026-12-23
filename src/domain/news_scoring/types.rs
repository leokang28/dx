//! Authority tier, horizon, novelty, notice flag enums and L2 extraction JSON Schema.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Strict JSON Schema sent by `dx` to `knowledge-platform`'s domain-agnostic `POST /v2/extract`.
pub fn l2_extract_output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["authority_tier", "horizon", "novelty", "notice_flag", "reason"],
        "properties": {
            "authority_tier": {
                "type": "string",
                "enum": ["T1", "T2", "T3", "T4", "Digest"]
            },
            "horizon": {
                "type": "string",
                "enum": ["pulse", "structural", "mixed"]
            },
            "novelty": {
                "type": "string",
                "enum": ["first_or_upgrade", "concrete_progress", "reiteration"]
            },
            "notice_flag": {
                "type": "string",
                "enum": ["none", "clarification", "regulatory_risk", "external_headwind"]
            },
            "reason": {
                "type": "string",
                "minLength": 2,
                "maxLength": 64
            }
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum AuthorityTier {
    /// Omnibus recaps, multi-item digests, daily calendars (lowest baseline: `0.2`).
    Digest,
    /// Routine C-level flashes, research recaps, interactive Q&A, intraday chatter, clarifications (`0.5`).
    T4,
    /// Concrete first-hand corporate/industry facts: major orders, M&A, earnings, price hikes, tech giants (`1.8`).
    T3,
    /// Core ministry policies, national standards, People's Daily / Qiushi / single-topic state media (`3.0`).
    T2,
    /// Top-level national policy: Politburo, Central Economic Work Conference, State Council Executive Meeting, Five-Year Plans (`5.0`).
    T1,
}

impl AuthorityTier {
    pub fn weight(self) -> f64 {
        match self {
            Self::T1 => 5.0,
            Self::T2 => 3.0,
            Self::T3 => 1.8,
            Self::T4 => 0.5,
            Self::Digest => 0.2,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::T4 => "T4",
            Self::Digest => "Digest",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::T1 => "T1顶层",
            Self::T2 => "T2部委",
            Self::T3 => "T3硬事实",
            Self::T4 => "T4常规",
            Self::Digest => "拼盘",
        }
    }

    pub fn is_policy_backing_eligible(self) -> bool {
        matches!(self, Self::T1 | Self::T2)
    }

    pub(super) fn downgrade_one(self) -> Self {
        match self {
            Self::T1 => Self::T2,
            Self::T2 => Self::T3,
            Self::T3 => Self::T4,
            Self::T4 => Self::T4,
            Self::Digest => Self::Digest,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalystHorizon {
    /// Short-term event / intraday or next-day pulse.
    Pulse,
    /// Long-term national planning, top-level reform, multi-year industrial policy.
    Structural,
    /// Both immediate catalyst and structural policy significance (e.g., national standard kickoff).
    Mixed,
}

impl CatalystHorizon {
    pub fn is_structural(self) -> bool {
        matches!(self, Self::Structural | Self::Mixed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalystNovelty {
    /// First-time mention, policy wording upgrade, or concrete new milestone/standard (`1.25`).
    FirstOrUpgrade,
    /// Regular new concrete development (`1.00`).
    ConcreteProgress,
    /// Routine reiteration / high-similarity repeat of prior reports (`0.50`).
    Reiteration,
}

impl CatalystNovelty {
    pub fn multiplier(self) -> f64 {
        match self {
            Self::FirstOrUpgrade => 1.25,
            Self::ConcreteProgress => 1.0,
            Self::Reiteration => 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeFlag {
    None,
    /// Clarification / non-core / no direct link / minimal revenue notices (attention badge, zero penalty).
    Clarification,
    /// Regulatory inquiry, share reduction, investigation, delisting/abnormal-move warning.
    RegulatoryRisk,
    /// External ban, tariff/anti-dumping, downgrade, delisting abroad.
    ExternalHeadwind,
}

impl NoticeFlag {
    pub fn short_label(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Clarification => Some("澄清"),
            Self::RegulatoryRisk => Some("监管/减持"),
            Self::ExternalHeadwind => Some("外部压制"),
        }
    }

    pub fn is_any(self) -> bool {
        !matches!(self, Self::None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalProvenance {
    RuleL1,
    LlmL2,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewsSignalProfile {
    pub authority_tier: AuthorityTier,
    pub horizon: CatalystHorizon,
    pub novelty: CatalystNovelty,
    pub notice_flag: NoticeFlag,
    /// `tier_w * novelty_w * level_a_boost` (strictly positive finite `f64`).
    pub base_weight: f64,
    pub provenance: SignalProvenance,
    pub rule_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
