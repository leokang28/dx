#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/state-report.sh 状态请求.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp date realpath mktemp wc; do
  command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }
done
task_request=$(realpath "$1")
(( $(wc -c <"$task_request")<=65536 )) || { echo '状态请求超过64KiB。' >&2; exit 2; }
jq -e '
  def uuid: type=="string" and test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$";"i") and ascii_downcase!="00000000-0000-0000-0000-000000000000";
  def timestamp: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|[+-][0-9]{2}:[0-9]{2})$");
  type=="object" and (.intent_key|type)=="string" and (.intent_key|length)>0 and (.intent_key|length)<=128
  and (.episode_id|type)=="string" and (.episode_id|test("^[0-9a-f]{64}$"))
  and (.sources|type)=="array" and (.sources|length)>=1 and (.sources|length)<=21
  and all(.sources[]; (.episode_run_id|uuid) and (.as_of|timestamp) and (.member_run_id==null or (.member_run_id|uuid)))
  and (.prior_member_run_id==null or (.prior_member_run_id|uuid))
  and (.previous==null or ((.previous|type)=="object" and (.previous.run_id|uuid) and (.previous.snapshot_as_of|timestamp)))
  and ((has("rules")|not) or (.rules|type)=="object")
  and ((has("retry")|not) or (.retry|type)=="object")
' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.state-client.lock"
flock -n 9 || { echo '该目录已有状态客户端运行。' >&2; exit 2; }
task_stage=$(mktemp -d "$task_dir/.state-export.XXXXXX")
trap 'rm -rf -- "$task_stage"' EXIT
canonical_time() {
  local task_stamp
  task_stamp=$(date -u --date="$1" '+%Y-%m-%dT%H:%M:%S.%6NZ')
  jq -nr --arg at "$task_stamp" '$at|sub("0+Z$";"Z")|sub("\\.Z$";"Z")'
}
jq -S '.prior_member_run_id=(if .prior_member_run_id==null then null else .prior_member_run_id|ascii_downcase end)
  | .previous=(if .previous==null then null else .previous|.run_id|=ascii_downcase end)
  | .sources|=map(.episode_run_id|=ascii_downcase | .member_run_id=(if .member_run_id==null then null else .member_run_id|ascii_downcase end))' \
  "$task_request" >"$task_stage/request.json"
task_expected=$(jq '.sources|length' "$task_stage/request.json")
for ((task_index=0;task_index<task_expected;task_index++)); do
  task_at=$(canonical_time "$(jq -r --argjson i "$task_index" '.sources[$i].as_of' "$task_stage/request.json")")
  jq -S --argjson i "$task_index" --arg at "$task_at" '.sources[$i].as_of=$at' "$task_stage/request.json" >"$task_stage/request.next"
  mv "$task_stage/request.next" "$task_stage/request.json"
done
if [[ $(jq '.previous!=null' "$task_stage/request.json") == true ]]; then
  task_at=$(canonical_time "$(jq -r '.previous.snapshot_as_of' "$task_stage/request.json")")
  jq -S --arg at "$task_at" '.previous.snapshot_as_of=$at' "$task_stage/request.json" >"$task_stage/request.next"
  mv "$task_stage/request.next" "$task_stage/request.json"
