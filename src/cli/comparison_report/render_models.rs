use super::{
    output::{Text, field, optional, state},
    wire::*,
};
use crate::{
    application::{comparison_queries::ComparisonView, comparison_work_plan::ComparisonWorkKind},
    domain::research_request::ResearchResponse,
};
use anyhow::Result;
use std::io::Write;

pub(super) fn model(
    w: &mut impl Write,
    view: &ComparisonView,
    payload: &ComparisonModelPayload,
) -> Result<()> {
    let ComparisonWorkKind::Model { baseline, .. } = payload.index.unit.work else {
        unreachable!("validated model")
    };
    let capability = &view.cohorts.model_capabilities[&baseline];
    writeln!(
        w,
        "\n## {baseline:?}：{}\n\n实际能力：{}。完整原文：[模型 JSON](models/{baseline:?}.json)。\n",
        Text(&capability.actual_name),
        Text(&state(&capability.status)?)
    )?;
    super::output::restrictions(w, "来源限制", &capability.limitations)?;
    match &payload.model.model {
        ComparisonModelPayloadBody::B0 { prepared } => {
            let model = &prepared.model;
            writeln!(
                w,
                "训练标签池 {} 条；训练状态：{}；训练阳性数：{}。\n",
                model.training_pool.len(),
                Text(&state(&model.training_state)?),
                Text(&super::output::raw(&model.positive_samples)?)
            )?;
            writeln!(w, "| 控制 | 状态 | 精确值 | 错误 |\n|---|---|---|---|")?;
            let historical = &model.historical;
            writeln!(
                w,
                "| {} | {} | {} | {} |\n",
                Text(&state(&historical.kind)?),
                Text(&state(&historical.status)?),
                optional(historical.value.as_deref()),
                Text(&super::output::raw(&historical.error)?)
            )?;
            let random = if matches!(model.target.response, ResearchResponse::Binary { .. }) {
                "固定种子均匀随机分数，独立于历史发生率；逐样本值见预测明细"
            } else {
                "固定种子从训练标签池抽样，空训练池时不可用；逐样本值见预测明细"
            };
            writeln!(w, "随机控制：{random}。两种控制同时报告，不按结果挑选。\n")?;
            field(w, "固定随机种子", &model.random_seed)?;
        }
        ComparisonModelPayloadBody::Linear { candidates, tuning } => {
            for batch in &candidates.batches {
                if let ComparisonCandidateBatchState::NumericalFailure { stage, error } =
                    &batch.model
                {
                    writeln!(
                        w,
                        "统计发布 {}（{} 个原样本）计算失败；阶段 {}；{}。\n",
                        batch.publication.ordinal,
                        batch.samples,
                        Text(&super::output::raw(stage)?),
                        Text(&super::output::raw(error)?)
                    )?;
                }
            }
            match &candidates.result {
                ComparisonCandidateResult::NumericalFailure { failure } => {
                    writeln!(
                        w,
                        "**模型准备数值失败，未产生可用候选；不记作样本不足。**\n"
                    )?;
                    field(w, "原失败阶段、批次及错误", failure)?;
                }
                ComparisonCandidateResult::Calculated {
                    candidates: model, ..
                } => {
                    linear_candidates(w, model)?;
                }
            }
            match &tuning.result {
                ComparisonTuningResult::CandidateNumericalFailure { failure } => {
                    writeln!(w, "Tune 未选择：模型准备失败。\n")?;
                    field(w, "保留原失败", failure)?;
                }
                ComparisonTuningResult::Calculated {
                    selection: selected,
                } => {
                    selection(w, selected)?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn linear_candidates(
    w: &mut impl Write,
    model: &ComparisonLinearCandidates,
) -> Result<()> {
    writeln!(
        w,
        "训练合格/使用：{}/{}；独立组：{}；训练限制：{}。\n",
        model.training.eligible_samples,
        model.training.used_samples,
        model.training.combined_groups,
        Text(&super::output::reasons(&model.training.exclusions)?)
    )?;
    writeln!(w, "| λ | 拟合状态 | 原错误 |\n|---|---|---|")?;
    for fit in &model.candidates {
        writeln!(
            w,
            "| {} | {} | {} |",
            Text(&fit.penalty),
            Text(&state(&fit.status)?),
            Text(&super::output::raw(&fit.error)?)
        )?;
    }
    writeln!(w, "\n<details><summary>训练变换与全部候选参数</summary>\n")?;
    field(w, "原训练缩放", &model.scaler)?;
    for fit in &model.candidates {
        if let Some(solution) = &fit.solution {
            writeln!(
                w,
                "λ={}，训练样本 {}，维度 {}。\n",
                Text(&fit.penalty),
                solution.sample_count,
                solution.dimensions
            )?;
            field(w, "截距", &solution.intercept)?;
            field(w, "按原字段顺序的系数", &solution.coefficients)?;
            field(w, "求解残差与容差", &solution.residual)?;
        }
    }
    field(w, "统计正文摘要", &model.statistics_hash)?;
    writeln!(
        w,
        "完整矩阵、原字段与发布引用保存在本模型 JSON。\n\n</details>\n"
    )?;
    Ok(())
}

pub(super) fn selection(w: &mut impl Write, selection: &ComparisonTuningSelection) -> Result<()> {
    writeln!(
        w,
        "Tune：{}；原选择 λ={}；合格/使用样本 {}/{}，独立组 {}。\n",
        Text(&state(&selection.status)?),
        optional(selection.selected_penalty.as_deref()),
        selection.eligible_samples,
        selection.used_samples,
        selection.combined_groups
    )?;
    writeln!(
        w,
        "未选择原因：{}。\n",
        Text(&super::output::reasons(&selection.exclusions)?)
    )?;
    writeln!(
        w,
        "| λ | 损失状态 | 评分/失败样本 | 平方误差和 | 平均平方误差 |\n|---|---|---|---|---|"
    )?;
    for loss in &selection.losses {
        writeln!(
            w,
            "| {} | {} | {}/{} | {} | {} |",
            Text(&loss.penalty),
            Text(&state(&loss.status)?),
            loss.scored_samples,
            loss.failed_samples,
            optional(loss.sum_squared_error.as_deref()),
            optional(loss.mean_squared_error.as_deref())
        )?;
    }
    for loss in &selection.losses {
        if loss.fit_error.is_some() || loss.first_failure.is_some() || loss.summary_error.is_some()
        {
            writeln!(
                w,
                "\nλ={} 原错误：{}。\n",
                Text(&loss.penalty),
                Text(&super::output::raw(&(
                    &loss.fit_error,
                    &loss.first_failure,
                    &loss.summary_error
                ))?)
            )?;
        }
    }
    writeln!(
        w,
        "\n选择只使用 Tune 原始损失；没有原选择时不补默认 λ，不把训练拟合成功当作研究通过。\n"
    )?;
    Ok(())
}
