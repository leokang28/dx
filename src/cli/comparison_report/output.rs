//! Shared output primitives for this comparison report only.
use anyhow::Result;
use serde::Serialize;
use std::{
    fmt,
    io::{self, Write},
};

const OUTPUT_BYTES: usize = 1024 * 1024 * 1024;
pub(super) struct Output<W> {
    inner: W,
    remaining: usize,
}
impl<W: Write> Output<W> {
    pub(super) fn new(inner: W) -> Self {
        Self {
            inner,
            remaining: OUTPUT_BYTES,
        }
    }
}
impl<W: Write> Write for Output<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.remaining {
            return Err(io::Error::other("comparison_report_output_limit"));
        }
        let n = self.inner.write(bytes)?;
        self.remaining -= n;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Stream escaped text; hostile text cannot allocate an enlarged second body.
pub(super) struct Text<'a>(pub(super) &'a str);
impl fmt::Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for c in self.0.chars() {
            match c {
                '&' => f.write_str("&amp;")?,
                '<' => f.write_str("&lt;")?,
                '>' => f.write_str("&gt;")?,
                '|' => f.write_str("&#124;")?,
                '`' => f.write_str("&#96;")?,
                '[' => f.write_str("&#91;")?,
                ']' => f.write_str("&#93;")?,
                '*' => f.write_str("&#42;")?,
                '_' => f.write_str("&#95;")?,
                '\\' => f.write_str("&#92;")?,
                '#' => f.write_str("&#35;")?,
                c if c.is_control() => f.write_str(" ")?,
                c => write!(f, "{c}")?,
            }
        }
        Ok(())
    }
}

pub(super) fn raw(value: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}
pub(super) fn optional(value: Option<&str>) -> Text<'_> {
    Text(value.unwrap_or("缺失（null）"))
}
pub(super) fn state(value: &impl Serialize) -> Result<String> {
    let encoded = raw(value)?;
    let code = encoded
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(&encoded);
    let label = match code {
        "available" => "可用",
        "supported" => "支持",
        "unsupported" => "不支持",
        "degraded" => "降级",
        "fitted" => "已拟合",
        "selected" => "已选择",
        "not_selected" | "model_not_selected" => "未选择",
        "no_training_data" => "无训练样本",
        "no_tuning_data" => "无调参样本",
        "single_class" => "训练标签仅有一类",
        "training_unavailable" | "model_unavailable" => "模型不可用",
        "numerical_failure" => "数值计算失败",
        "fit_numerical_failure" => "拟合数值失败",
        "preparation_numerical_failure" => "模型准备数值失败",
        "input_excluded" => "预测输入被排除",
        "insufficient_samples" => "样本数不足",
        "insufficient_groups" => "独立组数不足",
        "no_fitted_candidate" => "无已拟合候选",
        "no_scored_candidate" => "无可评分候选",
        "scored" => "已计算调参损失",
        "triggered" => "已触发",
        "not_triggered" => "未触发",
        "unknown" => "未知",
        "positive" => "阳性",
        "negative" => "阴性",
        "not_applicable" => "不适用",
        "incomplete_predictions" => "预测不完整，仅为观测下界",
        "no_positive_denominator" => "无阳性分母",
        "no_population_samples" => "无总体内样本",
        "observed" => "已观测首次触发",
        "earlier_prediction_unknown" => "较早预测未知，延迟仅为上界",
        "training_rate" => "训练历史发生率",
        "training_mean" => "训练历史均值",
        "seeded_uniform_score" => "固定种子随机分数",
        "seeded_training_response" => "固定种子训练标签抽样",
        "train" => "训练段",
        "tune" => "调参段",
        "calibration" => "独立校准段",
        "test" => "最终测试段",
        "missing" => "来源缺失",
        "partial" => "部分可用",
        "model_unsupported" => "模型来源不支持",
        "missing_features" => "原特征缺失",
        "common_intersection_missing" => "不在共同样本交集",
        "outside_population" => "不在目标总体",
        "outside_partitions" => "四段区间外",
        "unknown_label" => "标签未知",
        "original_isolation_excluded" => "原时点隔离不合格",
        "event_not_defined" => "未定义二元事件",
        "purged_next_partition" => "与下一分段重叠而剔除",
        "embargo_session" => "处于隔离交易日",
        "unknown_label_end" => "标签结束时点未知",
        "label_not_temporal" => "标签不符合时点要求",
        _ => return Ok(code.to_owned()),
    };
    Ok(format!("{label}（{code}）"))
}

