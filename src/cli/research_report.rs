//! Offline validation and bounded rendering of downloaded fixed research pages.
use crate::{
    application::{
        research_pages::{
            RESEARCH_PAGE_BYTES, ResearchExclusionPage, ResearchPageProgress, ResearchSamplePage,
        },
        research_persistence::ResearchPreparationStatus,
        research_queries::ResearchView,
    },
    domain::{
        research_candidates::ResearchDiscoveryPath,
        research_capabilities::{
            ResearchCapabilityEvidence, ResearchCapabilityStatus, ResearchFeatureFamily,
        },
        research_isolation::ResearchIsolationReason,
        research_labels::ResearchLabelValue,
        research_partitions::ResearchStage,
    },
};
use serde::de::DeserializeOwned;
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

const VIEW_BYTES: u64 = 128 * 1024 * 1024;
const INPUT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const OUTPUT_BYTES: u64 = 1024 * 1024 * 1024;

fn read<T: DeserializeOwned>(path: &Path, maximum: u64, total: &mut u64) -> anyhow::Result<T> {
    anyhow::ensure!(
        std::fs::metadata(path)?.is_file(),
        "report_input_limit: regular file required"
    );
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    let limit = maximum.min(INPUT_BYTES.saturating_sub(*total));
    anyhow::ensure!(
        metadata.is_file() && metadata.len() <= limit,
        "report_input_limit: bounded regular file required"
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= limit,
        "report_input_limit: input grew beyond its budget"
    );
    *total += bytes.len() as u64;
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn read_view(path: &Path) -> anyhow::Result<ResearchView> {
    let view: ResearchView = read(path, VIEW_BYTES, &mut 0)?;
    view.validate()?;
    Ok(view)
}

struct LimitedWriter<W> {
    inner: W,
    written: u64,
}
impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > OUTPUT_BYTES - self.written {
            return Err(std::io::Error::other(
                "report_output_limit: report exceeds 1 GiB",
            ));
        }
        let count = self.inner.write(bytes)?;
        self.written += count as u64;
        Ok(count)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn cell(value: &str) -> String {
    let mut result = String::new();
    for ch in value.chars() {
        match ch {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '|' => result.push_str("&#124;"),
            '`' => result.push_str("&#96;"),
            '[' => result.push_str("&#91;"),
            ']' => result.push_str("&#93;"),
            '*' => result.push_str("&#42;"),
            '_' => result.push_str("&#95;"),
            '\\' => result.push_str("&#92;"),
            ch if ch.is_control() => result.push(' '),
            ch => result.push(ch),
        }
    }
    result
}
fn encoded(value: &impl serde::Serialize) -> anyhow::Result<String> {
    Ok(cell(&serde_json::to_string(value)?))
}
fn reason(value: &str) -> String {
    let (code, translated) = super::research_text::source_reason(value);
    translated
        .map(str::to_owned)
        .unwrap_or_else(|| format!("未翻译原因：{}", cell(code)))
}
fn reasons(values: &[String]) -> String {
    let translated = values
        .iter()
        .map(|v| reason(v))
        .collect::<std::collections::BTreeSet<_>>();
    if translated.is_empty() {
        "无附加限制".into()
    } else {
        translated.into_iter().collect::<Vec<_>>().join("；")
    }
}
fn stage(stage: ResearchStage) -> &'static str {
    match stage {
        ResearchStage::Train => "训练",
        ResearchStage::Tune => "调参",
        ResearchStage::Calibration => "校准",
        ResearchStage::Test => "最终测试",
    }
}

fn families(values: &[ResearchFeatureFamily]) -> String {
    if values.is_empty() {
        "无".into()
    } else {
        values
            .iter()
            .map(|x| super::research_text::family(*x))
            .collect::<Vec<_>>()
            .join("、")
    }
}
fn isolation(reason: ResearchIsolationReason) -> &'static str {
    match reason {
        ResearchIsolationReason::OutsidePopulation => "不属于声明候选人群",
        ResearchIsolationReason::OutsidePartitions => "不在四段登记区间",
        ResearchIsolationReason::UnknownLabelEnd => "标签实际终点未知",
        ResearchIsolationReason::LabelNotTemporal => "标签不满足时间资格",
        ResearchIsolationReason::PurgedNextPartition => "信息区间跨入后续阶段",
        ResearchIsolationReason::EmbargoSession => "处于交易日隔离区间",
    }
}

