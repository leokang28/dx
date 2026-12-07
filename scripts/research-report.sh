#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/research-report.sh 固定ResearchViewRequest.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp date realpath mktemp wc timeout; do
  command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }
done
task_binary=${DX_BIN:-target/release/dx}
[[ -x "$task_binary" ]] || { echo '请先构建当前版本，或用DX_BIN指定dx二进制路径' >&2; exit 2; }
task_binary=$(realpath "$task_binary")
task_deadline=$((SECONDS+3600)); task_received=0; task_fetches=0; task_artifacts=0
fail() { echo "$*；未发布新报告，已有完整报告保持不变。" >&2; exit 1; }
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
  type=="object" and ((keys-["job_id","read_as_of","through_batches","include_result"])|length)==0
  and (.job_id|type)=="string" and (.job_id|test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$";"i"))
  and (.job_id|ascii_downcase)!="00000000-0000-0000-0000-000000000000" and (.read_as_of|stamp)
  and (.through_batches==null or ((.through_batches|type)=="number" and .through_batches==(.through_batches|floor) and .through_batches>=0 and .through_batches<=512))
' "$task_request" >/dev/null
# Keep explicit false distinct from an omitted include_result.
bounded jq -e 'if has("include_result") then (.include_result|type)=="boolean" else true end' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.research-client.lock"
flock -n 9 || fail '该目录已有实验报告导出运行'
task_stage=$(mktemp -d "$task_dir/.research-export.XXXXXX")
trap 'rm -rf -- "$task_stage"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
task_at=$(canonical_time "$(bounded jq -r '.read_as_of' "$task_request")")
bounded jq -S --arg at "$task_at" '{job_id:(.job_id|ascii_downcase),read_as_of:$at,through_batches:(.through_batches // null),include_result:(if has("include_result") then .include_result else true end)}' "$task_request" >"$task_stage/request.json"
if [[ -f "$task_dir/summary.md" ]]; then
  for task_file in request.json context.json query.json view.json; do [[ -f "$task_dir/$task_file" ]] || fail '已有报告缺少固定读取依据'; done
fi
if [[ -f "$task_dir/request.json" ]]; then
  cmp -s "$task_dir/request.json" "$task_stage/request.json" || fail '目录绑定了其他读取请求，请使用新目录'
else
  [[ ! -e "$task_dir/context.json" && ! -e "$task_dir/query.json" ]] || fail '已有上下文缺少原请求'
  cp "$task_stage/request.json" "$task_stage/request.freeze"
  mv "$task_stage/request.freeze" "$task_dir/request.json"
fi
task_job=$(bounded jq -r '.job_id' "$task_stage/request.json")
task_through=$(bounded jq -r '.through_batches // empty' "$task_stage/request.json")
task_include=$(bounded jq -r '.include_result' "$task_stage/request.json")
if [[ -f "$task_dir/context.json" ]]; then
  (( $(wc -c <"$task_dir/context.json")<=8192 )) || fail '固定上下文超过8192字节'
  bounded jq -e --slurpfile q "$task_stage/request.json" '
    def utc: sub("\\+00:00$";"Z")|if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
    .job_id==$q[0].job_id and (.read_as_of|utc)==$q[0].read_as_of
    and (.through_batches|type)=="number" and .through_batches==(.through_batches|floor) and .through_batches>=0 and .through_batches<=512
    and ($q[0].through_batches==null or .through_batches==$q[0].through_batches)
    and ($q[0].include_result or .result_hash==null)
  ' "$task_dir/context.json" >/dev/null
  task_through=$(bounded jq -r '.through_batches' "$task_dir/context.json")
  task_include=$(bounded jq -r '.result_hash!=null' "$task_dir/context.json")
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
  (( task_remaining>0 && task_fetches<1026 )) || fail '总时限或1026次响应预算耗尽'
  (( task_remaining<=140 )) || task_remaining=140
  (( task_limit<=2147483648-task_received )) || task_limit=$((2147483648-task_received))
  (( task_limit>0 )) || fail '完整响应超过2GiB预算'
  curl --fail --silent --show-error --connect-timeout 10 --max-time "$task_remaining" --max-filesize "$task_limit" "$@" >"$task_destination"
  task_size=$(wc -c <"$task_destination")
  (( task_size<=task_limit )) || fail '响应超过字节预算'
  task_received=$((task_received+task_size)); task_fetches=$((task_fetches+1))
}
charge() {
  task_artifacts=$((task_artifacts+$(wc -c <"$1")))
  (( task_artifacts<=1073741824 )) || fail '完整产物超过1GiB预算'
}
task_args=(--get --data-urlencode "read_as_of=$task_at" --data-urlencode "include_result=$task_include")
[[ -z "$task_through" ]] || task_args+=(--data-urlencode "through_batches=$task_through")
fetch 134217728 "$task_stage/view.raw" "${task_args[@]}" "$task_api/research/runs/$task_job"
bounded "$task_binary" research-check-view --file "$task_stage/view.raw" >"$task_stage/view.json"
bounded jq -e --slurpfile q "$task_stage/request.json" --argjson include "$task_include" --arg through "$task_through" '
  def utc: sub("\\+00:00$";"Z")|if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
  .context.job_id==$q[0].job_id and (.context.read_as_of|utc)==$q[0].read_as_of
  and ($through=="" or .context.through_batches==($through|tonumber))
  and ($include or .result==null)
