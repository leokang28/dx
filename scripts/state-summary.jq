def cell: tostring | gsub("[\r\n|]";" ") | gsub("<";"&lt;") | gsub(">";"&gt;") | gsub("`";"&#96;");
def digest: type=="string" and test("^[0-9a-f]{64}$");
def count: type=="number" and .>=0 and .==floor;
def strings: type=="array" and all(.[];type=="string");
def decimal: type=="string" and length<=64 and test("^-?(0|[1-9][0-9]*)(\\.[0-9]+)?$");
def utc: sub("\\+00:00$";"Z") | if contains(".") then sub("0+Z$";"Z")|sub("\\.Z$";"Z") else . end;
def timestamp: type=="string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]{1,6})?(Z|\\+00:00)$");
def instant: utc | sub("Z$";"") | split(".") | .[0]+"."+((.[1] // "")+"000000")[0:6]+"Z";
def states: ["unobserved","anomaly","emerging","expanding","crowded","diverging","recovering","consolidating","declining","inactive"];
def metric_names: ["candidate","independent_evidence","breadth","abnormal_return","absolute_return","activity","concentration","price_extension","breadth_change","activity_change","new_confirmed","shock","core_resilience","price_repair","member_repair","repair_hold"];
def state_name: {unobserved:"尚未观察到候选",anomaly:"异常候选",emerging:"萌芽",expanding:"扩散",crowded:"拥挤",diverging:"分化",recovering:"修复",consolidating:"整理",declining:"衰退",inactive:"不活跃"}[.] // error("未知状态");
def status_name: {provisional:"暂定",supported:"满足注册规则（未校准）",insufficient_data:"数据不足，保留前态"}[.] // error("未知状态资格");
def metric_name: {candidate:"候选是否出现",independent_evidence:"独立证据",breadth:"冻结池异常广度",abnormal_return:"等权残差",absolute_return:"残差绝对值",activity:"成交额相对历史基准",concentration:"成交额HHI",price_extension:"冻结份额价格延伸",breadth_change:"广度变化",activity_change:"活跃度变化",new_confirmed:"动态新增确认数",shock:"负冲击",core_resilience:"核心相对韧性",price_repair:"冻结组合价格修复",member_repair:"冻结全体成员修复",repair_hold:"修复保持交易日数"}[.] // error("未知指标");
def measure_status: {observed:"已观察",unknown:"未知",not_applicable:"不适用",waiting_window:"窗口未完成"}[.] // error("未知指标资格");
def truth_ok: .=="true" or .=="false" or .=="unknown";
def truth_name: {true:"满足",false:"不满足",unknown:"未知"}[.] // error("未知条件结果");
def operator_name: {less:"<",less_equal:"≤",equal:"=",greater_equal:"≥",greater:">"}[.] // error("未知比较符");
def yes: if . then "是" else "否" end;
def measure_ok:
  type=="object" and has("value") and (.sample_count|count) and .sample_count<=210000
  and (.denominator|count) and .denominator<=10000 and (.reasons|strings)
  and (if .status=="observed" then (.value|decimal)
       else (.status=="unknown" or .status=="not_applicable" or .status=="waiting_window") and .value==null end);
def condition_ok:
  type=="object" and (.truth|truth_ok) and (.reasons|strings)
  and (.condition|type)=="object" and (.condition.metric as $m | (metric_names|index($m))!=null)
  and (.condition.operator as $op | (["less","less_equal","equal","greater_equal","greater"]|index($op))!=null)
  and (.condition.threshold|decimal)
  and (.condition.window_sessions|count) and .condition.window_sessions>=1 and .condition.window_sessions<=21
  and (.condition.minimum_samples|count) and .condition.minimum_samples>=1 and .condition.minimum_samples<=10000;
def predicate_ok:
  type=="object" and (.truth|truth_ok) and (.groups|type)=="array" and (.groups|length)>=1 and (.groups|length)<=8
  and all(.groups[];type=="array" and length>=1 and length<=8 and all(.[];condition_ok));
def rule_ok:
  (.state as $s | (states|index($s))!=null) and (.allowed|type)=="boolean"
  and (.priority|count) and .priority<=9 and (.name|type)=="string" and (.name|length)>0
  and (.consecutive_sessions|count) and .consecutive_sessions<=21
  and (.duration_required|count) and .duration_required>=1 and .duration_required<=21
  and (.enter|predicate_ok) and (.exit|predicate_ok);
def diffusion_ok:
  type=="object"
  and all([.frozen_denominator,.active_count,.missing_count,.continuously_active_count,.discovered_count,.confirmed_count,.new_confirmed_count,.confirmed_in_discovery_count][];count and .<=10000)
  and all([.continuity_known,.discovery_complete,.confirmation_complete][];type=="boolean")
  and .active_count+.missing_count<=.frozen_denominator and .continuously_active_count<=.active_count
  and .new_confirmed_count<=.confirmed_count
  and .confirmed_in_discovery_count<=.confirmed_count and .confirmed_in_discovery_count<=.discovered_count;
def frame_ok:
  (.as_of|timestamp) and (.session_date|type)=="string" and .session_date==(.as_of|utc|.[0:10])
  and (.as_of|utc|.[11:13]|tonumber)>=7 and (.as_of|utc|.[11:13]|tonumber)<=15
  and (.metrics|type)=="object" and (.metrics|keys)==(metric_names|sort) and all(.metrics[];measure_ok)
  and (.diffusion|diffusion_ok) and (.portfolio_value|measure_ok)
  and (.activity_distribution|type)=="array" and (.activity_distribution|length)<=.diffusion.frozen_denominator
  and all(.activity_distribution[];decimal)
  and .price_coordinate=="source_raw_close_times_adj_factor_not_total_return"
  and has("shock_date") and has("shock_pre_value") and has("shock_low_value")
  and (.shock_date==null or ((.shock_date|type)=="string" and (.shock_date|test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")) and .shock_date<=.session_date))
  and (.shock_pre_value==null or (.shock_pre_value|decimal)) and (.shock_low_value==null or (.shock_low_value|decimal));
. as $r | $request[0] as $q |
if .sealed!=true or .mode!="exploratory" or (.content_hash|digest|not)
 or .episode_id!=$q.episode_id or ($snapshots|length)!=.snapshots or .snapshots!=($q.sources|length)
 or .snapshots<1 or .snapshots>21
 or ($snapshots|map(.content_hash)|unique|length)!=.snapshots
 or ($snapshots|map(.frame.as_of|instant))!=($q.sources|map(.as_of|instant))
 or ($snapshots|map(.frame.as_of|instant))!=($snapshots|map(.frame.as_of|instant)|sort|unique)
 or ($snapshots|map(.frame.diffusion.frozen_denominator)|unique|length)!=1
 or any($snapshots[];
   .episode_id!=$r.episode_id or .mode!=$r.mode or .provenance!=$r.provenance
   or .rule_hash!=$r.rule_hash or .policy_hash!=$r.policy_hash
   or any([.episode_id,.rule_hash,.policy_hash,.source_hash,.content_hash][];digest|not)
   or (has("previous_hash")|not) or (.previous_hash!=null and (.previous_hash|digest|not))
   or (.changed_at|timestamp|not) or (.changed_at|instant)>(.frame.as_of|instant)
   or (.state as $s | (states|index($s))==null)
   or (.state_status!="provisional" and .state_status!="supported" and .state_status!="insufficient_data")
   or (.reasons|strings|not) or (.frame|frame_ok|not)
   or (.evidence|type)!="array" or (.evidence|length)!=10
   or (.evidence|map(.state)|sort)!=(states|sort)
   or (.evidence|map(.priority)|sort)!=[0,1,2,3,4,5,6,7,8,9]
   or any(.evidence[];rule_ok|not))
 or ($q.previous==null and $snapshots[0].previous_hash!=null)
 or ($q.previous!=null and ($snapshots[0].previous_hash|digest|not))
 or any(range(1;$snapshots|length); . as $i | $snapshots[$i].previous_hash!=$snapshots[$i-1].content_hash)
then error("状态导出不完整：身份、来源时点、顺序、快照链或指标/规则证据不符") else . end |
"# 盘后题材状态报告", "",
"片段：\($r.episode_id)。窗口：\($r.first_as_of) 至 \($r.last_as_of)，共 \($r.snapshots) 个连续交易日观察。模式：exploratory；来源资格：\($r.provenance)。", "",
"状态仅表示注册研究规则下的观察分类。supported表示规则满足，阈值尚未独立样本外校准；不表示产业因果、上涨概率、有效预测或交易建议。synthetic仅为合成工程验证。缺数据、零值与不适用分别保留。", "",
"冻结池及初始份额在本窗口保持不变；动态新增确认不进入冻结广度、价格组合或核心。价格坐标使用来源原价乘adj_factor，不是完整总回报或可执行成交路径。",
"来源限制：\($r.limitations|join("；")|cell)。", "",
"## 逐日状态", "",
"| 交易日 | 原分析时点 | 状态 | 资格 | 状态变更时点 | 原因/不足 |",
"| --- | --- | --- | --- | --- | --- |",
($snapshots[] | "| \(.frame.session_date) | \(.frame.as_of) | \(.state|state_name) | \(.state_status|status_name) | \(.changed_at) | \(.reasons|join("；")|cell) |"), "",
($snapshots | to_entries[] | .key as $day | .value as $s |
 "## \($s.frame.session_date)：完整指标与证据", "",
 "### 冻结池与动态扩散", "",
 ($s.frame.diffusion |
  "冻结分母：\(.frozen_denominator)；本日异常活跃：\(.active_count)；缺失：\(.missing_count)；窗口持续活跃：\(.continuously_active_count)；持续性已知：\(.continuity_known|yes)。",
  "发现覆盖完整：\(.discovery_complete|yes)；确认来源完整：\(.confirmation_complete|yes)；当日发现：\(.discovered_count)；当日确认：\(.confirmed_count)；新增确认：\(.new_confirmed_count)；确认且在发现范围：\(.confirmed_in_discovery_count)。"), "",
 "### 全部指标", "",
 "数值保留服务端十进制字符串；0.01表示比例1%。样本数和分母按各指标合同原样列出，不以有效样本替换冻结分母。", "",
 "| 指标 | 资格 | 数值 | 样本数 | 分母 | 原因/反证 |",
 "| --- | --- | --- | ---: | ---: | --- |",
 ($s.frame.metrics|to_entries[]|
  "| \(.key|metric_name) | \(.value.status|measure_status) | \(.value.value // "无值"|cell) | \(.value.sample_count) | \(.value.denominator) | \(.value.reasons|join("；")|cell) |"),
 ($s.frame.portfolio_value|
  "| 冻结初始份额组合价值 | \(.status|measure_status) | \(.value // "无值"|cell) | \(.sample_count) | \(.denominator) | \(.reasons|join("；")|cell) |"), "",
 "成交额相对基准分布：\($s.frame.activity_distribution|join(", ")|cell)。",
 "冲击日：\($s.frame.shock_date // "无已知冲击")；冲击前组合价值：\($s.frame.shock_pre_value // "无值")；冲击以来共同收盘低点：\($s.frame.shock_low_value // "无值")。", "",
 "### 注册规则的进入与退出证据", "",
 "每个条件组内为AND，组间为OR；未知不当作不满足或零。以下完整列出命中、未满足和未知条件，不据此补写市场结论。", "",
 ($s.evidence | sort_by(.priority)[] | . as $rule |
  "#### \(.state|state_name)：\(.name|cell)", "",
  "优先级：\(.priority)；允许由前态进入：\(.allowed|yes)；连续满足：\(.consecutive_sessions)/\(.duration_required) 个交易日；进入：\(.enter.truth|truth_name)；退出：\(.exit.truth|truth_name)。", "",
  "| 方向 | 组/条件 | 指标 | 比较符 | 阈值 | 窗口/最少样本 | 结果 | 原因/反证 |",
  "| --- | --- | --- | --- | --- | --- | --- | --- |",
  (["enter","exit"][] as $direction | $rule[$direction].groups|to_entries[] | .key as $group |
   .value|to_entries[] | .key as $index | .value |
   "| \(if $direction=="enter" then "进入" else "退出" end) | \($group+1)/\($index+1) | \(.condition.metric|metric_name) | \(.condition.operator|operator_name) | \(.condition.threshold|cell) | \(.condition.window_sessions)/\(.condition.minimum_samples) | \(.truth|truth_name) | \(.reasons|join("；")|cell) |"), ""),
 "### 当日来源追溯", "",
 "来源片段运行：\($q.sources[$day].episode_run_id)；当日成员运行：\($q.sources[$day].member_run_id // "未选择，确认覆盖未知")。",
 "来源hash：\($s.source_hash)。快照hash：\($s.content_hash)。前驱快照hash：\($s.previous_hash // "无")。", ""),
"## 版本与完整性", "",
"运行：\($r.id)。规则：\($r.rule_version)；规则hash：\($r.rule_hash)。",
"政策hash：\($r.policy_hash)。构建指纹：\($r.build_fingerprint)。",
"领域输入hash：\($r.input_hash)。冻结装配输入hash：\($r.frozen_input_hash)。结果hash：\($r.content_hash)。",
"窗口前成员运行：\($q.prior_member_run_id // "无先验验证池")。前驱状态运行：\($q.previous.run_id // "无")；所选前驱快照时点：\($q.previous.snapshot_as_of // "无")。",
"request.json保存规范化来源时点及固定请求；result.json保存封存运行元数据；snapshots.jsonl保存全部分页快照和全部条件证据。",
"导出器核对字段、来源时点、数量、排序及快照引用链；canonical业务hash由服务端Rust核验，jq没有重新计算这些hash。"
