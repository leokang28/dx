# Read-only history export. Validate complete arrays before emitting any prose.
def digest: type=="string" and test("^[0-9a-f]{64}$");
def uuid: type=="string" and test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$") and .!="00000000-0000-0000-0000-000000000000";
def integer($max): type=="number" and .==floor and .>=0 and .<=$max;
def strings: type=="array" and all(.[];type=="string");
def hashes: type=="array" and all(.[];digest) and .==(sort|unique);
def stamp: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|\\+00:00)$");
def utc: sub("\\+00:00$";"Z")|if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
def instant: utc|sub("Z$";"")|split(".")|.[0]+"."+((.[1] // "")+"000000")[0:6]+"Z";
def cell: tostring|gsub("[\r\n|]";" ")|gsub("<";"&lt;")|gsub(">";"&gt;")|gsub("`";"&#96;");
def truth: if .==null then "未知" elif . then "是" else "否" end;
def required($keys): . as $o | type=="object" and all($keys[];. as $k|$o|has($k));
def origin:
  type=="object" and (if .kind=="news_event" then (.event_id|digest)
    elif .kind=="market_group" then (.group_id|digest)
    elif .kind=="business_target" then (.namespace|type)=="string" and (.namespace|length)>0 and (.namespace|length)<=128
      and (.target|type)=="string" and (.target|length)>0 and (.target|length)<=256 else false end);
def reference($kind;$parent;$day;$view):
  required(["work_key","episode_id","trigger_day","receipt","state_window"])
  and (.work_key|digest) and (.receipt|required(["child_id","result_hash","snapshot_hash","plan_hash"]))
  and (.receipt.child_id|uuid) and (.receipt.result_hash|digest)
  and (if $kind=="episode" then .episode_id==null and .trigger_day==null and .state_window==null
      and .receipt.snapshot_hash==null and .receipt.plan_hash==null
    elif $kind=="state" then
      (.episode_id|digest) and .trigger_day==null and (.receipt.snapshot_hash|digest) and .receipt.plan_hash==null
      and (.state_window|required(["parent_id","episode_id","first_day_index","window_index","window_start_index","window_start","prior_member_run_id","previous_snapshot"]))
      and .state_window.episode_id==.episode_id and .state_window.parent_id==$parent
      and (.state_window.first_day_index|integer($day)) and (.state_window.window_start_index|integer($day))
      and (.state_window.window_index|integer(2)) and .state_window.first_day_index<=.state_window.window_start_index
      and .state_window.window_start_index==(.state_window.first_day_index+21*.state_window.window_index)
      and ($day-.state_window.window_start_index)<21
      and (.state_window.window_start|stamp)
      and (.state_window.window_start|instant)==($view.days[.state_window.window_start_index].as_of|instant)
      and (.state_window.prior_member_run_id==null or (.state_window.prior_member_run_id|uuid))
      and (if .state_window.window_index==0 then .state_window.previous_snapshot==null else
        .state_window as $w | $w.previous_snapshot as $p |
        ($p|required(["run_id","snapshot_as_of","content_hash"])) and ($p.run_id|uuid) and ($p.content_hash|digest)
        and ($p.snapshot_as_of|stamp) and ($p.snapshot_as_of|instant)==($view.days[$w.window_start_index-1].as_of|instant) end)
    elif $kind=="outcome" then (.episode_id|digest) and (.trigger_day|integer($day))
      and .state_window==null and .receipt.snapshot_hash==null and (.receipt.plan_hash|digest)
    else false end);
def metric_names: ["total_return","total_return_close_mfe","total_return_close_mae","total_return_close_max_drawdown","analysis_price_return","analysis_price_close_mfe","analysis_price_close_mae","analysis_price_close_max_drawdown","benchmark_return","excess_return"];
def metrics:
  [{key:"total_return",value:.total_return.endpoint_return},
   {key:"total_return_close_mfe",value:.total_return.close_mfe},
   {key:"total_return_close_mae",value:.total_return.close_mae},
   {key:"total_return_close_max_drawdown",value:.total_return.close_max_drawdown},
   {key:"analysis_price_return",value:.analysis_price.endpoint_return},
   {key:"analysis_price_close_mfe",value:.analysis_price.close_mfe},
   {key:"analysis_price_close_mae",value:.analysis_price.close_mae},
   {key:"analysis_price_close_max_drawdown",value:.analysis_price.close_max_drawdown},
   {key:"benchmark_return",value:.benchmark_return},{key:"excess_return",value:.excess_return}];
def measure($clock):
  required(["status","value","sample_count","denominator","outcome_available_at","required_evidence_available_at","latest_received_at","reasons","time_limitations"])
  and (.sample_count|integer(10000)) and (.denominator|integer(10000)) and .sample_count<=.denominator
  and (.reasons|strings) and (.time_limitations|strings)
  and (.time_limitations|index("exploratory_not_research_eligible"))!=null
  and (if .status=="observed" then .denominator>0 and .sample_count==.denominator and $clock.status=="ended"
    and (.value|type)=="string" and (.value|length)<=64 and (.value|test("^-?(0|[1-9][0-9]*)(\\.[0-9]+)?$"))
    and (.outcome_available_at|stamp) and (.required_evidence_available_at|stamp) and (.latest_received_at|stamp)
    and (.outcome_available_at|instant)>=($clock.window_end|instant)
    and (.outcome_available_at|instant)<=($clock.evaluation_as_of|instant)
    and (.required_evidence_available_at|instant)<=(.outcome_available_at|instant)
  else .value==null and .outcome_available_at==null and .required_evidence_available_at==null and .latest_received_at==null
    and (.reasons|length)>0 and .status==(if .denominator==0 then "not_applicable"
      elif $clock.status=="ended" then "incomplete" elif $clock.status=="anchor_pending" then "anchor_pending" else "pending" end)
  end);
def windows($reference;$day;$view):
  type=="array" and length==4 and [.[].window.clock.horizon]==[1,3,5,10]
  and all(.[]; . as $read | .window.clock as $c |
    required(["result_hash","plan_hash","query_as_of","window","eligibility"])
    and .result_hash==$reference.receipt.result_hash and .plan_hash==$reference.receipt.plan_hash
    and (.query_as_of|stamp) and (.query_as_of|instant)==($view.context.as_of|instant)
    and ($c|required(["horizon","evaluation_as_of","planned_anchor_at","window_end","status","censoring","reasons"]))
    and ($c.evaluation_as_of|stamp) and ($c.evaluation_as_of|instant)==($view.days[$day].as_of|instant)
    and ($c.planned_anchor_at==null or ($c.planned_anchor_at|stamp)) and ($c.window_end==null or ($c.window_end|stamp))
    and ($c.reasons|strings)
    and ([$c.status,$c.censoring]==(if $c.planned_anchor_at==null then ["calendar_pending","calendar_unknown"]
      elif ($c.planned_anchor_at|instant)>($c.evaluation_as_of|instant) then ["anchor_pending","right_censored"]
      elif $c.window_end==null then ["calendar_pending","calendar_unknown"]
      elif ($c.window_end|instant)>($c.evaluation_as_of|instant) then ["pending","right_censored"] else ["ended","none"] end))
    and (.eligibility|type)=="object" and (.eligibility|keys)==(metric_names|sort)
    and all(.window|metrics[]; . as $m | ($m.value|measure($c))
      and ($read.eligibility[$m.key]|required(["temporal_eligible","research_eligible","reasons"]))
      and ($read.eligibility[$m.key].temporal_eligible|type)=="boolean"
      and $read.eligibility[$m.key].temporal_eligible==($m.value.status=="observed" and ($m.value.outcome_available_at|instant)<=($view.context.as_of|instant))
      and $read.eligibility[$m.key].research_eligible==false
      and ($read.eligibility[$m.key].reasons|strings)
      and $read.eligibility[$m.key].reasons==(($m.value.reasons+$m.value.time_limitations+["exploratory_not_research_eligible"]
        +(if $read.eligibility[$m.key].temporal_eligible then [] else ["mature_visible_numeric_label_required"] end))|sort|unique)));
def member($source):
  required(["run_id","content_hash","origin","theme_id","as_of","mode","input_manifest_id","input_manifest_hash","evidence_run_id","evidence_hash","freeze_report_id","freeze_report_hash","evaluation_report_id","evaluation_report_hash","rule_version","rule_hash","policy_hash","numeric_environment","return_policy_hash","residual_contract_hash","calendar_hash","member_count","rows_hash"])
  and all([.run_id,.input_manifest_id,.evidence_run_id,.freeze_report_id,.evaluation_report_id][];uuid)
  and all([.content_hash,.theme_id,.input_manifest_hash,.evidence_hash,.freeze_report_hash,.evaluation_report_hash,.rule_hash,.policy_hash,.return_policy_hash,.residual_contract_hash,.calendar_hash,.rows_hash][];digest)
  and (.origin|origin) and (.member_count|integer(10000)) and .rule_version=="m2-member-v1"
  and (.as_of|stamp) and (.as_of|instant)==($source.as_of|instant) and .mode==$source.mode
  and .evaluation_report_id==$source.report_id and .evaluation_report_hash==$source.report_hash
  and .input_manifest_id==$source.input_manifest_id and .input_manifest_hash==$source.input_manifest_hash
  and .policy_hash==$source.policy_hash and .numeric_environment==$source.numeric_environment
  and .return_policy_hash==$source.return_policy_hash and .residual_contract_hash==$source.residual_contract_hash;
def metric_text: "\(.status)：\(.value // "无值")（\(.sample_count)/\(.denominator)）";

. as $v | $request[0] as $q |
if ($request|length)!=1 or ($q|required(["parent_id","as_of","through_day"])|not)
  or ($q.parent_id|uuid|not) or ($q.as_of|stamp|not) or ($q.through_day!=null and ($q.through_day|integer(62)|not))
  or ($v|required(["context","build_fingerprint","requested_first_as_of","requested_last_as_of","expected_days","partial","days","limitations"])|not)
  or ($v.context|required(["parent_id","through_day","as_of","mode","input_hash","rule_hashes","prefix_hash"])|not)
  or $v.context.parent_id!=$q.parent_id or ($v.context.as_of|stamp|not) or ($v.context.as_of|instant)!=($q.as_of|instant)
  or ($v.context.through_day|integer(62)|not) or ($q.through_day!=null and $v.context.through_day!=$q.through_day)
  or $v.context.mode!="exploratory" or ($v.context.rule_hashes|keys)!=["episode","history","outcome","state"]
  or any([$v.context.input_hash,$v.context.prefix_hash,$v.build_fingerprint,$v.context.rule_hashes[]][];digest|not)
  or ($v.expected_days|integer(63)|not) or $v.expected_days<1 or ($v.partial|type)!="boolean"
  or ($v.days|type)!="array" or ($v.days|length)!=($v.context.through_day+1) or ($v.days|length)>$v.expected_days
  or $v.partial!=(($v.days|length)<$v.expected_days) or ($v.limitations|strings|not)
  or ($v.requested_first_as_of|stamp|not) or ($v.requested_last_as_of|stamp|not)
  or ($v.requested_first_as_of|instant)>($v.requested_last_as_of|instant)
  or ($v.days[0].as_of|instant)!=($v.requested_first_as_of|instant)
  or ($v.days[-1].as_of|instant)>($v.context.as_of|instant)
  or ($v.days[-1].as_of|instant)>($v.requested_last_as_of|instant)
  or (if $v.partial then ($v.days[-1].as_of|instant)==($v.requested_last_as_of|instant) else ($v.days[-1].as_of|instant)!=($v.requested_last_as_of|instant) end)
  or ([$v.days[].as_of|instant] as $times | $times!=($times|sort|unique))
  or any($v.days|to_entries[];.key as $i|.value|
    (required(["day_index","as_of","source_hash","day_plan_hash","content_hash","states","outcomes","retirements"])|not)
    or .day_index!=$i or (.as_of|stamp|not) or any([.source_hash,.day_plan_hash,.content_hash][];digest|not)
    or (.states|integer(42048)|not) or (.outcomes|integer(200000)|not) or (.retirements|integer(21024)|not))
then error("区间视图身份、前缀、时点或完整数量冲突") else . end |
if $section=="check" then true else
  if ($days|length)!=($v.days|length) or [$days[].index]!=$v.days or any($days[];.kind!="day")
  then error("完整日索引分页缺失或与固定视图不符") else . end |
  if $section=="header" then
    "# 盘后历史区间报告", "",
    "父任务：\($v.context.parent_id)；模式：exploratory。读取时点：\($v.context.as_of)。",
    "范围状态：\(if $v.partial then "partial=true，部分封存前缀，不能称为完整区间成功" else "partial=false，请求区间全部日期已封存" end)。已封存 \($v.days|length) / 请求 \($v.expected_days) 日，固定 through_day=\($v.context.through_day)。",
    "请求区间：\($v.requested_first_as_of) 至 \($v.requested_last_as_of)。本报告截至：\($v.days[-1].as_of)。", "",
    "仅支持收盘后历史日线与新闻探索。保留全部候选、未知、无映射、缺席与终止记录；无映射股票指标不适用，未知不能当作否或零。状态窗口保留原先验池；后续确认和未来结果不能回填早期判断。",
    "工程封存不授予研究资格；全部窗口 research_eligible=false。observed 仅表示当时探索证据可计算，不表示已验证预测、产业因果或可成交收益。分析价格坐标不等于总回报，缺公司行动、指数或成员证据继续保留原因。", "",
    "输入hash：\($v.context.input_hash)。固定前缀hash：\($v.context.prefix_hash)。构建：\($v.build_fingerprint)。",
    "规则hash：\($v.context.rule_hashes|tojson)。限制：\($v.limitations|join("；")|cell)。",
    "完整日索引见 days.jsonl；days/NN/detail.json 保存全部来源、计划、终止记录及子引用；states.jsonl 保存全部状态窗口引用，outcomes.jsonl 保存全部结果引用、H1/3/5/10窗口与逐指标资格。目录固定前缀，后续日期请使用新目录。", ""
  elif $section=="day" then
    if ($detail|length)!=1 then error("每日详情缺失或重复") else . end |
    $detail[0] as $d | $d.result.day_index as $day | $v.days[$day] as $index |
    if ($d|required(["context","source","plan","result"])|not) or $d.context!=$v.context
      or ($day|integer($v.context.through_day)|not)
      or ($d.result|required(["parent_id","day_index","source_hash","day_plan_hash","episode","states","outcomes","limitations","content_hash"])|not)
      or $d.result.parent_id!=$v.context.parent_id or $d.result.source_hash!=$index.source_hash
      or $d.result.day_plan_hash!=$index.day_plan_hash or $d.result.content_hash!=$index.content_hash
      or ($d.result.limitations|strings|not) or ($d.result.states|type)!="array" or ($d.result.outcomes|type)!="array"
      or ($d.result.states|length)!=$index.states or ($d.result.outcomes|length)!=$index.outcomes
      or ($d.plan|required(["day_index","episode_run_id","episode_hash","targets","content_hash"])|not)
      or $d.plan.day_index!=$day or $d.plan.content_hash!=$index.day_plan_hash
      or $d.plan.episode_run_id!=$d.result.episode.receipt.child_id or $d.plan.episode_hash!=$d.result.episode.receipt.result_hash
      or ($d.plan.targets|required(["targets","retirements"])|not) or ($d.plan.targets.targets|type)!="array" or ($d.plan.targets.retirements|type)!="array"
      or ($d.plan.targets.targets|length)!=$index.states or ($d.plan.targets.retirements|length)!=$index.retirements
      or ([$d.plan.targets.targets[].episode_id] as $ids | $ids!=($ids|sort|unique))
      or ([$d.plan.targets.targets[].snapshot_id]|unique|length)!=$index.states
      or any($d.plan.targets.targets[]; (required(["episode_id","snapshot_id","candidate","retired"])|not)
        or (.episode_id|digest|not) or (.snapshot_id|digest|not) or (.retired|type)!="boolean" or (.candidate!=null and (.candidate|type)!="boolean")
        or (.candidate==true and .retired))
      or ([$d.plan.targets.retirements[].episode_id] as $ids | $ids!=($ids|sort|unique))
      or any($d.plan.targets.retirements[];(.episode_id|digest|not) or (.reason!="continuation_expired" and .reason!="structurally_replaced"))
      or ($d.result.episode|reference("episode";$v.context.parent_id;$day;$v)|not)
      or any($d.result.states[];reference("state";$v.context.parent_id;$day;$v)|not)
      or any($d.result.outcomes[];reference("outcome";$v.context.parent_id;$day;$v)|not)
      or [$d.result.states[].episode_id]!=[$d.plan.targets.targets[].episode_id]
      or ([$d.result.outcomes[]|[.trigger_day,.episode_id]] as $ids | $ids!=($ids|sort|unique))
      or ([$d.result.outcomes[]|select(.trigger_day==$day)|.episode_id]!=[$d.plan.targets.targets[]|select(.candidate==true)|.episode_id])
      or ([$d.result.episode,$d.result.states[],$d.result.outcomes[]]|length)!=([$d.result.episode,$d.result.states[],$d.result.outcomes[]]|map(.work_key)|unique|length)
      or ([$d.result.episode,$d.result.states[],$d.result.outcomes[]]|length)!=([$d.result.episode,$d.result.states[],$d.result.outcomes[]]|map(.receipt.child_id)|unique|length)
      or ($states|length)!=$index.states or [$states[].reference]!=$d.result.states or any($states[];.kind!="state")
      or ($outcomes|length)!=$index.outcomes or [$outcomes[].reference]!=$d.result.outcomes or any($outcomes[];. as $item|.kind!="outcome" or (.windows|windows($item.reference;$day;$v)|not))
    then error("每日计划、状态窗口、结果引用或四窗口资格不完整") else . end |
    $d.source as $s |
    if ($s|required(["evidence_run_id","evidence_hash","evidence_business_hash","report_id","report_hash","input_manifest_id","input_manifest_hash","as_of","session_date","mode","provenance","policy_hash","numeric_environment","calendar","calendar_hash","return_policy_hash","residual_contract_hash","observations","links","projected_observations","projection_hash","current_event_ids","relation_hashes","members"])|not)
      or any([$s.evidence_run_id,$s.report_id,$s.input_manifest_id][];uuid|not)
      or any([$s.evidence_hash,$s.evidence_business_hash,$s.report_hash,$s.input_manifest_hash,$s.policy_hash,$s.calendar_hash,$s.return_policy_hash,$s.residual_contract_hash,$s.projection_hash][];digest|not)
      or ($s.as_of|stamp|not) or ($s.as_of|instant)!=($index.as_of|instant) or $s.mode!="exploratory" or ($s.provenance!="source" and $s.provenance!="synthetic")
      or ($s.session_date|type)!="string" or ($s.session_date|test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")|not)
      or ($s.numeric_environment|type)!="string" or ($s.numeric_environment|length)==0
      or ($s.calendar|required(["version","source","observed_at","from","to","days","source_content_hash"])|not)
      or ($s.calendar.observed_at|stamp|not) or ($s.calendar.source_content_hash|digest|not)
      or ($s.calendar.days|type)!="object" or any($s.calendar.days[];type!="boolean") or $s.calendar.days[$s.session_date]!=true
      or ($s.observations|integer(21024)|not) or ($s.links|integer(100000)|not) or ($s.projected_observations|integer(21024)|not)
      or $s.projected_observations>($s.observations) or $s.projected_observations!=([$d.plan.targets.targets[]|select(.candidate==true)]|length)
      or ($s.current_event_ids|hashes|not) or ($s.relation_hashes|hashes|not)
      or ($s.current_event_ids|length)>$s.projected_observations or ($s.relation_hashes|length)>100000
      or (($s.current_event_ids|length)==0 and ($s.relation_hashes|length)!=0)
      or ($s.members|type)!="array" or ($s.members|length)>21024 or any($s.members[];member($s)|not)
      or ([$s.members[].run_id] as $ids|$ids!=($ids|sort|unique))
    then error("每日冻结来源身份、完整关系或成员证据字段不完整") else . end |
    "## 第\($day+1)日：\($s.session_date)", "",
    "原时点：\($index.as_of)；来源：\($s.provenance)。M2：\($s.evidence_run_id) / \($s.evidence_hash)。日报：\($s.report_id) / \($s.report_hash)。输入清单：\($s.input_manifest_id) / \($s.input_manifest_hash)。",
    "原观察 \($s.observations)，投影候选 \($s.projected_observations)，关联 \($s.links)，当日事件 \($s.current_event_ids|length)，冻结关系 \($s.relation_hashes|length)，显式成员来源 \($s.members|length)。空关系集合保留，不自动纳入后来关系。",
    "片段子任务：\($d.result.episode.receipt.child_id)；结果hash：\($d.result.episode.receipt.result_hash)。日结果hash：\($index.content_hash)；计划hash：\($index.day_plan_hash)。",
    "日限制：\($d.result.limitations|join("；")|cell)。", "",
    "| 片段 | 当日候选 | 本日终止 | 状态子任务 / 最后快照hash | 窗口起点 / 序号 | 原先验成员 |",
    "| --- | --- | --- | --- | --- | --- |",
    ($states|to_entries[]|.key as $i|.value.reference as $r|$d.plan.targets.targets[$i] as $t|
      "| \($r.episode_id) | \($t.candidate|truth) | \($t.retired|truth) | \($r.receipt.child_id) / \($r.receipt.snapshot_hash) | \($r.state_window.window_start) / \($r.state_window.window_index) | \($r.state_window.prior_member_run_id // "未知，不能用后来确认补入") |"),
    (if $index.states==0 then "本日显式无状态目标；不是缺页。" else empty end), "",
    ($d.plan.targets.retirements[]|"终止片段 \(.episode_id)：\(.reason)。"),
    "| 结果片段 / 触发日 | 子运行 / 计划hash | 窗口 | 成熟时钟 / 终点 | 分析坐标 | 总回报 | 超额 | 时间合格数 / 研究合格数 |",
    "| --- | --- | --- | --- | --- | --- | --- | --- |",
    ($outcomes[]|.reference as $r|.windows[]|
      "| \($r.episode_id) / \($r.trigger_day) | \($r.receipt.child_id) / \(.plan_hash) | H\(.window.clock.horizon) | \(.window.clock.status) / \(.window.clock.window_end // "日历未知") | \(.window.analysis_price.endpoint_return|metric_text|cell) | \(.window.total_return.endpoint_return|metric_text|cell) | \(.window.excess_return|metric_text|cell) | \([.eligibility[]|select(.temporal_eligible)]|length)/10；0/10 |"),
    (if $index.outcomes==0 then "本日显式无到期或新增结果；不是缺页。" else empty end), ""
  else error("未知摘要阶段") end
end
