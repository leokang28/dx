# 盘后历史区间回放

区间回放消费已封存的 M2 关联证据及其 M1 日报，逐日生成完整片段、状态和未来结果版本。它不重新采集来源，也不把规则状态或日线价格变化称为已验证预测。每个区间最多 63 个连续交易日，全部候选均保留；超过规则容量时明确失败，不抽取成功样本。

当前生产仍为 M2/schema22。本说明对应新增的 schema27 功能；迁移及运行先在专用副本验收。实际完成状态与检查日志见[区间验收记录](validation/m3-history.md)。

## 1. 准备冻结请求

`dx history-rules` 不需要数据库，返回区间规则和依赖的片段、状态、结果规则及构建指纹。区间固定使用 `m3-state-v2`，其 4 日 Inactive 边界与片段缺席容忍一致；原 `m3-state-v1` 继续可读，不改写旧结果。

请求的 `sources` 按交易日递增，每项指定已封存 `evidence_run_id`、当日 `as_of` 及可用的 `member_run_ids`。`calendar` 使用来源封存的实际日历，不补造未来交易日。`prior_member_run_ids` 只填写首日前已可见的成员结果；没有时保留空数组，后续状态如实记录缺先验池。`previous_episode_run_id` 可空，非空时必须符合前驱规则。普通调用可省略四组规则与 retry 字段，服务端使用注册默认值；规范化输出会完整展开。

```sh
dx history-rules
dx history-request --file history-input.json > history-request.json
dx history --file history-request.json
dx history --file history-request.json --run
```

`history-request` 会验证并读取来源，输出完整请求；`history` 持久登记并冻结实际来源、完整候选数量与当时事件关系选择。同一 `intent_key` 和原构建重试返回同一任务，不重新选择后来关系。业务输入或执行构建变化必须使用新意图；未完成任务应保留原二进制接续，不能改写任务指纹来接管。源产物的原构建指纹与数值环境保留，不替换为当前构建；新版本仍可按明确ID读取旧封存结果。

`--run` 在一个进程内连续处理该父任务及其专属子任务。正常依赖等待释放执行槽并不消耗失败尝试，总期限不重置。停止、取消或失败时命令先输出已提交进度，再以非零状态退出；未完成不能读作全区间成功。通用 `m1-worker --once` 仍只执行一次领取，不表示完成整个历史区间。

## 2. 进度、恢复与取消

```sh
dx history-status --id PARENT_UUID
dx history-cancel --id PARENT_UUID
dx history --file history-request.json --run
```

日 checkpoint 只在完整当日封存后推进。微步骤、当前阶段、等待子任务及最后错误用于解释进行中的工作；超过 1024 个微步骤不影响固定日 checkpoint。父子任务已经登记或封存后进程中断，可按原请求接续，不重复计算已封存结果。取消只影响该区间独占的未完成子任务，旧来源和已封存日不删除。正常退出仍遵循既有 worker 释放及下次领取语义；普通退出接管可能增加失败尝试计数，与专属 waiting 唤醒不同。

HTTP 对应 `POST /history/jobs`、`GET /history/jobs/{id}`、`POST /history/jobs/{id}/cancel`。状态包含 completed_days/total_days、micro_steps、current_phase/current_day、waiting_child_id、registered_work/completed_work、last_error；仅成功时有 run_id。日期序号从 0 开始，完成时 current_day 等于 total_days。

## 3. 固定前缀读取

`HistoryViewRequest` JSON 包含 `parent_id`、显式 `as_of` 及 `through_day`。`through_day` 为 0—62 的末日序号；为 null 时仅首次选择当前已完成前缀。尚无完整日时返回 not_ready。查询时点必须不早于选中末日。

```sh
dx history-view --file view-request.json > view.json
```

返回的 `context` 绑定父任务、末日、查询时钟、模式、冻结输入、四组规则及完整前缀 hash。分页和逐日读取必须原样携带它。`partial=true` 表示只读取了请求区间的一部分，即使父任务后来已成功仍如此；旧前缀 hash 不受后续日完成影响。

```sh
dx history-page --file page-request.json
dx history-day --file context.json --day 0
```

分页请求包含 `context`、`collection`（days/states/outcomes）、`day_index`、`limit` 和 `after`。days 的 day_index 为 null，limit 为 1—63；states/outcomes 指定已选中日，limit 为 1—128。after 直接使用返回的 next_cursor；它是 JSON 字符串，绑定查询上下文、集合、日、页大小和位置，不能跨请求拼接。末页 next_cursor 为 null，不等于省略后续数据。

HTTP 使用 `GET /history/runs/{id}?as_of=...&through_day=...` 选择前缀；只读分页为 `POST /history/runs/{id}/pages`，body 是完整分页请求；逐日为 `POST /history/runs/{id}/days/{day}`，body 是 context。路径与 body 必须一致。登记 body 上限 8 MiB，分页及日上下文 body 上限 8192 字节。

逐日 detail 包含完整冻结来源、片段计划及全部子引用。状态页核对已封存状态与末日快照；结果页返回每个触发的封存版本及 H1/3/5/10 四窗口、十项目标的时点与研究资格。晚查询不自动把旧 pending 版本变成熟结果；必须读取区间当时实际生成的完成版本。研究资格不足继续为 false。

## 4. 中文报告

```sh
DX_API_URL=http://127.0.0.1:8080 \
  bash scripts/history-report.sh view-request.json history-report
```

客户端只读已封存前缀，冻结实际查询 context，完整导出各日 detail、状态及结果页。不需要重新执行任务。摘要明确整体或部分、每日候选与子结果数量、未知及能力限制；完整引用和窗口资格保存在 JSON/JSONL 中。同目录重复导出必须逐字节一致；缺页、资格字段缺失、上下文混用或预算超限时拒绝发布，旧完整报告保留。查看更晚前缀应使用新目录。

数据能力与工程成功分别判定：没有历史先验成员、完整公司行动、真实指数或足够未来日历时保留对应未知/不完整结果。raw OHLC 不变，来源复权坐标分析变化不等同可执行总回报。盘后日线范围不要求分钟、逐笔或盘口能力。