fi
# Fixed-width UTC strings preserve microsecond ordering without floating-point epochs.
jq -e '
  def instant: sub("Z$";"") | split(".") | .[0]+"."+((.[1] // "")+"000000")[0:6]+"Z";
  ([.sources[].episode_run_id]|unique|length)==(.sources|length)
  and ([.sources[].as_of|instant] as $times | $times==($times|sort|unique))
  and (.previous==null or ((.previous.snapshot_as_of|instant)<(.sources[0].as_of|instant)))
' "$task_stage/request.json" >/dev/null
[[ ! -f "$task_dir/summary.md" || -f "$task_dir/request.json" ]] || { echo '已有摘要缺少冻结请求，拒绝覆盖。' >&2; exit 2; }
if [[ -f "$task_dir/request.json" ]]; then
  cmp -s "$task_dir/request.json" "$task_stage/request.json" || { echo '输出目录已绑定不同请求，请使用新目录。' >&2; exit 2; }
else
  cp "$task_stage/request.json" "$task_dir/request.json"
fi
task_asof=$(jq -r '.sources[-1].as_of' "$task_stage/request.json")
task_api=${DX_API_URL:-}
if [[ -z "$task_api" ]]; then
  task_binding=$(docker compose --env-file .local/compose.env port app 8080)
  task_api="http://$task_binding"
fi
task_api=${task_api%/}
task_deadline=$((SECONDS+3700))
fetch() {
  local task_limit=$1 task_destination=$2 task_remaining=$((task_deadline-SECONDS))
  shift 2
  (( task_remaining>0 )) || { echo '导出超过总时限，未发布摘要；可重跑固定请求。' >&2; return 1; }
  (( task_remaining<=30 )) || task_remaining=30
  curl --fail --silent --show-error --max-time "$task_remaining" --max-filesize "$task_limit" "$@" >"$task_destination"
  (( $(wc -c <"$task_destination")<=task_limit )) || { echo '响应超过字节预算，未发布摘要。' >&2; return 1; }
}
fetch 1048576 "$task_stage/created.raw" -H 'Content-Type: application/json' --data-binary "@$task_stage/request.json" "$task_api/states/jobs"
task_run=$(jq -er '.job_id|select(type=="string" and test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$") and .!="00000000-0000-0000-0000-000000000000")' "$task_stage/created.raw")
# Creation state can differ on retries; retain the stable identity, then the final status.
jq -S '{job_id}' "$task_stage/created.raw" >"$task_stage/created.json"
task_state=''; task_last=''
while (( SECONDS<task_deadline )); do
  fetch 1048576 "$task_stage/status.raw" "$task_api/states/jobs/$task_run"
  jq -e --arg id "$task_run" '
    .job_id==$id and (.state|type)=="string" and .total_units==1
    and (.completed_units==0 or .completed_units==1)
    and has("run_id") and (.run_id==null or .run_id==$id)
    and has("last_error") and (.last_error==null or (.last_error|type)=="string")
    and (.state!="succeeded" or (.completed_units==1 and .run_id==$id))
  ' "$task_stage/status.raw" >/dev/null
  task_state=$(jq -r '.state' "$task_stage/status.raw")
  if [[ "$task_state" != "$task_last" ]]; then echo "盘后状态：$task_state（$task_run）"; task_last=$task_state; fi
  case "$task_state" in
    succeeded) break ;;
    failed|cancelled) jq '{job_id,state,last_error}' "$task_stage/status.raw" >&2; exit 1 ;;
    queued|running|retry_wait) sleep 2 ;;
    *) echo '未知任务状态，未发布摘要。' >&2; exit 1 ;;
  esac
