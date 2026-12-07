# 单股多来源解释（M2-05）

固定选择一个封存日报、1—4个关联运行及可选的0—16个成员运行，查询股票的业务/新闻/交易证据。只读本地封存产物，无需来源凭证，不启动任务、不重算日报。实现依据：[详细设计](../openspec/changes/explain-multiple-themes/design.md)、[逐项任务](../openspec/changes/explain-multiple-themes/tasks.md)。

2026-11-19已完成11项验收并部署，见[验证记录](validation/m2-explanations.md)。可直接查看正式样本：[响应候选603893.SH](../.local/reports/2026-11-17-explanations/603893.SH/summary.md)、[unknown 000001.SZ](../.local/reports/2026-11-17-explanations/000001.SZ/summary.md)、[22来源仍为unknown的000402.SZ](../.local/reports/2026-11-17-explanations/000402.SZ/summary.md)。

## 使用已有真实样本

在项目根目录执行。以下选择2026-11-17评估日报、当日关联和10月20日冻结来源，加入已完成的20日成员检验：

```bash
mkdir -p .local/explanation-requests
docker compose --env-file .local/compose.env exec -T app dx explanation-request \
  --report-id 410f48c8-2112-4f51-a2a1-bec034d9034a \
  --security-id 603893.SH \
  --evidence-run-ids 0a126ffd-a499-4ee6-8cd7-591588c1b768,d9bc9a6e-c0b0-4973-9288-fe11f1efd049 \
  --member-run-ids db010933-fefe-41af-a99e-1583d544c768 \
  > .local/explanation-requests/603893.SH.json
bash scripts/explanation-report.sh .local/explanation-requests/603893.SH.json \
  .local/reports/2026-11-17-explanations/603893.SH
```

阅读`summary.md`，全部来源见`explanations.csv`，证据和时间见`result.json`。换股票时修改`--security-id`并使用新输出目录。重复执行同一请求得到相同内容指纹；构建或规则改变时使用新目录保留旧版本。

请求生成器读取原日报的时间和输入版本，不使用当前时间。报告脚本消费生成器输出的UTC时间；API接受有效RFC3339时区表示。仅有日线与名称提示时，结果可能为unknown，这表示证据不足。未选定某来源的成员检验显示未评估，不能理解为该来源已经检验失败。

## 如何判断内容

1. 先看来源范围、公开/确认时间、反证及缺失。文章描述只是文章描述，未命名交易群体仍是候选。
2. 分开看三通道。业务原事实2分；明确新闻提及1分、独立新闻资格2分；发现统计1分、后续窗口响应确认2分。重复提及不累加，同通道有效反证抑制正分。收盘后新闻不解释此前日线。
3. 有2分通道才是受支持候选。无此证据为unknown；一个为single_candidate；多个为multiple_candidates；受支持来源高度重叠时为unresolved_overlap。并列不选赢家。
4. 核查正式相对强度是否可用。bootstrap共同响应不提供正式强度，也不证明产业关系。背景价格和成交额不增加解释分。

总分是证据层级，不是概率、收益预测或买入/仓位信号。来源重叠按剔除本股票后的发现名单计算；交并比分子/分母保留为整数，不冒充因子相关。当前没有行业/风格与匹配对照，所有结果均为`causal_status=unidentified`。

## API与CLI合同

- `GET /explanations/rules`：注册规则、规则hash、构建指纹。
- `POST /explanations/query`：下列JSON，最大32 KiB；成功200返回完整单股结果，不分页。
- `dx explanation-rules`：无需数据库。
- `dx explanation-request --report-id ... --security-id ... --evidence-run-ids ID,ID [--member-run-ids ID,ID]`：生成并验证请求。
- `dx explain 请求.json`：只读本地数据库，输出完整JSON；错误非零退出。

```json
{
  "report_id": "410f48c8-2112-4f51-a2a1-bec034d9034a",
  "context": {
    "as_of": "2026-11-17T08:00:00Z",
    "mode": "exploratory",
    "input_manifest_id": "361e5ba8-6b5c-45eb-b65a-b2080252a2db"
  },
  "security_id": "603893.SH",
  "evidence_run_ids": ["0a126ffd-a499-4ee6-8cd7-591588c1b768", "d9bc9a6e-c0b0-4973-9288-fe11f1efd049"],
  "member_run_ids": ["db010933-fefe-41af-a99e-1583d544c768"],
  "rule_version": "m2-explanation-v1"
}
```

同一股票参与解释的同一来源不能同时选不同关联版本；成员必须对应同一评估日报/上下文且每来源最多一个成员版本。来源ID顺序不影响hash。缺省成员列表为空、缺省规则为m2-explanation-v1；其他未知字段拒绝。

响应含`request/status/causal_status/reasons/counts/market/explanations/overlaps/evidence_sources/member_sources`及报告、输入、规则、构建和结果指纹。每条解释保留三个通道、成员原结果、原关联引用和公开/采集/有效时间；金额与变化值使用原十进制字符串。`counts`用于导出完整性检查。无关联是成功的unknown，数据库失败不会伪装为空成功。

错误沿用`{"error":{"code":"...","retryable":false,"field":"..."}}`，HTTP带`x-request-id`。400非法输入；404运行不存在；409未封存/上下文或行指纹冲突；422模式能力/容量不足；503存储或超时。请求内应用预算20秒、投影SQL5秒、HTTP外层25秒。最多64个来源、4096条本股票关联、100000条去重发现关系、128 MiB输入和4 MiB输出；超界明确拒绝。

schema保持22，没有新增表或后台队列。源库当前值即使发生变化，也不会替换已封存解释输入。不同日报需先按既有[关联说明](m2-usage.md)和[成员说明](m2-members-usage.md)生成相应版本；不得借旧成员结果回填早期报告。
