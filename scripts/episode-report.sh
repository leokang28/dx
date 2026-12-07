#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 2 ]]; then echo '用法：bash scripts/episode-report.sh 片段请求.json 输出目录' >&2; exit 2; fi
for task_command in jq curl flock cmp date realpath mktemp; do
  command -v "$task_command" >/dev/null || { echo "缺少命令：$task_command" >&2; exit 2; }
done
task_request=$(realpath "$1")
jq -e 'type=="object" and (.intent_key|type)=="string" and (.intent_key|length)>0
  and (.evidence_run_id|type)=="string" and .context.mode=="exploratory"
  and (.context.as_of|type)=="string"
  and (.context.as_of|test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|[+-][0-9]{2}:[0-9]{2})$"))
  and (.context.input_manifest_id|type)=="string"' "$task_request" >/dev/null
mkdir -p "$2"
task_dir=$(cd "$2" && pwd)
exec 9>"$task_dir/.episode-client.lock"
flock -n 9 || { echo '该目录已有片段客户端运行。' >&2; exit 2; }
task_stage=$(mktemp -d "$task_dir/.episode-export.XXXXXX")
trap 'rm -rf -- "$task_stage"' EXIT
# Canonicalize equivalent RFC3339 offsets without floating-point time conversion.
task_asof=$(date -u --date="$(jq -er '.context.as_of' "$task_request")" '+%Y-%m-%dT%H:%M:%S.%6NZ')
task_asof=$(jq -nr --arg at "$task_asof" '$at|sub("0+Z$";"Z")|sub("\\.Z$";"Z")')
jq -S --arg at "$task_asof" '.context.as_of=$at | .previous_run_id=(.previous_run_id // null)' "$task_request" >"$task_stage/request.json"
if [[ -f "$task_dir/request.json" ]]; then
  cmp -s "$task_dir/request.json" "$task_stage/request.json" || { echo '输出目录已绑定不同请求，请使用新目录。' >&2; exit 2; }
else
  # Keep the immutable intent even when execution fails, so a retry cannot change scope.
  cp "$task_stage/request.json" "$task_dir/request.json"
fi
task_api=${DX_API_URL:-}
if [[ -z "$task_api" ]]; then
  task_binding=$(docker compose --env-file .local/compose.env port app 8080)
  task_api="http://$task_binding"
fi
task_api=${task_api%/}
task_deadline=$((SECONDS+3700))
fetch() {
  local task_remaining=$((task_deadline-SECONDS))
  (( task_remaining>0 )) || { echo '导出超过总时限，未发布摘要；可重跑固定请求。' >&2; return 1; }
  (( task_remaining<=30 )) || task_remaining=30
  curl --fail --silent --show-error --max-time "$task_remaining" --max-filesize 8388608 "$@"
}
fetch -H 'Content-Type: application/json' --data-binary "@$task_stage/request.json" "$task_api/episodes/jobs" >"$task_stage/created.json"
task_run=$(jq -er '.job_id | select(type=="string" and test("^[0-9a-f-]{36}$"))' "$task_stage/created.json")
task_state=''; task_last=''
while (( SECONDS<task_deadline )); do
  fetch "$task_api/episodes/jobs/$task_run" >"$task_stage/status.json"
  jq -e --arg id "$task_run" '.job_id==$id and (.state|type)=="string"' "$task_stage/status.json" >/dev/null
  task_state=$(jq -er '.state' "$task_stage/status.json")
  if [[ "$task_state" != "$task_last" ]]; then echo "片段追踪：$task_state（$task_run）"; task_last=$task_state; fi
  case "$task_state" in
    succeeded) break ;;
    failed|cancelled) jq '{job_id,state,last_error}' "$task_stage/status.json" >&2; exit 1 ;;
    queued|running|retry_wait) sleep 2 ;;
    *) echo '未知任务状态，未发布摘要。' >&2; exit 1 ;;
  esac
done
[[ "$task_state" == succeeded ]] || { echo '等待超时，可重跑固定请求继续查看。' >&2; exit 1; }
fetch --get --data-urlencode "as_of=$task_asof" "$task_api/episodes/runs/$task_run" >"$task_stage/result.json"
jq -e --arg id "$task_run" --slurpfile request "$task_stage/request.json" '
  def utc: sub("\\+00:00$";"Z") | if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
  def count: type=="number" and .>=0 and .==floor;
  .id==$id and .sealed==true and .context.source_run_id==$request[0].evidence_run_id
  and .previous_run_id==$request[0].previous_run_id and .context.mode=="exploratory"
  and (.context.as_of|utc)==($request[0].context.as_of|utc)
  and .context.input_manifest_id==$request[0].context.input_manifest_id
  and all([.content_hash,.prepared_hash,.input_hash,.context.chain_id,.context.source_hash,.context.policy_hash,.context.build_fingerprint][];
    type=="string" and test("^[0-9a-f]{64}$")) and .content_hash==.prepared_hash
  and all([.snapshots,.relations,.frontier,.expiries][];count)
  and .snapshots<=21024 and .relations<=100000 and .frontier<=42048 and .expiries<=21024
  and .frontier>=.snapshots and (.frontier-.snapshots+.expiries)<=21024
  and all([.coverage.news,.coverage.market,.coverage.business][]; .=="complete" or .=="partial" or .=="unavailable")
  and (.limitations|type)=="array"
