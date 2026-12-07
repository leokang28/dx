# M2 关联证据接口

本变更提供新闻、交易和业务三类关联的可追溯结果。仍为本机服务，沿用 M1 持久 worker，不增加调度服务；关联不代表因果、独立验证成员、核心角色或预测。

## 创建及控制

| 方法和路径 | 输入 | 输出 |
| --- | --- | --- |
| POST `/themes/jobs` | ThemeRunRequest，最多32 KiB | 202 ThemeJobView |
| GET `/themes/jobs/{id}` | 任务UUID | 200 ThemeJobView |
| POST `/themes/jobs/{id}/cancel` | 无请求体 | 200 ThemeJobView，终态不变 |

ThemeRunRequest 必填 `intent_key`（非空、最多128字节）、`report_id`（已封存 M1 报告）、`context`（原报告的 `as_of`、`mode`、`input_manifest_id`）。`mode` 当前只接受 `exploratory`。`business_context` 默认为 null；提供时是 M0 ReadContext，含封存数据集和政策版本，时点/模式必须与报告一致。默认 `rule_version=m2-evidence-v1`；可选 `retry` 沿用 M1 重试合同，默认单元300秒、进展360秒、总时限3600秒。未知字段拒绝。请求中不放凭证。

相同意图和内容返回原任务；同意图改变内容返回409。独立意图的相同冻结输入在相同构建下产生同一结果hash。构建变化后使用新意图，不能用新构建继续旧的未完成任务。业务数据没有提供时，业务摘要为 `unavailable`，仍处理新闻和交易来源。

ThemeJobView 字段为 `job_id`、`state`、`completed_units`、`total_units`、`attempt_count`、`last_error`（可null）、`run_id`（成功时UUID，否则null）、`input_manifest_id`。状态沿用 queued/running/retry_wait/succeeded/failed/cancelled；不返回所有权令牌、generation或连接配置。

## 固定读取和分页

历史GET必须提供原报告的 `as_of`、`mode`、`input_manifest_id`；运行ID固定报告、可选业务数据集和规则。

| 路径，前缀 `/themes/runs/{id}` | 内容 |
| --- | --- |
| 空路径 | ThemeResultView：run_id、report_id、dataset_id（可null）、context、rule_version、rule_hash、content_hash、summary |
| `/observations` | 新闻候选、群体、业务事实的独立观察，包含无映射/未分类新闻；可按theme_id筛选 |
| `/links` | 股票关联，包含完整来源观察；可按security_id、theme_id及二者交集筛选 |

分页 `limit` 默认20，允许1..20；`cursor` 使用上一页 `next_cursor`。返回 `run_id`、`report_id`、`content_hash`、`context`、`items`、`next_cursor`（末页null）。按64位小写十六进制产物ID升序，无offset。游标绑定运行hash、集合及筛选条件，允许更改分页大小；不得跨运行/集合/筛选使用。theme_id 同为64位小写十六进制；证券使用来源规范代码，如 `000001.SZ`，合成证据必须带 `TEST.` 前缀。observations不接受证券筛选，避免静默忽略参数。

观察项为 `{"kind":"observation","value":{"observation":...,"recorded_at":...}}`；关联项为 `{"kind":"link","value":{"link":...,"recorded_at":...,"source":{"observation":...,"recorded_at":...}}}`。观察含 id/theme_id/content；关联含 id/observation_id/theme_id/evidence。每项内容上限8 KiB，最多21024观察和100000关联，超预算失败，不能截断成功。

evidence 中 `link_kind` 为 fundamental_link/news_link/trading_link，`support` 为 supports/refutes/uncertain；quality 区分业务来源事实、明确代码、已验证历史名、当前名称提示、未验证群体、通过注册统计对照。保留有效期、公开时间证据、真实观察时间、来源延迟、source/synthetic和限制。新闻的 supports/refutes 是原文表述方向，不等于真实性已经独立验证。

新闻引用包含 report_id/candidate_ordinal/anchor_evidence_id/entity_index/fact_index（可null）；原文章引用继续通过 `/candidate/reports/{report_id}/news/{candidate_ordinal}/evidence` 读取，使用相同上下文。交易引用包含 report_id/group_id；业务引用包含 dataset_id/revision_id。当前名称提示不升级为业务事实；群体保持原统计状态，成员仍未独立验证。

summary 分别列新闻/未映射/未分类/歧义、三类关联、群体/通过统计对照数，以及市场、业务状态及限制。业务来源不可用与合格来源下零条结果分开。recorded_at 是本地追加记录时间，不参与业务hash；observed_at 保留真实来源采集时间，exploratory允许它晚于历史as_of，不回填。

## 错误与兼容

错误沿用 `{"error":{"code":"...","retryable":false,"field":null}}`，响应有 x-request-id。400无效参数，404不存在，409 not_ready/上下文/意图冲突，422能力或容量不足，503存储或请求超时，500不变量错误。未开始的运行404；已暂存未封存409，不返回部分结果。错误不包含SQL或凭证。

新增接口不改变 M0/M1 路径或旧产物。0021和新版worker/API共同发布；保留旧数据及新增表，旧版严格就绪检查会拒绝新增迁移，不能只切旧镜像声称已回滚。验证入口为 `scripts/check.sh`，API反例在 `tests/api_themes.rs`。
