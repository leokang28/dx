def cell: tostring | gsub("[\r\n|]";" ") | gsub("<";"&lt;") | gsub(">";"&gt;");
def conclusion: {unknown:"证据不足，暂不能给出受支持的解释",single_candidate:"所选来源中有一个受支持候选，仍未证明因果",multiple_candidates:"有多个受支持候选，保留并列解释",unresolved_overlap:"受支持来源高度重叠，目前无法区分其作用"}[.] // error("未知解释状态");
def reason: {no_links_or_selected_member_evidence:"所选来源没有该股票的关联或成员证据",only_hints_or_discovery_without_independent_support:"只有提示或发现线索，缺少独立确认",membership_not_assessed_for_some_sources:"部分来源未选定成员验证，不能据此判断无响应",overlapping_supported_sources_cannot_be_separated:"多个受支持来源的同伴高度重叠",conflicting_source_statements:"有相互矛盾的有效来源表述",security_not_in_report_observed_scope:"该股票不在所选日报观测范围",market_anomaly_without_selected_theme_evidence:"有行情异动，但所选来源没有解释证据",independent_news_without_confirmed_response:"新闻事实有独立资格，但交易响应尚未确认"}[.] // .;
def channel: {source_fact:"业务原始事实",confirmed_fact:"独立新闻事实",identified_mention:"明确提及，待独立确认",discovery_statistic:"发现统计，待后续确认",confirmed_response:"后续窗口响应确认",not_assessed:"未选成员验证",not_confirmed:"响应未确认",conflicted:"存在反证，正分被抑制",unsupported:"证据不足",not_applicable:"该通道无证据"}[.] // .;
def role: {core:"独立事实资格",responsive:"共同响应确认",candidate:"待确认",not_assessed:"未选验证",not_in_selected_run:"不在该验证范围"}[.] // .;
. as $r |
if (.explanations|length)!=.counts.themes or ([.explanations[].evidence|length]|add // 0)!=.counts.evidence_links
 or ([.explanations[]|select(.supported_candidate)]|length)!=.counts.supported or (.overlaps|length)!=.counts.overlaps
 or (.explanations|length)>64 or (.explanations|map(.theme_id)|unique|length)!=(.explanations|length)
 or (.overlaps|length)!=((.explanations|length)*((.explanations|length)-1)/2)
 or any(.explanations[]; .score!=(.business.score+.news.score+.trading.score) or .score>6 or (.supported_candidate!=([.business.score,.news.score,.trading.score]|any(.==2))))
then error("解释响应不完整或计数/分数冲突") else . end |
"# 单股多来源解释：\(.request.security_id)","",
"截止：\(.request.context.as_of)；模式：\(.request.context.mode)。仅覆盖明确选择的\(.evidence_sources|length)个关联运行及\(.member_sources|length)个成员运行，不代表全市场来源已穷尽。","",
"## 当前判断","",
(.status|conclusion),"",
(.reasons[]|"- \(.|reason)"),"",
"先看证据是否独立、何时生效，再看交易响应和重叠。分数是0—6的证据层级总和，不是上涨概率；不能据此决定买入、仓位或预期收益。即使只剩一个候选，因果仍未识别。","",
"## 当日行情背景","",
"来源：\(.market.source_status)；量额状态：\(.market.activity_status)；成交额（元）：\(.market.amount_cny // "缺失")；历史中位数倍数：\(.market.amount_ratio // "不可用")；是否量额异常：\(if .market.activity_anomaly==null then "未知" elif .market.activity_anomaly then "是" else "否" end)。",
"收益状态：\(.market.return_status)；来源复权坐标变化：\(.market.adjusted_change // "不可用")；市场残差状态：\(.market.residual_status)；z：\(.market.residual_z // "不可用")。变化值0.01表示1%；原始十进制字符串保持不变。行情背景不为解释自行加分。","",
"## 全部来源与并列","",
"每个通道最多2分，同一篇新闻重复提及不累加；任一通道达到2分才是受支持候选。相同总分并列。新闻标题是文章描述，不自动成为行业名称。","",
"| 排名 | 来源描述 | 业务 | 新闻 | 交易 | 总分 | 受支持 | 成员资格 |",
"| ---: | --- | ---: | ---: | ---: | ---: | --- | --- |",
(.explanations[]|"| \(.rank) | \(.label|cell) | \(.business.score) | \(.news.score) | \(.trading.score) | \(.score) | \(if .supported_candidate then "是" else "否" end) | \((.member.membership // .member_status)|role|cell) |"),"",
(.explanations[]|
 "### \(.rank). \(.label|cell)","",
 "业务：\(.business.status|channel)；新闻：\(.news.status|channel)；交易：\(.trading.status|channel)。",
 "确认生效：\(.member.valid_from // "无确认")；正式相对强度：\(.member.strength.relative_change // .member.strength.status // "未评估")。unknown不能当成0。",
 (if .member.response.observation.reference_kind=="bootstrap" then "响应依据为冻结时尚未确认的bootstrap同伴，仅说明共同响应，不证明产业关系。" else empty end),
 "证据共\(.evidence|length)条，其中收盘后\([.evidence[]|select(.timing=="after_session_close")]|length)条、失效或不可用\([.evidence[]|select(.active_at_evaluation==false)]|length)条。收盘后新闻不计入此前日线解释分；反证和不确定提及仍在JSON中保留。",
 "来源ID：`\(.theme_id)`；关联运行：`\(.evidence_run_id)`；成员运行：`\(.member_run_id // "未选择")`。",""),
"## 来源重叠","",
"按原发现名单剔除本股票后计算，共同同伴至少3只且交并比至少1/2记为高度重叠。样本不足与低重叠分开；这不是因子相关检验。全部配对保存在result.json。","",
(.overlaps[]|select(.status=="high_overlap")|
 . as $p | ($r.explanations[]|select(.theme_id==$p.left_theme_id)|.rank) as $left |
 ($r.explanations[]|select(.theme_id==$p.right_theme_id)|.rank) as $right |
 "- 排名\($left) / \($right)：共同\(.shared_peers)只，并集\(.union_peers)只，高度重叠。"),"",
"产业业务来源状态：\(.evidence_sources|map(.business_status)|unique|join(", "))。未提供业务来源不能解释成企业没有相关业务。当前仅market_only控制，无行业/风格控制和匹配对照；不输出因果归因、注意力分配或预测。","",
"## 追溯","",
"日报：`\(.request.report_id)`；规则：`\(.request.rule_version)`；规则hash：`\(.rule_hash)`。",
"输入hash：`\(.input_hash)`；结果hash：`\(.content_hash)`；构建：`\(.build_fingerprint)`。",
"request.json冻结查询范围；result.json包含每条证据的类型引用、公开/采集/有效时间、成员确认、完整重叠与原始精确值。explanations.csv用于逐来源核查。"
