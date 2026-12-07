#!/usr/bin/env bash
# Read an existing frozen report; the shared durable worker owns processing.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -lt 1 || $# -gt 2 ]]; then echo '用法：bash scripts/link-report.sh 日报目录 [关联输出目录]' >&2; exit 2; fi
for task_command in jq curl flock sha256sum; do command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }; done
task_report_dir=$(cd "$1" && pwd)
task_report="$task_report_dir/report.json"
jq -e '.id and .content_hash and .input_manifest_id and .as_of and .mode=="exploratory"' "$task_report" >/dev/null
mkdir -p "${2:-$task_report_dir/theme-evidence}"
task_dir=$(cd "${2:-$task_report_dir/theme-evidence}" && pwd)
exec 9>"$task_dir/.theme-client.lock"
flock -n 9 || { echo '该目录已有证据客户端运行。' >&2; exit 2; }
task_api=${DX_API_URL:-}
if [[ -z "$task_api" ]]; then
  task_binding=$(docker compose --env-file .local/compose.env port app 8080)
  task_api="http://$task_binding"
fi
task_id=$(jq -er '.id' "$task_report")
task_as_of=$(jq -er '.as_of' "$task_report")
task_manifest=$(jq -er '.input_manifest_id' "$task_report")
task_query=(--data-urlencode "as_of=$task_as_of" --data-urlencode mode=exploratory --data-urlencode "input_manifest_id=$task_manifest")
curl --fail --silent --show-error --max-time 20 --get "${task_query[@]}" "$task_api/candidate/reports/$task_id" >"$task_dir/source-report.json.tmp"
jq -e --slurpfile local "$task_report" '.id==$local[0].id and .content_hash==$local[0].content_hash' "$task_dir/source-report.json.tmp" >/dev/null
mv "$task_dir/source-report.json.tmp" "$task_dir/source-report.json"
task_key=$(printf '%s' "$task_dir" | sha256sum | cut -c1-24)
if [[ ! -f "$task_dir/request.json" ]]; then
  jq --arg key "theme-$task_id-$task_key" '{intent_key:$key,report_id:.id,context:{as_of,mode,input_manifest_id}}' "$task_report" >"$task_dir/request.json.tmp"
  mv "$task_dir/request.json.tmp" "$task_dir/request.json"
fi
jq -e --arg id "$task_id" --arg at "$task_as_of" --arg manifest "$task_manifest" '.report_id==$id and .context.as_of==$at and .context.input_manifest_id==$manifest and .context.mode=="exploratory"' "$task_dir/request.json" >/dev/null
if [[ ! -f "$task_dir/created.json" ]]; then
  curl --fail --silent --show-error --max-time 20 -H 'Content-Type: application/json' --data-binary "@$task_dir/request.json" "$task_api/themes/jobs" >"$task_dir/created.json.tmp"
  jq -e '.job_id' "$task_dir/created.json.tmp" >/dev/null
  mv "$task_dir/created.json.tmp" "$task_dir/created.json"
fi
task_run=$(jq -er '.job_id' "$task_dir/created.json")
task_deadline=$((SECONDS+3700))
task_last=''
while (( SECONDS < task_deadline )); do
  curl --fail --silent --show-error --max-time 20 "$task_api/themes/jobs/$task_run" >"$task_dir/status.json.tmp"
  mv "$task_dir/status.json.tmp" "$task_dir/status.json"
  task_state=$(jq -er '.state' "$task_dir/status.json")
  if [[ "$task_state" != "$task_last" ]]; then echo "关联证据：$task_state（$task_run）"; task_last=$task_state; fi
  case "$task_state" in
    succeeded) break ;;
    failed|cancelled) jq '{job_id,state,last_error}' "$task_dir/status.json" >&2; exit 1 ;;
    queued|running|retry_wait) sleep 2 ;;
    *) echo '未知任务状态。' >&2; exit 1 ;;
  esac
done
[[ "$task_state" == succeeded ]] || { echo '等待超时；重跑同一命令继续查看，不会重复创建。' >&2; exit 1; }
curl --fail --silent --show-error --max-time 20 --get "${task_query[@]}" "$task_api/themes/runs/$task_run" >"$task_dir/result.json.tmp"
jq -e --arg run "$task_run" --arg report "$task_id" '.run_id==$run and .report_id==$report and .content_hash' "$task_dir/result.json.tmp" >/dev/null
mv "$task_dir/result.json.tmp" "$task_dir/result.json"
for task_collection in observations links; do
  task_cursor=''
  : >"$task_dir/$task_collection.jsonl.tmp"
  for ((task_page=0;task_page<6000;task_page++)); do
    task_page_query=("${task_query[@]}" --data-urlencode limit=20)
    [[ -z "$task_cursor" ]] || task_page_query+=(--data-urlencode "cursor=$task_cursor")
    curl --fail --silent --show-error --max-time 20 --get "${task_page_query[@]}" "$task_api/themes/runs/$task_run/$task_collection" >"$task_dir/page.json.tmp"
    jq -e --slurpfile result "$task_dir/result.json" '.run_id==$result[0].run_id and .content_hash==$result[0].content_hash and (.items|type)=="array"' "$task_dir/page.json.tmp" >/dev/null
    jq -c '.items[].value' "$task_dir/page.json.tmp" >>"$task_dir/$task_collection.jsonl.tmp"
    task_cursor=$(jq -r '.next_cursor // empty' "$task_dir/page.json.tmp")
    [[ -n "$task_cursor" ]] || break
  done
  [[ -z "$task_cursor" ]] || { echo '导出超过预算，未生成摘要。' >&2; exit 1; }
  task_expected=$(jq -r --arg c "$task_collection" '.summary.counts | if $c=="observations" then .news_observations+.group_observations+.business_links else .news_links+.trading_links+.business_links end' "$task_dir/result.json")
  task_actual=$(wc -l <"$task_dir/$task_collection.jsonl.tmp")
  [[ "$task_actual" -eq "$task_expected" ]] || { echo "$task_collection 数量不符，未生成摘要。" >&2; exit 1; }
  mv "$task_dir/$task_collection.jsonl.tmp" "$task_dir/$task_collection.jsonl"
done
jq -r --slurpfile observations "$task_dir/observations.jsonl" --slurpfile links "$task_dir/links.jsonl" -f scripts/theme-summary.jq "$task_dir/result.json" >"$task_dir/summary.md.tmp"
mv "$task_dir/summary.md.tmp" "$task_dir/summary.md"
{
  echo 'security_id,theme_id,link_kind,support,quality,known_at,observed_at,source_reference,limitations'
  jq -r '.link | [.evidence.security_id,.theme_id,.evidence.link_kind,.evidence.support,.evidence.quality,.evidence.known_at.at,.evidence.observed_at,(.evidence.evidence|tojson),(.evidence.limitations|join(";"))] | @csv' "$task_dir/links.jsonl"
} >"$task_dir/links.csv.tmp"
mv "$task_dir/links.csv.tmp" "$task_dir/links.csv"
rm -f "$task_dir/page.json.tmp"
echo "完成。阅读 $task_dir/summary.md，按股票检索 links.csv 或 links.jsonl。"
