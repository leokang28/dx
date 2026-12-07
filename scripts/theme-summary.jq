def cell: tostring | gsub("[\r\n|]"; " ") | gsub("<"; "&lt;") | gsub(">"; "&gt;");
def quality:
  {business_source_fact:"业务来源事实",explicit_security_code:"明确证券代码",verified_historical_name:"核验过的历史名称",current_name_hint:"当前名称提示",unvalidated_group:"未通过统计对照",passed_registered_null:"通过注册统计对照"}[.] // error("未知证据质量");
def direction: {supports:"原文支持该表述",refutes:"否认或取消的反证",uncertain:"主体/实现情况未确定"}[.] // error("未知支持方向");
. as $result | .summary.counts as $counts |
if ($observations|length) != ($counts.news_observations+$counts.group_observations+$counts.business_links)
   or ($links|length) != ($counts.news_links+$counts.trading_links+$counts.business_links)
   or ($observations|map(.observation.id)|unique|length) != ($observations|length)
   or ($links|map(.link.id)|unique|length) != ($links|length)
then error("关联导出不完整或存在重复") else . end |
INDEX($observations[];.observation.id) as $sources |
if any($links[]; $sources[.link.observation_id] == null or .link.observation_id != .source.observation.id or .link.theme_id != .source.observation.theme_id)
then error("关联缺少匹配的来源观察") else . end |
INDEX($links[];.link.observation_id) as $linked |
($links | map(select(.link.evidence.link_kind=="news_link"))
 | group_by(.link.evidence.security_id,.link.evidence.evidence.candidate_ordinal)
 | map({rows:.,preview:(sort_by((if .link.evidence.quality=="explicit_security_code" then 0 else 1 end),.link.id)|.[0])})
 | sort_by((if .preview.link.evidence.quality=="explicit_security_code" then 0 else 1 end),.preview.link.evidence.security_id,.preview.link.evidence.evidence.candidate_ordinal)) as $news_groups |
"# 股票关联证据", "",
"原日报：\($result.report_id)；关联运行：\($result.run_id)。截止：\($result.context.as_of)。模式：exploratory。", "",
"## 先区分关联的含义", "",
"| 类型 | 条数 | 可以核查什么 |",
"| --- | ---: | --- |",
"| 新闻关联 | \($counts.news_links) | 文章提到了哪家公司，原文支持、否认还是尚未明确 |",
"| 交易关联 | \($counts.trading_links) | 哪些股票出现在同一发现群体，以及原群体的统计状态 |",
"| 业务关联 | \($counts.business_links) | 在声明时点有效的封存业务事实 |", "",
(if $result.summary.business.status == "unavailable" then
  "当前没有提供合格业务数据集，业务关联不可用；0 条不能解释为这些股票没有相关业务。"
 elif $result.summary.business.status == "partial" then
  "业务来源存在选择冲突，结果受限；请核查 result.json 的业务诊断。"
 else "业务关系来源已处理；只说明声明范围内的时点事实，不证明当日价格驱动。" end), "",
"## 怎样核查一只股票", "",
"1. 在 links.csv 或 links.jsonl 按 security_id 查找，区分新闻、交易、业务三类关联。",
"2. 新闻先看匹配质量：明确代码与当前名称提示分开；再看原文方向，否认和取消属于反证，计划或主体不明不能按已兑现理解。",
"3. 对照 known_at、observed_at 和日报的价格方向。新闻发布时间晚于收盘时，不能用它解释收盘前走势；日线共现本身也不能证明因果。",
"4. 用 evidence 引用复核来源：新闻的 report_id/candidate_ordinal/anchor_evidence_id 指向原候选与文章，群体引用 group_id，业务引用 dataset_id/revision_id。", "",
"这些步骤帮助排查关联依据。独立成员验证需另外运行scripts/member-report.sh，操作见docs/m2-members-usage.md；本关联报告不包含成员确认、核心角色、后续持续性或买卖/概率结论。", "",
"## 新闻关联预览", "",
"\($counts.news_links) 条新闻证据对应 \($news_groups|length) 个股票—新闻候选组合。预览合并同一股票/候选的证据，最多20行，优先展示明确代码，其后按代码与候选序号排列；不代表重要性排名。完整记录见 links.jsonl。",
"当前名称提示可能命中同名普通词，需回到原文核对公司身份；明确代码也只证明出现该代码，不证明公司是标题所述事项的主体。", "",
"| 股票 | 匹配质量 | 原文方向 | 标题线索 | 候选序号 | 证据条数 |",
"| --- | --- | --- | --- | ---: | ---: |",
($news_groups | .[:20][] | .rows as $rows | .preview |
 "| \(.link.evidence.security_id|cell) | \($rows|map(.link.evidence.quality|quality)|unique|join(" / ")) | \($rows|map(.link.evidence.support|direction)|unique|join(" / ")) | \(.source.observation.content.observation.description|cell) | \(.link.evidence.evidence.candidate_ordinal) | \($rows|length) |"), "",
"处理了 \($counts.news_observations) 个新闻观察；\($counts.unmapped_news) 个没有股票关联，\($counts.unclassified_news) 个事件未分类，另有 \($counts.ambiguous_news_entities) 个歧义实体。这些计数可重叠。",
($observations | map(select(.observation.content.kind=="news" and $linked[.observation.id]==null)) | .[:3][] |
 "- 未关联示例：\(.observation.content.observation.description|cell)；候选序号 \(.observation.content.observation.candidate_ordinal)。"), "",
"## 交易群体", "",
"计算状态：\($result.summary.market.status)；图状态：\($result.summary.market.graph_status)；统计对照：\($result.summary.market.null_status)。",
"共有 \($counts.group_observations) 个群体观察，其中 \($counts.passed_statistical_groups) 个通过原注册统计对照；所有成员仍未进行独立验证。未命名群体保持未命名。", "",
($observations | map(select(.observation.content.kind=="group")) | .[:10][] |
 "- 群体 \(.observation.content.observation.origin.group_id)：\((.observation.content.observation.name // "未命名")|cell)；\(.observation.content.observation.statistical_status)。"), "",
"## 追溯文件", "",
"- links.csv：按股票查三类关联、方向、质量和引用。",
"- links.jsonl：完整关联及来源观察；observations.jsonl：包含没有股票关联的新闻和群体观察。",
"- result.json：固定运行摘要、规则与内容hash；source-report.json：所依据的原日报。",
"- 新闻原文章可通过 /candidate/reports/{report_id}/news/{candidate_ordinal}/evidence 读取引用，必须携带相同历史上下文。", "",
"结果hash：\($result.content_hash)。本地 recorded_at 表示追加时间，公开及实际观察边界仍以证据自身字段为准。"