/// Output is staging text until this function succeeds; publishing is a separate operation.
pub fn render(directory: &Path, output: impl Write) -> anyhow::Result<()> {
    let mut received = 0;
    let view: ResearchView = read(&directory.join("view.json"), VIEW_BYTES, &mut received)?;
    view.validate()?;
    let mut progress = ResearchPageProgress::new(&view)?;
    let mut out = LimitedWriter {
        inner: output,
        written: 0,
    };
    writeln!(out, "# 实验准备报告\n")?;
    match &view.result {
        None => writeln!(
            out,
            "本报告是已冻结的部分视图，没有可见的完整实验汇总。已提交范围核验通过后才能使用本报告；任务是否仍在运行或已取消，请查看任务状态。\n"
        )?,
        Some(result) => match result.content.status {
            ResearchPreparationStatus::InsufficientData => writeln!(
                out,
                "实验准备已完整封存，但四段合格样本不足（insufficient_data）。当前不能用于拟合、比较或发布预测结果。零合格阶段：{}。\n",
                result
                    .content
                    .empty_eligible_stages
                    .iter()
                    .map(|s| stage(*s))
                    .collect::<Vec<_>>()
                    .join("、")
            )?,
            ResearchPreparationStatus::Prepared => writeln!(
                out,
                "实验准备已完整封存（prepared），四段均有分段合格样本；样本充分性、模型拟合、样本外校准和预测有效性仍需后续研究验证。\n"
            )?,
        },
    }
    writeln!(
        out,
        "本实验为事后历史模拟。真实登记时间：{}；固定读取时点：{}。这些时间不替代原训练标签截止。\n",
        view.context.registered_at, view.context.read_as_of
    )?;
    writeln!(
        out,
        "实验ID：`{}`；原构建：`{}`；固定视图：`{}`。\n",
        view.context.job_id, view.context.build_fingerprint, view.context.view_hash
    )?;
    writeln!(
        out,
        "来源入册 {}，声明人群 {}，人群范围外 {}，四段区间外 {}；当前导出 {} / {} 批、{} / {} 样本。\n",
        view.counts.registered,
        view.counts.population,
        view.counts.outside_population,
        view.counts.outside_partitions,
        view.batches.len(),
        view.expected_batches,
        view.committed_samples,
        view.counts.registered
    )?;
    writeln!(
        out,
        "人群是新闻与行情候选并集，不是全证券观测网格。未知标签不当作负例；分段合格不代表研究有效。模型未拟合，未获得研究有效资格。\n"
    )?;
    writeln!(
        out,
        "目标与窗口（原精确口径）：{}。分析价变化不表示可执行含成本收益。\n",
        encoded(&view.configuration.target)?
    )?;
    writeln!(
        out,
        "## 四段登记分母\n\n下表是完整登记范围；部分视图实际导出数量另见文末。\n"
    )?;
    writeln!(
        out,
        "| 阶段 | 起点（含） | 终点（不含） | 标签读取截止 | 入册 | 人群 | 有值 | 未知 | 分段合格 |\n| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: |"
    )?;
    for s in ResearchStage::ALL {
        let part = view.configuration.partitions.partition(s);
        let count = &view.counts.stages[&s];
        writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            stage(s),
            part.start,
            part.end,
            part.label_read_as_of,
            count.registered,
            count.population,
            count.known_labels,
            count.unknown_labels,
            count.partition_eligible
        )?;
    }
    writeln!(
        out,
        "\n## 基准能力\n\n能力仅说明来源可构造；supported也不等同模型已经实现或预测有效。部分覆盖和缺失能力按原证据保留。\n"
    )?;
    writeln!(
        out,
        "| 基准 | 实际名称 | 来源能力 | 缺失 | 部分覆盖 | 限制说明（完整原码保留在视图） |\n| --- | --- | --- | --- | --- | --- |"
    )?;
    for (baseline, capability) in &view.capabilities.baselines {
        let status = match capability.status {
            ResearchCapabilityStatus::Supported => "可构造",
            ResearchCapabilityStatus::Degraded => "能力受限",
            ResearchCapabilityStatus::Unsupported => "不支持",
        };
        writeln!(
            out,
            "| {:?} | {} | {} | {} | {} | {} |",
            baseline,
            cell(&capability.actual_name),
            status,
            families(&capability.missing_families),
            families(&capability.partial_families),
            reasons(&capability.limitations)
        )?;
    }
    writeln!(
        out,
        "\n### 逐日十一类证据\n\n下列可用证据仍受公开时间核验和实际覆盖限制；完整时间证据、来源hash与能力配置见 [固定视图](view.json)。\n"
    )?;
    writeln!(
        out,
        "| 原时点 | 特征族 | 状态 | 实际接收时间 | 限制或缺失原因 |\n| --- | --- | --- | --- | --- |"
    )?;
    for source in &view.capabilities.sources {
        for (kind, evidence) in &source.families {
            let (status, received_at, reason) = match evidence {
                ResearchCapabilityEvidence::Available {
                    received_at,
                    limitations,
                    ..
                } => ("来源可用", received_at.to_string(), reasons(limitations)),
                ResearchCapabilityEvidence::Missing { reason } => {
                    ("缺失", "未知".into(), self::reason(reason))
                }
            };
            writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                source.as_of,
                super::research_text::family(*kind),
                status,
                received_at,
                reason
            )?;
        }
    }
    let dependencies = &view.dependencies;
    writeln!(
        out,
        "\n## 依赖与完整样本\n\n谱系组 {}，证券关联组 {}，时间块 {}，时间关联组 {}，合并依赖组 {}。这些组是保守关联分组，不是独立样本数量的统计证明。\n",
        dependencies.lineage_groups,
        dependencies.security_groups,
        dependencies.time_blocks,
        dependencies.time_groups,
        dependencies.combined_groups
    )?;
    writeln!(
        out,
        "每个已提交样本均列出；原候选、证券成员、完整标签时钟、隔离及依赖正文保存在对应批的JSON账本。数值按来源精确字符串展示；二元标签的真实零值与未知分开。\n"
    )?;
    writeln!(
        out,
        "| 序号 | 样本ID | 触发时点 | 阶段 | 发现路径 | 成员数 | 标签值 | 分段资格 | 标签研究资格 | 原因 | 账本 |\n| ---: | --- | --- | --- | --- | ---: | --- | --- | --- | --- | --- |"
    )?;
    let mut excluded = 0;
    for batch in 0..view.batches.len() {
        let dir = directory.join(format!("pages/{batch:03}"));
        let samples: ResearchSamplePage = read(
            &dir.join("samples.json"),
            RESEARCH_PAGE_BYTES as u64,
            &mut received,
        )?;
        let exclusions: ResearchExclusionPage = read(
            &dir.join("exclusions.json"),
            RESEARCH_PAGE_BYTES as u64,
            &mut received,
        )?;
        progress.accept_with_exclusions(&samples, &exclusions)?;
        excluded += exclusions.excluded.len();
        for row in &samples.batch.samples {
            let label = row.outcome.label.as_ref();
            let measurement = match label.and_then(|l| l.value.as_ref()) {
                None => "未知".into(),
                Some(ResearchLabelValue::Continuous { value }) => cell(value),
                Some(ResearchLabelValue::Binary {
                    measurement,
                    positive,
                }) => format!("{}；正例={}", cell(measurement), positive),
            };
            let mut reasons = row
                .isolation
                .reasons
                .iter()
                .map(|r| isolation(*r).to_string())
                .collect::<Vec<_>>();
            if let Some(label) = label {
                reasons.extend(label.reasons.iter().map(|r| format!("标签：{}", reason(r))));
            }
            if !row.candidate.registration_notes.is_empty() {
                reasons.push(format!(
                    "登记说明：{}",
                    encoded(&row.candidate.registration_notes)?
                ));
            }
            let discovery = match row.candidate.discovery_path {
                Some(ResearchDiscoveryPath::News) => "新闻",
                Some(ResearchDiscoveryPath::Market) => "行情",
                None => "人群外",
            };
            writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | [样本](pages/{batch:03}/samples.json) / [排除](pages/{batch:03}/exclusions.json) |",
                row.ordinal,
                row.candidate.sample_id,
                row.partition.trigger.trigger_at,
                row.isolation.stage.map(stage).unwrap_or("区间外"),
                discovery,
                row.candidate.snapshot.observation.members.len(),
                measurement,
                if row.isolation.partition_eligible {
                    "合格（探索性）"
                } else {
                    "排除"
                },
                match label {
                    Some(l) if l.research_eligible => "具备标签资格",
                    Some(_) => "不具备",
                    None => "不适用",
                },
                if reasons.is_empty() {
                    "无分段排除原因".into()
                } else {
                    reasons.join("；")
                }
            )?;
        }
    }
    let counts = progress.finish()?;
    writeln!(
        out,
        "\n## 导出完整性\n\n本固定前缀核验完成：{} 样本、{} 人群外、{} 区间外、{} 条分段排除。所有样本页与排除投影逐条对应；未读取的后续批次没有被计入本前缀。\n",
        counts.registered, counts.outside_population, counts.outside_partitions, excluded
    )?;
    writeln!(
        out,
        "| 当前导出阶段 | 入册 | 人群 | 有值 | 未知 | 分段合格 |\n| --- | ---: | ---: | ---: | ---: | ---: |"
    )?;
    for s in ResearchStage::ALL {
        let count = &counts.stages[&s];
        writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            stage(s),
            count.registered,
            count.population,
            count.known_labels,
            count.unknown_labels,
            count.partition_eligible
        )?;
    }
    writeln!(
        out,
        "\n判断顺序：先确认完整前缀与四段分母，再查看未知标签/排除原因及来源能力。尚未完成基准拟合、样本外评估和成交模拟，因此本报告不提供买卖结论或有效预测概率。"
    )?;
    out.flush()?;
    Ok(())
}
