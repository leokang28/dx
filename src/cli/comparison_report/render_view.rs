use super::output::{Text, field, raw, state};
use crate::{
    application::{comparison_queries::ComparisonView, comparison_work_plan::ComparisonWorkKind},
    domain::{research_capabilities::ResearchBaseline, research_request::ResearchTrack},
};
use anyhow::Result;
use std::io::Write;

pub(super) fn view(w: &mut impl Write, view: &ComparisonView) -> Result<()> {
    let count = &view.original.counts;
    writeln!(
        w,
        "# 基准比较报告\n\n**当前研究资格未通过，不能据此认定模型具有样本外优势。** 本报告用于核对实际来源能力、训练与选择状态、固定阈值观测结果及其完整分母。原始响应分数没有经过独立校准，不能解释为上涨概率或可成交收益。\n"
    )?;
    let prefix = if view.partial {
        "部分发布：只包含这个时点可见的前缀"
    } else {
        "完整发布：原最终汇总在固定前缀中可见"
    };
    writeln!(
        w,
        "工程范围：{prefix}；已发布 {}/{} 个执行单位，预测覆盖 {}/{} 个原样本。拟合和Tune选择单独列在逐模型章节，工程完成不授予研究资格。\n",
        view.context.through_units,
        view.plan.units().len(),
        view.published_prediction_samples,
        count.registered
    )?;
    if count.registered == 0 {
        writeln!(
            w,
            "原登记范围为零样本。零值来自已核验范围，不能解释为读取失败，也不能构成有效预测。\n"
        )?;
    }
    if view.partial {
        writeln!(
            w,
            "尚未发布的模型或汇总保持“尚未发布”；不能将其当作不支持、拟合失败或零结果。\n"
        )?;
    }
    writeln!(
        w,
        "## 如何判断这份结果\n\n1. 先看下面四段样本与逐模型的训练/Tune原因。无训练样本、无调参选择、来源不支持、数值失败分别处理；不能互相替代。\n2. 再核对比较轨道与分母。只有同一范围、目标、时点和样本口径才有可比性；总体、预测可用和结果可评估不是同一个分母。\n3. 阅读最终测试段的条件覆盖、已知误报及未知结果。训练/Tune结果与跨段审计总计不能作为样本外成绩。后续独立统计验证与校准未通过时，仍不能给模型下有效性结论。\n"
    )?;
    match view.original.configuration.track {
        ResearchTrack::Common => writeln!(
            w,
            "当前轨道：Common，共同样本交集；交集模型为 {}。不满足交集的样本仍保留在账本中。\n",
            Text(&raw(&view.cohorts.common_models)?)
        )?,
        ResearchTrack::Detector => writeln!(
            w,
            "当前轨道：Detector，各模型使用自己的可用样本。分母不同，不能把比率差直接当作同样本模型增益。\n"
        )?,
    }
    writeln!(
        w,
        "## 原始范围与四段时钟\n\n登记 {}，目标总体 {}，总体外 {}，四段区间外 {}。时刻保留原ISO8601/UTC表示；来源日期保持原交易日。\n",
        count.registered, count.population, count.outside_population, count.outside_partitions
    )?;
    writeln!(
        w,
        "| 分段 | 登记 | 目标总体 | 已知标签 | 未知标签 | 原时点合格 |\n|---|---|---|---|---|---|"
    )?;
    for (stage, c) in &count.stages {
        writeln!(
            w,
            "| {} | {} | {} | {} | {} | {} |",
            Text(&state(stage)?),
            c.registered,
            c.population,
            c.known_labels,
            c.unknown_labels,
            c.partition_eligible
        )?;
    }
    writeln!(w)?;
    field(w, "原目标", &view.original.configuration.target)?;
    field(
        w,
        "数据性质（合成夹具保留synthetic标记）",
        &view
            .original
            .capabilities
            .sources
            .first()
            .map(|source| &source.provenance),
    )?;
    field(
        w,
        "原四段区间与标签截止",
        &view.original.configuration.partitions,
    )?;
    field(w, "固定原始分数阈值", &view.configuration.score_threshold)?;
    field(
        w,
        "连续目标的注册事件阈值（null时二元指标不适用）",
        &view.configuration.outcome_event,
    )?;
    writeln!(
        w,
        "## 实际模型能力与发布状态\n\n| 基准 | 实际名称 | 能力 | 固定前缀中的发布 | 缺失来源 | 部分来源 |\n|---|---|---|---|---|---|"
    )?;
    for baseline in ResearchBaseline::ALL {
        let cap = &view.cohorts.model_capabilities[&baseline];
        let published = view.units.iter().any(|u| matches!(u.unit.work, ComparisonWorkKind::Model { baseline: b, .. } if b == baseline));
        writeln!(
            w,
            "| {baseline:?} | {} | {} | {} | {} | {} |",
            Text(&cap.actual_name),
            Text(&state(&cap.status)?),
            if published {
                "已发布，详见逐模型拟合/选择"
            } else {
                "尚未发布"
            },
            Text(&super::output::family_names(&cap.missing_families)?),
            Text(&super::output::family_names(&cap.partial_families)?)
        )?;
    }
    writeln!(
        w,
        "\n能力支持表示相应输入合同可用，不表示已拟合、已选择或研究通过。B0历史控制和随机控制独立报告；B1—B6保留全部惩罚候选和原Tune选择。\n"
    )?;
    writeln!(
        w,
        "<details><summary>完整比较选择分母与复算身份</summary>\n"
    )?;
    field(w, "共同样本各分段原始计数", &view.cohorts.common)?;
    for (baseline, counts) in &view.cohorts.models {
        field(w, &format!("{baseline:?}各分段原始计数"), counts)?;
    }
    field(w, "完整固定上下文", &view.context)?;
    super::output::restrictions(w, "来源范围限制", &view.cohorts.limitations)?;
    writeln!(
        w,
        "完整原文：[目录 JSON](view.json)。离线一致性不授予数据库来源或执行权限。\n\n</details>\n"
    )?;
    Ok(())
}
