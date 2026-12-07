def cell: tostring|gsub("[\r\n|]";" ")|gsub("<";"&lt;")|gsub(">";"&gt;")|gsub("\u0060";"&#96;");
def digest: type=="string" and test("^[0-9a-f]{64}$");
def uuid: type=="string" and test("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$") and .!="00000000-0000-0000-0000-000000000000";
def count: type=="number" and .>=0 and .==floor and .<=10000;
def strings: type=="array" and all(.[];type=="string");
def codes: strings and length<=10000 and .==(sort|unique) and all(.[];length>0 and length<=64);
def decimal: type=="string" and length<=64 and test("^-?(0|[1-9][0-9]*)(\\.[0-9]+)?$");
def utc: sub("\\+00:00$";"Z")|if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
def stamp: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|\\+00:00)$");
def instant: utc|sub("Z$";"")|split(".")|.[0]+"."+((.[1] // "")+"000000")[0:6]+"Z";
def optional_stamp: .==null or stamp;
def time_evidence:
  type=="object" and (if .status=="trusted" then (.at|stamp) and (.evidence|type)=="string"
    elif .status=="unverified" then (.at|stamp) and (.reason|type)=="string"
    elif .status=="missing" then (.reason|type)=="string" else false end);
def day: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$");
def close: .+"T07:00:00Z";
def yes: if .==null then "未知" elif . then "是" else "否" end;
def value_text: if .==null then "无值" else tostring end;
def status_name: {observed:"已观察",anchor_pending:"等待锚点",pending:"尚未成熟",incomplete:"依据不足",not_applicable:"不适用"}[.] // error("未知指标状态");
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
def metric_name:
  {total_return:"固定份额总回报",total_return_close_mfe:"总回报收盘MFE",total_return_close_mae:"总回报收盘MAE",total_return_close_max_drawdown:"总回报收盘最大回撤",
   analysis_price_return:"独立分析坐标变化",analysis_price_close_mfe:"分析坐标收盘MFE",analysis_price_close_mae:"分析坐标收盘MAE",analysis_price_close_max_drawdown:"分析坐标收盘最大回撤",
   benchmark_return:"同区间指数总回报",excess_return:"总回报减同区间指数",
   total_return_factor:"固定份额总回报累计因子",analysis_price_factor:"独立分析坐标累计因子",
   activity_rate:"冻结池异常活跃率",mean_residual:"冻结池逐日平均残差",liquidity_amount_cny:"冻结池成交额合计（元）",
   activity_hhi:"冻结池成交额HHI",core_amount_share:"冻结核心成交额占完整候选池比例",core_concentration_change:"核心成交额占比相对锚点变化"}[.] // error("未知指标");
def observation_names: ["activity_rate","mean_residual","liquidity_amount_cny","activity_hhi","core_amount_share","core_concentration_change"];
def measure_ok($evaluation;$end;$clock):
  type=="object" and has("value") and has("outcome_available_at") and has("required_evidence_available_at") and has("latest_received_at")
  and (.sample_count|count) and (.denominator|count) and .sample_count<=.denominator
  and (.reasons|strings) and (.time_limitations|strings)
  and (.time_limitations|index("exploratory_not_research_eligible"))!=null
  and (if .status=="observed" then
    (.value|decimal) and .denominator>0 and .sample_count==.denominator and $clock=="ended"
    and (.outcome_available_at|stamp) and (.required_evidence_available_at|stamp) and (.latest_received_at|stamp)
    and ($end|stamp) and (.outcome_available_at|instant)>=($end|instant)
    and (.outcome_available_at|instant)<=($evaluation|instant)
    and (.required_evidence_available_at|instant)<=(.outcome_available_at|instant)
  else .value==null and .outcome_available_at==null and .required_evidence_available_at==null and .latest_received_at==null
    and (.reasons|length)>0
    and .status==(if .denominator==0 then "not_applicable" elif $clock=="ended" then "incomplete" elif $clock=="anchor_pending" then "anchor_pending" else "pending" end)
  end);
def knowledge_ok($floor):
  .status!="observed" or $floor==null or
  ((.required_evidence_available_at|instant)>=($floor|instant) and (.outcome_available_at|instant)>=($floor|instant)
   and (.time_limitations|index("corrected_version_knowledge_boundary"))!=null);
def clock_expected($anchor;$end;$evaluation):
  if $anchor==null then ["calendar_pending","calendar_unknown"]
  elif ($anchor|instant)>($evaluation|instant) then ["anchor_pending","right_censored"]
  elif $end==null then ["calendar_pending","calendar_unknown"]
  elif ($end|instant)>($evaluation|instant) then ["pending","right_censored"] else ["ended","none"] end;
def flag_ok($required;$prerequisites):
  type=="object" and has("value") and has("outcome_available_at") and .required_horizons==$required
  and (.reasons|strings) and (.time_limitations|strings)
  and (.time_limitations|index("exploratory_not_research_eligible"))!=null
  and (if all($prerequisites[];.status=="observed") then
    (.value|type)=="boolean" and (.outcome_available_at|stamp)
    and (.outcome_available_at|instant)==($prerequisites|map(.outcome_available_at|instant)|max)
  else .value==null and .outcome_available_at==null and (.reasons|length)>0 end);
def metric_row($name;$m;$eligible):
  "| \($name|metric_name) | \($m.status|status_name) | \($m.value|value_text|cell) | \($m.sample_count) | \($m.denominator) | \($m.required_evidence_available_at // "无") | \($m.outcome_available_at // "无") | \($m.latest_received_at // "无") | \($eligible.temporal_eligible|yes) / 否 | \(($m.reasons+$m.time_limitations+($eligible.reasons // []))|unique|join("；")|cell) |";
def metric_header:
  "| 指标 | 状态 | 十进制值 | 样本数 | 分母 | 必需证据可用时间 | 结果可用时间 | 实际接收时间上界 | 时间资格/研究资格 | 原因与限制 |",
  "| --- | --- | --- | ---: | ---: | --- | --- | --- | --- | --- |";
. as $r | $request[0] as $q | $detail[0] as $detail | $detail.result as $o | $o.plan as $p | $p.candidate as $c | $query[0].as_of as $asof |
(if $p.anchor.session_date==null then [] else [$p.calendar.days|to_entries[]|select(.value==true and .key>=$p.anchor.session_date)|.key]|sort|.[0:11] end) as $dates |
(if $o.version.previous==null then null else $o.version.previous.correction_floor end) as $parent_floor |
([$parent_floor,$o.version.correction_known_at]|map(select(.!=null))|sort_by(instant)|last) as $floor |
if $detail.run!=$r or ($o|type)!="object" or $r.sealed!=true or $r.mode!="exploratory"
 or ($r.id|uuid|not) or ($asof|stamp|not) or ($r.content_hash|digest|not)
 or any([$r.plan_hash,$r.episode_id,$r.build_fingerprint,$r.rule_hash,$r.input_hash,$r.frozen_input_hash,$r.prepared_hash][];digest|not)
 or $r.content_hash!=$r.prepared_hash or $r.content_hash!=$o.content_hash or $r.input_hash!=$o.input_hash
 or $r.plan_hash!=$p.content_hash or $r.rule_hash!=$o.rule_hash or $r.rule_hash!=$p.rule_hash
 or $r.rule_version!="m3-outcome-v1" or $r.rule_version!=$o.rule_version
 or $r.episode_id!=$q.episode_id or $c.episode_id!=$r.episode_id or $c.episode_run_id!=$q.episode_run_id
 or $c.mode!=$r.mode or $c.provenance!=$r.provenance or ($r.provenance!="source" and $r.provenance!="synthetic")
 or ($c.trigger_at|utc)!=$q.trigger_as_of or ($r.source_as_of|utc)!=$q.evaluation_as_of
 or ($o.evaluation_as_of|utc)!=$asof or ($r.evaluation_as_of|utc)!=$asof or ($r.visible_from|utc)!=$asof or ($o.version.visible_from|utc)!=$asof
 or $r.windows!=4 or ($o.returns.windows|length)!=4 or ($windows|length)!=4
 or ($o.returns.windows|map(.clock.horizon))!=[1,3,5,10] or ($windows|map(.window.clock.horizon))!=[1,3,5,10]
 or $r.previous_run_id!=$q.previous.run_id or $r.previous_run_id!=$o.version.previous.run_id
 or $r.revision_kind!=($q.previous.kind // "initial") or $r.revision_kind!=$o.version.kind
 or $o.version.reason!=$q.revision_reason or ($o.version.reason|type)!="string"
 or ($o.version|has("previous")|not) or ($o.version|has("correction_known_at")|not)
 or ($o.version.correction_known_at|optional_stamp|not) or ($r|has("correction_floor")|not)
 or $r.correction_floor!=$floor
 or ($r.revision_kind=="initial" and ($o.version.previous!=null or $o.version.correction_known_at!=null))
 or ($r.revision_kind!="initial" and
   (($o.version.previous.run_id|uuid|not) or $o.version.previous.run_id==$r.id or ($o.version.previous.result_hash|digest|not)
    or $o.version.previous.plan_hash!=$p.content_hash or ($o.version.previous.evaluation_as_of|stamp|not)
    or ($o.version.previous.visible_from|instant)!=($o.version.previous.evaluation_as_of|instant)
    or ($o.version.previous.visible_from|instant)>=($asof|instant)
    or ($o.version.previous|has("correction_floor")|not) or ($parent_floor|optional_stamp|not)
    or ($parent_floor!=null and ($parent_floor|instant)>($o.version.previous.visible_from|instant))))
 or (if $r.revision_kind=="correction" then
     $o.version.correction_known_at==null or ($o.version.correction_known_at|instant)<=($o.version.previous.visible_from|instant)
     or ($asof|instant)!=([$q.evaluation_as_of,$o.version.correction_known_at]|map(instant)|max)
   else $o.version.correction_known_at!=null or ($asof|instant)!=($q.evaluation_as_of|instant) end)
 or ($c.securities|codes|not) or ($p.weights|type)!="array" or ($p.weights|map(.security_id))!=$c.securities
 or $p.total_weight_units!=($c.securities|length) or any($p.weights[];.units!=1 or (.core_at_trigger|type)!="boolean")
 or ($p.calendar|type)!="object" or ($p.calendar.days|type)!="object"
 or any($p.calendar.days|to_entries[];(.key|day|not) or (.value|type)!="boolean")
 or $p.calendar!=$q.calendar or ($c.session_date|day|not) or $p.calendar.days[$c.session_date]!=true
 or ($p.available_closes|type)!="array" or ($p.available_closes|length)>12
 or any($p.available_closes[]; (.session_date|day|not) or (.source_hash|digest|not)
    or (.complete_prices|type)!="boolean" or (.times.ingested_at|stamp|not)
    or (.times.version_published_at|time_evidence|not) or (.times.version_first_seen_at|time_evidence|not))
 or any([$c.snapshot_id,$c.snapshot_hash,$c.report_hash,$c.policy_hash,$c.analysis_policy_hash][];digest|not)
 or any([$c.report_id,$c.input_manifest_id][];uuid|not)
 or ($c|has("core")|not) or ($c|has("state_hash")|not) or ($c.state_hash!=null and ($c.state_hash|digest|not))
 or ($c.benchmark|type)!="object" or (if $c.benchmark.kind=="unavailable" then
    ($c.benchmark.reason|type)!="string" or ($c.benchmark.reason|length)==0
    elif $c.benchmark.kind=="total_return_index" then ($c.benchmark.instrument_id|type)!="string"
      or ($c.benchmark.policy_version|type)!="string" or ($c.benchmark.contract_hash|digest|not) else true end)
 or $c.core.member_run_id!=$q.core_member_run_id
 or ($c.core!=null and (($c.core.member_run_id|uuid|not) or ($c.core.source_hash|digest|not) or ($c.core.as_of|stamp|not)
    or ($c.core.as_of|instant)>($c.trigger_at|instant) or ($c.core.securities|codes|not)
    or any($c.core.securities[];. as $code|($c.securities|index($code))==null)))
 or any($p.weights[]; . as $weight | .core_at_trigger!=((($c.core.securities // [])|index($weight.security_id))!=null))
 or ($p.anchor|type)!="object" or (["available_close","future_close","calendar_pending"]|index($p.anchor.selection))==null
 or any(["session_date","planned_close_at","available_at","received_at","source_hash","delay_seconds"][];. as $key|($p.anchor|has($key)|not))
 or ($p.anchor.time_limitations|strings|not) or ($p.anchor.available_at|optional_stamp|not) or ($p.anchor.received_at|optional_stamp|not)
 or (if $p.anchor.session_date==null then $p.anchor.selection!="calendar_pending" or $p.anchor.planned_close_at!=null
   else ($p.anchor.session_date|day|not) or $p.calendar.days[$p.anchor.session_date]!=true
     or ($p.anchor.planned_close_at|utc)!=($p.anchor.session_date|close) end)
 or (if $p.anchor.selection=="available_close" then ($p.anchor.available_at|stamp|not) or ($p.anchor.received_at|stamp|not)
    or ($p.anchor.source_hash|digest|not) or ($p.anchor.available_at|instant)>($c.trigger_at|instant)
   else $p.anchor.available_at!=null or $p.anchor.received_at!=null or $p.anchor.source_hash!=null end)
 or ($p.windows|type)!="array" or ($p.windows|map(.horizon))!=[1,3,5,10]
 or any($p.windows[]; . as $w | .end_date!=($dates[$w.horizon] // null)
    or .window_end!=(if .end_date==null then null else (.end_date|close) end))
 or ($o.limitations|strings|not) or ($o.limitations|index("exploratory_not_research_eligible"))==null
then error("未来结果导出身份、冻结计划、父版本或更正时间不符") else . end |
if any(range(0;4); . as $i | $windows[$i] as $read | $read.window as $w |
    $read.result_hash!=$r.content_hash or $read.plan_hash!=$r.plan_hash or ($read.query_as_of|utc)!=$asof
    or $w!=$o.returns.windows[$i] or ($w.clock.evaluation_as_of|utc)!=$asof
    or $w.clock.planned_anchor_at!=$p.anchor.planned_close_at or $w.clock.window_end!=$p.windows[$i].window_end
    or ($w.clock.reasons|strings|not)
    or [$w.clock.status,$w.clock.censoring]!=clock_expected($p.anchor.planned_close_at;$w.clock.window_end;$asof)
    or ($read.eligibility|type)!="object" or ($read.eligibility|keys)!=(metric_names|sort)
    or any($w|metrics[]; . as $m | $read.eligibility[$m.key] as $e |
      (.value|measure_ok($asof;$w.clock.window_end;$w.clock.status)|not) or (.value|knowledge_ok($floor)|not)
      or .value.denominator!=(if .key=="benchmark_return" then 1 else $p.total_weight_units end)
      or ($e|type)!="object" or ($e.temporal_eligible|type)!="boolean" or $e.research_eligible!=false
      or ($e.reasons|strings|not) or ($e.reasons|index("exploratory_not_research_eligible"))==null
      or $e.temporal_eligible!=(.value.status=="observed" and (.value.outcome_available_at|instant)<=($asof|instant))))
 or ($o.returns.frames|type)!="array" or ($o.observations|type)!="array" or ($o.contexts|type)!="array"
 or ($o.returns.frames|map(.session_date))!=$dates or ($o.observations|map(.session_date))!=$dates or ($o.contexts|map(.session_date))!=$dates
 or any($o.returns.frames[]; . as $f | (.session_date|close) as $end |
   (if ($end|instant)<=($asof|instant) then "ended" else "pending" end) as $clock |
   any([.total_return_factor,.analysis_price_factor][];
     (measure_ok($asof;$end;$clock)|not) or (knowledge_ok($floor)|not) or .denominator!=$p.total_weight_units))
 or any($o.observations[]; . as $frame | (.session_date|close) as $end |
   (if ($end|instant)<=($asof|instant) then "ended" else "pending" end) as $clock |
   .fixed_denominator!=$p.total_weight_units or any([.active_count,.missing_count,.continuously_active_count][];count|not)
   or any(["core_member_run_id","core_source_hash","core_denominator"][];. as $key|($frame|has($key)|not))
   or .active_count+.missing_count>.fixed_denominator or .continuously_active_count>.active_count or (.continuity_known|type)!="boolean"
   or .core_member_run_id!=$c.core.member_run_id or .core_source_hash!=$c.core.source_hash
   or .core_denominator!=(if $c.core==null then null else ($c.core.securities|length) end)
   or any(observation_names[];. as $key | $frame[$key] |
     (measure_ok($asof;$end;$clock)|not) or (knowledge_ok($floor)|not)
     or .denominator!=(if ($key=="core_amount_share" or $key=="core_concentration_change") then
        if $c.core==null then 1 elif ($c.core.securities|length)==0 then 0 else $p.total_weight_units end else $p.total_weight_units end)))
 or ($o.labels.basis!="analysis_price_not_total_return") or $o.labels.validation_status!="unvalidated_research_parameters"
 or ($o.labels.one_day_wonder|flag_ok([1,3];[$o.returns.windows[0].analysis_price.endpoint_return,$o.returns.windows[1].analysis_price.endpoint_return])|not)
 or ($o.labels.startup_failed|flag_ok([3];[$o.returns.windows[1].analysis_price.endpoint_return])|not)
then error("未来结果窗口缺页、指标资格/日期/分母不符或标签前置证据不完整") else . end |
if any($o.contexts[]; . as $f |
   any(["dynamic_source","discovered_count","confirmed_count","discovered_outside_candidate_count","confirmed_outside_candidate_count","future_state","state_pool_matches_candidate"][];. as $k|($f|has($k)|not))
   or (.reasons|strings|not)
   or (if .dynamic_source==null then .discovered_count!=null or .confirmed_count!=null or .discovered_outside_candidate_count!=null or .confirmed_outside_candidate_count!=null
      else .dynamic_source as $d |
       ($d.episode_run_id|uuid|not) or ($d.episode_run_hash|digest|not) or $d.episode_id!=$c.episode_id
       or $d.session_date!=.session_date or ($d.as_of|stamp|not) or ($d.as_of|instant)>($asof|instant)
       or ($d.as_of|utc|.[0:10])!=.session_date or ($d.as_of|instant)<=(.session_date+"T06:59:59.999999Z"|instant)
       or ($d.discovery_complete|type)!="boolean" or ($d.confirmation_complete|type)!="boolean"
       or ($d.discovered|codes|not) or ($d.confirmed|codes|not)
       or ($d|has("member_run_id")|not) or ($d|has("member_source_hash")|not)
       or (if $d.member_run_id==null then $d.member_source_hash!=null or $d.confirmation_complete or ($d.confirmed|length)>0
         else ($d.member_run_id|uuid|not) or ($d.member_source_hash|digest|not) end)
       or .discovered_count!=(if $d.discovery_complete then ($d.discovered|length) else null end)
       or .confirmed_count!=(if $d.confirmation_complete then ($d.confirmed|length) else null end)
       or .discovered_outside_candidate_count!=(if $d.discovery_complete then ([$d.discovered[]|. as $code|select(($c.securities|index($code))==null)]|length) else null end)
       or .confirmed_outside_candidate_count!=(if $d.confirmation_complete then ([$d.confirmed[]|. as $code|select(($c.securities|index($code))==null)]|length) else null end)
      end)
   or (if .future_state==null then .state_pool_matches_candidate!=null else .future_state as $s |
      ($s.state_run_id|uuid|not) or ($s.pool_hash|digest|not) or ($s.pool|codes|not)
      or $s.snapshot.frame.session_date!=.session_date or ($s.snapshot.frame.as_of|stamp|not)
      or ($s.snapshot.frame.as_of|instant)>($asof|instant)
      or ($s.snapshot.frame.as_of|instant)<(.session_date|close|instant)
      or ($s.snapshot.frame.as_of|utc|.[0:10])!=.session_date
      or $s.snapshot.episode_id!=$c.episode_id or $s.snapshot.mode!=$c.mode or $s.snapshot.provenance!=$c.provenance
      or $s.snapshot.policy_hash!=$c.policy_hash or any([$s.snapshot.rule_hash,$s.snapshot.source_hash,$s.snapshot.content_hash][];digest|not)
      or ($s.snapshot.frame.diffusion.frozen_denominator!=($s.pool|length))
      or (.state_pool_matches_candidate|type)!="boolean" or .state_pool_matches_candidate!=($s.pool==$c.securities)
      or (["unobserved","anomaly","emerging","expanding","crowded","diverging","recovering","consolidating","declining","inactive"]|index($s.snapshot.state))==null
      or (["provisional","supported","insufficient_data"]|index($s.snapshot.state_status))==null
      or ($s.snapshot.changed_at|stamp|not) or ($s.snapshot.changed_at|instant)>($s.snapshot.frame.as_of|instant)
      or ($s.snapshot|has("previous_hash")|not) or ($s.snapshot.previous_hash!=null and ($s.snapshot.previous_hash|digest|not))
      or ($s.snapshot.reasons|strings|not) or ($s.snapshot.evidence|type)!="array" end))
then error("未来结果动态发现、确认或独立状态池上下文不完整") else . end |
"# 盘后题材未来结果报告", "",
"片段：\($r.episode_id)。运行：\($r.id)。模式：exploratory；来源资格：\($r.provenance)。",
"请求来源截止：\($q.evaluation_as_of)。服务端评估与版本可见时间：\($asof)。版本类型：\($r.revision_kind)。研究资格：false。", "",
"observed仅表示探索模式下可以计算。未核验收盘公开锚点与真实接收时间分别保留；阈值未经样本外验证，不表示预测概率、产业因果或可成交收益。synthetic只表示合成工程验证。", "",
"## 冻结计划与锚点", "",
"候选形成：\($c.trigger_at)。来源片段运行：\($c.episode_run_id)。快照：\($c.snapshot_id)；快照hash：\($c.snapshot_hash)。",
"候选日报：\($c.report_id)；日报hash：\($c.report_hash)。冻结完整证券数：\($p.total_weight_units)。",
"锚点选择：\($p.anchor.selection)；交易日：\($p.anchor.session_date // "日历未知")；计划收盘：\($p.anchor.planned_close_at // "未知")；可用时间：\($p.anchor.available_at // "尚不可用")；实际接收：\($p.anchor.received_at // "尚无证据")；延迟秒数：\($p.anchor.delay_seconds // "未知")。",
"锚点时间限制：\($p.anchor.time_limitations|join("；")|cell)。",
"冻结核心：\(if $c.core==null then "来源未选择，资格未知" else "\($c.core.securities|length) 个；成员运行：\($c.core.member_run_id)；来源hash：\($c.core.source_hash)；原时点：\($c.core.as_of)" end)。",
"基准：\($c.benchmark|tojson|cell)。当时状态hash：\($c.state_hash // "未选择")。", "",
"| 冻结证券 | 初始权重单位 | 触发时属于核心 |", "| --- | ---: | --- |",
($p.weights[]|"| \(.security_id|cell) | \(.units) | \(.core_at_trigger|yes) |"),
(if ($p.weights|length)==0 then "无映射候选保留；股票指标不适用，不替换为零收益。" else "上述集合与初始份额冻结；未来发现和确认不会重配组合或更换核心。" end), "",
"## 四个交易日窗口", "",
"数值按服务端十进制字符串原样列出，不转换为浮点；比例0.01表示1%。总回报、独立分析坐标、同区间基准和逐日残差分别保留。", "",
($windows[]|. as $read|
 "### H\(.window.clock.horizon)", "",
 "窗口终点：\(.window.clock.window_end // "日历不足")；时钟状态：\(.window.clock.status)；删失：\(.window.clock.censoring)；原因：\(.window.clock.reasons|join("；")|cell)。", "",
 metric_header,
 (.window|metrics[]|metric_row(.key;.value;$read.eligibility[.key])), ""),
"## 操作性标签", "",
"标签口径：analysis_price_not_total_return；阈值资格：unvalidated_research_parameters。未知不作为负样本，未成熟不作为失败。",
"| 标签 | 值 | 所需窗口 | 可用时间 | 时间限制/原因 |", "| --- | --- | --- | --- | --- |",
(["one_day_wonder","startup_failed"][] as $name | $o.labels[$name] |
 "| \(if $name=="one_day_wonder" then "一日游：H1≥0.02且H3≤0" else "启动失败：H3≤−0.02" end) | \(.value|yes) | \(.required_horizons|map(tostring)|join("/")) | \(.outcome_available_at // "未知") | \((.time_limitations+.reasons)|unique|join("；")|cell) |"), "",
"## 连续逐日结果", "",
($o.observations|to_entries[]|.key as $i|.value as $f|
 "### \($f.session_date)", "",
 "冻结分母：\($f.fixed_denominator)；异常活跃：\($f.active_count)；缺失：\($f.missing_count)；自锚点持续活跃：\($f.continuously_active_count)；持续性已知：\($f.continuity_known|yes)。",
 "冻结核心成员数：\($f.core_denominator // "未知")；核心成交额占比使用完整冻结候选池成交额为分母。", "",
 metric_header,
 (["total_return_factor","analysis_price_factor"][] as $key | $o.returns.frames[$i][$key] as $m |
   metric_row($key;$m;{temporal_eligible:($m.status=="observed"),research_eligible:false,reasons:[]})),
 (observation_names[] as $key | $f[$key] as $m | metric_row($key;$m;{temporal_eligible:($m.status=="observed"),research_eligible:false,reasons:[]})), "",
 ($o.contexts[$i] |
  "动态发现：\(.discovered_count // "未知")；动态确认：\(.confirmed_count // "未知")；候选池外发现/确认：\(.discovered_outside_candidate_count // "未知") / \(.confirmed_outside_candidate_count // "未知")。",
  "未来状态池与候选池相同：\(.state_pool_matches_candidate|yes)。未来状态：\(.future_state.snapshot.state // "未提供")；状态资格：\(.future_state.snapshot.state_status // "未知")。"),
 "动态与状态证据完整保留如下；不同池的状态不能冒充当前组合修复。", "",
 "~~~json", ($o.contexts[$i]|tojson), "~~~", ""),
"## 版本、限制与完整性", "",
"前驱运行：\($r.previous_run_id // "无")；本次更正已知时间：\($o.version.correction_known_at // "无")；累计更正下限：\($r.correction_floor // "无")。",
"版本原因：\($o.version.reason|cell)。限制：\($o.limitations|join("；")|cell)。",
"规则：\($r.rule_version)；规则hash：\($r.rule_hash)。计划hash：\($r.plan_hash)。",
"政策hash：\($c.policy_hash)；分析政策hash：\($c.analysis_policy_hash)；构建指纹：\($r.build_fingerprint)。",
"领域输入hash：\($r.input_hash)；冻结输入hash：\($r.frozen_input_hash)；结果hash：\($r.content_hash)。",
"request.json保留来源截止和固定请求；query.json记录实际显式读取时点；result.json保存运行摘要；detail.json保存完整计划、结果、逐日观察、上下文、标签与限制；windows.jsonl保存全部四个分页窗口及逐指标资格。",
"导出器校验完整性、身份、时点、日期顺序、分母和资格；canonical业务hash由服务端Rust核验，jq不重算业务hash。重复导出比较全部产物，冲突时保留旧报告。"
