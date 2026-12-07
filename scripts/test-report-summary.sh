#!/usr/bin/env bash
# Synthetic cases distinguish relative residual direction, actual returns and unknowns.
set -euo pipefail
cd "$(dirname "$0")/.."
task_tmp=$(mktemp -d)
trap 'rm -rf "$task_tmp"' EXIT
jq -nc '
  {security_id:"A",return_status:"qualified",adjusted_change:"-0.01",activity_status:"anomaly",residual_status:"anomaly",z:"4",amount:"100000000",amount_ratio:"3"},
  {security_id:"B",return_status:"qualified",adjusted_change:"0.02",activity_status:"anomaly",residual_status:"anomaly",z:"-4",amount:"100000000",amount_ratio:"4"},
  {security_id:"C",return_status:"missing_current",adjusted_change:null,activity_status:"missing_current",residual_status:"return_unavailable",z:null,amount:null,amount_ratio:null},
  {security_id:"D",return_status:"qualified",adjusted_change:"0",activity_status:"anomaly",residual_status:"normal",z:"0",amount:"100000000",amount_ratio:"3"},
  {security_id:"E",return_status:"qualified",adjusted_change:"0.01",activity_status:"normal",residual_status:"anomaly",z:"3.5",amount:"100000000",amount_ratio:"1"}
' >"$task_tmp/securities.jsonl"
jq -nc '
  {candidate:{content:{kind:"synthetic_event"},anchor:{published_at:"2026-11-17T06:59:59Z",title_excerpt:"盘中合成事件"}},market:{response_status:"anomaly_observed"}},
  {candidate:{content:{kind:null},anchor:{published_at:"2026-11-17T07:00:00.125Z",title_excerpt:"收盘合成事件 | <tag>"}},market:{response_status:"anomaly_observed"}},
  {candidate:{content:{kind:null},anchor:{published_at:"2026-11-17T07:30:00Z",title_excerpt:"无映射合成事件"}},market:{response_status:"not_evaluable_no_mapping"}}
' >"$task_tmp/news.jsonl"
jq -n '{rules:{amount_lookback:20,amount_ratio_cutoff:"2",residual_z_cutoff:"3",graph_candidate_cap:2}}' >"$task_tmp/rules.json"
jq -n '{id:"synthetic",session_date:"2026-11-17",summary:{overall_status:"partial",graph_status:{status:"partial",reasons:["graph_capacity_exceeded"]},counts:{securities:5,source_news_articles:3,news_candidates:3,unclassified:2,unmapped:1,graph_candidates:3,groups:0}}}' >"$task_tmp/report.json"
render() {
  jq -r --slurpfile securities "$task_tmp/securities.jsonl" --slurpfile news "$task_tmp/news.jsonl" \
    --slurpfile groups "$task_tmp/groups.jsonl" --slurpfile rules "$task_tmp/rules.json" -f scripts/report-summary.jq "$task_tmp/report.json" >"$task_tmp/summary.md"
}
expect() { rg -F -q -- "$1" "$task_tmp/summary.md" || { echo "未找到预期：$1" >&2; exit 1; }; }
: >"$task_tmp/groups.jsonl"
render
expect '价格变化可计算 4 只，另 1 只不进入涨跌统计'
expect '上涨 2 只，下跌 1 只，持平 1 只；下跌占可计算样本 25%'
expect '横截面中位数：0.5%'
expect '| 放量且相对偏强 | 1 | 0 | 1 | 0 | 0 |'
expect '| 放量且相对偏弱 | 1 | 1 | 0 | 0 | 0 |'
expect '| 未触发候选（含不可计算） | 1 | 0 | 0 | 0 | 1 |'
expect '2 个候选与关联股票的同日报告异常共现，其中 1 个未分类'
expect '有 1 个锚点发表于当日上海 15:00 或之后'
expect '收盘合成事件   &lt;tag&gt;（上海时间 2026-11-17 15:00:00，并未'
expect '共同异动群体：不可用。3 个候选超过本次规则容量 2'
# Missing data must not become zero returns; valid zero groups must not become a failure.
jq -c 'select(.security_id=="C")' "$task_tmp/securities.jsonl" >"$task_tmp/one.jsonl"
mv "$task_tmp/one.jsonl" "$task_tmp/securities.jsonl"
: >"$task_tmp/news.jsonl"
jq '.summary.counts |= (.securities=1 | .news_candidates=0 | .source_news_articles=0 | .unclassified=0 | .unmapped=0 | .graph_candidates=0) | .summary.graph_status={status:"complete",reasons:[]}' "$task_tmp/report.json" >"$task_tmp/empty.json"
mv "$task_tmp/empty.json" "$task_tmp/report.json"
render
expect '下跌占可计算样本 不可算'
expect '横截面中位数：不可算'
expect '当日方向不可判断'
expect '共同异动群体：本次规则识别 0 个'
# Complete computation is distinct from statistical support and independent membership.
jq -nc '{status:"unvalidated_candidate",members:["A","B","C"]},{status:"passed_registered_null",members:["D","E","F","G"]}' >"$task_tmp/groups.jsonl"
jq '.summary.counts.groups=2' "$task_tmp/report.json" >"$task_tmp/group-report.json"
mv "$task_tmp/group-report.json" "$task_tmp/report.json"
render
expect '1 个通过注册统计对照，1 个尚未通过；最大群体 4 只股票'
expect '统计对照通过也不等于成员已独立验证'
: >"$task_tmp/groups.jsonl"
if render 2>"$task_tmp/error"; then echo '不完整群体导出被错误接受' >&2; exit 1; fi
rg -F -q '摘要输入数量与冻结报告不符' "$task_tmp/error"
jq '.summary.counts.groups=0' "$task_tmp/report.json" >"$task_tmp/group-report.json"
mv "$task_tmp/group-report.json" "$task_tmp/report.json"
# An incomplete local export must fail, not publish a misleading summary.
: >"$task_tmp/securities.jsonl"
if render 2>"$task_tmp/error"; then echo '不完整导出被错误接受' >&2; exit 1; fi
rg -F -q '摘要输入数量与冻结报告不符' "$task_tmp/error"
echo '报告摘要：方向、分母、新闻时序、缺失数据、群体降级和完整性验证通过。'
