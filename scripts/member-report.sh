#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/member-report.sh 成员请求.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp; do command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }; done
task_request=$(realpath "$1")
jq -e '.intent_key and .evidence_run_id and .theme_id and .freeze_report_id and .evaluation_report_id and .evaluation_context.mode=="exploratory"' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.member-client.lock"
flock -n 9 || { echo '该目录已有成员客户端运行。' >&2; exit 2; }
jq -S . "$task_request" >"$task_dir/request.json.tmp"
if [[ -f "$task_dir/request.json" ]]; then
  cmp -s "$task_dir/request.json" "$task_dir/request.json.tmp" || { echo '输出目录已绑定不同请求，请使用新目录。' >&2; exit 2; }
fi
mv "$task_dir/request.json.tmp" "$task_dir/request.json"
task_api=${DX_API_URL:-}
if [[ -z "$task_api" ]]; then task_binding=$(docker compose --env-file .local/compose.env port app 8080); task_api="http://$task_binding"; fi
curl --fail --silent --show-error --max-time 20 -H 'Content-Type: application/json' --data-binary "@$task_dir/request.json" "$task_api/members/jobs" >"$task_dir/created.json.tmp"
task_run=$(jq -er '.job_id' "$task_dir/created.json.tmp")
mv "$task_dir/created.json.tmp" "$task_dir/created.json"
task_deadline=$((SECONDS+3700)); task_last=''; task_state=''
while (( SECONDS < task_deadline )); do
  curl --fail --silent --show-error --max-time 20 "$task_api/members/jobs/$task_run" >"$task_dir/status.json.tmp"
  mv "$task_dir/status.json.tmp" "$task_dir/status.json"
  task_state=$(jq -er '.state' "$task_dir/status.json")
  if [[ "$task_state" != "$task_last" ]]; then echo "成员验证：$task_state（$task_run）"; task_last=$task_state; fi
  case "$task_state" in
    succeeded) break ;;
    failed|cancelled) jq '{job_id,state,last_error}' "$task_dir/status.json" >&2; exit 1 ;;
    queued|running|retry_wait) sleep 2 ;;
    *) echo '未知任务状态。' >&2; exit 1 ;;
  esac
done
[[ "$task_state" == succeeded ]] || { echo '等待超时，重跑同一命令继续查看。' >&2; exit 1; }
task_query=(--data-urlencode "as_of=$(jq -er '.evaluation_context.as_of' "$task_dir/request.json")" --data-urlencode mode=exploratory --data-urlencode "input_manifest_id=$(jq -er '.evaluation_context.input_manifest_id' "$task_dir/request.json")")
curl --fail --silent --show-error --max-time 20 --get "${task_query[@]}" "$task_api/members/runs/$task_run" >"$task_dir/result.json.tmp"
jq -e --arg id "$task_run" --slurpfile request "$task_dir/request.json" '.run_id==$id and .content_hash and .evidence_run_id==$request[0].evidence_run_id and .theme_id==$request[0].theme_id and .freeze_report_id==$request[0].freeze_report_id and .evaluation_report_id==$request[0].evaluation_report_id and .context==$request[0].evaluation_context' "$task_dir/result.json.tmp" >/dev/null
mv "$task_dir/result.json.tmp" "$task_dir/result.json"
for task_collection in securities pool; do
  task_cursor=''; : >"$task_dir/$task_collection.jsonl.tmp"
  for ((task_page=0;task_page<501;task_page++)); do
    task_page_query=("${task_query[@]}" --data-urlencode limit=20)
    [[ -z "$task_cursor" ]] || task_page_query+=(--data-urlencode "cursor=$task_cursor")
    curl --fail --silent --show-error --max-time 20 --get "${task_page_query[@]}" "$task_api/members/runs/$task_run/$task_collection" >"$task_dir/page.json.tmp"
    jq -e --slurpfile result "$task_dir/result.json" '.run_id==$result[0].run_id and .content_hash==$result[0].content_hash and .context==$result[0].context and (.items|type)=="array"' "$task_dir/page.json.tmp" >/dev/null
    jq -c '.items[].value' "$task_dir/page.json.tmp" >>"$task_dir/$task_collection.jsonl.tmp"
    task_cursor=$(jq -r '.next_cursor // empty' "$task_dir/page.json.tmp")
    [[ -n "$task_cursor" ]] || break
  done
  [[ -z "$task_cursor" ]] || { echo '导出超过预算，未生成摘要。' >&2; exit 1; }
  task_expected=$(jq -r '.summary.counts | .discovery+.prior_only' "$task_dir/result.json")
  [[ $(wc -l <"$task_dir/$task_collection.jsonl.tmp") -eq "$task_expected" ]] || { echo '导出数量不符，未生成摘要。' >&2; exit 1; }
  mv "$task_dir/$task_collection.jsonl.tmp" "$task_dir/$task_collection.jsonl"
done
jq -r --slurpfile securities "$task_dir/securities.jsonl" --slurpfile pool "$task_dir/pool.jsonl" -f scripts/member-summary.jq "$task_dir/result.json" >"$task_dir/summary.md.tmp"
mv "$task_dir/summary.md.tmp" "$task_dir/summary.md"
{
  echo 'security_id,membership,valid_from,core_eligible,fact_conflict,response_status,response_reference_kind,correlation,max_statistic_tail,response_passed,strength_status,relative_change,peer_count,reasons'
  jq -r '.member | [.security_id,.membership,.valid_from,.core.eligible,.core.conflict,.response.observation.status,.response.observation.reference_kind,.response.observation.correlation,.response.max_statistic_tail,.response.passed,.strength.status,.strength.relative_change,.strength.denominator,((.reasons + .strength.reasons + (.response.observation.reasons // []))|unique|join(";"))] | @csv' "$task_dir/securities.jsonl"
} >"$task_dir/members.csv.tmp"
mv "$task_dir/members.csv.tmp" "$task_dir/members.csv"
rm -f "$task_dir/page.json.tmp"
echo "完成。阅读 $task_dir/summary.md，按股票查 members.csv、securities.jsonl 和 pool.jsonl。"
