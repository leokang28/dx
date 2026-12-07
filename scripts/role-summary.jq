def kinds: ["first_response","historical_lead","elasticity","liquidity","trend","resilience"];
def cell: tostring|gsub("[\r\n|]";" ")|gsub("<";"&lt;")|gsub(">";"&gt;");
def name: {first_response:"首次异常",historical_lead:"历史领先",elasticity:"弹性",liquidity:"流动性",trend:"趋势",resilience:"韧性"}[.];
def state: {candidate:"角色候选",no_candidate:"不满足规则",unknown:"证据不足",not_applicable:"无适用冲击",waiting_window:"等待窗口结束"}[.] // error("未知角色状态");
def reason: {no_prior_independent_core:"冻结时没有先验独立核心资格",formal_leave_one_out_peers_insufficient:"正式留一同伴不足",leave_one_out_peers_insufficient:"留一同伴不足",complete_target_window_required:"完整20日窗口不可用",conditional_samples_insufficient:"条件事件或对照样本不足",earlier_observation_missing:"更早日观测缺失",frozen_peer_observation_missing:"冻结同伴观测缺失",no_registered_negative_shock:"没有满足注册定义的负向冲击",repair_window_not_finished:"修复窗口尚未结束",target_calendar_unavailable:"目标交易日历不完整",no_significant_daily_response:"未观察到达阈值的日线异常",daily_observation_missing:"日线观测缺失",no_positive_residual_anomaly:"没有正向残差异常",current_source_unavailable:"当日行情来源不可用",amount_history_incomplete:"前20日成交额不完整",amount_unavailable:"成交额缺失",zero_amount_or_baseline:"当日成交额或历史中位数为零",low_historical_liquidity:"历史成交额低于注册下限",positive_residual_persistence_not_met:"正向残差持续性不达标",no_positive_conditional_difference:"事件与对照差值不为正",shock_window_unavailable:"冲击窗口不可用",shock_history_missing:"冲击历史观测缺失",prior_core_expired_at_shock:"原核心资格在冲击时已过期",formal_peer_expired_at_shock:"正式同伴在冲击时已过期",shock_or_repair_resilience_not_met:"冲击抵抗或修复条件不满足"}[.] // .;
def membership: {core:"独立事实核心",responsive:"共同响应确认",candidate:"待确认"}[.] // .;
def detail:
 if .kind=="first_response" then "残差z方向：\({positive:"正向",negative:"负向"}[.direction // ""] // "未知")；z：\(.z // "缺失")"
 elif .kind=="historical_lead" then "\(.reference_kind)；事件/对照：\(.event_count)/\(.control_count)"
 elif .kind=="elasticity" then "峰值日：\(.peak_date // "无")；z：\(.peak_z // "缺失")"
 elif .kind=="liquidity" then "当日成交额：\(.current_amount_cny // "缺失")元"
 elif .kind=="trend" then "正日：\(.positive_days)；最长连续：\(.longest_positive_run)"
 else "完成/待结束：\(.events|length)/\(.pending_dates|length)；平均修复差：\(.mean_relative_repair // "缺失")" end;
. as $r |
if (.members|type)!="array" or (.members|length)!=.counts.members or .counts.members>1024
 or (.members|map(.security_id)|unique|length)!=.counts.members
 or .counts.evidence!=(.counts.members*6)
 or any(.members[]; (.evidence|map(.kind)|sort)!=(kinds|sort))
 or any(.members[].evidence[]; .details.kind!=.kind or .rule_version!=$r.request.rule_version
   or (.status=="candidate" and ((.rank|type)!="number" or .rank<1 or (.value|type)!="string"))
   or (.status!="candidate" and .rank!=null))
 or any(kinds[]; . as $k | ($r.counts.statuses[$k] // {}) !=
   ([$r.members[].evidence[]|select(.kind==$k)]|group_by(.status)|map({key:.[0].status,value:length})|from_entries))
then error("角色响应不完整或计数/排名冲突") else . end |
"# 题材角色证据","",
"截至\(.request.context.as_of)，模式\(.request.context.mode)。冻结范围\(.counts.members)只股票、\(.counts.evidence)条角色记录；不代表全市场。","",
"六类角色分别判断，允许并列、多角色或没有合格候选。角色候选不提升成员资格，不产生唯一龙头、综合分数或上涨概率。unknown是证据不足，不能当成0。日线同日首次异常并列，不推断盘中先后。","",
"窗口：\(.source.target_window.freeze_date)冻结，\(.source.target_window.evaluation_date)评估，已结束\(.source.target_window.ended_sessions)个交易日。available_at表示exploratory封存分析边界，不冒充真实接收时刻。","",
(kinds[]|. as $k|
 "## \(.|name)","",
 ({first_response:"按首次绝对残差z≥3的日期升序；负向异常仍标记方向，缺少更早观测就不能确认首次。",historical_lead:"固定不重叠的当日/次日样本，对比正向异常事件与中性对照之后的留一同伴残差。每组至少3个样本，bootstrap同伴仅表示共同响应，不能证明产业关系或因果领先。",elasticity:"完整20日窗口中的正向异常残差峰值降序，不把负向剧烈波动算成正向弹性。",liquidity:"前20个交易日成交额中位数降序，单位人民币元，保留十进制原值。这是日线成交额代理，不代表盘口深度或实际可成交。",trend:"完整20日市场残差和为正且至少12日为正，按残差和降序。残差累计不是可执行总收益。",resilience:"仅对冻结前独立确认、冲击时仍有效的核心成员，使用正式留一同伴的负向冲击与已结束3日修复。个股修复和同伴修复分开，后来强股不倒填为先前核心。"}[$k]),"",
 "| 股票 | 成员资格 | 状态 | 排名 | 指标原值 | 样本量 | 关键证据 | 原因 |",
 "| --- | --- | --- | ---: | --- | ---: | --- | --- |",
 ($r.members[]|. as $m|.evidence[]|select(.kind==$k)|
  "| \($m.security_id|cell) | \($m.membership|membership|cell) | \(.status|state) | \(.rank // "—") | \(.value // "不可用"|cell) | \(.sample_count) | \(.details|detail|cell) | \(.reasons|map(reason)|join("；")|cell) |"),""),
"## 能力和追溯","",
"当前仅market_only控制，未消除行业、风格和共同新闻的混淆，因果仍未识别，未通过独立样本外验证。分钟先后、盘口深度、历史涨停板情绪及成交冲击/成交保证不可用。M3生命周期和M4预测验证不属于本报告。","",
"题材：`\(.source.theme_id)`；原始来源类型：\(.source.origin.kind)。",
"成员运行：`\(.request.member_run_id)`；关联运行：`\(.source.evidence_run_id)`。",
"规则：`\(.request.rule_version)`；规则hash：`\(.rule_hash)`。",
"输入hash：`\(.input_hash)`；结果hash：`\(.content_hash)`；构建：`\(.build_fingerprint)`。","",
"request.json固定查询范围；result.json保存全部行hash、角色时点、方向、条件对照、冲击及个股/同伴修复样本；roles.csv包含所有角色，包括unknown。"
