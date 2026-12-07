# Presentation only: frozen statuses own selection; rounding never feeds the engine.
def rounded: (tonumber * 100 | round) / 100 | tostring;
def percent: if . == null then "不可算" else (tonumber * 100 | rounded) + "%" end;
def cell: tostring | gsub("[\r\n|]"; " ") | gsub("<"; "&lt;") | gsub(">"; "&gt;");
def direction:
  if .return_status != "qualified" or .adjusted_change == null then "不可算"
  elif (.adjusted_change | tonumber) > 0 then "上涨"
  elif (.adjusted_change | tonumber) < 0 then "下跌" else "持平" end;
def bucket:
  if .activity_status == "anomaly" and .residual_status == "anomaly" then
    if (.z | tonumber) > 0 then "放量且相对偏强" else "放量且相对偏弱" end
  elif .activity_status == "anomaly" then "仅成交额异常"
  elif .residual_status == "anomaly" then "仅价格残差异常"
  else "未触发候选（含不可计算）" end;
def preview($rows; $label):
  "### \($label)", "",
  "| 代码 | 当日价格变化 | 成交额（亿元） | 成交额倍数 | 残差 z |",
  "| --- | ---: | ---: | ---: | ---: |",
  ($rows | sort_by(.security_id) | .[:10][] |
    "| \(.security_id | cell) | \(.adjusted_change | percent) | \(if .amount == null then "不可算" else (.amount | tonumber / 100000000 | rounded) end) | \(if .amount_ratio == null then "不可算" else (.amount_ratio | rounded) end) | \(if .z == null then "不可算" else (.z | rounded) end) |"),
  (if ($rows | length) == 0 then "此类为 0。" else empty end), "";

. as $report | .summary as $summary | $rules[0].rules as $rule |
if ($securities | length) != $summary.counts.securities or ($news | length) != $summary.counts.news_candidates
   or ($groups | length) != $summary.counts.groups
then error("摘要输入数量与冻结报告不符") else . end |
if any($groups[]; .status != "unvalidated_candidate" and .status != "passed_registered_null")
then error("未知群体统计状态") else . end |
[$securities[] | select(.return_status == "qualified") | .adjusted_change | tonumber] | sort as $returns |
($returns | length) as $n |
($returns | map(select(. > 0)) | length) as $up |
($returns | map(select(. < 0)) | length) as $down |
($returns | map(select(. == 0)) | length) as $flat |
[$securities[] | select(bucket == "放量且相对偏强")] as $strong |
[$securities[] | select(bucket == "放量且相对偏弱")] as $weak |
[$news[] | select(.market.response_status == "anomaly_observed")] as $cooccurring |
($report.session_date + "T07:00:00Z" | fromdateiso8601) as $close |
[$cooccurring[] | select((.candidate.anchor.published_at | sub("\\.[0-9]+Z$"; "Z") | fromdateiso8601) >= $close)] as $after_close |
"# \($report.session_date) 盘后观察报告", "",
"报告：\($report.id)；状态：\($summary.overall_status)。用于描述当日表现、筛选复核对象；主线、核心角色和后续持续性尚无结论。", "",
"## 先看当日整体表现", "",
"- 报告范围 \($securities | length) 只；价格变化可计算 \($n) 只，另 \(($securities | length) - $n) 只不进入涨跌统计。",
"- 上涨 \($up) 只，下跌 \($down) 只，持平 \($flat) 只；下跌占可计算样本 \(if $n == 0 then null else $down / $n end | percent)。",
"- 个股价格变化的横截面中位数：\(if $n == 0 then null else ($returns[(($n - 1) / 2 | floor)] + $returns[($n / 2 | floor)]) / 2 end | percent)。",
"",
(if $n == 0 then "当日方向不可判断：没有可计算样本。"
 elif $down > ($n / 2) then "当日多数可计算股票下跌。下面的偏强候选应放在这一背景中查看。"
 elif $up > ($n / 2) then "当日多数可计算股票上涨。下面的偏强候选应放在这一背景中查看。"
 else "当日可计算样本中，上涨、下跌均未超过半数。" end),
