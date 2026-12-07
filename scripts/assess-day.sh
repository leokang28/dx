#!/usr/bin/env bash
# Local client only: existing durable workers own execution, retry and cancellation.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -lt 1 || $# -gt 2 || ! "$1" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]]; then
  echo '用法：bash scripts/assess-day.sh YYYY-MM-DD [结果目录]' >&2
  exit 2
fi
for task_command in docker cargo jq curl date sha256sum flock timeout; do
  command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }
done
task_day=$1
task_as_of=$(date -u -d "$task_day 16:00:00 +0800" '+%Y-%m-%dT%H:%M:%SZ')
if (( $(date -d "$task_as_of" +%s) > $(date +%s) )); then
  echo '请选择已结束且行情已经入库的交易日；此入口固定使用上海16:00作为截止点。' >&2
  exit 2
fi
task_news_from=$(date -u -d "$task_as_of - 1 day" '+%Y-%m-%dT%H:%M:%SZ')
umask 022
mkdir -p "${2:-.local/reports/$task_day}"
task_dir=$(cd "${2:-.local/reports/$task_day}" && pwd)
exec 9>"$task_dir/.client.lock"
flock -n 9 || { echo '该结果目录已有客户端运行。' >&2; exit 2; }
# Stable intent survives client exit between server commit and local response.
task_key=$(printf '%s' "$task_dir" | sha256sum | cut -c1-16)
task_compose=(docker compose --env-file .local/compose.env --profile m1)
task_binding=$("${task_compose[@]}" port app 8080)
task_api="http://$task_binding"
curl --fail --silent --show-error --max-time 20 "$task_api/health/ready" >/dev/null
"${task_compose[@]}" exec -T m1-worker dx --version >/dev/null
if [[ -f "$task_dir/market-plan.json" ]]; then
  jq -e --arg day "$task_day" --arg at "$task_as_of" \
    '.plan.as_of==$at and .calendar.days[$day]==true' "$task_dir/market-plan.json" >/dev/null || {
    echo '目录中的已冻结日期/时点不同，请使用新的结果目录。' >&2; exit 2;
  }
fi
save_json() {
  local task_file=$1
  shift
  if [[ ! -f "$task_file" ]]; then
    "$@" >"$task_file.tmp"
    jq -e 'type=="object"' "$task_file.tmp" >/dev/null
    mv "$task_file.tmp" "$task_file"
  fi
}
worker_cli() { timeout 30s "${task_compose[@]}" exec -T m1-worker dx "$@"; }
submit_file() {
  "${task_compose[@]}" run --rm --no-deps -T -v "$task_dir:/input:ro" \
    m1-worker "$1" "/input/$2"
}
wait_job() {
  local task_id=$1 task_label=$2 task_last='' task_state task_progress
  local task_deadline=$((SECONDS+3700))
  while (( SECONDS < task_deadline )); do
    worker_cli m1-status "$task_id" >"$task_dir/$task_label-status.json.tmp"
    mv "$task_dir/$task_label-status.json.tmp" "$task_dir/$task_label-status.json"
    task_state=$(jq -r '.state' "$task_dir/$task_label-status.json")
    task_progress=$(jq -r '"\(.state) \(.checkpoint)/\(.total_units)"' "$task_dir/$task_label-status.json")
    if [[ "$task_progress" != "$task_last" ]]; then echo "$task_label：$task_progress（$task_id）"; task_last=$task_progress; fi
    case "$task_state" in
      succeeded) return 0 ;;
      failed|cancelled)
        jq '{id,state,last_error}' "$task_dir/$task_label-status.json" >&2
        echo '请先处理上述原因；新一轮评估使用新的结果目录，旧结果不会覆盖。' >&2
        return 1 ;;
      queued|running|retry_wait) sleep 3 ;;
      *) echo '未知任务状态。' >&2; return 1 ;;
    esac
  done
  echo '客户端等待超时；任务状态已保存，可重新执行同一命令继续查询。' >&2
  return 1
}
echo "评估 $task_day，截止上海16:00；新闻范围为此前24小时。结果目录：$task_dir"
# The example supplies only calendar/plan. Numerical configuration comes from the worker executable.
save_json "$task_dir/market-plan.json" cargo run --quiet --locked --example m1_market_plan -- "$task_day" "$task_as_of"
save_json "$task_dir/market-rules.json" worker_cli market-rules
save_json "$task_dir/news-rules.json" worker_cli news-rules
save_json "$task_dir/dictionary.json" worker_cli news-dictionary --env-file /run/dx/source.env
save_json "$task_dir/capture-request.json" jq --arg key "assess-input-$task_day-$task_key" --arg start "$task_news_from" --arg at "$task_as_of" \
  '{intent_key:$key,plan:(.plan | .units += [{kind:"news",window:{from:$start,to:$at,as_of:$at}}])}' "$task_dir/market-plan.json"
