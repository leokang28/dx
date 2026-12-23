//! Declarative business strategy policy configuration (`dx-policy.toml`) and zero-I/O
//! static smoke validation (RFC-0006).
//!
//! Default values are 100% numerically identical to DX v2 production rules so running
//! without an external policy file preserves exact baseline behavior.
use crate::domain::{
    error::{DomainError, Result},
    policy::content_hash,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

pub const DEFAULT_POLICY_VERSION: &str = "dx-policy-v1";
pub const DEFAULT_CHARTER_START_DATE: &str = "2026-12-22";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MacroLightsPolicy {
    pub volume_expand_ratio: f64,
    pub volume_shrink_ratio: f64,
    pub emotion_low_pct: f64,
    pub emotion_high_pct: f64,
    pub mainline_min_limit_up: usize,
    pub mainline_min_board_ret: f64,
    pub mainline_min_mkt_share: f64,
}

impl Default for MacroLightsPolicy {
    fn default() -> Self {
        Self {
            volume_expand_ratio: 1.15,
            volume_shrink_ratio: 0.85,
            emotion_low_pct: 0.30,
            emotion_high_pct: 0.70,
            mainline_min_limit_up: 5,
            mainline_min_board_ret: 0.025,
            mainline_min_mkt_share: 0.010,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HeatWeightsPolicy {
    pub weighted_excess: f64,
    pub volume_liquidity: f64,
    pub leader_echelon: f64,
    pub close_resilience: f64,
    pub news_catalyst: f64,
    pub capacity_floor_share: f64,
    pub capacity_min_damper: f64,
}

impl Default for HeatWeightsPolicy {
    fn default() -> Self {
        Self {
            weighted_excess: 0.25,
            volume_liquidity: 0.25,
            leader_echelon: 0.25,
            close_resilience: 0.15,
            news_catalyst: 0.10,
            capacity_floor_share: 0.020,
            capacity_min_damper: 0.76,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WatchlistPolicy {
    pub max_families: usize,
    pub max_total_stocks: usize,
    pub min_board_mkt_share: f64,
    pub early_seal_cutoff: String,
    pub late_raid_cutoff: String,
    pub max_open_board_count: u16,
    pub min_primary_amount_yi: f64,
}

impl Default for WatchlistPolicy {
    fn default() -> Self {
        Self {
            max_families: 2,
            max_total_stocks: 6,
            min_board_mkt_share: 0.020,
            early_seal_cutoff: "10:00".into(),
            late_raid_cutoff: "14:15".into(),
            max_open_board_count: 2,
            min_primary_amount_yi: 2.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CharterStagePolicy {
    pub stage: u8,
    pub name: String,
    pub attack_cap_pct: u8,
    pub thermo_cap_pct: u8,
    pub defense_cap_pct: u8,
    pub min_closed_trades: usize,
    pub min_compliant_pf: f64,
    pub max_severe_rate: f64,
    pub max_drawdown_pct: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CharterAuditPolicy {
    pub buy_window_start: String,
    pub buy_window_end: String,
    pub forbid_window_start: String,
    pub forbid_window_end: String,
    pub min_order_amount_cny: f64,
    pub quick_switch_secs: u64,
    pub cooldown_secs: u64,
    pub max_loss_hold_days: usize,
    pub hard_stop_loss_pct: f64,
    pub stages: Vec<CharterStagePolicy>,
}

impl Default for CharterAuditPolicy {
    fn default() -> Self {
        Self {
            buy_window_start: "09:30".into(),
            buy_window_end: "10:00".into(),
            forbid_window_start: "10:30".into(),
            forbid_window_end: "14:30".into(),
            min_order_amount_cny: 5000.0,
            quick_switch_secs: 300,
            cooldown_secs: 3600,
            max_loss_hold_days: 2,
            hard_stop_loss_pct: 0.10,
            stages: vec![
                CharterStagePolicy {
                    stage: 1,
                    name: "Stage 1 · 验证期".into(),
                    attack_cap_pct: 30,
                    thermo_cap_pct: 10,
                    defense_cap_pct: 0,
                    min_closed_trades: 30,
                    min_compliant_pf: 1.30,
                    max_severe_rate: 0.05,
                    max_drawdown_pct: 0.10,
                },
                CharterStagePolicy {
                    stage: 2,
                    name: "Stage 2 · 扩仓期".into(),
                    attack_cap_pct: 60,
                    thermo_cap_pct: 10,
                    defense_cap_pct: 0,
                    min_closed_trades: 30,
                    min_compliant_pf: 1.40,
                    max_severe_rate: 0.03,
                    max_drawdown_pct: 0.08,
                },
                CharterStagePolicy {
                    stage: 3,
                    name: "Stage 3 · 成熟进攻期".into(),
                    attack_cap_pct: 100,
                    thermo_cap_pct: 20,
                    defense_cap_pct: 0,
                    min_closed_trades: 30,
                    min_compliant_pf: 1.40,
                    max_severe_rate: 0.02,
                    max_drawdown_pct: 0.10,
                },
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DxPolicyConfig {
    pub policy_version: String,
    pub charter_start_date: Option<String>,
    pub macro_lights: MacroLightsPolicy,
    pub heat_weights: HeatWeightsPolicy,
    pub watchlist: WatchlistPolicy,
    pub charter_audit: CharterAuditPolicy,
}

impl Default for DxPolicyConfig {
    fn default() -> Self {
        Self {
            policy_version: DEFAULT_POLICY_VERSION.into(),
            charter_start_date: Some(DEFAULT_CHARTER_START_DATE.into()),
            macro_lights: MacroLightsPolicy::default(),
            heat_weights: HeatWeightsPolicy::default(),
            watchlist: WatchlistPolicy::default(),
            charter_audit: CharterAuditPolicy::default(),
        }
    }
}

fn parse_hhmm(raw: &str) -> Option<u32> {
    let (h, m) = raw.trim().split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let hh: u32 = h.parse().ok()?;
    let mm: u32 = m.parse().ok()?;
    if hh > 23 || mm > 59 {
        return None;
    }
    let mins = hh * 60 + mm;
    // A-share session bounds 09:15..=15:00
    if (555..=900).contains(&mins) {
        Some(mins)
    } else {
        None
    }
}

impl DxPolicyConfig {
    /// Zero-I/O static smoke validator collecting all contract violations (RFC-0006 §3.2).
    pub fn smoke_validate(&self) -> std::result::Result<(), Vec<String>> {
        let mut errs = Vec::new();
        if self.policy_version.trim().is_empty() {
            errs.push("policy_version cannot be empty".into());
        }
        if let Some(ref dt) = self.charter_start_date
            && NaiveDate::parse_from_str(dt.trim(), "%Y-%m-%d").is_err()
        {
            errs.push(format!("charter_start_date must be YYYY-MM-DD, got {dt:?}"));
        }

        // Macro lights checks
        let ml = &self.macro_lights;
        if !ml.volume_shrink_ratio.is_finite()
            || !ml.volume_expand_ratio.is_finite()
            || ml.volume_shrink_ratio <= 0.0
            || ml.volume_shrink_ratio >= ml.volume_expand_ratio
        {
            errs.push("macro_lights requires 0 < volume_shrink_ratio < volume_expand_ratio".into());
        }
        if !ml.emotion_low_pct.is_finite()
            || !ml.emotion_high_pct.is_finite()
            || ml.emotion_low_pct <= 0.0
            || ml.emotion_low_pct >= ml.emotion_high_pct
            || ml.emotion_high_pct >= 1.0
        {
            errs.push("macro_lights requires 0 < emotion_low_pct < emotion_high_pct < 1".into());
        }
        if ml.mainline_min_limit_up == 0 {
            errs.push("macro_lights.mainline_min_limit_up must be >= 1".into());
        }
        if !ml.mainline_min_board_ret.is_finite() || ml.mainline_min_board_ret < 0.0 {
            errs.push("macro_lights.mainline_min_board_ret must be finite and >= 0".into());
        }
        if !ml.mainline_min_mkt_share.is_finite()
            || ml.mainline_min_mkt_share <= 0.0
            || ml.mainline_min_mkt_share > 0.5
        {
            errs.push("macro_lights.mainline_min_mkt_share must be in (0, 0.5]".into());
        }

        // Heat weights checks
        let hw = &self.heat_weights;
        let ws = [
            ("weighted_excess", hw.weighted_excess),
            ("volume_liquidity", hw.volume_liquidity),
            ("leader_echelon", hw.leader_echelon),
            ("close_resilience", hw.close_resilience),
            ("news_catalyst", hw.news_catalyst),
        ];
        let mut sum = 0.0;
        for (name, v) in ws {
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                errs.push(format!("heat_weights.{name} must be finite in [0.0, 1.0]"));
            } else {
                sum += v;
            }
        }
        if (sum - 1.0).abs() > 1e-6 {
            errs.push(format!(
                "heat_weights must sum to 1.0 (±1e-6), got {sum:.6}"
            ));
        }
        if !hw.capacity_floor_share.is_finite() || !(0.0..=0.5).contains(&hw.capacity_floor_share) {
            errs.push("heat_weights.capacity_floor_share must be in [0.0, 0.5]".into());
        }
        if !hw.capacity_min_damper.is_finite()
            || hw.capacity_min_damper <= 0.0
            || hw.capacity_min_damper > 1.0
        {
            errs.push("heat_weights.capacity_min_damper must be in (0.0, 1.0]".into());
        }

        // Watchlist checks
        let wl = &self.watchlist;
        if !(1..=5).contains(&wl.max_families) {
            errs.push("watchlist.max_families must be in 1..=5".into());
        }
        if !(1..=20).contains(&wl.max_total_stocks) {
            errs.push("watchlist.max_total_stocks must be in 1..=20".into());
        }
        if !wl.min_board_mkt_share.is_finite() || !(0.0..=0.5).contains(&wl.min_board_mkt_share) {
            errs.push("watchlist.min_board_mkt_share must be in [0.0, 0.5]".into());
        }
        if !wl.min_primary_amount_yi.is_finite() || wl.min_primary_amount_yi < 0.0 {
            errs.push("watchlist.min_primary_amount_yi must be finite and >= 0".into());
        }
        match (
            parse_hhmm(&wl.early_seal_cutoff),
            parse_hhmm(&wl.late_raid_cutoff),
        ) {
            (Some(e), Some(l)) if e < l => {}
            _ => errs.push(
                "watchlist requires valid HH:MM within 09:15..=15:00 with early_seal_cutoff < late_raid_cutoff"
                    .into(),
            ),
        }

        // Charter audit checks
        let ca = &self.charter_audit;
        match (
            parse_hhmm(&ca.buy_window_start),
            parse_hhmm(&ca.buy_window_end),
            parse_hhmm(&ca.forbid_window_start),
            parse_hhmm(&ca.forbid_window_end),
        ) {
            (Some(bs), Some(be), Some(fs), Some(fe)) if bs < be && be <= fs && fs < fe => {}
            _ => errs.push(
                "charter_audit requires valid HH:MM buy_window_start < buy_window_end <= forbid_window_start < forbid_window_end"
                    .into(),
            ),
        }
        if !ca.min_order_amount_cny.is_finite() || ca.min_order_amount_cny < 0.0 {
            errs.push("charter_audit.min_order_amount_cny must be finite and >= 0".into());
        }
        if ca.quick_switch_secs > ca.cooldown_secs {
            errs.push("charter_audit.quick_switch_secs must be <= cooldown_secs".into());
        }
        if !ca.hard_stop_loss_pct.is_finite()
            || ca.hard_stop_loss_pct <= 0.01
            || ca.hard_stop_loss_pct > 0.50
        {
            errs.push("charter_audit.hard_stop_loss_pct must be in (0.01, 0.50]".into());
        }
        if ca.stages.is_empty() {
            errs.push("charter_audit.stages must not be empty".into());
        }
        let mut seen_stages = HashSet::new();
        for st in &ca.stages {
            if !seen_stages.insert(st.stage) {
                errs.push(format!("duplicate charter stage {}", st.stage));
            }
            if st.defense_cap_pct > st.thermo_cap_pct
                || st.thermo_cap_pct > st.attack_cap_pct
                || st.attack_cap_pct > 100
            {
                errs.push(format!(
                    "stage {} requires 0 <= defense_cap_pct <= thermo_cap_pct <= attack_cap_pct <= 100",
                    st.stage
                ));
            }
            if !st.min_compliant_pf.is_finite() || st.min_compliant_pf < 1.0 {
                errs.push(format!(
                    "stage {} min_compliant_pf must be >= 1.0",
                    st.stage
                ));
            }
            if !st.max_severe_rate.is_finite() || !(0.0..=1.0).contains(&st.max_severe_rate) {
                errs.push(format!(
                    "stage {} max_severe_rate must be in [0.0, 1.0]",
                    st.stage
                ));
            }
            if !st.max_drawdown_pct.is_finite()
                || st.max_drawdown_pct <= 0.0
                || st.max_drawdown_pct > 1.0
            {
                errs.push(format!(
                    "stage {} max_drawdown_pct must be in (0.0, 1.0]",
                    st.stage
                ));
            }
        }

        if errs.is_empty() { Ok(()) } else { Err(errs) }
    }

    pub fn policy_hash(&self) -> Result<String> {
        content_hash(self)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct LoadedPolicy {
    pub source: String,
    pub policy_version: String,
    pub policy_hash: String,
    pub policy: DxPolicyConfig,
}

impl LoadedPolicy {
    pub fn builtin_default() -> Self {
        let policy = DxPolicyConfig::default();
        let policy_hash = policy.policy_hash().expect("default policy hashes cleanly");
        Self {
            source: "builtin_default".into(),
            policy_version: policy.policy_version.clone(),
            policy_hash,
            policy,
        }
    }

    /// Load from explicit path or `DX_POLICY_FILE` env var; fail-closed on parse or validation errors.
    pub fn load(explicit_path: Option<&Path>) -> Result<Self> {
        let env_path = std::env::var("DX_POLICY_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let chosen: Option<std::path::PathBuf> = explicit_path
            .map(Path::to_path_buf)
            .or_else(|| env_path.map(std::path::PathBuf::from));
        let Some(path) = chosen else {
            return Ok(Self::builtin_default());
        };
        let raw = std::fs::read_to_string(&path).map_err(|e| {
            DomainError::invalid(
                "policy_file",
                &format!("cannot read policy file {:?}: {e}", path.file_name()),
            )
        })?;
        let policy: DxPolicyConfig = toml::from_str(&raw).map_err(|e| {
            DomainError::invalid("policy_file", &format!("invalid policy TOML: {e}"))
        })?;
        if let Err(violations) = policy.smoke_validate() {
            return Err(DomainError::invalid(
                "policy_smoke",
                &format!("policy smoke validation failed: {}", violations.join("; ")),
            ));
        }
        let policy_hash = policy.policy_hash()?;
        let source = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("custom_policy.toml")
            .to_string();
        Ok(Self {
            source,
            policy_version: policy.policy_version.clone(),
            policy_hash,
            policy,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_passes_smoke_validation_and_hashes_deterministically() {
        let p = DxPolicyConfig::default();
        assert!(p.smoke_validate().is_ok());
        let h1 = p.policy_hash().unwrap();
        let h2 = DxPolicyConfig::default().policy_hash().unwrap();
        assert_eq!(h1.len(), 64);
        assert_eq!(h1, h2);
    }

    #[test]
    fn smoke_validation_catches_invalid_weights_and_inverted_bounds() {
        let mut p = DxPolicyConfig::default();
        p.heat_weights.weighted_excess = 0.50; // sum becomes 1.25
        p.macro_lights.volume_shrink_ratio = 1.30; // > expand_ratio
        p.watchlist.early_seal_cutoff = "14:30".into(); // > late_raid_cutoff
        p.charter_audit.stages[0].defense_cap_pct = 50; // > thermo_cap_pct
        let errs = p.smoke_validate().unwrap_err();
        assert!(errs.len() >= 4, "expected >=4 errors, got {errs:?}");
    }

    #[test]
    fn toml_roundtrip_preserves_policy_hash() {
        let p = DxPolicyConfig::default();
        let txt = toml::to_string_pretty(&p).unwrap();
        let parsed: DxPolicyConfig = toml::from_str(&txt).unwrap();
        assert!(parsed.smoke_validate().is_ok());
        assert_eq!(p.policy_hash().unwrap(), parsed.policy_hash().unwrap());
    }
}
