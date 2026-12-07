#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/history-report.sh 固定HistoryViewRequest.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp date realpath mktemp wc timeout sort uniq comm; do
  command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }
done
task_deadline=$((SECONDS+3600))
task_received=0; task_fetches=0; task_pages=0; task_artifact_bytes=0; task_rows=0; task_triggers=0
fail() { echo "$*；未发布新摘要，已有报告保持不变。" >&2; exit 1; }
bounded() {
  local task_remaining=$((task_deadline-SECONDS))
  (( task_remaining>0 )) || fail '导出超过3600秒总时限'
  timeout --foreground --kill-after=5s "${task_remaining}s" "$@"
}
canonical_time() {
  local task_stamp
  task_stamp=$(bounded date -u --date="$1" '+%Y-%m-%dT%H:%M:%S.%6NZ')
  bounded jq -nr --arg at "$task_stamp" '$at|sub("0+Z$";"Z")|sub("\\.Z$";"Z")'
}
task_request=$(realpath "$1")
[[ -f "$task_request" ]] || fail '读取请求必须是普通文件'
(( $(wc -c <"$task_request")<=8192 )) || fail '读取请求超过8192字节'
bounded jq -e '
  def stamp: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|[+-][0-9]{2}:[0-9]{2})$");
  type=="object" and ((keys-["parent_id","as_of","through_day"])|length)==0
  and (.parent_id|type)=="string" and (.parent_id|test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$";"i"))
  and (.parent_id|ascii_downcase)!="00000000-0000-0000-0000-000000000000"
  and (.as_of|stamp) and (.through_day==null or ((.through_day|type)=="number" and .through_day==(.through_day|floor) and .through_day>=0 and .through_day<63))
' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.history-client.lock"
flock -n 9 || fail '该目录已有历史报告客户端运行'
task_stage=$(mktemp -d "$task_dir/.history-export.XXXXXX")
trap 'rm -rf -- "$task_stage"' EXIT
task_asof=$(canonical_time "$(bounded jq -r '.as_of' "$task_request")")
bounded jq -S --arg at "$task_asof" '{parent_id:(.parent_id|ascii_downcase),as_of:$at,through_day:(.through_day // null)}' "$task_request" >"$task_stage/request.json"
[[ ! -f "$task_dir/summary.md" || ( -f "$task_dir/request.json" && -f "$task_dir/context.json" && -f "$task_dir/query.json" ) ]] || fail '已有摘要缺少固定读取依据'
if [[ -f "$task_dir/request.json" ]]; then
  cmp -s "$task_dir/request.json" "$task_stage/request.json" || fail '目录已绑定不同读取请求，请使用新目录'
else
  [[ ! -f "$task_dir/context.json" ]] || fail '已有固定上下文缺少原请求'
  cp "$task_stage/request.json" "$task_dir/request.json"
fi
task_parent=$(bounded jq -r '.parent_id' "$task_stage/request.json")
task_through=$(bounded jq -r '.through_day // empty' "$task_stage/request.json")
if [[ -f "$task_dir/context.json" ]]; then
  (( $(wc -c <"$task_dir/context.json")<=8192 )) || fail '固定上下文超过8192字节'
  bounded jq -e --slurpfile q "$task_stage/request.json" '
    def utc: sub("\\+00:00$";"Z")|if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
    .parent_id==$q[0].parent_id and (.as_of|utc)==($q[0].as_of|utc)
    and (.through_day|type)=="number" and .through_day==(.through_day|floor) and .through_day>=0 and .through_day<63
    and ($q[0].through_day==null or .through_day==$q[0].through_day)
  ' "$task_dir/context.json" >/dev/null
  task_through=$(bounded jq -r '.through_day' "$task_dir/context.json")
fi
task_api=${DX_API_URL:-}
if [[ -z "$task_api" ]]; then
  task_binding=$(bounded docker compose --env-file .local/compose.env port app 8080)
  task_api="http://$task_binding"
fi
task_api=${task_api%/}
fetch() {
  local task_limit=$1 task_destination=$2 task_remaining=$((task_deadline-SECONDS)) task_size
  shift 2
  (( task_remaining>0 && task_fetches<16100 )) || fail '导出总时限或16100次响应预算耗尽'
  (( task_remaining<=30 )) || task_remaining=30
  (( task_limit<=2147483648-task_received )) || task_limit=$((2147483648-task_received))
  (( task_limit>0 )) || fail '完整响应超过2GiB预算'
  curl --fail --silent --show-error --connect-timeout 10 --max-time "$task_remaining" --max-filesize "$task_limit" "$@" >"$task_destination"
  task_size=$(wc -c <"$task_destination")
  (( task_size<=task_limit )) || fail '响应超过字节预算'
  task_received=$((task_received+task_size)); task_fetches=$((task_fetches+1))
}
charge() {
  local task_file=$1
  task_artifact_bytes=$((task_artifact_bytes+$(wc -c <"$task_file")))
  (( task_artifact_bytes<=1073741824 )) || fail '完整产物超过1GiB预算'
}
task_view_args=(--get --data-urlencode "as_of=$task_asof")
[[ -z "$task_through" ]] || task_view_args+=(--data-urlencode "through_day=$task_through")
fetch 1048576 "$task_stage/view.raw" "${task_view_args[@]}" "$task_api/history/runs/$task_parent"
bounded jq -S . "$task_stage/view.raw" >"$task_stage/view.json"
bounded jq -e --arg section check --slurpfile request "$task_stage/request.json" \
  --argjson days '[]' --argjson detail '[]' --argjson states '[]' --argjson outcomes '[]' \
  -f scripts/history-summary.jq "$task_stage/view.json" >/dev/null
# Freeze the prefix as soon as a valid view exists, even if a later page fails.
# Persisting context first is sufficient to reconstruct query.json after a crash.
bounded jq -S '.context' "$task_stage/view.json" >"$task_stage/context.json"
if [[ -f "$task_dir/context.json" ]]; then
  cmp -s "$task_dir/context.json" "$task_stage/context.json" || fail '固定前缀、来源hash或规则上下文变化'
else
  cp "$task_stage/context.json" "$task_stage/context.freeze"
  mv "$task_stage/context.freeze" "$task_dir/context.json"
fi
bounded jq -S '{parent_id,through_day,as_of}' "$task_stage/context.json" >"$task_stage/query.json"
if [[ -f "$task_dir/query.json" ]]; then
  cmp -s "$task_dir/query.json" "$task_stage/query.json" || fail '目录固定查询不一致'
else
  cp "$task_stage/query.json" "$task_stage/query.freeze"
  mv "$task_stage/query.freeze" "$task_dir/query.json"
fi
(( $(wc -c <"$task_stage/context.json")<=8192 )) || fail '读取上下文超过8192字节'
task_days=$(bounded jq '.days|length' "$task_stage/view.json")
task_files=(request.json query.json context.json view.json days.jsonl)
for task_file in request.json query.json context.json view.json; do charge "$task_stage/$task_file"; done

pages() {
  local task_collection=$1 task_day=$2 task_total=$3 task_destination=$4
  local task_limit=128 task_count=0 task_cursor='' task_page_count=0 task_expected
  local -A task_seen_cursors=()
  [[ "$task_collection" != days ]] || task_limit=20
  task_expected=$(((task_total+task_limit-1)/task_limit)); (( task_expected>0 )) || task_expected=1
  (( task_expected<=1563 )) || fail '单集合超过1563页预算'
  : >"$task_destination"
  while (( task_page_count<task_expected )); do
    (( task_pages<16000 )) || fail '分页超过16000页预算'
    bounded jq -nS --slurpfile context "$task_stage/context.json" --arg collection "$task_collection" \
      --argjson day "$task_day" --argjson limit "$task_limit" --arg after "$task_cursor" \
      '{context:$context[0],collection:$collection,day_index:$day,limit:$limit,after:(if $after=="" then null else $after end)}' >"$task_stage/page-request.json"
    (( $(wc -c <"$task_stage/page-request.json")<=8192 )) || fail '分页请求超过8192字节'
    fetch 134217728 "$task_stage/page.json" -H 'Content-Type: application/json' --data-binary "@$task_stage/page-request.json" "$task_api/history/runs/$task_parent/pages"
    bounded jq -e --slurpfile q "$task_stage/page-request.json" --argjson total "$task_total" --argjson start "$task_count" '
      .context==$q[0].context and .collection==$q[0].collection and has("day_index") and .day_index==$q[0].day_index and .total==$total
      and (.items|type)=="array" and (.items|length)==([$total-$start,$q[0].limit]|min)
      and has("next_cursor") and (if $total-$start>$q[0].limit then
        (.next_cursor|type)=="string" and (.next_cursor|length)>0 and (.next_cursor|length)<=4096
        and ((.next_cursor|fromjson) as $c | ($c|keys)==["collection","context","day_index","limit","ordinal"]
          and $c.context==$q[0].context and $c.collection==$q[0].collection and $c.day_index==$q[0].day_index
          and $c.limit==$q[0].limit and $c.ordinal==($start+$q[0].limit-1))
      else .next_cursor==null end)
    ' "$task_stage/page.json" >/dev/null
    bounded jq -cS '.items[]' "$task_stage/page.json" >>"$task_destination"
    (( $(wc -c <"$task_destination")<=268435456 )) || fail '单集合导出超过256MiB预算'
    task_count=$((task_count+$(bounded jq '.items|length' "$task_stage/page.json")))
    task_cursor=$(bounded jq -r '.next_cursor // empty' "$task_stage/page.json")
    task_page_count=$((task_page_count+1)); task_pages=$((task_pages+1))
    [[ -n "$task_cursor" ]] || break
    [[ -z ${task_seen_cursors[$task_cursor]+present} ]] || fail '分页游标循环'
    task_seen_cursors[$task_cursor]=1
  done
  [[ -z "$task_cursor" && "$task_count" -eq "$task_total" ]] || fail '分页缺页或条目数量不符'
  charge "$task_destination"
}
pages days null "$task_days" "$task_stage/days.jsonl"
bounded jq -r --arg section header --slurpfile request "$task_stage/request.json" --slurpfile days "$task_stage/days.jsonl" \
  --argjson detail '[]' --argjson states '[]' --argjson outcomes '[]' -f scripts/history-summary.jq "$task_stage/view.json" >"$task_stage/summary.md"
for task_keyfile in work.keys child.keys trigger.keys outcome.keys plan.keys; do : >"$task_stage/$task_keyfile"; done
for ((task_day=0;task_day<task_days;task_day++)); do
  task_name=$(printf '%02d' "$task_day")
  task_day_dir="$task_stage/days/$task_name"
  mkdir -p "$task_day_dir"
  fetch 167772160 "$task_stage/detail.raw" -H 'Content-Type: application/json' --data-binary "@$task_stage/context.json" "$task_api/history/runs/$task_parent/days/$task_day"
  bounded jq -e --argjson day "$task_day" '.result.day_index==$day and .plan.day_index==$day' "$task_stage/detail.raw" >/dev/null
  bounded jq -cS . "$task_stage/detail.raw" >"$task_day_dir/detail.json"
  charge "$task_day_dir/detail.json"
  task_states=$(bounded jq --argjson day "$task_day" '.days[$day].states' "$task_stage/view.json")
  task_outcomes=$(bounded jq --argjson day "$task_day" '.days[$day].outcomes' "$task_stage/view.json")
  task_rows=$((task_rows+1+task_states+task_outcomes))
  (( task_rows<=2000000 )) || fail '完整子引用超过2000000条预算'
  pages states "$task_day" "$task_states" "$task_day_dir/states.jsonl"
  pages outcomes "$task_day" "$task_outcomes" "$task_day_dir/outcomes.jsonl"
  bounded jq -r --arg section day --slurpfile request "$task_stage/request.json" --slurpfile days "$task_stage/days.jsonl" \
    --slurpfile detail "$task_day_dir/detail.json" --slurpfile states "$task_day_dir/states.jsonl" \
    --slurpfile outcomes "$task_day_dir/outcomes.jsonl" -f scripts/history-summary.jq "$task_stage/view.json" >>"$task_stage/summary.md"
  (( task_artifact_bytes+$(wc -c <"$task_stage/summary.md")<=1073741824 )) || fail '完整报告超过1GiB预算'
  task_triggers=$((task_triggers+$(bounded jq '.source.projected_observations' "$task_day_dir/detail.json")))
  (( task_triggers<=200000 )) || fail '完整候选触发超过200000条预算'
  bounded jq -r '[.result.episode,.result.states[],.result.outcomes[]][].work_key' "$task_day_dir/detail.json" >>"$task_stage/work.keys"
  bounded jq -r '[.result.episode,.result.states[],.result.outcomes[]][].receipt.child_id' "$task_day_dir/detail.json" >>"$task_stage/child.keys"
  bounded jq -r --argjson day "$task_day" '.plan.targets.targets[]|select(.candidate==true)|"\($day) \(.episode_id)"' "$task_day_dir/detail.json" >>"$task_stage/trigger.keys"
  bounded jq -r '.result.outcomes[]|"\(.trigger_day) \(.episode_id)"' "$task_day_dir/detail.json" >>"$task_stage/outcome.keys"
  bounded jq -r '.result.outcomes[]|"\(.trigger_day) \(.episode_id) \(.receipt.plan_hash)"' "$task_day_dir/detail.json" >>"$task_stage/plan.keys"
  task_files+=("days/$task_name/detail.json" "days/$task_name/states.jsonl" "days/$task_name/outcomes.jsonl")
done
# Full cross-day inventory, bounded above by the registered micro-step/trigger budgets.
for task_keyfile in work.keys child.keys trigger.keys; do
  LC_ALL=C bounded sort "$task_stage/$task_keyfile" | bounded uniq -d >"$task_stage/duplicates"
  [[ ! -s "$task_stage/duplicates" ]] || fail '跨日工作、子运行或触发身份重复'
done
LC_ALL=C bounded sort -u "$task_stage/trigger.keys" >"$task_stage/trigger.sorted"
LC_ALL=C bounded sort -u "$task_stage/outcome.keys" >"$task_stage/outcome.sorted"
LC_ALL=C bounded comm -23 "$task_stage/outcome.sorted" "$task_stage/trigger.sorted" >"$task_stage/missing-trigger"
[[ ! -s "$task_stage/missing-trigger" ]] || fail '结果引用不存在于完整候选触发集合'
LC_ALL=C bounded sort -u "$task_stage/plan.keys" | bounded jq -Rsc '
  split("\n")[:-1]|map(split(" "))|group_by(.[0:2])|all(.[];length==1)
' >"$task_stage/plan-check.json"
bounded jq -e '.==true' "$task_stage/plan-check.json" >/dev/null
charge "$task_stage/summary.md"
task_files+=(summary.md)
(( SECONDS<task_deadline )) || fail '导出超过总时限'
if [[ -f "$task_dir/summary.md" ]]; then
  for task_file in "${task_files[@]}"; do
    cmp -s "$task_dir/$task_file" "$task_stage/$task_file" || fail '固定前缀完整导出内容变化，请使用新目录'
  done
else
  for task_file in "${task_files[@]}"; do
    [[ "$task_file" != summary.md ]] || continue
    mkdir -p "$(dirname "$task_dir/$task_file")"
    mv "$task_stage/$task_file" "$task_dir/$task_file"
  done
  mv "$task_stage/summary.md" "$task_dir/summary.md"
fi
echo "完成。阅读 $task_dir/summary.md；全部日详情、状态引用和四窗口资格保存在 days/。"