save_json "$task_dir/capture-created.json" submit_file capture-inputs capture-request.json
task_capture_id=$(jq -er '.id' "$task_dir/capture-created.json")
wait_job "$task_capture_id" capture
task_manifest=$(jq -er '.manifest_id' "$task_dir/capture-created.json")
save_json "$task_dir/report-request.json" jq -n \
  --arg key "assess-report-$task_day-$task_key" --arg manifest "$task_manifest" --arg day "$task_day" --arg at "$task_as_of" \
  --slurpfile plan "$task_dir/market-plan.json" --slurpfile market "$task_dir/market-rules.json" \
  --slurpfile news "$task_dir/news-rules.json" --slurpfile dictionary "$task_dir/dictionary.json" \
  '{intent_key:$key,input_manifest_id:$manifest,session_date:$day,as_of:$at,mode:"exploratory",news_rules:$news[0],dictionary:$dictionary[0],market_rules:$market[0].rules,return_policy:$market[0].return_policy,calendar:$plan[0].calendar,numeric_environment:$market[0].numeric_environment,retry:{lease_seconds:30,heartbeat_seconds:5,unit_timeout_seconds:300,progress_timeout_seconds:360,max_attempts:3,total_timeout_seconds:1800,backoff_seconds:1,max_backoff_seconds:30}}'
save_json "$task_dir/report-created.json" submit_file discover report-request.json
task_report_id=$(jq -er '.job.id' "$task_dir/report-created.json")
wait_job "$task_report_id" report
save_json "$task_dir/report.json" worker_cli report "$task_report_id" --as-of "$task_as_of" --mode exploratory --input-manifest-id "$task_manifest"
# Use bounded historical API pages; fail explicitly above this local export budget.
for task_collection in securities news groups; do
  task_cursor=''
  : >"$task_dir/$task_collection.jsonl.tmp"
  for (( task_page=0; task_page<500; task_page++ )); do
    task_query=(--data-urlencode "as_of=$task_as_of" --data-urlencode mode=exploratory --data-urlencode "input_manifest_id=$task_manifest" --data-urlencode limit=20)
    if [[ -n "$task_cursor" ]]; then task_query+=(--data-urlencode "cursor=$task_cursor"); fi
    curl --fail --silent --show-error --max-time 20 --get "${task_query[@]}" \
      "$task_api/candidate/reports/$task_report_id/$task_collection" >"$task_dir/page.json.tmp"
    jq -e --arg id "$task_report_id" '.report_id==$id and (.items|type)=="array"' "$task_dir/page.json.tmp" >/dev/null
    if [[ "$task_collection" == securities ]]; then
      jq -c '.items[].value | {security_id,source_status,activity_status:.activity.status,amount:.activity.current_amount,amount_ratio:.activity.ratio,return_status:.price_return.status,adjusted_change:.price_return.adjusted_change,residual_status:.residuals[-1].status,z:.residuals[-1].z,candidate}' "$task_dir/page.json.tmp" >>"$task_dir/$task_collection.jsonl.tmp"
    else
      jq -c '.items[].value' "$task_dir/page.json.tmp" >>"$task_dir/$task_collection.jsonl.tmp"
    fi
    task_cursor=$(jq -r '.next_cursor // empty' "$task_dir/page.json.tmp")
    [[ -z "$task_cursor" ]] && break
  done
  if [[ -n "$task_cursor" ]]; then echo "集合$task_collection超过本地导出10000项上限；报告已生成，请使用分页API继续读取。" >&2; exit 1; fi
  task_expected=$(jq -r --arg c "$task_collection" '.summary.counts | if $c=="news" then .news_candidates else .[$c] end' "$task_dir/report.json")
  task_actual=$(wc -l <"$task_dir/$task_collection.jsonl.tmp")
  [[ "$task_actual" -eq "$task_expected" ]] || { echo "$task_collection 导出数量与报告不符。" >&2; exit 1; }
  mv "$task_dir/$task_collection.jsonl.tmp" "$task_dir/$task_collection.jsonl"
  echo "已导出 $task_collection：$task_actual 项"
done
rm -f "$task_dir/page.json.tmp"
for task_output in stocks anomalies; do
  {
    echo 'security_id,activity_status,amount_cny,amount_ratio,return_status,adjusted_change,residual_status,z,candidate'
    jq -r --arg output "$task_output" 'select($output=="stocks" or .candidate) | [.security_id,.activity_status,.amount,.amount_ratio,.return_status,.adjusted_change,.residual_status,.z,.candidate] | @csv' "$task_dir/securities.jsonl"
  } >"$task_dir/$task_output.csv.tmp"
  mv "$task_dir/$task_output.csv.tmp" "$task_dir/$task_output.csv"
done
jq -r --slurpfile securities "$task_dir/securities.jsonl" \
  --slurpfile news "$task_dir/news.jsonl" --slurpfile rules "$task_dir/market-rules.json" \
  --slurpfile groups "$task_dir/groups.jsonl" \
  -f scripts/report-summary.jq "$task_dir/report.json" >"$task_dir/summary.md.tmp"
mv "$task_dir/summary.md.tmp" "$task_dir/summary.md"
bash scripts/link-report.sh "$task_dir"
echo "完成。先查看 $task_dir/summary.md 和 theme-evidence/summary.md，再按股票查看 anomalies.csv 和 theme-evidence/links.csv。"
