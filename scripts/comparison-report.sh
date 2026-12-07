#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/comparison-report.sh 固定ComparisonViewRequest.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp date realpath mktemp wc timeout diff; do
  command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }
done
task_binary=${DX_BIN:-target/release/dx}
[[ -x "$task_binary" ]] || { echo '请先构建当前版本，或用DX_BIN指定dx二进制路径' >&2; exit 2; }
task_binary=$(realpath "$task_binary")
task_deadline=$((SECONDS+3600)); task_received=0; task_fetches=0
fail() { echo "$*；未发布新报告，已有完整报告保持不变。" >&2; exit 1; }
bounded() {
  local task_remaining=$((task_deadline-SECONDS))
  (( task_remaining>0 )) || fail '导出超过3600秒总时限'
  timeout --foreground --kill-after=5s "${task_remaining}s" "$@"
}
small_file() {
  [[ -f "$1" && ! -L "$1" ]] || fail '元数据必须是普通文件'
  (( $(wc -c <"$1")<=8192 )) || fail '元数据超过8192字节'
}
task_request=$(realpath "$1")
small_file "$task_request"
bounded jq -e '
  def stamp: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|[+-][0-9]{2}:[0-9]{2})$");
  type=="object" and ((keys-["job_id","read_as_of","through_units"])|length)==0
  and (.job_id|type)=="string" and (.job_id|test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$";"i"))
  and (.job_id|ascii_downcase)!="00000000-0000-0000-0000-000000000000" and (.read_as_of|stamp)
  and (.through_units==null or ((.through_units|type)=="number" and .through_units==(.through_units|floor) and .through_units>=0 and .through_units<=776))
' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.comparison-client.lock"
flock -n 9 || fail '该目录已有比较报告导出运行'
task_stage=$(mktemp -d "$task_dir/.comparison-export.XXXXXX")
trap 'rm -rf -- "$task_stage"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir "$task_stage/report"
task_at=$(bounded date -u --date="$(bounded jq -r '.read_as_of' "$task_request")" '+%Y-%m-%dT%H:%M:%S.%6NZ')
task_at=$(bounded jq -nr --arg at "$task_at" '$at|sub("0+Z$";"Z")|sub("\\.Z$";"Z")')
bounded jq -S --arg at "$task_at" '{job_id:(.job_id|ascii_downcase),read_as_of:$at,through_units:(.through_units // null)}' "$task_request" >"$task_stage/report/request.json"
if [[ -e "$task_dir/report" || -L "$task_dir/report" ]]; then
  [[ -d "$task_dir/report" && ! -L "$task_dir/report" ]] || fail '已有发布路径必须是完整报告目录'
  [[ -f "$task_dir/report/report.md" ]] || fail '已有报告缺少完成文件'
  small_file "$task_dir/request.json"; small_file "$task_dir/context.json"
fi
if [[ -e "$task_dir/request.json" || -L "$task_dir/request.json" ]]; then
  small_file "$task_dir/request.json"
  cmp -s "$task_dir/request.json" "$task_stage/report/request.json" || fail '目录绑定了其他读取请求，请使用新目录'
else
  [[ ! -e "$task_dir/context.json" && ! -L "$task_dir/context.json" ]] || fail '已有上下文缺少原请求'
  cp "$task_stage/report/request.json" "$task_stage/request.freeze"
  mv "$task_stage/request.freeze" "$task_dir/request.json"
fi
task_job=$(bounded jq -r '.job_id' "$task_stage/report/request.json")
task_api=${DX_API_URL:-}
if [[ -z "$task_api" ]]; then
  task_binding=$(bounded docker compose --env-file .local/compose.env port app 8080)
  task_api="http://$task_binding"
fi
task_api=${task_api%/}
fetch() {
  local task_destination=$1 task_remaining=$((task_deadline-SECONDS)) task_limit=134217728 task_size
  shift
  (( task_remaining>0 && task_fetches<1033 )) || fail '总时限或1033次响应预算耗尽'
  (( task_remaining<=340 )) || task_remaining=340
  (( task_limit<=2147483648-task_received )) || task_limit=$((2147483648-task_received))
  (( task_limit>0 )) || fail '完整响应超过2GiB预算'
  curl --fail --silent --show-error --connect-timeout 10 --max-time "$task_remaining" --max-filesize "$task_limit" "$@" >"$task_destination"
  task_size=$(wc -c <"$task_destination")
  (( task_size<=task_limit )) || fail '响应超过字节预算'
  task_received=$((task_received+task_size)); task_fetches=$((task_fetches+1))
}
task_url="$task_api/comparison/runs/$task_job"
if [[ -e "$task_dir/context.json" || -L "$task_dir/context.json" ]]; then
  small_file "$task_dir/context.json"
  fetch "$task_stage/report/view.json" -H 'Content-Type: application/json' --data-binary "@$task_dir/context.json" "$task_url/view"
else
  task_through=$(bounded jq -r '.through_units // empty' "$task_stage/report/request.json")
  task_args=(--get --data-urlencode "read_as_of=$task_at")
  [[ -z "$task_through" ]] || task_args+=(--data-urlencode "through_units=$task_through")
  fetch "$task_stage/report/view.json" "${task_args[@]}" "$task_url"
fi
bounded "$task_binary" comparison-check-view --file "$task_stage/report/view.json" >"$task_stage/checked-view.json"
bounded jq -e --slurpfile q "$task_stage/report/request.json" '
  def utc: sub("\\+00:00$";"Z")|if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
  .context.job_id==$q[0].job_id and (.context.read_as_of|utc)==$q[0].read_as_of
  and ($q[0].through_units==null or .context.through_units==$q[0].through_units)
' "$task_stage/checked-view.json" >/dev/null
bounded jq -S '.context' "$task_stage/checked-view.json" >"$task_stage/report/context.json"
small_file "$task_stage/report/context.json"
if [[ -e "$task_dir/context.json" ]]; then
  cmp -s "$task_dir/context.json" "$task_stage/report/context.json" || fail '固定上下文或原始来源内容变化'
else
  cp "$task_stage/report/context.json" "$task_stage/context.freeze"
  mv "$task_stage/context.freeze" "$task_dir/context.json"
fi
task_context="$task_stage/report/context.json"
bounded jq -r '.units[]|select(.unit.work.kind=="model")|.unit.work.baseline' "$task_stage/checked-view.json" >"$task_stage/models"
while IFS= read -r task_baseline; do
  [[ "$task_baseline" =~ ^B[0-6]$ ]] || fail '未知模型'
  mkdir -p "$task_stage/report/models"
  bounded jq -nS --slurpfile context "$task_context" --arg baseline "$task_baseline" '{context:$context[0],baseline:$baseline}' >"$task_stage/body.json"
  small_file "$task_stage/body.json"
  fetch "$task_stage/report/models/$task_baseline.json" -H 'Content-Type: application/json' --data-binary "@$task_stage/body.json" "$task_url/model"
done <"$task_stage/models"
if bounded jq -e '.partial==false' "$task_stage/checked-view.json" >/dev/null; then
  fetch "$task_stage/report/summary.json" -H 'Content-Type: application/json' --data-binary "@$task_context" "$task_url/summary"
fi
bounded jq -r '.units[]|select(.unit.work.kind=="prediction")|.unit.work.input_page' "$task_stage/checked-view.json" >"$task_stage/pages"
while IFS= read -r task_page; do
  [[ "$task_page" =~ ^[0-9]+$ ]] && (( task_page<512 )) || fail '未知原页'
  task_name=$(printf '%03d' "$task_page")
  mkdir -p "$task_stage/report/pages/$task_name"
  bounded jq -nS --slurpfile context "$task_context" --argjson page "$task_page" '{context:$context[0],input_page:$page}' >"$task_stage/body.json"
  small_file "$task_stage/body.json"
  for task_kind in prediction exclusions; do
    task_endpoint=$task_kind; [[ "$task_kind" != prediction ]] || task_endpoint=pages
    fetch "$task_stage/report/pages/$task_name/$task_kind.json" -H 'Content-Type: application/json' --data-binary "@$task_stage/body.json" "$task_url/$task_endpoint"
  done
done <"$task_stage/pages"
bounded "$task_binary" comparison-render --directory "$task_stage/report" >"$task_stage/report/report.md"
(( SECONDS<task_deadline )) || fail '导出超过总时限'
if [[ -d "$task_dir/report" ]]; then
  bounded diff --no-dereference -qr -- "$task_dir/report" "$task_stage/report" >/dev/null || fail '固定报告文件或内容变化，请使用新目录'
else
  # Both directories share a parent filesystem; only this complete rename publishes.
  mv -T -- "$task_stage/report" "$task_dir/report"
fi
echo "完成。阅读 $task_dir/report/report.md；全部原始响应和固定读取依据在 report/。"
