#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/outcome-report.sh 未来结果请求.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp date realpath mktemp wc; do
  command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }
done
task_request=$(realpath "$1")
(( $(wc -c <"$task_request")<=65536 )) || { echo '结果请求超过64KiB。' >&2; exit 2; }
jq -e '
  def uuid: type=="string" and test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$";"i") and ascii_downcase!="00000000-0000-0000-0000-000000000000";
  def stamp: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|[+-][0-9]{2}:[0-9]{2})$");
  type=="object" and (.intent_key|type)=="string" and (.intent_key|length)>0 and (.intent_key|length)<=128
  and (.episode_run_id|uuid) and (.episode_id|type)=="string" and (.episode_id|test("^[0-9a-f]{64}$"))
  and (.trigger_as_of|stamp) and (.evaluation_as_of|stamp)
  and (.core_member_run_id==null or (.core_member_run_id|uuid))
  and (.calendar|type)=="object" and (.calendar.observed_at|stamp)
  and (.sources|type)=="array" and (.sources|length)<=12
  and all(.sources[]; (.report_id|uuid) and (.as_of|stamp)
    and (.episode_run_id==null or (.episode_run_id|uuid)) and (.member_run_id==null or (.member_run_id|uuid))
    and (.state_run_id==null or (.state_run_id|uuid))
    and (.episode_run_id!=null or (.member_run_id==null and .state_run_id==null)))
  and (.previous==null or ((.previous.run_id|uuid) and (.previous.kind=="completion" or .previous.kind=="correction")))
  and (.revision_reason|type)=="string" and (.revision_reason|length)>0
  and ((has("rules")|not) or (.rules|type)=="object") and ((has("retry")|not) or (.retry|type)=="object")
' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.outcome-client.lock"
flock -n 9 || { echo '该目录已有未来结果客户端运行。' >&2; exit 2; }
task_stage=$(mktemp -d "$task_dir/.outcome-export.XXXXXX")
trap 'rm -rf -- "$task_stage"' EXIT
canonical_time() {
  local task_stamp
  task_stamp=$(date -u --date="$1" '+%Y-%m-%dT%H:%M:%S.%6NZ')
  jq -nr --arg at "$task_stamp" '$at|sub("0+Z$";"Z")|sub("\\.Z$";"Z")'
}
jq -S '
  def optional_uuid: if .==null then null else ascii_downcase end;
  .episode_run_id|=ascii_downcase | .core_member_run_id|=optional_uuid
  | .previous=(if .previous==null then null else .previous|.run_id|=ascii_downcase end)
  | .sources|=map(.report_id|=ascii_downcase | .episode_run_id|=optional_uuid | .member_run_id|=optional_uuid | .state_run_id|=optional_uuid)
' "$task_request" >"$task_stage/request.json"
for task_field in trigger_as_of evaluation_as_of; do
  task_at=$(canonical_time "$(jq -r --arg key "$task_field" '.[$key]' "$task_stage/request.json")")
  jq -S --arg key "$task_field" --arg at "$task_at" '.[$key]=$at' "$task_stage/request.json" >"$task_stage/request.next"
  mv "$task_stage/request.next" "$task_stage/request.json"
done
task_at=$(canonical_time "$(jq -r '.calendar.observed_at' "$task_stage/request.json")")
jq -S --arg at "$task_at" '.calendar.observed_at=$at' "$task_stage/request.json" >"$task_stage/request.next"
mv "$task_stage/request.next" "$task_stage/request.json"
task_sources=$(jq '.sources|length' "$task_stage/request.json")
for ((task_index=0;task_index<task_sources;task_index++)); do
  task_at=$(canonical_time "$(jq -r --argjson i "$task_index" '.sources[$i].as_of' "$task_stage/request.json")")
  jq -S --argjson i "$task_index" --arg at "$task_at" '.sources[$i].as_of=$at' "$task_stage/request.json" >"$task_stage/request.next"
  mv "$task_stage/request.next" "$task_stage/request.json"
