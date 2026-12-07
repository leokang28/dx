# M3 未来结果使用说明

未来结果按触发时的完整候选冻结证券、整数权重、核心证据、来源政策和明确日历，输出1/3/5/10交易日窗口。初版、补齐和更正均为不可变版本；读取必须指定运行ID及`as_of`。实现与验收进度见[记录](validation/m3-outcomes.md)。当前生产仍为M2/schema22，以下命令须用于已升级到schema25的环境。

## 请求与执行

请求只选择已封存来源，不接受客户端价格、公司行动或更正知识时间。`episode_run_id`和`episode_id`选定触发快照，`trigger_as_of`与该运行一致。`sources`按时点递增选择最多12份盘后日报，可附相同时点的片段、成员和状态运行；`core_member_run_id`只能选择触发时已经可用的成员证据。省略触发日报时服务器会补入对应的封存来源。

`calendar`使用真实已核验来源的`CalendarSnapshot`完整对象，不能把自然日或未知节假日补为交易日。`evaluation_as_of`是来源截止时点，不能早于触发。初版`previous=null`；补齐或更正指定`previous={"run_id":"前驱UUID","kind":"completion或correction"}`，并保存非空`revision_reason`。补齐不得改写前版已存在的事实，更正采用服务器实际冻结时间作为知识下限。后续补齐继续继承该下限。

```sh
cargo run --locked -- outcome-rules
cargo run --locked -- outcome-request outcome-input.json > outcome-frozen-request.json
cargo run --locked -- outcomes outcome-frozen-request.json --run
cargo run --locked -- outcome-result 运行UUID --as-of 2026-11-17T08:00:00Z
cargo run --locked -- outcome-page outcome-page.json
bash scripts/outcome-report.sh outcome-frozen-request.json .local/reports/outcome-example
```

分页请求为`{"run_id":"运行UUID","as_of":"版本可见时点","limit":2,"after":null}`；下一页原样带回`next_cursor`，不能改变运行、时点或页大小。`outcome-request`验证来源并输出含默认规则的请求，不创建任务。创建任务时才冻结完整输入；后续同一意图始终使用第一次成功冻结的内容。新意图不能为已发布计划产生第二条初版，也不能给已发布前驱产生两条后继；取消或失败的未发布尝试可用新意图重建。

## HTTP与导出

本机API提供`GET /outcomes/rules`、`POST /outcomes/jobs`、`GET /outcomes/jobs/{id}`及`POST /outcomes/jobs/{id}/cancel`。成功任务返回实际`evaluation_as_of`，报告客户端以此为显式读取时间；更正运行的时间可能晚于请求中的历史来源截止，二者分别保存。

`GET /outcomes/runs/{id}?as_of=...`返回版本摘要；`/detail`返回`{run,result}`，含计划、全部连续观察、上下文和操作标签；`/windows`接受`as_of`、`limit=1..4`和可选`after`，返回四窗口分页及逐指标时间、研究资格。缺少或非法参数为400，其他任务种类/不存在为404，未封存或读取早于版本可见时间为409。游标绑定冲突拒绝，较晚查询不会让旧版本中的pending自动成熟。

报告脚本通过`DX_API_URL`选择本机服务，未设置时沿用本地Docker Compose地址。导出完整结果和窗口证据，并在校验数量、顺序、上下文、资格字段后发布中文摘要。输出目录绑定请求；重复执行逐文件比较，发现缺页、内容变化或失败时保留原摘要。取消/失败任务须检查错误，不能更改原请求冒充重试。

## 结果口径

`observed`表示该指标在该版本可计算，`pending`表示未到窗口终点，`anchor_pending`表示尚无合法锚点，`incomplete`表示缺少必需证据，`not_applicable`保留无映射/零分母。合法零值仍为十进制字符串`"0"`，缺失不转零或负样本。每个指标分别保存覆盖数、原分母、可用时间、真实接收时间及原因。

总回报按固定初始份额和有证据的股份、现金变动计算，端点与完整共同收盘路径分别判定。来源当前缺真实指数和完整公司行动覆盖，因此相应指标保持不完整。原价乘当日因子的`analysis_price`是独立分析坐标收益，不是总回报或可成交收益。MFE/MAE/最大回撤仅基于共同收盘路径，不推断日内高低点。

动态发现/确认、未来状态及其独立池单列，不回填触发候选、核心或权重。操作标签保留连续结果和未验证阈值；任一必要条件未知时标签仍未知。`temporal_eligible`只表明成熟且该版本可见，当前`research_eligible`均为false；exploratory未核验收盘锚点和实际接收时间均可追溯，不能据此声称样本外预测有效。
