## ADDED Requirements

### Requirement: Explicit frozen read context

读取器 MUST 要求 as_of、mode、data_version 和固定的可用性、来源选择、日历、证券范围版本。参数可以由指定 run_id 唯一解析，但不得默认为当前时间或最新版本。

#### Scenario: Missing historical time
- **WHEN** 请求未指定 as_of，且不能从指定运行及其时点唯一解析
- **THEN** 返回参数错误，不读取最新事实

#### Scenario: Conflicting run context
- **WHEN** 请求 data_version 与指定运行绑定版本不一致
- **THEN** 返回上下文冲突，不混用两个版本

### Requirement: Sealed dataset membership

系统 SHALL 仅读取封存清单中的准确版本成员，清单记录内容哈希、来源捕获范围和版本链完整性；封存后成员不可增删。

#### Scenario: Historical data appended after sealing
- **WHEN** D1 封存后导入公开时间更早的新闻并形成 D2
- **THEN** D1 的读取和哈希不变，新新闻只可能进入 D2 的合格视图

#### Scenario: Concurrent seal and import
- **WHEN** 封存期间另一个事务分配了 ID 但尚未提交事实
- **THEN** 清单不包含未提交事实，不通过最大 ID 推测成员

#### Scenario: Omitted known retraction
- **WHEN** 清单构建范围包含原文及已捕获撤回，但只选择原文
- **THEN** 完整性检查拒绝把该清单标为完整历史视图，不能悄悄复活原文

### Requirement: Knowledge-time version selection

系统 MUST 先限定清单与合格解析版本，按模式可用时间过滤，再选择当时可见的事实修订。修订先后无可靠依据时返回冲突。

#### Scenario: Future correction
- **WHEN** 初版和修订版都在清单中，修订版 available_at 大于查询时点
- **THEN** 选择初版，不读取修订版正文或提取字段

#### Scenario: Out-of-order arrival
- **WHEN** 较旧来源修订晚于新修订到达
- **THEN** 根据可信来源修订顺序选择，不把最后到达者自动当成最新正文

#### Scenario: Ambiguous conflicting revisions
- **WHEN** 两个可见冲突版本没有可信先后或来源优先策略
- **THEN** 返回冲突及降级原因，不依赖入库顺序或随机 ID 选择

### Requirement: Valid-time facts and tombstones

证券及关系读取 SHALL 在选择可见修订后应用业务有效区间 `[valid_from, valid_to)`，撤回版本阻止旧事实作为当前有效事实重现。

#### Scenario: Future effective relationship
- **WHEN** 关系已获知但生效时间晚于请求的业务时点
- **THEN** 当前关系集合不包含该关系

#### Scenario: Later-known historical relationship
- **WHEN** 关系生效时间早于 as_of，但获知时间晚于 as_of
- **THEN** 历史查询不包含该关系

#### Scenario: Corrected validity interval
- **WHEN** 后来修订关系生效区间，使其不覆盖当前请求的业务时点
- **THEN** 不返回已被该可见修订替代的旧区间，不因筛掉新版本而回退旧版

### Requirement: Completed market interval

行情读取 MUST 同时要求 available_at 和 interval_end 不晚于 as_of；日线还须满足冻结日历中的会话已结束。

#### Scenario: Daily bar supplied during morning
- **WHEN** 来源错误地将完整日线标记为上午已发布
- **THEN** 上午查询仍不得返回该日完整日线，并记录时间异常

#### Scenario: Late bar
- **WHEN** 分钟区间已经结束，但 strict_live 实际接收晚于查询时点
- **THEN** 该时点不可见，之后允许新快照使用，但不修改旧快照

### Requirement: Consistent deterministic snapshot

系统 SHALL 在同一短只读一致性事务内读取多类事实，以固定排序和规范序列化形成内容哈希。跨运行 ID 和写入时间不参与领域内容相等比较。

#### Scenario: Repeat with changed current database
- **WHEN** 固定数据版本、时点和规则，修改当前数据库或当前配置后重跑
- **THEN** 输入内容哈希与质量结果一致，实际输出保留原冻结上下文

#### Scenario: Concurrent multi-table writes
- **WHEN** 读取新闻和行情之间另有事务提交
- **THEN** 本次读取保持同一事务视图，不拼接不同提交状态

#### Scenario: Reproducing actual online input
- **WHEN** 某条记录在原在线快照读取后才提交入库，即使载荷接收时间早于该快照时点
- **THEN** 严格复现仍使用原实际输入清单，不把该记录补入；缺实际输入清单的重算不得声称精确复现当时系统输出

### Requirement: Auditable quality denominators

质量报告 MUST 包含分项分子、分母、来源范围、策略版本及原因；分母未知时输出 unknown，不以已返回记录数量充当完整证券池。

#### Scenario: Unknown universe
- **WHEN** 只取得部分股票行情且没有可靠预期证券范围
- **THEN** 覆盖率为未知，不能输出 100% 覆盖或允许全市场有效性主张

#### Scenario: Confirmed suspension
- **WHEN** 版本化证券状态和政策确认某证券当日停牌
- **THEN** 按冻结政策单列停牌，不将其与无原因行情缺口混为一类

#### Scenario: Complete source daily trading roster
- **WHEN** 用户确认来源日 K 不漏日，独立查询来源完整逐日名单并冻结 observed_daily，运行明确选择 exploratory
- **THEN** 系统 SHALL 按已结束会话的日期和交易所计算采集覆盖分母，不要求历史证券状态；分子只计该来源已封存合格日线，本地缺行仍为 missing，不能根据本地页数量输出 100%

#### Scenario: Daily roster is not historical security status
- **WHEN** 查询证券最新日线日期，或某日名单没有该证券
- **THEN** 系统 SHALL 保留最后交易日或缺席事实，不据此写入退市日、停牌或 ST；后来日期的成员不投射到过去，缺日期不当成已知空范围

#### Scenario: Observed roster cannot grant strict historical qualification
- **WHEN** strict_live 或 historical_public 请求使用 observed_daily 范围，或名单缺少当前所需日期/日历
- **THEN** 覆盖为 unknown 并记录原因、阻断研究；旧策略未包含该字段时保留原行为和封存哈希

### Requirement: Empty, missing and failed sources remain distinct

系统 SHALL 区分有效空结果、未抓取、来源错误、缺字段及不适用；质量不足返回事实和原因，但不得生成正常市场判断。

#### Scenario: Successful empty news response
- **WHEN** 来源在约定覆盖窗口成功返回零条且没有缺口
- **THEN** 记录成功空结果及来源范围，不宣称全市场没有新闻

#### Scenario: Failed news request
- **WHEN** 来源请求失败或没有执行
- **THEN** 记录 failed/not_collected，不能用空数组伪装成功采集

#### Scenario: Missing quality policy
- **WHEN** 必需生产质量规则尚未配置
- **THEN** 状态为 unknown，阻断研究判断，仍保留输入和诊断证据
