use super::{
    output::{Text, field, optional, state},
    wire::*,
};
use anyhow::Result;
use std::io::Write;

pub(super) fn component(value: &ComparisonTriggerComponentKind) -> Result<String> {
    match value {
        ComparisonTriggerComponentKind::SelectedLinear => Ok("原Tune选择的线性模型".into()),
        ComparisonTriggerComponentKind::B0(kind) => state(kind),
    }
}
fn counts(w: &mut impl Write, c: &ComparisonDetectionCounts) -> Result<()> {
    writeln!(
        w,
        "| 登记 | 目标总体 | 总体外 | 已知标签 | 未知标签 | 特征齐备 | 预测输入合格 | 标签使用合格 | 样本内 |\n|---|---|---|---|---|---|---|---|---|\n| {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
        c.registered,
        c.population,
        c.outside_population,
        c.known_labels,
        c.unknown_labels,
        c.features_available,
        c.prediction_input_eligible,
        c.label_use_eligible,
        c.in_sample
    )?;
    writeln!(
        w,
        "| 可预测 | 预测未知 | 触发 | 未触发 | 阳性 | 阴性 | 事件未知 | 事件不适用 |\n|---|---|---|---|---|---|---|---|\n| {} | {} | {} | {} | {} | {} | {} | {} |\n",
        c.predicted,
        c.unknown_prediction,
        c.triggered,
        c.not_triggered,
        c.positive,
        c.negative,
        c.unknown_event,
        c.not_applicable_event
    )?;
    writeln!(
        w,
        "| 合格阳性 | 合格阴性 | 可预测合格阳性 | 无预测合格阳性 | 未触发合格阳性 | 已触发合格阳性 | 已触发合格阴性 |\n|---|---|---|---|---|---|---|\n| {} | {} | {} | {} | {} | {} | {} |\n",
        c.eligible_positive,
        c.eligible_negative,
        c.predictable_eligible_positive,
        c.eligible_positive_without_prediction,
        c.eligible_not_triggered_positive,
        c.eligible_triggered_positive,
        c.eligible_triggered_negative
    )?;
    writeln!(
        w,
        "| 触发且阳性 | 触发且阴性 | 触发但事件未知 | 触发但事件不适用 | 被排除评估的触发 |\n|---|---|---|---|---|\n| {} | {} | {} | {} | {} |\n",
        c.triggered_positive,
        c.triggered_negative,
        c.triggered_unknown,
        c.triggered_not_applicable,
        c.evaluation_excluded_triggers
    )?;
    super::output::reason_counts(w, "预测输入排除原因计数", &c.input_exclusions)?;
    super::output::reason_counts(w, "标签排除原因计数", &c.label_exclusions)?;
    super::output::reason_counts(w, "事件评估排除原因计数", &c.event_exclusions)?;
    super::output::reason_counts(w, "预测未知原因计数", &c.prediction_unknown_reasons)?;
    Ok(())
}
fn coverage(w: &mut impl Write, name: &str, v: &ComparisonCoverage) -> Result<()> {
    writeln!(
        w,
        "{name}：{}；分子/分母 {}/{}，原值 {}。\n",
        Text(&state(&v.status)?),
        v.numerator,
        v.denominator,
        optional(v.value.as_deref())
    )?;
    Ok(())
}
fn scopes(w: &mut impl Write, scope: &ComparisonDetectionScopes) -> Result<()> {
    writeln!(w, "\n全范围审计计数（混合分段，不能作为样本外成绩）：\n")?;
    counts(w, &scope.all)?;
    for (stage, metric) in &scope.stages {
        writeln!(w, "\n**{}**\n", Text(&state(stage)?))?;
        counts(w, &metric.counts)?;
        coverage(w, "总体合格阳性条件覆盖", &metric.conditional_coverage)?;
        coverage(w, "可预测合格阳性条件覆盖", &metric.predictable_coverage)?;
        field(w, "已知误报触发数", &metric.known_false_positive_triggers)?;
    }
    writeln!(w, "\n**四段区间外：不计入训练或样本外成绩**\n")?;
    counts(w, &scope.outside_partitions)?;
    Ok(())
}
pub(super) fn summary(w: &mut impl Write, payload: &ComparisonSummaryPayload) -> Result<()> {
    let body = &payload.summary;
    writeln!(
        w,
        "\n## 检测结果与完整分母\n\n完整原文：[汇总 JSON](summary.json)。只有固定阈值下的观测计数；本阶段研究资格未通过，不能据此宣称样本外增益。\n\n条件覆盖需要同时阅读分子、全部合格阳性分母和未知预测数；预测不完整时，已观测覆盖只是下界。未定义事件的连续目标，二元覆盖和误报不适用。未知标签不补零，也不计作阴性。\n"
    )?;
    field(w, "检测研究资格", &body.detection.research_eligible)?;
    super::output::restrictions(w, "原限制", &body.detection.limitations)?;
    for detector in &body.detection.detectors {
        writeln!(
            w,
            "\n### {:?} · {} · {}\n",
            detector.identity.baseline,
            Text(&detector.identity.original_capability.actual_name),
            Text(&component(&detector.identity.component)?)
        )?;
        field(w, "预测器实际可用", &detector.identity.predictor_available)?;
        scopes(w, &detector.total)?;
        for (date, day) in &detector.days {
            writeln!(
                w,
                "\n#### 来源日 {date}\n\n本日误报是实际计数，不把跨段总数除以日期数。\n"
            )?;
            scopes(w, day)?;
        }
    }
    writeln!(
        w,
        "\n## 同片段相对检测延迟\n\n参照为该片段已登记候选并集的最早时刻；单位是自然经过时间的微秒，不是交易日或交易时段数。没有独立事件起点，不能称为行情启动提前量。较早候选的预测未知时，首次已观测触发只能给出延迟上界。\n"
    )?;
    field(w, "事件提前/滞后", &body.delay.event_lead_lag)?;
    field(w, "无事件起点原因", &body.delay.event_lead_lag_reason)?;
    field(w, "延迟研究资格", &body.delay.research_eligible)?;
    super::output::restrictions(w, "延迟原限制", &body.delay.limitations)?;
    for episode in &body.delay.episodes {
        writeln!(
            w,
            "\n### 片段 {}\n\n登记 {}，目标总体 {}。\n",
            Text(&episode.episode_id),
            episode.registered,
            episode.population
        )?;
        field(w, "原登记并集参照（时刻/样本/快照）", &episode.reference)?;
        for scope in &episode.scopes {
            let title = match scope.stage {
                Some(s) => state(&s)?,
                None => "四段区间外".into(),
            };
            writeln!(w, "\n**{}**\n", Text(&title))?;
            for (identity, row) in body.delay.detectors.iter().zip(&scope.detectors) {
                writeln!(
                    w,
                    "\n{:?} · {}：{}；相对微秒 {}。\n",
                    identity.baseline,
                    Text(&component(&identity.component)?),
                    Text(&state(&row.status)?),
                    optional(row.relative_microseconds.as_deref())
                )?;
                field(w, "首次已观测触发", &row.first_observed_trigger)?;
                field(w, "首次未知预测", &row.first_unknown_prediction)?;
                counts(w, &row.counts)?;
            }
        }
    }
    Ok(())
}