done
jq -e '
  def instant: sub("Z$";"")|split(".")|.[0]+"."+((.[1] // "")+"000000")[0:6]+"Z";
  . as $q | (.trigger_as_of|instant)<=(.evaluation_as_of|instant)
  and ([.sources[].report_id]|unique|length)==(.sources|length)
  and ([.sources[]|select(.episode_run_id!=null)|.episode_run_id] as $ids | ($ids|length)==($ids|unique|length))
  and ([.sources[].as_of|instant] as $times | $times==($times|sort|unique))
  and all(.sources[]; (.as_of|instant)>=($q.trigger_as_of|instant) and (.as_of|instant)<=($q.evaluation_as_of|instant))
' "$task_stage/request.json" >/dev/null
[[ ! -f "$task_dir/summary.md" || -f "$task_dir/request.json" ]] || { echo '已有摘要缺少冻结请求，拒绝覆盖。' >&2; exit 2; }
if [[ -f "$task_dir/request.json" ]]; then
  cmp -s "$task_dir/request.json" "$task_stage/request.json" || { echo '目录已绑定不同请求，请使用新目录。' >&2; exit 2; }
else
  cp "$task_stage/request.json" "$task_dir/request.json"
fi
task_api=$(printenv DX_API_URL || true)
if [[ -z "$task_api" ]]; then
  task_binding=$(docker compose --env-file .local/compose.env port app 8080)
  task_api="http://$task_binding"
fi
task_api=$(jq -nr --arg url "$task_api" '$url|sub("/+$";"")')
task_deadline=$((SECONDS+3700))
fetch() {
  local task_limit=$1 task_destination=$2 task_remaining=$((task_deadline-SECONDS))
  shift 2
  (( task_remaining>0 )) || { echo '导出超过总时限，未发布摘要；可重跑固定请求。' >&2; return 1; }
  (( task_remaining<=30 )) || task_remaining=30
  curl --fail --silent --show-error --connect-timeout 10 --max-time "$task_remaining" --max-filesize "$task_limit" "$@" >"$task_destination"
  (( $(wc -c <"$task_destination")<=task_limit )) || { echo '响应超过字节预算，未发布摘要。' >&2; return 1; }
}
fetch 1048576 "$task_stage/created.raw" -H 'Content-Type: application/json' --data-binary "@$task_stage/request.json" "$task_api/outcomes/jobs"
task_run=$(jq -er '.job_id|select(type=="string" and test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$") and .!="00000000-0000-0000-0000-000000000000")' "$task_stage/created.raw")
jq -S '{job_id}' "$task_stage/created.raw" >"$task_stage/created.json"
task_state=''; task_last=''
while (( SECONDS<task_deadline )); do
  fetch 1048576 "$task_stage/status.raw" "$task_api/outcomes/jobs/$task_run"
  jq -e --arg id "$task_run" '
    def stamp: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|\\+00:00)$");
    .job_id==$id and (.state|type)=="string" and .total_units==1 and (.completed_units==0 or .completed_units==1)
    and has("run_id") and (.run_id==null or .run_id==$id) and has("last_error") and (.last_error==null or (.last_error|type)=="string")
    and has("evaluation_as_of")
    and (if .state=="succeeded" then .completed_units==1 and .run_id==$id and (.evaluation_as_of|stamp) else .evaluation_as_of==null end)
  ' "$task_stage/status.raw" >/dev/null
  task_state=$(jq -r '.state' "$task_stage/status.raw")
  if [[ "$task_state" != "$task_last" ]]; then echo "未来结果：$task_state（$task_run）"; task_last=$task_state; fi
  case "$task_state" in
    succeeded) break ;;
    failed|cancelled) jq '{job_id,state,last_error}' "$task_stage/status.raw" >&2; exit 1 ;;
    queued|running|retry_wait) sleep 2 ;;
    *) echo '未知任务状态，未发布摘要。' >&2; exit 1 ;;
  esac