' "$task_stage/result.json" >/dev/null
task_total_bytes=0
for task_collection in snapshots relations absences; do
  task_cursor=''; task_count=0
  declare -A task_seen_cursors=()
  : >"$task_stage/$task_collection.jsonl"
  task_expected=$(jq -er --arg collection "$task_collection" 'if $collection=="absences" then .frontier-.snapshots+.expiries else .[$collection] end' "$task_stage/result.json")
  case "$task_collection" in snapshots) task_kind=snapshot ;; relations) task_kind=relation ;; absences) task_kind=absence ;; esac
  for ((task_page=0;task_page<5001;task_page++)); do
    task_query=(--data-urlencode "as_of=$task_asof" --data-urlencode limit=20)
    [[ -z "$task_cursor" ]] || task_query+=(--data-urlencode "after=$task_cursor")
    fetch --get "${task_query[@]}" "$task_api/episodes/runs/$task_run/$task_collection" >"$task_stage/page.json"
    jq -e --arg collection "$task_collection" --arg kind "$task_kind" --slurpfile result "$task_stage/result.json" '
      def utc: sub("\\+00:00$";"Z") | if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
      .run_id==$result[0].id and .chain_id==$result[0].context.chain_id and .content_hash==$result[0].content_hash
      and (.as_of|utc)==($result[0].context.as_of|utc) and .collection==$collection
      and (.items|type)=="array" and (.items|length)<=20
      and all(.items[]; .kind==$kind and (.value|type)=="object")
      and has("next_cursor") and (.next_cursor==null or ((.next_cursor|type)=="string" and (.next_cursor|length)<=4096 and (.next_cursor|test("^[0-9a-f]+$"))))
      and (.next_cursor==null or (.items|length)>0)
    ' "$task_stage/page.json" >/dev/null
    task_count=$((task_count+$(jq '.items|length' "$task_stage/page.json")))
    (( task_count<=task_expected )) || { echo '导出数量超出封存声明，未发布摘要。' >&2; exit 1; }
    jq -c '.items[].value' "$task_stage/page.json" >>"$task_stage/$task_collection.jsonl"
    (( task_total_bytes+$(wc -c <"$task_stage/$task_collection.jsonl")<=134217728 )) || { echo '导出超过128MiB预算，未发布摘要。' >&2; exit 1; }
    task_cursor=$(jq -r '.next_cursor // empty' "$task_stage/page.json")
    [[ -n "$task_cursor" ]] || break
    [[ -z ${task_seen_cursors[$task_cursor]+present} ]] || { echo '分页游标循环，未发布摘要。' >&2; exit 1; }
    task_seen_cursors[$task_cursor]=1
  done
  [[ -z "$task_cursor" && "$task_count" -eq "$task_expected" ]] || { echo '导出缺页或超过分页预算，未发布摘要。' >&2; exit 1; }
  task_total_bytes=$((task_total_bytes+$(wc -c <"$task_stage/$task_collection.jsonl")))
done
jq -r --slurpfile snapshots "$task_stage/snapshots.jsonl" --slurpfile relations "$task_stage/relations.jsonl" --slurpfile absences "$task_stage/absences.jsonl" -f scripts/episode-summary.jq "$task_stage/result.json" >"$task_stage/summary.md"
# A complete prior export is immutable. Validate every core artifact before deciding
# that a repeated request is the same export, and leave it untouched on all failures.
if [[ -f "$task_dir/summary.md" ]]; then
  for task_file in result.json snapshots.jsonl relations.jsonl absences.jsonl summary.md; do
    cmp -s "$task_dir/$task_file" "$task_stage/$task_file" || { echo '结果或导出内容变化，请用新目录保留不同版本。' >&2; exit 1; }
  done
else
  for task_file in created.json status.json result.json snapshots.jsonl relations.jsonl absences.jsonl; do
    mv "$task_stage/$task_file" "$task_dir/$task_file"
  done
  # Summary is the completion marker; no network or validation occurs after publication.
  mv "$task_stage/summary.md" "$task_dir/summary.md"
fi
echo "完成。阅读 $task_dir/summary.md；全部快照、父子谱系和缺席证据见 snapshots.jsonl、relations.jsonl、absences.jsonl。"
