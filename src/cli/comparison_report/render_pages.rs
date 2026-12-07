use super::{
    output::{Text, field, optional, raw, reasons, state},
    wire::*,
};
use anyhow::Result;
use std::io::Write;

pub(super) fn page(
    w: &mut impl Write,
    page: &ComparisonPredictionPayload,
    exclusions: &ComparisonExclusionPayload,
) -> Result<()> {
    let index = page.input_page;
    writeln!(
        w,
        "\n## 预测原页 {index:03}\n\n本页 {} 个原样本；排除投影扫描 {} 个样本，命中 {} 个样本、{} 个模型行。下一原页：{}。\n\n完整原文：[预测 JSON](pages/{index:03}/prediction.json) · [排除 JSON](pages/{index:03}/exclusions.json)。所有分数均为原始响应值，未校准为概率。\n",
        page.prediction.samples.len(),
        exclusions.scanned_samples,
        exclusions.samples.len(),
        exclusions
            .samples
            .iter()
            .map(|s| s.triggers.len())
            .sum::<usize>(),
        Text(&raw(&page.next_input_page)?)
    )?;
    for sample in &page.prediction.samples {
        let first = &sample.triggers[0];
        writeln!(
            w,
            "\n### 样本序号 {} · {}\n\n触发时刻 {}；片段 {}；快照 {}。\n",
            sample.ordinal,
            Text(&first.original_isolation.interval.sample_id),
            first.context.trigger_at,
            Text(&sample.episode_id),
            Text(&sample.snapshot_id)
        )?;
        let stage = match first.original_isolation.stage {
            Some(s) => state(&s)?,
            None => "四段区间外".into(),
        };
        writeln!(
            w,
            "所属分段：{}；原时点隔离合格：{}；原隔离原因：{}。\n",
            Text(&stage),
            first.original_isolation.partition_eligible,
            Text(&reasons(&first.original_isolation.reasons)?)
        )?;
        if let Some(label) = &first.original_label {
            field(w, "原目标标签（null 表示未知，不是零或阴性）", &label.value)?;
            writeln!(
                w,
                "原标签样本/分母：{}/{}；时点合格：{}；研究合格：{}。\n",
                Text(&raw(&label.sample_count)?),
                Text(&raw(&label.denominator)?),
                label.temporal_eligible,
                label.research_eligible
            )?;
            field(
                w,
                "原标签截止、实际结束及可用时刻",
                &(
                    &label.selection.label_read_as_of,
                    &label.actual_label_end,
                    &label.required_evidence_available_at,
                    &label.outcome_available_at,
                    &label.latest_received_at,
                ),
            )?;
            super::output::restrictions(w, "原标签限制", &label.reasons)?;
        } else {
            writeln!(w, "原标签未读取（null）；不能当作零值或阴性。\n")?;
        }
        for row in &sample.triggers {
            trigger(w, row)?;
        }
    }
    Ok(())
}

pub(super) fn trigger(w: &mut impl Write, row: &ComparisonTriggerRow) -> Result<()> {
    writeln!(
        w,
        "\n#### {:?}\n\n特征齐备：{}；预测输入合格：{}；标签使用合格：{}；样本内：{}。\n",
        row.baseline,
        row.cohort.features_available,
        row.cohort.prediction_input_eligible,
        row.cohort.label_use_eligible,
        row.cohort.in_sample
    )?;
    field(w, "缺失原字段", &row.cohort.missing_columns)?;
    writeln!(
        w,
        "输入排除：{}。标签排除：{}。\n",
        Text(&reasons(&row.cohort.prediction_exclusions)?),
        Text(&reasons(&row.cohort.label_exclusions)?)
    )?;
    writeln!(
        w,
        "事件：{}；事件评估合格：{}；评估排除：{}。\n",
        Text(&state(&row.outcome.state)?),
        row.outcome.evaluation_eligible,
        Text(&reasons(&row.outcome.exclusions)?)
    )?;
    writeln!(
        w,
        "| 检测组件 | 原始分数 | 触发状态 | 未知原因 | 原错误 |\n|---|---|---|---|---|"
    )?;
    for component in &row.components {
        let reason = component
            .unknown_reason
            .as_ref()
            .map(state)
            .transpose()?
            .unwrap_or_else(|| "无".into());
        writeln!(
            w,
            "| {} | {} | {} | {} | {} |",
            Text(&super::render_summary::component(&component.kind)?),
            optional(component.score.as_deref()),
            Text(&state(&component.state)?),
            Text(&reason),
            Text(&raw(&component.error)?)
        )?;
    }
    writeln!(w)?;
    match &row.prediction {
        ComparisonTriggerPrediction::PreparationFailure { failure, .. } => {
            field(w, "模型准备失败（保留阶段、批次、原错误）", failure)?;
        }
        ComparisonTriggerPrediction::B0 { prediction } => {
            writeln!(
                w,
                "B0训练状态：{}；历史控制：{}；随机控制：{}。\n",
                Text(&state(&prediction.training_state)?),
                Text(&state(&prediction.historical.status)?),
                Text(&state(&prediction.random.status)?)
            )?;
            field(w, "随机控制原抽样身份", &prediction.draw)?;
            field(
                w,
                "两个控制的原错误",
                &(&prediction.historical.error, &prediction.random.error),
            )?;
        }
        ComparisonTriggerPrediction::Linear {
            prediction,
            selected_penalty,
            tuning_exclusions,
            ..
        } => {
            writeln!(
                w,
                "原选择 λ={}；Tune限制：{}。\n",
                optional(selected_penalty.as_deref()),
                Text(&reasons(tuning_exclusions)?)
            )?;
            writeln!(
                w,
                "| λ候选 | 原始响应分数 | 评分状态 | 原错误 |\n|---|---|---|---|"
            )?;
            for score in &prediction.scores {
                writeln!(
                    w,
                    "| {} | {} | {} | {} |",
                    Text(&score.penalty),
                    optional(score.value.as_deref()),
                    Text(&state(&score.status)?),
                    Text(&raw(&score.error)?)
                )?;
            }
            writeln!(w)?;
            field(w, "原变换错误", &prediction.transform_error)?;
            field(w, "原缩放值、缺失及外推标记", &prediction.transformed)?;
        }
    }
    Ok(())
}
