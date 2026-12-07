use super::{ComparisonReportScan, ReportItem, output::Output, walk};
use anyhow::Result;
use std::{io::Write, path::Path};

/// Streams the complete fixed prefix. A failed write, flush or input check is an
/// error; callers publishing files must stage output until this returns success.
pub fn render(directory: &Path, writer: impl Write) -> Result<ComparisonReportScan> {
    let mut out = Output::new(writer);
    let scan = walk(directory, |item| match item {
        ReportItem::View(view) => super::render_view::view(&mut out, view),
        ReportItem::Model(view, model) => super::render_models::model(&mut out, view, model),
        ReportItem::Summary(summary) => super::render_summary::summary(&mut out, summary),
        ReportItem::Page(prediction, exclusions) => {
            super::render_pages::page(&mut out, prediction, exclusions)
        }
    })?;
    writeln!(
        out,
        "\n## 固定前缀核验结果\n\n全部输入核验通过：{} 个已发布模型，{} 页，{}/{} 个原样本，{} 个模型行，{} 个检测组件；排除投影 {} 个样本、{} 个模型行。\n",
        scan.models,
        scan.pages,
        scan.samples,
        scan.registered_samples,
        scan.model_rows,
        scan.components,
        scan.excluded_samples,
        scan.excluded_model_rows
    )?;
    writeln!(
        out,
        "前缀性质：{}。输入链摘要：{}。\n\n核验不改变原拟合、选择、来源能力或研究资格。只有命令成功退出并完成输出，才能发布这份报告。",
        if scan.partial {
            "部分发布，保留原范围"
        } else {
            "完整发布"
        },
        scan.content_hash
    )?;
    out.flush()?;
    Ok(scan)
}