"这是个股等权计数和中位数，价格变化采用来源复权坐标；不能替代指数、资金净流入、市场阶段或次日方向。", "",
"## 再把异常按方向分开", "",
"放量沿用已冻结规则：当日成交额 / 此前 \($rule.amount_lookback) 个交易日成交额中位数，阈值 \($rule.amount_ratio_cutoff) 倍。残差异常阈值 |z| = \($rule.residual_z_cutoff)。",
"相对偏强/偏弱指 z 的正负；它衡量相对自身历史残差分布的异常程度，基准只控制市场因子。z 为正也可能当日下跌，故必须同时读价格变化。", "",
"| 类别 | 数量 | 当日上涨 | 当日下跌 | 持平 | 价格不可算 |",
"| --- | ---: | ---: | ---: | ---: | ---: |",
(["放量且相对偏强", "放量且相对偏弱", "仅成交额异常", "仅价格残差异常", "未触发候选（含不可计算）"][] as $label |
  [$securities[] | select(bucket == $label)] as $rows |
  "| \($label) | \($rows | length) | \($rows | map(select(direction == "上涨")) | length) | \($rows | map(select(direction == "下跌")) | length) | \($rows | map(select(direction == "持平")) | length) | \($rows | map(select(direction == "不可算")) | length) |"), "",
"偏强类用于核查异常表现的来源，偏弱类用于核查下跌背景；成交额倍数只表示活跃程度，不代表买入意愿。未触发也可能是数据不足。",
"以下各预览最多 10 只，按代码排序，方便定位原始记录；不是推荐排名，完整候选均保留在 anomalies.csv。表内数字为约两位小数展示，原始精度见 CSV/JSON。", "",
preview($strong; "放量且相对偏强预览"), preview($weak; "放量且相对偏弱预览"),
"## 新闻能支持什么判断", "",
"- \($summary.counts.source_news_articles) 篇文章形成 \($news | length) 个候选，其中 \($summary.counts.unclassified) 个未分类、\($summary.counts.unmapped) 个未映射到股票；同一文章可能有多个候选。",
"- \($cooccurring | length) 个候选与关联股票的同日报告异常共现，其中 \($cooccurring | map(select(.candidate.content.kind == null)) | length) 个未分类；这是候选数，不是独立利好数。",
"- 上述共现候选有 \($after_close | length) 个锚点发表于当日上海 15:00 或之后，不能据此解释此前的价格变化。更早发布也不能仅凭日线确定先后和因果。",
"",
"阅读顺序：核实原文发生了什么 → 核实公司映射 → 对照发布时间与价格变化方向。当前名称命中仅为提示；收评、涨停分析等行情复述不能直接充当独立驱动证据。", "",
($after_close | sort_by(.candidate.anchor.published_at) | .[:3][] |
  "- 收盘后共现示例：\(.candidate.anchor.title_excerpt | cell)（上海时间 \(.candidate.anchor.published_at | sub("\\.[0-9]+Z$"; "Z") | fromdateiso8601 + 28800 | strftime("%Y-%m-%d %H:%M:%S"))，并未确认为驱动原因）。"), "",
"## 哪些判断仍然没有答案", "",
(if ($summary.graph_status.reasons | index("graph_capacity_exceeded")) != null then
  "- 共同异动群体：不可用。\($summary.counts.graph_candidates) 个候选超过本次规则容量 \($rule.graph_candidate_cap)，群体数 0 不表示当天没有题材。"
 elif $summary.graph_status.status != "complete" then
  "- 共同异动群体：结果受限；已有 \($summary.counts.groups) 个群体，不能据此认定已覆盖当日题材，具体原因见下方原始状态。"
 else "- 共同异动群体：本次规则识别 \($summary.counts.groups) 个；即使为 0，也仅表示未识别到符合本规则的群体。" end),
(if ($groups | length) > 0 then
  "- 群体统计状态：\($groups | map(select(.status == "passed_registered_null")) | length) 个通过注册统计对照，\($groups | map(select(.status == "unvalidated_candidate")) | length) 个尚未通过；最大群体 \($groups | map(.members | length) | max) 只股票。连通群体可能包含多种共同影响，不能直接视为一个产业题材；统计对照通过也不等于成员已独立验证。"
 else empty end),
"- 主线、题材成员及核心角色需要后续关联验证；持续、分歧、修复需要跨日跟踪；胜率和交易增益需要独立样本外检验。当前报告没有提供这些结论。",
"- 数据缺失/拒绝会限制个股计算；历史名称、日线公开时间、行业/风格控制等研究限制仍保留。", "",
"## 原始状态与追溯", "",
($summary | to_entries[] | select(.value | type == "object" and has("status")) |
  "- \(.key)：\(.value.status)；\(.value.reasons | join(", "))"), "",
"全体证券见 stocks.csv，全部候选见 anomalies.csv，新闻证据见 news.jsonl，群体见 groups.jsonl。报告身份和规则以 report.json、market-rules.json 为准。"