done
[[ "$task_state" == succeeded ]] || { echo '等待超时，可重跑固定请求继续查看。' >&2; exit 1; }
jq -S . "$task_stage/status.raw" >"$task_stage/status.json"
# A correction's clock comes from this sealed run, never client wall time.
task_asof=$(canonical_time "$(jq -r '.evaluation_as_of' "$task_stage/status.json")")
jq -nS --arg at "$task_asof" '{as_of:$at}' >"$task_stage/query.json"
jq -e --arg at "$task_asof" '
  def instant: sub("Z$";"")|split(".")|.[0]+"."+((.[1] // "")+"000000")[0:6]+"Z";
  if .previous.kind=="correction" then ($at|instant)>=(.evaluation_as_of|instant) else $at==.evaluation_as_of end
' "$task_stage/request.json" >/dev/null
fetch 1048576 "$task_stage/result.raw" --get --data-urlencode "as_of=$task_asof" "$task_api/outcomes/runs/$task_run"
jq -e --arg id "$task_run" --arg at "$task_asof" --slurpfile request "$task_stage/request.json" '
  def utc: sub("\\+00:00$";"Z")|if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
  def digest: type=="string" and test("^[0-9a-f]{64}$");
  .id==$id and .episode_id==$request[0].episode_id and .sealed==true and .mode=="exploratory"
  and (.provenance=="source" or .provenance=="synthetic")
  and (.source_as_of|utc)==$request[0].evaluation_as_of and (.evaluation_as_of|utc)==$at and (.visible_from|utc)==$at
  and .windows==4 and .rule_version=="m3-outcome-v1" and .content_hash==.prepared_hash
  and all([.plan_hash,.episode_id,.build_fingerprint,.rule_hash,.input_hash,.frozen_input_hash,.prepared_hash,.content_hash][];digest)
' "$task_stage/result.raw" >/dev/null
jq -S . "$task_stage/result.raw" >"$task_stage/result.json"
fetch 134217728 "$task_stage/detail.raw" --get --data-urlencode "as_of=$task_asof" "$task_api/outcomes/runs/$task_run/detail"
jq -S . "$task_stage/detail.raw" >"$task_stage/detail.json"
: >"$task_stage/windows.jsonl"
task_cursor=''
for ((task_page=0;task_page<2;task_page++)); do
  if [[ "$task_page" -eq 0 ]]; then
    fetch 8388608 "$task_stage/page.json" --get --data-urlencode "as_of=$task_asof" --data-urlencode limit=2 "$task_api/outcomes/runs/$task_run/windows"
  else
    fetch 8388608 "$task_stage/page.json" --get --data-urlencode "as_of=$task_asof" --data-urlencode limit=2 --data-urlencode "after=$task_cursor" "$task_api/outcomes/runs/$task_run/windows"
  fi
  jq -e --arg at "$task_asof" --argjson page "$task_page" --slurpfile result "$task_stage/result.json" '
    def utc: sub("\\+00:00$";"Z")|if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
    .run_id==$result[0].id and .episode_id==$result[0].episode_id and .plan_hash==$result[0].plan_hash
    and .content_hash==$result[0].content_hash and (.as_of|utc)==$at and (.evaluation_as_of|utc)==$at and (.visible_from|utc)==$at
    and (.items|type)=="array" and (.items|length)==2
    and ([.items[].window.clock.horizon]==(if $page==0 then [1,3] else [5,10] end))
    and has("next_cursor") and (if $page==0 then (.next_cursor|type)=="string" and (.next_cursor|length)>0
      and (.next_cursor|length)<=4096 and (.next_cursor|test("^[0-9a-f]+$")) else .next_cursor==null end)
  ' "$task_stage/page.json" >/dev/null
  jq -cS '.items[]' "$task_stage/page.json" >>"$task_stage/windows.jsonl"
  task_cursor=$(jq -r '.next_cursor // empty' "$task_stage/page.json")
done
[[ -z "$task_cursor" ]] || { echo '窗口缺页，未发布摘要。' >&2; exit 1; }
# Check real calendar instants as well as the bounded UTC syntax checked by jq.
jq -r '[..|strings|select(test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|\\+00:00)$"))]|unique[]' "$task_stage/detail.json" |
while IFS= read -r task_at; do
  (( SECONDS<task_deadline )) || { echo '时间证据校验超时，未发布摘要。' >&2; exit 1; }
  canonical_time "$task_at" >/dev/null
done
jq -r --slurpfile request "$task_stage/request.json" --slurpfile detail "$task_stage/detail.json" \
  --slurpfile windows "$task_stage/windows.jsonl" --slurpfile query "$task_stage/query.json" \
  -f scripts/outcome-summary.jq "$task_stage/result.json" >"$task_stage/summary.md"
task_total_bytes=0
for task_file in request.json created.json status.json query.json result.json detail.json windows.jsonl summary.md; do
  task_total_bytes=$((task_total_bytes+$(wc -c <"$task_stage/$task_file")))
done
(( SECONDS<task_deadline && task_total_bytes<=268435456 )) || { echo '报告超过总时限或256MiB产物预算，未发布摘要。' >&2; exit 1; }
if [[ -f "$task_dir/summary.md" ]]; then
  for task_file in request.json created.json status.json query.json result.json detail.json windows.jsonl summary.md; do
    cmp -s "$task_dir/$task_file" "$task_stage/$task_file" || { echo '完整导出内容变化，请使用新目录；旧报告保持不变。' >&2; exit 1; }
  done
else
  for task_file in created.json status.json query.json result.json detail.json windows.jsonl; do
    mv "$task_stage/$task_file" "$task_dir/$task_file"
  done
  mv "$task_stage/summary.md" "$task_dir/summary.md"
fi
echo "完成。阅读 $task_dir/summary.md；完整结果保存在 detail.json，四个窗口及读取资格保存在 windows.jsonl。"
