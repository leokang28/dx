//! Lightweight M4 Statistical Validation, PAV Isotonic Calibration,
//! Deterministic SplitMix64 Cluster Bootstrap, Holm-Bonferroni Correction,
//! Honest Release Gate & Markdown Report Rendering.
use super::{
    error::{DomainError, Result},
    m4_models::{
        FittedLinearModel, ModelKind, RobustScaler, binary_log_loss, fit_constant, regression_mse,
        tune_l2_logistic, tune_l2_ridge,
    },
    m4_splits::{
        AssignedSample, BaselineId, M4_RULE_VERSION, ResearchSampleInput, SplitKind, SplitProtocol,
        TargetKindM4, assign_splits,
    },
    policy::content_hash,
    time::Mode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseGateStatus {
    Unvalidated,
    ExploratoryOnly,
    NegativeOrInconclusive,
    PassedShadowGate,
}

impl ReleaseGateStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unvalidated => "unvalidated",
            Self::ExploratoryOnly => "exploratory_only",
            Self::NegativeOrInconclusive => "negative_or_inconclusive",
            Self::PassedShadowGate => "passed_shadow_gate",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "unvalidated" => Ok(Self::Unvalidated),
            "exploratory_only" => Ok(Self::ExploratoryOnly),
            "negative_or_inconclusive" => Ok(Self::NegativeOrInconclusive),
            "passed_shadow_gate" => Ok(Self::PassedShadowGate),
            _ => Err(DomainError::invalid(
                "release_gate_status",
                "unknown release_gate_status",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExperimentStatus {
    Running,
    Completed,
    InsufficientData,
    Failed,
}

impl ExperimentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::InsufficientData => "insufficient_data",
            Self::Failed => "failed",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "running" => Ok(Self::Running),
            "completed" => Ok(Self::Completed),
            "insufficient_data" => Ok(Self::InsufficientData),
            "failed" => Ok(Self::Failed),
            _ => Err(DomainError::invalid("status", "unknown experiment status")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BaselineFitStatus {
    Fitted,
    InsufficientData,
    SkippedCapability,
}

impl BaselineFitStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fitted => "fitted",
            Self::InsufficientData => "insufficient_data",
            Self::SkippedCapability => "skipped_capability",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "fitted" => Ok(Self::Fitted),
            "insufficient_data" => Ok(Self::InsufficientData),
            "skipped_capability" => Ok(Self::SkippedCapability),
            _ => Err(DomainError::invalid("status", "unknown baseline status")),
        }
    }
}

/// Deterministic SplitMix64 PRNG for reproducible cluster bootstrap replicates.
#[derive(Clone, Debug)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn next_index(&mut self, len: usize) -> usize {
        (self.next_u64() % (len as u64)) as usize
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReliabilityBin {
    pub bin: usize,
    pub count: usize,
    pub mean_pred: f64,
    pub empirical_rate: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassificationMetrics {
    pub count: usize,
    pub positives: usize,
    pub pr_auc: f64,
    pub brier: f64,
    pub log_loss: f64,
    pub ece: f64,
    pub reliability: Vec<ReliabilityBin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegressionMetrics {
    pub count: usize,
    pub mae: f64,
    pub mse: f64,
    pub rmse: f64,
    pub bias: f64,
    pub r2: f64,
}

/// Tied-group non-interpolated Average Precision (PR-AUC):
/// groups identical predicted scores together so discrete/constant predictions have zero order bias.
pub fn tied_group_pr_auc(y: &[f64], score: &[f64]) -> f64 {
    let total_pos: f64 = y.iter().filter(|&&v| v >= 0.5).count() as f64;
    if total_pos == 0.0 || y.is_empty() {
        return 0.0;
    }
    let mut pairs: Vec<(f64, f64)> = score.iter().copied().zip(y.iter().copied()).collect();
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut ap = 0.0;
    let mut tp = 0.0;
    let mut fp = 0.0;
    let mut idx = 0;
    while idx < pairs.len() {
        let s = pairs[idx].0;
        let mut group_pos = 0.0;
        let mut group_neg = 0.0;
        while idx < pairs.len() && (pairs[idx].0 - s).abs() <= 1e-12 {
            if pairs[idx].1 >= 0.5 {
                group_pos += 1.0;
            } else {
                group_neg += 1.0;
            }
            idx += 1;
        }
        tp += group_pos;
        fp += group_neg;
        if group_pos > 0.0 {
            let precision = tp / (tp + fp);
            let delta_recall = group_pos / total_pos;
            ap += precision * delta_recall;
        }
    }
    ap
}

pub fn classification_metrics(y: &[f64], p: &[f64]) -> ClassificationMetrics {
    let n = y.len();
    if n == 0 {
        return ClassificationMetrics {
            count: 0,
            positives: 0,
            pr_auc: 0.0,
            brier: 0.0,
            log_loss: 0.0,
            ece: 0.0,
            reliability: vec![],
        };
    }
    let positives = y.iter().filter(|&&v| v >= 0.5).count();
    let pr_auc = tied_group_pr_auc(y, p);
    let brier = y
        .iter()
        .zip(p)
        .map(|(&yi, &pi)| (pi - yi).powi(2))
        .sum::<f64>()
        / n as f64;
    let log_loss = binary_log_loss(y, p);

    let mut bins = vec![(0usize, 0.0f64, 0.0f64); 10];
    for (&yi, &pi) in y.iter().zip(p) {
        let pc = pi.clamp(0.0, 1.0);
        let b = ((pc * 10.0).floor() as usize).min(9);
        bins[b].0 += 1;
        bins[b].1 += pc;
        bins[b].2 += yi;
    }
    let mut ece = 0.0;
    let mut reliability = Vec::with_capacity(10);
    for (bin, (count, sum_p, sum_y)) in bins.into_iter().enumerate() {
        if count > 0 {
            let mean_pred = sum_p / count as f64;
            let empirical_rate = sum_y / count as f64;
            ece += (count as f64 / n as f64) * (mean_pred - empirical_rate).abs();
            reliability.push(ReliabilityBin {
                bin,
                count,
                mean_pred,
                empirical_rate,
            });
        }
    }
    ClassificationMetrics {
        count: n,
        positives,
        pr_auc,
        brier,
        log_loss,
        ece,
        reliability,
    }
}

pub fn regression_metrics(y: &[f64], pred: &[f64]) -> RegressionMetrics {
    let n = y.len();
    if n == 0 {
        return RegressionMetrics {
            count: 0,
            mae: 0.0,
            mse: 0.0,
            rmse: 0.0,
            bias: 0.0,
            r2: 0.0,
        };
    }
    let mae = y
        .iter()
        .zip(pred)
        .map(|(&yi, &pi)| (yi - pi).abs())
        .sum::<f64>()
        / n as f64;
    let mse = regression_mse(y, pred);
    let rmse = mse.sqrt();
    let bias = y.iter().zip(pred).map(|(&yi, &pi)| pi - yi).sum::<f64>() / n as f64;
    let y_mean = y.iter().sum::<f64>() / n as f64;
    let ss_tot: f64 = y.iter().map(|&yi| (yi - y_mean).powi(2)).sum();
    let ss_res: f64 = y.iter().zip(pred).map(|(&yi, &pi)| (yi - pi).powi(2)).sum();
    let r2 = if ss_tot > 1e-12 {
        1.0 - ss_res / ss_tot
    } else {
        0.0
    };
    RegressionMetrics {
        count: n,
        mae,
        mse,
        rmse,
        bias,
        r2,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PavBlock {
    pub upper_score: f64,
    pub calibrated_prob: f64,
    pub weight: usize,
}

/// Pool-Adjacent-Violators (PAV) isotonic calibrator fitted strictly on Calibration split.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PavCalibrator {
    pub blocks: Vec<PavBlock>,
}

impl PavCalibrator {
    pub fn fit(raw_scores: &[f64], y: &[f64]) -> Self {
        if raw_scores.is_empty() || raw_scores.len() != y.len() {
            return Self { blocks: vec![] };
        }
        let mut pairs: Vec<(f64, f64)> =
            raw_scores.iter().copied().zip(y.iter().copied()).collect();
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

        // Stack entries: (max_score, sum_y, count)
        let mut stack: Vec<(f64, f64, usize)> = Vec::new();
        for (s, yi) in pairs {
            if let Some(last) = stack.last_mut()
                && (last.0 - s).abs() <= 1e-12
            {
                last.1 += yi;
                last.2 += 1;
            } else {
                stack.push((s, yi, 1));
            }
            while stack.len() >= 2 {
                let len = stack.len();
                let prev_mean = stack[len - 2].1 / stack[len - 2].2 as f64;
                let curr_mean = stack[len - 1].1 / stack[len - 1].2 as f64;
                if prev_mean > curr_mean {
                    let top = stack.pop().unwrap();
                    let prev = stack.last_mut().unwrap();
                    prev.0 = top.0;
                    prev.1 += top.1;
                    prev.2 += top.2;
                } else {
                    break;
                }
            }
        }
        let blocks = stack
            .into_iter()
            .map(|(upper, sum_y, count)| PavBlock {
                upper_score: upper,
                calibrated_prob: (sum_y / count as f64).clamp(1e-6, 1.0 - 1e-6),
                weight: count,
            })
            .collect();
        Self { blocks }
    }

    pub fn predict_one(&self, score: f64) -> f64 {
        if self.blocks.is_empty() {
            return score.clamp(1e-6, 1.0 - 1e-6);
        }
        for block in &self.blocks {
            if score <= block.upper_score {
                return block.calibrated_prob;
            }
        }
        self.blocks.last().unwrap().calibrated_prob
    }

    pub fn predict_all(&self, scores: &[f64]) -> Vec<f64> {
        scores.iter().map(|&s| self.predict_one(s)).collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BootstrapSummary {
    pub metric_name: String,
    pub observed: f64,
    pub ci_low_95: f64,
    pub ci_high_95: f64,
    pub replicates: usize,
    pub cluster_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairedTestSummary {
    pub baseline_compared: String,
    pub metric_name: String,
    /// Positive means this model improves over B0 (e.g., B0_brier - model_brier, or B0_mse - model_mse).
    pub observed_improvement: f64,
    pub ci_low_95: f64,
    pub ci_high_95: f64,
    pub raw_p_value: f64,
    pub holm_adjusted_p_value: Option<f64>,
    pub cluster_count: usize,
}

fn nearest_rank_quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((q * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    sorted[rank - 1]
}

/// Fast deterministic `SplitMix64` cluster bootstrap for primary metric & paired improvement vs B0.
/// Higher improvement = better model (`B0_loss - model_loss` for Brier/MSE).
pub fn cluster_bootstrap_and_paired(
    clusters: &[String],
    y: &[f64],
    model_pred: &[f64],
    b0_pred: Option<&[f64]>,
    target_kind: TargetKindM4,
    replicates: usize,
    seed: u64,
) -> (BootstrapSummary, Option<PairedTestSummary>) {
    let mut grouped: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (idx, c) in clusters.iter().enumerate() {
        grouped.entry(c.as_str()).or_default().push(idx);
    }
    let cluster_indices: Vec<Vec<usize>> = grouped.into_values().collect();
    let k = cluster_indices.len();

    let metric_name = match target_kind {
        TargetKindM4::Binary => "brier",
        TargetKindM4::Continuous => "mse",
    };
    let loss_fn = |ys: &[f64], ps: &[f64]| -> f64 {
        if ys.is_empty() {
            return 0.0;
        }
        ys.iter()
            .zip(ps)
            .map(|(&yi, &pi)| (yi - pi).powi(2))
            .sum::<f64>()
            / ys.len() as f64
    };

    let obs_metric = loss_fn(y, model_pred);
    let obs_improvement = b0_pred.map(|b0| loss_fn(y, b0) - obs_metric);

    if k == 0 {
        return (
            BootstrapSummary {
                metric_name: metric_name.into(),
                observed: obs_metric,
                ci_low_95: obs_metric,
                ci_high_95: obs_metric,
                replicates: 0,
                cluster_count: 0,
            },
            None,
        );
    }

    // Precompute cluster sums for O(K * B) speed (< 2ms for 1,024 replicates!).
    let cluster_stats: Vec<(usize, f64, f64)> = cluster_indices
        .iter()
        .map(|idxs| {
            let n = idxs.len();
            let m_sum: f64 = idxs.iter().map(|&i| (y[i] - model_pred[i]).powi(2)).sum();
            let b0_sum: f64 = match b0_pred {
                Some(b0) => idxs.iter().map(|&i| (y[i] - b0[i]).powi(2)).sum(),
                None => 0.0,
            };
            (n, m_sum, b0_sum)
        })
        .collect();

    let mut rng = SplitMix64::new(seed);
    let mut metric_reps = Vec::with_capacity(replicates);
    let mut imp_reps = Vec::with_capacity(replicates);
    let mut centered_extreme = 0usize;

    for _ in 0..replicates {
        let mut tot_n = 0usize;
        let mut tot_m = 0.0;
        let mut tot_b0 = 0.0;
        for _ in 0..k {
            let (cn, cm, cb0) = cluster_stats[rng.next_index(k)];
            tot_n += cn;
            tot_m += cm;
            tot_b0 += cb0;
        }
        let rep_m = if tot_n > 0 { tot_m / tot_n as f64 } else { 0.0 };
        metric_reps.push(rep_m);
        if let Some(obs_imp) = obs_improvement {
            let rep_imp = if tot_n > 0 {
                (tot_b0 - tot_m) / tot_n as f64
            } else {
                0.0
            };
            // Centered paired bootstrap two-sided test under H0: E[imp] = 0.
            if (rep_imp - obs_imp).abs() >= obs_imp.abs() - 1e-12 {
                centered_extreme += 1;
            }
            imp_reps.push(rep_imp);
        }
    }

    metric_reps.sort_by(f64::total_cmp);
    let boot = BootstrapSummary {
        metric_name: metric_name.into(),
        observed: obs_metric,
        ci_low_95: nearest_rank_quantile(&metric_reps, 0.025),
        ci_high_95: nearest_rank_quantile(&metric_reps, 0.975),
        replicates,
        cluster_count: k,
    };

    let paired = obs_improvement.map(|obs_imp| {
        imp_reps.sort_by(f64::total_cmp);
        let raw_p = (1 + centered_extreme) as f64 / (replicates + 1) as f64;
        PairedTestSummary {
            baseline_compared: "B0".into(),
            metric_name: format!("{metric_name}_improvement_over_B0"),
            observed_improvement: obs_imp,
            ci_low_95: nearest_rank_quantile(&imp_reps, 0.025),
            ci_high_95: nearest_rank_quantile(&imp_reps, 0.975),
            raw_p_value: raw_p,
            holm_adjusted_p_value: None,
            cluster_count: k,
        }
    });

    (boot, paired)
}

/// Holm-Bonferroni step-down multiple-testing p-value adjustment (exact finite f64).
pub fn holm_bonferroni(p_values: &[f64]) -> Vec<f64> {
    let m = p_values.len();
    if m == 0 {
        return vec![];
    }
    let mut order: Vec<(usize, f64)> = p_values.iter().copied().enumerate().collect();
    order.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));

    let mut adjusted = vec![1.0f64; m];
    let mut running_max = 0.0f64;
    for (rank, (orig_idx, p)) in order.into_iter().enumerate() {
        let factor = (m - rank) as f64;
        let adj = (p * factor).min(1.0);
        running_max = running_max.max(adj);
        adjusted[orig_idx] = running_max;
    }
    adjusted
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestPredictionRow {
    pub observation_key: String,
    pub as_of: DateTime<Utc>,
    pub y_true: f64,
    pub raw_pred: f64,
    pub calibrated_pred: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BaselineResult {
    pub baseline: BaselineId,
    pub target_key: String,
    pub target_kind: TargetKindM4,
    pub model_kind: ModelKind,
    pub status: BaselineFitStatus,
    pub selected_lambda: Option<f64>,
    pub scaler: Option<RobustScaler>,
    pub model: Option<FittedLinearModel>,
    pub calibration: Option<PavCalibrator>,
    pub metrics: serde_json::Value,
    pub bootstrap: Option<BootstrapSummary>,
    pub paired_tests: Option<PairedTestSummary>,
    pub sensitivity: serde_json::Value,
    pub predictions: Vec<TestPredictionRow>,
    pub content_hash: String,
}

fn canonicalize_json_for_hash(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                let clean = if f.abs() < 1e-12 { 0.0 } else { f };
                serde_json::Value::String(format!("{clean:.10}"))
            } else {
                value.clone()
            }
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(canonicalize_json_for_hash).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            let sorted: BTreeMap<&String, &serde_json::Value> = map.iter().collect();
            for (k, v) in sorted {
                out.insert(k.clone(), canonicalize_json_for_hash(v));
            }
            serde_json::Value::Object(out)
        }
        _ => value.clone(),
    }
}

impl BaselineResult {
    pub fn compute_hash(&self) -> Result<String> {
        let payload = serde_json::json!({
            "baseline": self.baseline,
            "target_key": self.target_key,
            "model_kind": self.model_kind,
            "status": self.status,
            "selected_lambda": self.selected_lambda,
            "metrics": self.metrics,
            "bootstrap": self.bootstrap,
            "paired_tests": self.paired_tests,
            "predictions_len": self.predictions.len(),
        });
        content_hash(&canonicalize_json_for_hash(&payload))
    }

    pub fn verify_hash(&self) -> Result<()> {
        if self.content_hash != self.compute_hash()? {
            return Err(DomainError::new(
                "invariant_violation",
                "research_baseline_result.content_hash",
                "stored baseline result hash mismatch",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExperimentRunRequest {
    pub intent_key: String,
    pub name: String,
    pub mode: Mode,
    pub protocol: SplitProtocol,
    pub samples: Vec<ResearchSampleInput>,
}

impl ExperimentRunRequest {
    pub fn validate(&self) -> Result<()> {
        if self.intent_key.trim().is_empty() || self.intent_key.len() > 128 {
            return Err(DomainError::invalid(
                "intent_key",
                "intent_key must be 1..=128 chars",
            ));
        }
        if self.name.trim().is_empty() || self.name.len() > 256 {
            return Err(DomainError::invalid("name", "name must be 1..=256 chars"));
        }
        self.protocol.validate()?;
        if self.samples.is_empty() {
            return Err(DomainError::invalid(
                "samples",
                "at least one sample required",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResearchExperimentArtifact {
    pub id: Uuid,
    pub intent_key: String,
    pub name: String,
    pub mode: Mode,
    pub rule_version: String,
    pub protocol: SplitProtocol,
    pub status: ExperimentStatus,
    pub release_gate_status: ReleaseGateStatus,
    pub summary: serde_json::Value,
    pub samples: Vec<AssignedSample>,
    pub baselines: Vec<BaselineResult>,
    pub prior_holdout_exposures: usize,
    pub content_hash: String,
    pub created_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
}

impl ResearchExperimentArtifact {
    pub fn compute_hash(&self) -> Result<String> {
        let baseline_hashes: Vec<&str> = self
            .baselines
            .iter()
            .map(|b| b.content_hash.as_str())
            .collect();
        #[derive(Serialize)]
        struct ExpHash<'a> {
            rule_version: &'a str,
            intent_key: &'a str,
            mode: Mode,
            status: ExperimentStatus,
            release_gate_status: ReleaseGateStatus,
            sample_count: usize,
            baseline_hashes: Vec<&'a str>,
        }
        content_hash(&ExpHash {
            rule_version: &self.rule_version,
            intent_key: &self.intent_key,
            mode: self.mode,
            status: self.status,
            release_gate_status: self.release_gate_status,
            sample_count: self.samples.len(),
            baseline_hashes,
        })
    }

    pub fn verify_hash(&self) -> Result<()> {
        for b in &self.baselines {
            b.verify_hash()?;
        }
        if self.content_hash != self.compute_hash()? {
            return Err(DomainError::new(
                "invariant_violation",
                "research_experiment.content_hash",
                "stored experiment content_hash mismatch",
            ));
        }
        Ok(())
    }
}

/// Run the full lightweight M4 experiment deterministically in memory (finite f64, <50ms typical).
pub fn execute_experiment(
    req: &ExperimentRunRequest,
    prior_holdout_exposures: usize,
    now: DateTime<Utc>,
) -> Result<ResearchExperimentArtifact> {
    req.validate()?;
    let samples = assign_splits(&req.samples, &req.protocol, req.mode)?;

    let mut split_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut test_clusters: BTreeSet<&str> = BTreeSet::new();
    for s in &samples {
        *split_counts.entry(s.split.as_str()).or_insert(0) += 1;
        if s.split == SplitKind::Test {
            test_clusters.insert(s.dependency_group_id.as_str());
        }
    }

    let mut baselines_to_run: Vec<BaselineId> = vec![BaselineId::B0];
    for &b in req.protocol.baseline_features.keys() {
        if b != BaselineId::B0 {
            baselines_to_run.push(b);
        }
    }

    let mut results: Vec<BaselineResult> = Vec::new();
    let mut any_fitted = false;

    for target in &req.protocol.targets {
        let pick = |kind: SplitKind| -> Vec<&AssignedSample> {
            samples
                .iter()
                .filter(|s| {
                    s.split == kind
                        && s.targets
                            .get(&target.key)
                            .copied()
                            .flatten()
                            .is_some_and(f64::is_finite)
                })
                .collect()
        };
        let train = pick(SplitKind::Train);
        let tune = pick(SplitKind::Tune);
        let cal = pick(SplitKind::Calibration);
        let test = pick(SplitKind::Test);

        let y_of = |rows: &[&AssignedSample]| -> Vec<f64> {
            rows.iter()
                .map(|s| s.targets[&target.key].unwrap())
                .collect()
        };
        let y_train = y_of(&train);
        let y_tune = y_of(&tune);
        let y_cal = y_of(&cal);
        let y_test = y_of(&test);
        let test_cluster_vec: Vec<String> =
            test.iter().map(|s| s.dependency_group_id.clone()).collect();

        let enough_data = train.len() >= req.protocol.min_split_samples
            && tune.len() >= req.protocol.min_split_samples.min(3)
            && test.len() >= req.protocol.min_split_samples;

        let mut b0_test_preds: Option<Vec<f64>> = None;

        for (b_idx, &baseline) in baselines_to_run.iter().enumerate() {
            let model_kind = match (baseline, target.kind) {
                (BaselineId::B0, _) => ModelKind::Constant,
                (_, TargetKindM4::Binary) => ModelKind::L2Logistic,
                (_, TargetKindM4::Continuous) => ModelKind::L2Ridge,
            };

            if !enough_data {
                let mut res = BaselineResult {
                    baseline,
                    target_key: target.key.clone(),
                    target_kind: target.kind,
                    model_kind,
                    status: BaselineFitStatus::InsufficientData,
                    selected_lambda: None,
                    scaler: None,
                    model: None,
                    calibration: None,
                    metrics: serde_json::json!({
                        "reason": "minimum_split_samples_not_met",
                        "train_n": train.len(),
                        "tune_n": tune.len(),
                        "cal_n": cal.len(),
                        "test_n": test.len(),
                    }),
                    bootstrap: None,
                    paired_tests: None,
                    sensitivity: serde_json::json!({}),
                    predictions: vec![],
                    content_hash: String::new(),
                };
                res.content_hash = res.compute_hash()?;
                results.push(res);
                continue;
            }

            let (scaler_opt, model, raw_cal_preds, raw_test_preds) = if baseline == BaselineId::B0 {
                let m = fit_constant(&y_train)?;
                let cal_p = vec![m.weights[0]; cal.len()];
                let test_p = vec![m.weights[0]; test.len()];
                (None, m, cal_p, test_p)
            } else {
                let feat_cols = req
                    .protocol
                    .baseline_features
                    .get(&baseline)
                    .cloned()
                    .unwrap_or_default();
                if feat_cols.is_empty() {
                    let mut res = BaselineResult {
                        baseline,
                        target_key: target.key.clone(),
                        target_kind: target.kind,
                        model_kind,
                        status: BaselineFitStatus::SkippedCapability,
                        selected_lambda: None,
                        scaler: None,
                        model: None,
                        calibration: None,
                        metrics: serde_json::json!({ "reason": "no_features_configured" }),
                        bootstrap: None,
                        paired_tests: None,
                        sensitivity: serde_json::json!({}),
                        predictions: vec![],
                        content_hash: String::new(),
                    };
                    res.content_hash = res.compute_hash()?;
                    results.push(res);
                    continue;
                }
                let scaler = RobustScaler::fit(&train, &feat_cols)?;
                let col_names = scaler.column_names();
                let x_train: Vec<Vec<f64>> =
                    train.iter().map(|s| scaler.transform_row(s)).collect();
                let x_tune: Vec<Vec<f64>> = tune.iter().map(|s| scaler.transform_row(s)).collect();
                let x_cal: Vec<Vec<f64>> = cal.iter().map(|s| scaler.transform_row(s)).collect();
                let x_test: Vec<Vec<f64>> = test.iter().map(|s| scaler.transform_row(s)).collect();
                let m = match target.kind {
                    TargetKindM4::Binary => tune_l2_logistic(
                        &x_train,
                        &y_train,
                        &x_tune,
                        &y_tune,
                        &req.protocol.lambda_grid,
                        &col_names,
                    )?,
                    TargetKindM4::Continuous => tune_l2_ridge(
                        &x_train,
                        &y_train,
                        &x_tune,
                        &y_tune,
                        &req.protocol.lambda_grid,
                        &col_names,
                    )?,
                };
                let cal_p = m.predict_all(&x_cal)?;
                let test_p = m.predict_all(&x_test)?;
                (Some(scaler), m, cal_p, test_p)
            };

            let (calibration, final_test_preds, metrics_json) = match target.kind {
                TargetKindM4::Binary => {
                    let raw_metrics = classification_metrics(&y_test, &raw_test_preds);
                    let (calibrator, cal_test_preds) =
                        if baseline != BaselineId::B0 && !cal.is_empty() {
                            let pav = PavCalibrator::fit(&raw_cal_preds, &y_cal);
                            let cp = pav.predict_all(&raw_test_preds);
                            (Some(pav), cp)
                        } else {
                            (None, raw_test_preds.clone())
                        };
                    let cal_metrics = classification_metrics(&y_test, &cal_test_preds);
                    let mj = serde_json::json!({
                        "raw_test": raw_metrics,
                        "calibrated_test": cal_metrics,
                    });
                    (calibrator, cal_test_preds, mj)
                }
                TargetKindM4::Continuous => {
                    let reg = regression_metrics(&y_test, &raw_test_preds);
                    (
                        None,
                        raw_test_preds.clone(),
                        serde_json::json!({ "test": reg }),
                    )
                }
            };

            if baseline == BaselineId::B0 {
                b0_test_preds = Some(final_test_preds.clone());
            }
            any_fitted = true;

            let rep_seed = req
                .protocol
                .seed
                .wrapping_add((b_idx as u64).wrapping_mul(10007));
            let (boot, paired) = cluster_bootstrap_and_paired(
                &test_cluster_vec,
                &y_test,
                &final_test_preds,
                if baseline == BaselineId::B0 {
                    None
                } else {
                    b0_test_preds.as_deref()
                },
                target.kind,
                req.protocol.bootstrap_replicates,
                rep_seed,
            );

            // Sensitivity slices by regime_tag (if present).
            let mut by_regime: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (i, s) in test.iter().enumerate() {
                if let Some(tag) = &s.regime_tag {
                    by_regime.entry(tag.clone()).or_default().push(i);
                }
            }
            let mut slices = BTreeMap::new();
            for (tag, idxs) in by_regime {
                let ys: Vec<f64> = idxs.iter().map(|&i| y_test[i]).collect();
                let ps: Vec<f64> = idxs.iter().map(|&i| final_test_preds[i]).collect();
                let slice_val = match target.kind {
                    TargetKindM4::Binary => {
                        serde_json::to_value(classification_metrics(&ys, &ps)).unwrap()
                    }
                    TargetKindM4::Continuous => {
                        serde_json::to_value(regression_metrics(&ys, &ps)).unwrap()
                    }
                };
                slices.insert(tag, slice_val);
            }

            let predictions: Vec<TestPredictionRow> = test
                .iter()
                .enumerate()
                .map(|(i, s)| TestPredictionRow {
                    observation_key: s.observation_key.clone(),
                    as_of: s.as_of,
                    y_true: y_test[i],
                    raw_pred: raw_test_preds[i],
                    calibrated_pred: final_test_preds[i],
                })
                .collect();

            let mut res = BaselineResult {
                baseline,
                target_key: target.key.clone(),
                target_kind: target.kind,
                model_kind,
                status: BaselineFitStatus::Fitted,
                selected_lambda: model.lambda,
                scaler: scaler_opt,
                model: Some(model),
                calibration,
                metrics: metrics_json,
                bootstrap: Some(boot),
                paired_tests: paired,
                sensitivity: serde_json::json!({ "regime_slices": slices }),
                predictions,
                content_hash: String::new(),
            };
            res.content_hash = res.compute_hash()?;
            results.push(res);
        }
    }

    // Apply Holm-Bonferroni correction across ALL paired tests in this experiment.
    let paired_indices: Vec<usize> = results
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.paired_tests.as_ref().map(|_| i))
        .collect();
    let raw_ps: Vec<f64> = paired_indices
        .iter()
        .map(|&i| results[i].paired_tests.as_ref().unwrap().raw_p_value)
        .collect();
    let adj_ps = holm_bonferroni(&raw_ps);
    for (idx, adj_p) in paired_indices.into_iter().zip(adj_ps) {
        let r = &mut results[idx];
        r.paired_tests.as_mut().unwrap().holm_adjusted_p_value = Some(adj_p);
        r.content_hash = r.compute_hash()?;
    }

    // Honest Release Gate determination.
    let status = if any_fitted {
        ExperimentStatus::Completed
    } else {
        ExperimentStatus::InsufficientData
    };
    let significant_beat = results.iter().any(|r| {
        r.baseline != BaselineId::B0
            && r.status == BaselineFitStatus::Fitted
            && r.paired_tests.as_ref().is_some_and(|p| {
                p.cluster_count >= req.protocol.min_clusters
                    && p.observed_improvement > 0.0
                    && p.ci_low_95 > 0.0
                    && p.holm_adjusted_p_value.is_some_and(|adj| adj < 0.05)
            })
    });
    let release_gate_status = if !any_fitted || test_clusters.len() < req.protocol.min_clusters {
        ReleaseGateStatus::Unvalidated
    } else if req.mode == Mode::Exploratory {
        ReleaseGateStatus::ExploratoryOnly
    } else if significant_beat {
        ReleaseGateStatus::PassedShadowGate
    } else {
        ReleaseGateStatus::NegativeOrInconclusive
    };

    let summary = serde_json::json!({
        "rule_version": M4_RULE_VERSION,
        "split_counts": split_counts,
        "test_cluster_count": test_clusters.len(),
        "prior_holdout_exposures": prior_holdout_exposures,
        "significant_baseline_beat_b0": significant_beat,
        "release_gate_status": release_gate_status.as_str(),
        "disclosure": if req.mode == Mode::Exploratory {
            "exploratory_mode_cannot_pass_release_gate"
        } else if release_gate_status == ReleaseGateStatus::PassedShadowGate {
            "passed_offline_holm_cluster_gate_eligible_for_shadow_only"
        } else {
            "no_statistically_significant_out_of_sample_improvement_over_B0"
        },
    });

    let mut artifact = ResearchExperimentArtifact {
        id: Uuid::new_v4(),
        intent_key: req.intent_key.clone(),
        name: req.name.clone(),
        mode: req.mode,
        rule_version: M4_RULE_VERSION.into(),
        protocol: req.protocol.clone(),
        status,
        release_gate_status,
        summary,
        samples,
        baselines: results,
        prior_holdout_exposures,
        content_hash: String::new(),
        created_at: now,
        finished_at: now,
    };
    artifact.content_hash = artifact.compute_hash()?;
    Ok(artifact)
}

/// Render a direct-read Markdown research report from a sealed `ResearchExperimentArtifact`.
pub fn render_markdown_report(exp: &ResearchExperimentArtifact) -> String {
    let mut out = String::new();
    out.push_str(&format!("# DX v2 样本外统计检验报告: {}\n\n", exp.name));
    out.push_str(&format!("- **Experiment ID**: `{}`\n", exp.id));
    out.push_str(&format!("- **Intent Key**: `{}`\n", exp.intent_key));
    out.push_str(&format!("- **Mode**: `{:?}`\n", exp.mode));
    out.push_str(&format!("- **Rule Version**: `{}`\n", exp.rule_version));
    out.push_str(&format!("- **Status**: `{}`\n", exp.status.as_str()));
    out.push_str(&format!(
        "- **Release Gate**: **{}**\n",
        exp.release_gate_status.as_str()
    ));
    out.push_str(&format!(
        "- **Prior Holdout Exposures**: `{}`\n",
        exp.prior_holdout_exposures
    ));
    out.push_str(&format!("- **Content Hash**: `{}`\n\n", exp.content_hash));

    out.push_str("## 切分与去泄漏统计 (Purged + Post-Split Embargo)\n\n");
    out.push_str(&format!(
        "- `train_end`: {} | `tune_end`: {} | `cal_end`: {}\n",
        exp.protocol.train_end, exp.protocol.tune_end, exp.protocol.cal_end
    ));
    out.push_str(&format!(
        "- `embargo_days`: {} (仅切分后段) | `block_days`: {} (非重叠日历分块聚类)\n",
        exp.protocol.embargo_days, exp.protocol.block_days
    ));
    out.push_str(&format!(
        "- Split counts: `{}`\n\n",
        exp.summary["split_counts"]
    ));

    out.push_str("## 基线模型对比与聚类自助法检验 (Holm-Bonferroni 校正)\n\n");
    out.push_str("| Baseline | Target | Kind | Status | Lambda | Test Loss (95% CI) | Δ vs B0 (95% CI) | Holm p-value |\n");
    out.push_str("|---|---|---|---|---|---|---|---|\n");
    for b in &exp.baselines {
        let lam = b
            .selected_lambda
            .map(|l| format!("{l:.3}"))
            .unwrap_or_else(|| "-".into());
        let loss = b
            .bootstrap
            .as_ref()
            .map(|bt| {
                format!(
                    "{:.5} [{:.5}, {:.5}]",
                    bt.observed, bt.ci_low_95, bt.ci_high_95
                )
            })
            .unwrap_or_else(|| "-".into());
        let delta = b
            .paired_tests
            .as_ref()
            .map(|p| {
                format!(
                    "{:+.5} [{:+.5}, {:+.5}]",
                    p.observed_improvement, p.ci_low_95, p.ci_high_95
                )
            })
            .unwrap_or_else(|| "-".into());
        let pval = b
            .paired_tests
            .as_ref()
            .and_then(|p| p.holm_adjusted_p_value)
            .map(|p| format!("{p:.4}"))
            .unwrap_or_else(|| "-".into());
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
            b.baseline.as_str(),
            b.target_key,
            b.model_kind.as_str(),
            b.status.as_str(),
            lam,
            loss,
            delta,
            pval
        ));
    }
    out.push_str("\n> 声明：所有样本外统计检验结果均受历史样本覆盖与市场机制变迁限制，不构成任何投资或交易建议。\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::m4_splits::TargetSpec;
    use chrono::Duration;
    use std::time::Instant;

    fn build_synthetic_request(
        planted_signal: bool,
        mode: Mode,
        n_days: usize,
    ) -> ExperimentRunRequest {
        let start: DateTime<Utc> = "2024-01-01T08:00:00Z".parse().unwrap();
        let mut rng = SplitMix64::new(98765);
        let mut samples = Vec::new();
        for d in 0..n_days {
            for k in 0..2 {
                let u = (rng.next_u64() as f64) / (u64::MAX as f64);
                let x = (u - 0.5) * 6.0;
                let u2 = (rng.next_u64() as f64) / (u64::MAX as f64);
                let p_true = if planted_signal {
                    1.0 / (1.0 + (-2.5 * x).exp())
                } else {
                    0.5
                };
                let y = if u2 < p_true { 1.0 } else { 0.0 };
                let y_reg = if planted_signal {
                    0.02 * x + (u2 - 0.5) * 0.005
                } else {
                    (u2 - 0.5) * 0.05
                };
                samples.push(ResearchSampleInput {
                    observation_key: format!("d{d:03}-k{k}"),
                    as_of: start + Duration::days(d as i64),
                    outcome_available_at: Some(start + Duration::days(d as i64 + 1)),
                    episode_id: format!("ep-{}", d / 5),
                    research_eligible: true,
                    features: BTreeMap::from([("signal_x".into(), Some(x))]),
                    targets: BTreeMap::from([
                        ("hit_bin".into(), Some(y)),
                        ("ret_cont".into(), Some(y_reg)),
                    ]),
                    regime_tag: Some(if d % 2 == 0 {
                        "high_vol".into()
                    } else {
                        "low_vol".into()
                    }),
                });
            }
        }
        ExperimentRunRequest {
            intent_key: format!("test-exp-{planted_signal}-{mode:?}"),
            name: "Synthetic M4 Honesty Test".into(),
            mode,
            protocol: SplitProtocol {
                train_end: start + Duration::days(80),
                tune_end: start + Duration::days(110),
                cal_end: start + Duration::days(140),
                embargo_days: 2,
                block_days: 5,
                bootstrap_replicates: 1024,
                seed: 2026,
                min_split_samples: 10,
                min_clusters: 5,
                lambda_grid: vec![0.01, 0.1, 1.0, 10.0],
                targets: vec![
                    TargetSpec {
                        key: "hit_bin".into(),
                        kind: TargetKindM4::Binary,
                    },
                    TargetSpec {
                        key: "ret_cont".into(),
                        kind: TargetKindM4::Continuous,
                    },
                ],
                baseline_features: BTreeMap::from([(BaselineId::B1, vec!["signal_x".into()])]),
            },
            samples,
        }
    }

    #[test]
    fn planted_signal_passes_historical_gate_while_noise_and_exploratory_stay_honest_and_fast() {
        let now: DateTime<Utc> = "2026-10-01T08:00:00Z".parse().unwrap();

        // 1. Planted signal in HistoricalPublic passes shadow gate in milliseconds!
        let req_sig = build_synthetic_request(true, Mode::HistoricalPublic, 200);
        let t0 = Instant::now();
        let exp_sig = execute_experiment(&req_sig, 0, now).unwrap();
        let elapsed_ms = t0.elapsed().as_millis();
        assert!(elapsed_ms < 500, "M4 execution took {elapsed_ms}ms");
        assert_eq!(
            exp_sig.release_gate_status,
            ReleaseGateStatus::PassedShadowGate
        );
        exp_sig.verify_hash().unwrap();
        let md = render_markdown_report(&exp_sig);
        assert!(md.contains("passed_shadow_gate"));

        // 2. Same planted signal in Exploratory is strictly locked to ExploratoryOnly!
        let req_exp = build_synthetic_request(true, Mode::Exploratory, 200);
        let exp_expl = execute_experiment(&req_exp, 0, now).unwrap();
        assert_eq!(
            exp_expl.release_gate_status,
            ReleaseGateStatus::ExploratoryOnly
        );

        // 3. Pure noise in HistoricalPublic fails gate honestly!
        let req_noise = build_synthetic_request(false, Mode::HistoricalPublic, 200);
        let exp_noise = execute_experiment(&req_noise, 0, now).unwrap();
        assert_eq!(
            exp_noise.release_gate_status,
            ReleaseGateStatus::NegativeOrInconclusive
        );
    }

    #[test]
    fn pav_calibrator_improves_overconfident_probabilities_and_holm_orders_monotonely() {
        let raw = vec![0.05, 0.15, 0.25, 0.75, 0.85, 0.95, 0.96, 0.97, 0.98, 0.99];
        let y = vec![0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0];
        let pav = PavCalibrator::fit(&raw, &y);
        let cal = pav.predict_all(&raw);
        let before = classification_metrics(&y, &raw);
        let after = classification_metrics(&y, &cal);
        assert!(after.brier <= before.brier + 1e-9);
        assert!(after.ece <= before.ece + 1e-9);

        let adj = holm_bonferroni(&[0.01, 0.04, 0.20, 0.002]);
        assert!((adj[3] - 0.008).abs() < 1e-12);
        assert!((adj[0] - 0.03).abs() < 1e-12);
        assert!((adj[1] - 0.08).abs() < 1e-12);
        assert!((adj[2] - 0.20).abs() < 1e-12);
    }

    #[test]
    fn tied_group_pr_auc_is_invariant_to_row_order_on_constant_scores() {
        let y1 = vec![1.0, 1.0, 0.0, 0.0];
        let y2 = vec![0.0, 0.0, 1.0, 1.0];
        let s = vec![0.5, 0.5, 0.5, 0.5];
        assert!((tied_group_pr_auc(&y1, &s) - 0.5).abs() < 1e-12);
        assert!((tied_group_pr_auc(&y2, &s) - 0.5).abs() < 1e-12);
    }
}
