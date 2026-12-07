# M2 成员验证 API

沿用本机 API 和持久 worker；不是公开多租户服务。请求、来源和规则见[操作说明](m2-members-usage.md)。只支持 `exploratory`。

| 方法与路径 | 合同 |
| --- | --- |
| GET `/members/rules` | 当前注册规则、rule_hash、数值环境、构建指纹 |
| POST `/members/jobs` | MemberRunRequest JSON（最多32 KiB）；202返回 job_id，相同意图/请求幂等 |
| GET `/members/jobs/{id}` | 状态、检查点、尝试次数和结构化错误码；成功才提供 run_id |
| POST `/members/jobs/{id}/cancel` | 使用现有所有权规则取消；不能取消其他类型的任务 |
| GET `/members/runs/{id}` | 封存摘要、来源ID/hash、正式与响应参考、窗口和统计诊断 |
| GET `/members/runs/{id}/securities` | 逐证券成员状态、确认时间、核心事实、响应、留一强度及实际 recorded_at |
| GET `/members/runs/{id}/pool` | 发现引用、前序确认、冻结参考排名、排除原因和特征hash |

三个运行查询都必须显式携带评估报告的 `as_of`、`mode`、`input_manifest_id`，与封存上下文完全一致；不能用当前时点替代。路径 UUID 错误、缺失上下文、未知字段/枚举及非法分页为400；未支持模式为422；时点/请求冲突、未封存结果为409；不存在或任务类型不匹配为404。错误响应沿用 request_id，状态接口不返回租约所有者、令牌或内部请求载荷。

分页默认/最大20条，最少1条，按证券代码的 C 排序读取。`items`为带 `kind/value` 的行；证券行为 `member`，池行为 `pool`。下一页原样传递 `next_cursor`，null表示结束。游标绑定运行、内容hash、集合及筛选；不能跨运行、集合或修改筛选使用。可调页大小。两集合支持 `security_id`，只有证券集合支持 `membership=core|responsive|candidate`。空数组是成功的空结果，不等于失败或未知。

`frozen_context.evidence_context`与`freeze_context`分别用于回查原关联和冻结日报；顶层`context`用于评估日报。`pool.discovery_link_ids`在 `evidence_run_id` 的 `/themes/runs/{id}/links` 中按 theme_id/security_id追溯，保留新闻、业务及交易原始引用。`core.links`保留逐证据资格和排除原因；`confirmations`保留旧/新有效时间。正式参考不足时相对强度为unknown，响应可单列bootstrap；尾部统计不是预测概率。所有精确变化、成交额、相关及尾部数值为十进制字符串，时间为RFC3339。