' "$task_stage/view.json" >/dev/null
bounded jq -S '.context' "$task_stage/view.json" >"$task_stage/context.json"
(( $(wc -c <"$task_stage/context.json")<=8192 )) || fail '固定上下文超过8192字节'
if [[ -f "$task_dir/context.json" ]]; then
  cmp -s "$task_dir/context.json" "$task_stage/context.json" || fail '固定上下文或原始来源内容变化'
else
  cp "$task_stage/context.json" "$task_stage/context.freeze"
  mv "$task_stage/context.freeze" "$task_dir/context.json"
fi
bounded jq -S '{job_id,read_as_of,through_batches,include_result:(.result_hash!=null)}' "$task_stage/context.json" >"$task_stage/query.json"
if [[ -f "$task_dir/query.json" ]]; then
  cmp -s "$task_dir/query.json" "$task_stage/query.json" || fail '目录固定查询变化'
else
  cp "$task_stage/query.json" "$task_stage/query.freeze"
  mv "$task_stage/query.freeze" "$task_dir/query.json"
fi
task_files=(request.json context.json query.json view.json)
for task_file in "${task_files[@]}"; do charge "$task_stage/$task_file"; done
task_batches=$(bounded jq '.batches|length' "$task_stage/view.json")
for ((task_batch=0;task_batch<task_batches;task_batch++)); do
  task_name=$(printf '%03d' "$task_batch")
  mkdir -p "$task_stage/pages/$task_name"
  bounded jq -nS --slurpfile context "$task_stage/context.json" --argjson batch "$task_batch" '{context:$context[0],batch:$batch}' >"$task_stage/page-request.json"
  (( $(wc -c <"$task_stage/page-request.json")<=8192 )) || fail '分页请求超过8192字节'
  for task_kind in samples exclusions; do
    task_endpoint=$task_kind; [[ "$task_kind" != samples ]] || task_endpoint=pages
    task_file="pages/$task_name/$task_kind.json"
    fetch 167772160 "$task_stage/$task_file" -H 'Content-Type: application/json' --data-binary "@$task_stage/page-request.json" "$task_api/research/runs/$task_job/$task_endpoint"
    charge "$task_stage/$task_file"; task_files+=("$task_file")
  done
done
bounded "$task_binary" research-render --directory "$task_stage" >"$task_stage/summary.md"
charge "$task_stage/summary.md"; task_files+=(summary.md)
(( SECONDS<task_deadline )) || fail '导出超过总时限'
if [[ -f "$task_dir/summary.md" ]]; then
  for task_file in "${task_files[@]}"; do cmp -s "$task_dir/$task_file" "$task_stage/$task_file" || fail '固定报告内容变化，请使用新目录'; done
else
  for task_file in "${task_files[@]}"; do
    [[ "$task_file" != summary.md ]] || continue
    mkdir -p "$(dirname "$task_dir/$task_file")"
    mv "$task_stage/$task_file" "$task_dir/$task_file"
  done
  mv "$task_stage/summary.md" "$task_dir/summary.md"
fi
echo "完成。阅读 $task_dir/summary.md；完整样本和排除账本保存在 pages/，原能力/配置在 view.json。"
