#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/explanation-report.sh 解释请求.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp; do command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }; done
task_request=$(realpath "$1")
jq -e '.report_id and .context and .security_id and (.evidence_run_ids|type)=="array"' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.explanation-client.lock"
flock -n 9 || { echo '该目录已有解释客户端运行。' >&2; exit 2; }
jq -S '.evidence_run_ids|=sort | .member_run_ids=((.member_run_ids // [])|sort) | .rule_version=(.rule_version // "m2-explanation-v1")' "$task_request" >"$task_dir/request.json.tmp"
if [[ -f "$task_dir/request.json" ]]; then
  cmp -s "$task_dir/request.json" "$task_dir/request.json.tmp" || { echo '输出目录已绑定不同请求，请使用新目录。' >&2; exit 2; }
fi
mv "$task_dir/request.json.tmp" "$task_dir/request.json"
task_api=${DX_API_URL:-}
if [[ -z "$task_api" ]]; then task_binding=$(docker compose --env-file .local/compose.env port app 8080); task_api="http://$task_binding"; fi
curl --fail --silent --show-error --max-time 30 --max-filesize 4194304 -H 'Content-Type: application/json' --data-binary "@$task_dir/request.json" "$task_api/explanations/query" >"$task_dir/result.json.tmp"
# The original timestamp representation may use +00:00; compare its instant as well as all other fields.
jq -e --slurpfile request "$task_dir/request.json" '
  def utc: sub("\\+00:00$";"Z");
  (.request|.context.as_of|=utc)==($request[0]|.context.as_of|=utc)
  and (.content_hash|test("^[0-9a-f]{64}$")) and .causal_status=="unidentified"
  and (.explanations|type)=="array" and (.overlaps|type)=="array"
  and (.evidence_sources|map(.run_id)|sort)==$request[0].evidence_run_ids
  and (.member_sources|map(.run_id)|sort)==$request[0].member_run_ids
' "$task_dir/result.json.tmp" >/dev/null
jq -r -f scripts/explanation-summary.jq "$task_dir/result.json.tmp" >"$task_dir/summary.md.tmp"
{
  echo 'rank,theme_id,label,business_score,news_score,trading_score,score,supported_candidate,member_status,membership,relative_change,strength_status,evidence_run_id,member_run_id'
  jq -r '.explanations[]|[.rank,.theme_id,.label,.business.score,.news.score,.trading.score,.score,.supported_candidate,.member_status,.member.membership,.member.strength.relative_change,.member.strength.status,.evidence_run_id,.member_run_id]|@csv' "$task_dir/result.json.tmp"
} >"$task_dir/explanations.csv.tmp"
if [[ -f "$task_dir/result.json" ]]; then
  jq -e --slurpfile prior "$task_dir/result.json" '.content_hash==$prior[0].content_hash' "$task_dir/result.json.tmp" >/dev/null || { echo '结果指纹变化，请用新目录保留不同构建版本。' >&2; exit 1; }
fi
mv "$task_dir/result.json.tmp" "$task_dir/result.json"
mv "$task_dir/summary.md.tmp" "$task_dir/summary.md"
mv "$task_dir/explanations.csv.tmp" "$task_dir/explanations.csv"
echo "完成。阅读 $task_dir/summary.md；全部证据与时间见 result.json。"
