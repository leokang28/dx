# M2 成员验证操作

成员验证使用已经封存的候选日报与关联运行，不需要行情/新闻源库凭证。正式部署和验收状态见[持续实施记录](validation/full-plan-progress.md)；本文件描述新增命令合同。

先导出规则，再从明确的来源 ID 生成请求文件。`theme_id`取关联报告中的来源 ID；冻结日报是发现时点，评估日报应覆盖其后20个交易日。新闻/业务核心资格可先评价；窗口未结束时，响应检验显示等待。不要为得到通过结果反复调整冻结日或参数。

已通过Docker运行本机服务时，使用同一发布版本生成请求，保证数值环境一致：

```bash
docker compose --env-file .local/compose.env exec -T m1-worker dx member-rules > member-rules.json
docker compose --env-file .local/compose.env exec -T m1-worker dx member-request \
  --intent-key member-evaluation-001 \
  --evidence-run-id EVIDENCE_RUN_UUID --theme-id THEME_HASH \
  --freeze-report-id FREEZE_REPORT_UUID \
  --evaluation-report-id EVALUATION_REPORT_UUID > member-request.json
bash scripts/member-report.sh member-request.json .local/reports/member-evaluation-001
```

生成请求时会校验固定来源并填入评估日报的原始时间、模式和输入清单；不会读取最新行情替换旧特征。相同意图和请求复用原任务；修改请求需新的意图名。开发环境也可使用配置了`DATABASE_URL`的同版本二进制执行`dx members member-request.json --run`，省略`--run`则只排队。不要把连接串或源库凭证粘贴到聊天/报告；debug构建的数值环境与正式release不同，不能混用已有正式报告。

已有相同来源的历史成员运行时，可在生成请求时增加`--previous-member-run-id UUID`。其评估时间必须严格早于本次冻结时间，且来源身份相同。它提供先验正式池；本次新确认不能加入当前正式池。

查询任务用`m1-status JOB_UUID`，取消用`m1-cancel JOB_UUID`。读取封存结果必须使用请求文件中的**评估上下文**：

```bash
docker compose --env-file .local/compose.env exec -T m1-worker dx member-result RUN_UUID \
  --as-of EVALUATION_AS_OF --mode exploratory \
  --input-manifest-id EVALUATION_INPUT_MANIFEST_UUID
```

`members --run`只执行一次任务尝试，失败、取消或尚未完成均返回非零退出码。未封存结果不能作为正式结果读取。`core`表示独立事实资格，`responsive`表示后续窗口通过注册响应检验，`candidate`表示尚无有效确认；这些状态不是买卖建议、因果结论或收益概率。没有正式参考池时，即使bootstrap检验通过，当期正式相对强度仍为unknown。

生成可读报告使用同一个请求文件。脚本通过本机API排队，由已有worker执行，随后按原上下文导出全部成员和冻结池；已有任务可重复查看，不会重复生成业务结果。

```bash
bash scripts/member-report.sh member-request.json .local/reports/member-evaluation-001
```

默认自动读取Docker映射端口，也可设置`DX_API_URL=http://127.0.0.1:18080`。输出`summary.md`解释当前资格、等待/缺失及参考池，`members.csv`方便按代码检索，`securities.jsonl`和`pool.jsonl`保留全部证据。目录绑定请求，不同请求使用新目录。若窗口未成熟，应在原冻结日后的第20个交易日取得新的评估日报，以新意图生成新请求；不要覆盖原结果。

HTTP完整合同见[成员API](m2-members-api.md)。这些入口须部署包含0022迁移的成员版本；当前实际发布证据以持续实施记录为准。
