#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/role-report.sh 角色请求.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp; do command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }; done
task_request=$(realpath "$1")
jq -e '.member_run_id and .context' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.role-client.lock"
flock -n 9 || { echo '该目录已有角色客户端运行。' >&2; exit 2; }
jq -S '.rule_version=(.rule_version // "m2-role-v1")' "$task_request" >"$task_dir/request.json.tmp"
if [[ -f "$task_dir/request.json" ]]; then
  cmp -s "$task_dir/request.json" "$task_dir/request.json.tmp" || { echo '输出目录已绑定不同请求，请使用新目录。' >&2; exit 2; }
fi
mv "$task_dir/request.json.tmp" "$task_dir/request.json"
task_api=${DX_API_URL:-}
if [[ -z "$task_api" ]]; then task_binding=$(docker compose --env-file .local/compose.env port app 8080); task_api="http://$task_binding"; fi
curl --fail --silent --show-error --max-time 30 --max-filesize 16777216 -H 'Content-Type: application/json' --data-binary "@$task_dir/request.json" "$task_api/roles/query" >"$task_dir/result.json.tmp"
jq -e --slurpfile request "$task_dir/request.json" '
  def utc: sub("\\+00:00$";"Z");
  (.request|.context.as_of|=utc)==($request[0]|.context.as_of|=utc)
  and all([.content_hash,.input_hash,.rule_hash,.source.member_content_hash][]; type=="string" and test("^[0-9a-f]{64}$"))
  and .causal_status=="unidentified" and .time_basis=="exploratory_frozen_reports_not_actual_receipt"
  and (.limitations|type)=="array" and (.unavailable_capabilities|type)=="array"
' "$task_dir/result.json.tmp" >/dev/null
jq -r -f scripts/role-summary.jq "$task_dir/result.json.tmp" >"$task_dir/summary.md.tmp"
{
  echo 'security_id,membership,kind,status,rank,value,sample_count,window_start,window_end,available_at,rule_version,reasons'
  jq -r '.members[]|. as $m|.evidence[]|[$m.security_id,$m.membership,.kind,.status,.rank,.value,.sample_count,.window_start,.window_end,.available_at,.rule_version,(.reasons|join(";"))]|@csv' "$task_dir/result.json.tmp"
} >"$task_dir/roles.csv.tmp"
if [[ -f "$task_dir/result.json" ]]; then
  jq -e --slurpfile prior "$task_dir/result.json" '.content_hash==$prior[0].content_hash' "$task_dir/result.json.tmp" >/dev/null || { echo '结果指纹变化，请用新目录保留不同构建版本。' >&2; exit 1; }
fi
mv "$task_dir/result.json.tmp" "$task_dir/result.json"
mv "$task_dir/summary.md.tmp" "$task_dir/summary.md"
mv "$task_dir/roles.csv.tmp" "$task_dir/roles.csv"
echo "完成。阅读 $task_dir/summary.md；全部角色、样本和时点见 result.json。"