done
[[ "$task_state" == succeeded ]] || { echo '等待超时，可重跑固定请求继续查看。' >&2; exit 1; }
jq -S . "$task_stage/status.raw" >"$task_stage/status.json"
fetch 1048576 "$task_stage/result.raw" --get --data-urlencode "as_of=$task_asof" "$task_api/states/runs/$task_run"
jq -e --arg id "$task_run" --slurpfile request "$task_stage/request.json" '
  def utc: sub("\\+00:00$";"Z") | if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
  def digest: type=="string" and test("^[0-9a-f]{64}$");
  .id==$id and .episode_id==$request[0].episode_id and .sealed==true and .mode=="exploratory"
  and (.provenance=="source" or .provenance=="synthetic")
  and (.first_as_of|utc)==$request[0].sources[0].as_of and (.last_as_of|utc)==$request[0].sources[-1].as_of
  and .rule_version==($request[0].rules.version // "m3-state-v1")
  and all([.episode_id,.policy_hash,.build_fingerprint,.rule_hash,.input_hash,.frozen_input_hash,.prepared_hash,.content_hash][];digest)
  and .content_hash==.prepared_hash and .snapshots==($request[0].sources|length)
  and (.limitations|type)=="array" and all(.limitations[];type=="string")
' "$task_stage/result.raw" >/dev/null
jq -S . "$task_stage/result.raw" >"$task_stage/result.json"
task_cursor=''; task_count=0; task_page_bytes=0
declare -A task_seen_cursors=()
: >"$task_stage/snapshots.jsonl"
for ((task_page=0;task_page<2;task_page++)); do
  task_query=(--data-urlencode "as_of=$task_asof" --data-urlencode limit=20)
  [[ -z "$task_cursor" ]] || task_query+=(--data-urlencode "after=$task_cursor")
  fetch 134217728 "$task_stage/page.json" --get "${task_query[@]}" "$task_api/states/runs/$task_run/snapshots"
  task_page_bytes=$((task_page_bytes+$(wc -c <"$task_stage/page.json")))
  (( task_page_bytes<=134217728 )) || { echo '分页响应总量超过128MiB，未发布摘要。' >&2; exit 1; }
  jq -e --argjson start "$task_count" --slurpfile result "$task_stage/result.json" '
    def utc: sub("\\+00:00$";"Z") | if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
    ($result[0].snapshots-$start) as $remaining |
    .run_id==$result[0].id and .episode_id==$result[0].episode_id and .content_hash==$result[0].content_hash
    and (.as_of|utc)==($result[0].last_as_of|utc)
    and (.items|type)=="array" and (.items|length)==([$remaining,20]|min)
    and all(.items[];type=="object") and has("next_cursor")
    and (if $remaining>20 then (.next_cursor|type)=="string" and (.next_cursor|length)<=4096 and (.next_cursor|test("^[0-9a-f]+$")) else .next_cursor==null end)
  ' "$task_stage/page.json" >/dev/null
  task_count=$((task_count+$(jq '.items|length' "$task_stage/page.json")))
  jq -cS '.items[]' "$task_stage/page.json" >>"$task_stage/snapshots.jsonl"
  (( $(wc -c <"$task_stage/snapshots.jsonl")<=134217728 )) || { echo '快照导出超过128MiB，未发布摘要。' >&2; exit 1; }
  task_cursor=$(jq -r '.next_cursor // empty' "$task_stage/page.json")
  [[ -n "$task_cursor" ]] || break
  [[ -z ${task_seen_cursors[$task_cursor]+present} ]] || { echo '分页游标循环，未发布摘要。' >&2; exit 1; }
  task_seen_cursors[$task_cursor]=1
done
[[ -z "$task_cursor" && "$task_count" -eq "$task_expected" ]] || { echo '导出缺页或数量冲突，未发布摘要。' >&2; exit 1; }
# Reject invalid calendar instants as well as syntactically malformed timestamps.
jq -er '.changed_at' "$task_stage/snapshots.jsonl" | while IFS= read -r task_changed; do
  canonical_time "$task_changed" >/dev/null
done
jq -r --slurpfile request "$task_stage/request.json" --slurpfile snapshots "$task_stage/snapshots.jsonl" \
  -f scripts/state-summary.jq "$task_stage/result.json" >"$task_stage/summary.md"
task_files=(request.json created.json status.json result.json snapshots.jsonl summary.md)
task_total_bytes=0
for task_file in "${task_files[@]}"; do
  task_total_bytes=$((task_total_bytes+$(wc -c <"$task_stage/$task_file")))
done
(( task_total_bytes<=134217728 )) || { echo '完整报告产物超过128MiB，未发布摘要。' >&2; exit 1; }
if [[ -f "$task_dir/summary.md" ]]; then
  for task_file in "${task_files[@]}"; do
    cmp -s "$task_dir/$task_file" "$task_stage/$task_file" || { echo '结果或完整导出内容变化，请使用新目录。' >&2; exit 1; }
  done
else
  for task_file in created.json status.json result.json snapshots.jsonl; do
    mv "$task_stage/$task_file" "$task_dir/$task_file"
  done
  mv "$task_stage/summary.md" "$task_dir/summary.md"
fi
echo "完成。阅读 $task_dir/summary.md；全部逐日快照及证据保存在 snapshots.jsonl。"
