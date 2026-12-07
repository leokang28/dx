# M1 本机 API 契约

服务继续绑定本机端口，没有账号系统；与 M0 `/replay/*`、`/data-quality` 并存。HTTP 只持久创建任务，执行进程为 `dx m1-worker`（Docker `m1` profile），不自动按日创建任务。

## 创建与控制

| 方法及路径 | 请求 | 成功响应 |
| --- | --- | --- |
| `POST /candidate/jobs` | 与 `dx discover FILE` 相同的 DailyReportRequest JSON，最多8 MiB | 202 CandidateJobView |
| `GET /candidate/jobs/{id}` | UUID任务身份 | 200 CandidateJobView |
| `POST /candidate/jobs/{id}/cancel` | 无请求体 | 200 CandidateJobView；终态保持原状 |

DailyReportRequest 必填：`intent_key`（1..128字节）、`input_manifest_id`（封存且含新闻和行情窗口的UUID）、`session_date`（上海交易日）、`as_of`（UTC时间）、`mode`（当前只能exploratory）、完整 `news_rules`、`dictionary`、`market_rules`、`return_policy`、`calendar`、`numeric_environment`、`retry`。未知字段拒绝。规则和日历等嵌套结构以 `news-rules`、`news-dictionary`、`market-rules`、`m1_market_plan` 的JSON输出为可执行模板，不由调用者猜测指纹；生成方式见[使用指南](m1-usage.md)。请求不得包含数据库凭证。

规则版本与已冻结内容必须一致；输入时间/模式、日历交易日和最后收盘范围交叉校验。相同 intent_key+内容重试返回同一任务；同键不同内容409。不同意图可重算同一固定输入，结果业务指纹相同。规则或构建变更后创建新意图，不能恢复旧构建的未完成任务。

CandidateJobView 固定字段：`job_id`、`state`、`completed_units`、`total_units`、`attempt_count`、`last_error`（可null）、`report_id`（成功时UUID，否则null）、`input_manifest_id`。不返回所有权令牌或数据库配置。任务状态为 queued/running/retry_wait/succeeded/failed/cancelled；成功与业务能力完整分开。

## 固定日报与分页

全部历史GET必填 `as_of`、`mode`、`input_manifest_id`，必须与指定封存报告完全一致；缺失400，冲突409。这里固定报告ID已经固定规则和数值环境，不读取“最新版本”替代。

| 路径（前缀 `/candidate/reports/{id}`） | 输出/排序 |
| --- | --- |
| 空路径 | CandidateReport：身份、输入/子运行ID、日期、时点、模式、内容指纹和ReportSummary |
| `/news` | kind=news，value含candidate及market响应上下文；按ordinal升序 |
| `/securities` | kind=security，value含全体个股特征、状态和当日/前交易日价格证据；按证券代码C排序 |
| `/groups` | kind=group，value含冻结成员、密度、桥链、未命名/检验状态；按群体ID排序 |
| `/edges` | kind=edge，value含共同样本、相关、最大统计量尾部和检验状态；按左右证券代码C排序 |
| `/news/{ordinal}/evidence` | kind=evidence，value含该运行冻结文章引用、指纹、公开/实际读取时间、标题片段、URL；按证据UUID排序 |

分页参数 `limit` 默认为20，范围1..20；`cursor` 为上一响应 `next_cursor`。响应包含 `report_id`、`content_hash`、`context`、`items`、`next_cursor`（末页null）。游标绑定报告内容与集合，不能跨报告/集合混用；稳定键集分页，无offset。最大响应8 MiB，超限422，调用者降低limit；不返回截断成功。所有精确量额、价格和派生小数均以字符串表示。

新闻证据只从固定运行成员关联，公开时间不晚于报告as_of；exploratory可展示后来实际读取的旧终稿，实际读取时间不回填。后来补录、事件成员扩充或行情响应不能改变旧报告。原文全文不在本接口存储；证据引用不能恢复源库已删除的文章。

ReportSummary 分别返回 execution_status、overall_status、news_status、activity_status、return_status、graph_status、data_quality、research_eligibility、完整计数和子产物/输入指纹。新闻响应为 anomaly_observed / no_registered_anomaly / partially_evaluated / not_evaluable_no_mapping，仅表示同一盘后日线范围的描述性观察，不推断新闻引起涨跌；当前名称映射仍标 current_dictionary_hint。行业/风格控制不可用、研究资格受限、图/零假设超限均保留原因。

## 错误

所有响应含 `x-request-id`。错误体固定为 `{"error":{"code":"...","retryable":false,"field":null}}`；field可字符串或null，不输出SQL、密码或原始来源载荷。400用于结构/字段/游标错误，404资源不存在或尚未封存，409身份/上下文冲突，422能力或容量不足，503存储不可用/请求超时，500内部不变量错误。任务异步失败通过状态中的 last_error 返回，不能视为零候选成功。HTTP请求上限15秒，耗时分析在worker执行。

验证：`tests/api_candidates.rs`覆盖创建幂等/冲突/未知字段/不支持模式、历史上下文、分页遍历、游标跨集合拒绝、证据隔离、取消；M0 API回归共用统一检查入口。
