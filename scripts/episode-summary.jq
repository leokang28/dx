def cell: tostring | gsub("[\r\n|]";" ") | gsub("<";"&lt;") | gsub(">";"&gt;");
def digest: type=="string" and test("^[0-9a-f]{64}$");
def uuid: type=="string" and test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$") and .!="00000000-0000-0000-0000-000000000000";
def count: type=="number" and .>=0 and .==floor;
def transition: {started:"新建",continued:"延续",split:"拆分后新建",merged:"合并后新建",restructured:"重组后新建",restarted:"间隔后重启"}[.] // error("未知片段转移");
def coverage: {complete:"完整",partial:"部分，覆盖未知",unavailable:"不可用，覆盖未知"}[.] // error("未知覆盖状态");
def origin: if .kind=="news_event" then "新闻事件："+.event_id
  elif .kind=="market_group" then "交易群体："+.group_id
  elif .kind=="business_target" then "业务来源："+.namespace+" / "+.target
  else error("未知来源身份") end;
def limitation: {exploratory_only:"仅探索性输入",episode_identity_not_verified_theme_or_prediction:"片段身份不表示已确认题材或预测",discovery_members_not_independently_validated:"发现成员不等于独立验证成员",coverage_unknown_not_market_inactive:"覆盖未知不能解释为市场不活跃"}[.] // .;
. as $r |
if .sealed!=true or .context.mode!="exploratory" or (.content_hash|digest|not)
 or ($snapshots|length)!=.snapshots or ($relations|length)!=.relations
 or ($absences|length)!=(.frontier-.snapshots+.expiries)
 or ($snapshots|map(.snapshot_id)|unique|length)!=($snapshots|length)
 or ($snapshots|map(.episode_id)|unique|length)!=($snapshots|length)
 or ($relations|map([.child_snapshot_id,.parent_run_id,.parent_snapshot_id])|unique|length)!=($relations|length)
 or any($relations[]; (.parent_run_id|uuid|not) or .parent_run_id==$r.id)
 or ($absences|map(.episode_id)|unique|length)!=($absences|length)
 or ([$absences[]|select(.continuation_expired)]|length)!=.expiries
 or any($snapshots[]; .context!=$r.context or (.snapshot_id|digest|not) or (.episode_id|digest|not)
   or (.observation.members|type)!="array" or (.observation.members|unique|length)!=(.observation.members|length)
   or (.observation.source_observation_ids|type)!="array" or (.observation.source_observation_ids|length)==0
   or (.observation.omitted_name_hints|count|not) or (.parents|type)!="array")
 or any($absences[]; (.episode_id|digest|not) or (.last_snapshot_id|digest|not)
   or (.missing_sessions|count|not) or (.unknown_sessions|count|not)
   or (.continuation_expired!=(.missing_sessions>3))
   or (.coverage!="complete" and .coverage!="partial" and .coverage!="unavailable"))
then error("片段导出不完整、上下文不符、计数错误或存在重复") else . end |
([$snapshots[] | . as $s | .parents[] | [$s.snapshot_id,.episode_id,.snapshot_id,$s.transition,.evidence]] | sort_by(.[0],.[1],.[2])) as $expected |
([$relations[] | [.child_snapshot_id,.parent_episode_id,.parent_snapshot_id,.transition,.evidence]] | sort_by(.[0],.[1],.[2])) as $actual |
if $expected!=$actual then error("片段父子引用缺失、重复或与快照不符") else . end |
"# 盘后候选片段报告", "",
"交易日：\($r.context.session_date)；原分析时点：\($r.context.as_of)；模式：exploratory。", "",
"本报告跟踪候选观察的跨日身份。片段延续、合并、拆分和重启不代表已确认题材、产业因果、上涨概率或有效预测。发现成员保持原来源资格，不能视为已验证成员。", "",
"## 来源覆盖", "",
"新闻：\($r.coverage.news|coverage)；交易群体：\($r.coverage.market|coverage)；业务事实：\($r.coverage.business|coverage)。",
"覆盖部分或不可用时，缺席次数不增加，未知次数单独保留；不能据此判断衰退或不活跃。无映射候选仍保留，当前名称提示不计入发现成员。",
"限制：\($r.limitations|map(limitation)|join("；")|cell)。", "",
"## 当前快照", "",
"本日 \($r.snapshots) 个快照，\($r.relations) 条直接父子关系；无映射 \([$snapshots[]|select((.observation.members|length)==0)]|length) 个。前沿 \($r.frontier) 个，本日新过期 \($r.expiries) 个。完整证券和来源观察引用保留在 snapshots.jsonl。", "",
"| 片段ID | 快照ID | 来源身份 | 发现成员数 | 无映射 | 排除的当前名称提示 | 身份变化 |",
"| --- | --- | --- | ---: | --- | ---: | --- |",
($snapshots | sort_by(.snapshot_id)[] |
 "| \(.episode_id|cell) | \(.snapshot_id|cell) | \(.observation.origin|origin|cell) | \(.observation.members|length) | \(if (.observation.members|length)==0 then "是" else "否" end) | \(.observation.omitted_name_hints) | \(.transition|transition) |"), "",
"## 父子谱系与匹配依据", "",
"共同成员数/并集数是精确交并比计数。同一来源身份或截至原时点已知的事件关系也可提供身份匹配；它们不构成因果确认。合并、拆分、重组和重启均保留旧快照，并新建片段。", "",
"| 子快照 | 父片段 | 父快照 | 父运行 | 关系 | 共同成员/并集 | 同一来源 | 可见事件关系引用 |",
"| --- | --- | --- | --- | --- | --- | --- | --- |",
($relations | sort_by(.child_snapshot_id,.parent_run_id,.parent_snapshot_id)[] |
 "| \(.child_snapshot_id|cell) | \(.parent_episode_id|cell) | \(.parent_snapshot_id|cell) | \(.parent_run_id|cell) | \(.transition|transition) | \(.evidence.common_members)/\(.evidence.union_members) | \(if .evidence.same_origin then "是" else "否" end) | \(.evidence.event_relation_ids|join(", ")|cell) |"), "",
"## 未匹配片段", "",
"缺席与未知分别累计。超过3个完整观察下的未出现交易日，只表示旧身份不能继续；不是市场状态结论。", "",
"| 片段ID | 最后快照 | 完整覆盖缺席次数 | 覆盖未知次数 | 本日覆盖与原因 | 延续资格 |",
"| --- | --- | ---: | ---: | --- | --- |",
($absences | sort_by(.episode_id)[] |
 "| \(.episode_id|cell) | \(.last_snapshot_id|cell) | \(.missing_sessions) | \(.unknown_sessions) | \(if .coverage=="complete" then "覆盖完整，本日未匹配" else (.coverage|coverage)+"，不能将缺数据计为缺席" end) | \(if .continuation_expired then "已过期；再出现须新建" else "保留前沿" end) |"), "",
"## 追溯", "",
"运行：\($r.id)。前驱运行：\($r.previous_run_id // "链根")。序号：\($r.context.sequence)。",
"链身份：\($r.context.chain_id)。前驱结果hash：\($r.context.previous_run_hash // "无")。",
"封存M2来源运行：\($r.context.source_run_id)。来源hash：\($r.context.source_hash)。输入清单：\($r.context.input_manifest_id)。",
"政策hash：\($r.context.policy_hash)。构建指纹：\($r.context.build_fingerprint)。",
"冻结片段输入hash：\($r.input_hash)。结果hash：\($r.content_hash)。",
"本导出包含 snapshots.jsonl、relations.jsonl、absences.jsonl 的全部分页；没有把后来成员或未来结果回填到历史快照。"
