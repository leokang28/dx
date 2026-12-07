def cell: tostring | gsub("[\r\n|]"; " ") | gsub("<"; "&lt;") | gsub(">"; "&gt;");
def role: {core:"独立事实资格",responsive:"共同响应确认",candidate:"尚待确认"}[.] // error("未知成员状态");
def reason: {formal_reference_pool_insufficient:"正式参考池不足",leave_one_out_peers_insufficient:"剔除自身后同伴不足3只",own_return_unavailable:"自身当日变化缺失",frozen_peer_return_unavailable:"固定同伴数据缺失",waiting_window:"等待完整20交易日窗口",no_active_confirmation:"没有有效确认",insufficient_peers:"同伴不足",no_eligible_candidates:"没有可完成检验的候选",reference_insufficient:"同伴不足",incomplete:"数据不完整",constant_series:"序列恒定无法检验",no_complete_nonconstant_response_tests:"没有完整且可计算相关的检验",target_residuals_missing:"目标日期残差缺失",response_not_passed:"未通过固定响应阈值",frozen_leave_one_out_reference_insufficient:"固定同伴剔除自身后不足",full_window_and_all_fixed_peers_required:"缺少完整窗口或固定同伴数据",nonconstant_own_and_reference_series_required:"自身或同伴序列恒定",contradictory_source_statements:"存在相互矛盾的事实表述",prior_member_not_in_current_discovery:"前序独有成员，未参加本次新检验"}[.] // .;
. as $r | .summary.counts as $c | .frozen_context as $f |
if ($securities|length)!=($c.discovery+$c.prior_only) or ($pool|length)!=($securities|length)
 or ($securities|map(.member.security_id)|unique|length)!=($securities|length)
 or ($pool|map(.security.security_id)|unique|length)!=($pool|length)
 or ($securities|map(.member.security_id)|sort)!=($pool|map(.security.security_id)|sort)
 or ([$securities[].member|select(.membership=="core")]|length)!=$c.core
 or ([$securities[].member|select(.membership=="responsive")]|length)!=$c.responsive
 or ([$securities[].member|select(.membership=="candidate")]|length)!=$c.candidate
then error("成员导出不完整、计数不符或存在重复") else . end |
"# 成员验证报告", "",
"冻结日：\($f.window.freeze_date)；评估日：\($f.window.evaluation_date)。模式：exploratory。", "",
"## 当前能判断什么", "",
"发现池 \($c.discovery) 只，另有前序独有成员 \($c.prior_only) 只。独立事实资格 core：\($c.core)；共同响应确认 responsive：\($c.responsive)；尚待确认 candidate：\($c.candidate)。",
"独立事实资格说明公司有符合口径的事先业务/新闻事实；共同响应确认说明后续固定窗口通过注册检验。candidate只表示当前证据未完成确认，不能据此判定没有关联。两条资格分别记录，core优先展示不会隐藏响应检验。", "",
(if $f.window.status=="waiting_window" then "后续窗口尚未成熟：已结束 \($f.window.ended_sessions)/20 个交易日。等待原冻结日后完整20日，再用相应评估日报运行；不能把本次候选当作已验证成员。"
 elif $f.window.status=="incomplete" then "目标窗口已到评价阶段，但固定输入不完整。查看逐股票缺失日期；不能换成更晚的滚动20日补成通过。"
 else "目标20交易日窗口已对齐。仍须查看逐股票是否有全部同伴/日期、999轮是否完成和检验是否通过。" end), "",
"## 先核查参考池", "",
"正式参考：\(($f.formal_references|map(.security_id)|join(", ")) // "")（\($f.formal_references|length)只）。",
"响应参考类型：\($f.response_kind)；成员：\($f.response_references|map(.security_id)|join(", "))。",
(if $f.response_kind=="bootstrap" then "本次响应使用发现时点冻结的bootstrap同伴。这些成员当时尚未确认；正式相对强度仍可能为unknown。本次新确认只能进入后续时点的正式池。" else "响应参考来自较早时点的有效确认，按冻结日成交额选择，评价期间不按涨跌重选。" end),
"每只股票都剔除自身，至少保留3只同伴且不得丢弃缺失同伴后重算分母。", "",
"## 按股票核查", "",
"以下按代码展示前30只，完整结果见members.csv。变化差为小数：0.01表示比固定同伴高1个百分点；保留原十进制字符串。unknown不能按0解释。", "",
"| 股票 | 当前资格 | 新/旧确认生效时间 | 响应结论 | 正式相对变化差 | 固定分母 | 原因 |",
"| --- | --- | --- | --- | --- | ---: | --- |",
($securities | sort_by(.member.security_id) | .[:30][] | .member |
 "| \(.security_id|cell) | \(.membership|role) | \((.valid_from // "无确认")|cell) | \((if .response==null then "前序独有，未参加新检验" elif .response.passed then "通过" elif .response.observation.status=="qualified" then (if $r.summary.null.status=="complete" then "未通过阈值" else "统计对照未完成" end) else .response.observation.status|reason end)|cell) | \((.strength.relative_change // .strength.status)|cell) | \(.strength.denominator) | \((.reasons + .strength.reasons + (.response.observation.reasons // []))|unique|map(reason)|join("；")|cell) |"), "",
"逐证券securities.jsonl保留独立事实的link引用、冲突、相关系数、尾部、缺失日期及同伴名单；pool.jsonl保留发现引用、旧确认和冻结排名。事实冲突 \($c.fact_conflicts) 只；本次响应通过 \($c.response_passed) 只。",
"查看一只股票时，先看资格与确认时间，再查事实冲突或缺失；只有正式强度可用时才比较相对变化。正差只表示当日相对固定同伴更强，不给出领涨角色或买入信号。", "",
"## 响应检验证据", "",
"状态：\($r.summary.null.status)；原因：\(($r.summary.null.reason // "无")|reason)。已完成 \($r.summary.null.completed)/\($r.summary.null.requested) 轮；候选家族 \($r.summary.null.candidate_count) 只，可评价 \($r.summary.null.eligible_count) 只。",
"注册规则：\($r.rule_version)，20交易日、5日块、999轮、正相关≥0.6且最大统计量尾部≤0.05。种子：\($r.summary.null.seed)。尾部是对照统计，不是上涨概率。",
"目标日期：\($f.window.dates|join(", "))。最大值hash：\($r.summary.null.maxima_hash)。",
"共同因子控制仅market_only，缺少行业/风格控制；即使通过，也不能证明产业因果或预测有效性。", "",
"## 追溯", "",
"关联运行：\($r.evidence_run_id)；来源身份：\($r.theme_id)。冻结日报：\($r.freeze_report_id)；评估日报：\($r.evaluation_report_id)。",
"用pool.discovery_link_ids回查原关联的/themes/runs/{id}/links，携带result.json中frozen_context.evidence_context；原来源不随本次确认改写。recorded_at是真实追加时刻，valid_from是确认的生效时点，两者不能混用。",
"运行：\($r.run_id)；内容hash：\($r.content_hash)。全部输入和诊断见request.json、result.json。"