pub(super) fn reasons(values: &[impl Serialize]) -> Result<String> {
    if values.is_empty() {
        return Ok("无".into());
    }
    Ok(values
        .iter()
        .map(state)
        .collect::<Result<Vec<_>>>()?
        .join("；"))
}

pub(super) fn restrictions(w: &mut impl Write, name: &str, values: &[String]) -> Result<()> {
    writeln!(w, "{name}：\n")?;
    if values.is_empty() {
        writeln!(w, "无附加限制。\n")?;
    }
    for code in values {
        let (_, translated) = crate::cli::research_text::source_reason(code);
        writeln!(
            w,
            "- {}；原原因：{}",
            Text(translated.unwrap_or("保留原来源限制")),
            Text(code)
        )?;
    }
    writeln!(w)?;
    Ok(())
}

pub(super) fn family_names(
    values: &[crate::domain::research_capabilities::ResearchFeatureFamily],
) -> Result<String> {
    if values.is_empty() {
        return Ok("无".into());
    }
    values
        .iter()
        .map(|family| {
            Ok(format!(
                "{}（{}）",
                crate::cli::research_text::family(*family),
                raw(family)?
            ))
        })
        .collect::<Result<Vec<_>>>()
        .map(|v| v.join("、"))
}

pub(super) fn reason_counts<K: Serialize>(
    w: &mut impl Write,
    name: &str,
    values: &std::collections::BTreeMap<K, usize>,
) -> Result<()> {
    writeln!(w, "{name}：\n")?;
    if values.is_empty() {
        writeln!(w, "无。\n")?;
        return Ok(());
    }
    writeln!(w, "| 原因 | 原计数 |\n|---|---|")?;
    for (code, count) in values {
        writeln!(w, "| {} | {} |", Text(&state(code)?), count)?;
    }
    writeln!(w)?;
    Ok(())
}

pub(super) fn field(w: &mut impl Write, name: &str, value: &impl Serialize) -> Result<()> {
    writeln!(w, "{name}：{}。\n", Text(&raw(value)?))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparison_report_output_escapes_markup_without_changing_exact_values() {
        assert_eq!(
            Text("<a|`[x]*_\\#>\n汉字\u{1b}").to_string(),
            "&lt;a&#124;&#96;&#91;x&#93;&#42;&#95;&#92;&#35;&gt; 汉字 "
        );
        assert_eq!(
            optional(Some("0.0000000000000000001")).to_string(),
            "0.0000000000000000001"
        );
        assert_eq!(optional(Some("0")).to_string(), "0");
        assert_ne!(optional(None).to_string(), "0");
    }
    #[test]
    fn comparison_report_output_budget_counts_short_writes_and_preserves_prior_bytes() {
        #[derive(Default)]
        struct Short(Vec<u8>);
        impl Write for Short {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                let n = bytes.len().min(2);
                self.0.extend_from_slice(&bytes[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::Error::other("flush failed"))
            }
        }
        let mut out = Output::new(Short::default());
        assert_eq!(out.remaining, 1024 * 1024 * 1024);
        out.remaining = 5;
        out.write_all(b"12345").unwrap();
        assert_eq!(out.remaining, 0);
        assert!(out.write_all(b"6").is_err());
        assert_eq!(out.inner.0, b"12345");
        assert!(out.flush().is_err());
    }
}
