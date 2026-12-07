## ADDED Requirements

### Requirement: Typed normalized input

系统 MUST 按 normalized-0.1 契约接受新闻、行情、证券、日历及关系，记录来源身份、原始载荷、解析版本和时间可信度；非法记录进入可审计隔离结果，不默默丢弃。

#### Scenario: Missing source identity
- **WHEN** 输入缺少来源或稳定事实身份
- **THEN** 返回 invalid_schema，保留隔离原因，不产生可读事实版本

#### Scenario: Invalid bar interval or price range
- **WHEN** bar 结束时间不晚于开始，或 OHLC 违反区间关系
- **THEN** 隔离该记录并列入批次失败计数，不将批次标为完整成功

### Requirement: Per-version strict availability

系统 SHALL 用当前版本的可信公开时间、可信来源观测时间和本系统接收时间的最大值计算 strict_live 可用时间。后续修订不得复用初版观测时间。生产接收时间由可信边界赋值。

#### Scenario: Later version capture
- **WHEN** 测试版本公开于 09:00、来源首次见于 09:10、本系统接收于 09:12
- **THEN** 可用时间为 09:12，09:11 读取不可见，09:12 在清单包含该版本时可见

#### Scenario: Missing source observation
- **WHEN** 来源观测时间缺失但本系统接收时间可靠
- **THEN** 可从本系统接收时点及其他可信时间的最大值起使用，并保留 missing_first_seen 标志

#### Scenario: Backfill cannot forge capture
- **WHEN** 生产导入载荷试图把 ingested_at 设置为历史时间
- **THEN** 不接受该值作为本系统采集事实，使用真实接收时间并记录来源提供时间的原始值

### Requirement: Historical simulation eligibility

系统 MUST 将 historical_public 可用时间定义为可验证的版本公开时间加冻结的非负来源延迟。缺版本证据不能沿用原文公开时间，不能自动切换模式。

#### Scenario: Corrected article with known revision time
- **WHEN** 初版 09:00 公开，修订版 10:00 公开，策略延迟为 5 分钟
- **THEN** 修订版在 10:05 前不可见，09:05 后且 10:05 前只能选择具备证据的初版

#### Scenario: Only latest body is available
- **WHEN** 来源未确认稳定终稿，只有最新正文和原始新闻发布时间，没有当前版本公开时间证据
- **THEN** 该版本不具备 historical_public 资格，返回原因，不回填到原始发布时间

#### Scenario: User-confirmed final article
- **WHEN** 当前新闻源按用户确认的稳定终稿契约读取一条新闻，published_at 有效
- **THEN** 系统 SHALL 将 published_at 作为终稿公开时间用于 historical_public，并单独保留真实 ingested_at 作为 strict_live 边界，不要求修订或撤回日志

#### Scenario: Final contract parser upgrade
- **WHEN** 同一已捕获新闻改用 news-final-row-v2 解释
- **THEN** 追加派生版本并复用首次采集时间，旧解析、原始证据和封存结果保持不变

### Requirement: Immutable source and parser versions

系统 SHALL 为来源事实版本提供唯一性，并为解析器派生版本另行版本化。相同来源版本的不同原始内容属于冲突；重试不能覆盖旧事实。

#### Scenario: Concurrent duplicate import
- **WHEN** 两个事务导入相同来源版本和相同内容
- **THEN** 最终只有一个原始事实版本和同解析器下一个标准化版本，两个批次审计均可追溯

#### Scenario: Conflicting content under one revision key
- **WHEN** 相同来源版本键出现不同原始内容
- **THEN** 返回 revision_conflict 并保留双方证据，既有版本不被修改

#### Scenario: Parser upgrade
- **WHEN** 同一原始事实由新的解析器版本处理
- **THEN** 追加派生版本，原解析结果及使用它的封存清单保持不变

### Requirement: Retraction and correction history

对于实际提供撤回和更正的来源，系统 MUST 追加相关记录，保留旧正文和引用；不得物理删除证据或以撤回后筛掉撤回记录的方式复活原文。当前已确认稳定终稿的新闻源不要求采集或验收这些事件。

#### Scenario: Retraction becomes visible
- **WHEN** 原文在 t1 可见，撤回记录在 t2 可见且两者在清单中
- **THEN** t1 的历史视图仍有原文，t2 的当前有效视图显示撤回状态，审计仍能定位原文

### Requirement: Exact numeric boundaries

系统 SHALL 以规范十进制字符串接收精确值，按初始最多 28 位有效数字、10 位小数范围验证；禁止通过 f64 或数据库自动舍入修正非法输入。

#### Scenario: Exact round trip
- **WHEN** 合法十进制值经过解析、存储和返回
- **THEN** 数值及单位保持一致，0.1 不变成二进制近似文本

#### Scenario: Unsupported precision
- **WHEN** 输入超出契约精度、缺单位或为 NaN/Infinity
- **THEN** 返回相应字段错误并保留原始载荷，不截断、不填零

### Requirement: Source capability and bounded ingestion

系统 MUST 保存有证据的来源能力清单，按受限批次导入，记录游标和部分失败；不能预设两个 endpoint 包含所有参考数据。

#### Scenario: Non-advancing pagination
- **WHEN** 来源重复返回同一游标且不能证明已结束
- **THEN** 终止本次遍历并返回 non_advancing_cursor，不无限抓取

#### Scenario: Required reference data is missing
- **WHEN** 来源没有历史证券范围或交易日历
- **THEN** 对应能力保持 unsupported/partial，依赖它的研究功能不可用；已确认日 K 完整时可独立验收逐日交易范围和探索性接入，不把全部历史属性作为 P0 的前提

#### Scenario: Final news resume and late arrival
- **WHEN** 终稿新闻页读取失败后重连，或后来补入发布时间位于既有游标之前的终稿
- **THEN** 失败不推进持久游标，重连可按批次续读；同一窗口从头补扫应补入迟到终稿并复用已有记录，不能把页耗尽当成全市场覆盖证明

### Requirement: Unverified source capture boundaries

系统 MUST 保持原始未解释行情与标准化研究事实隔离；价格或会话定义未核验时可以有界采集原始证据，但不得创建猜测口径的行情版本。当前态证券的有效起点 MUST 由首次持久化时间锚定，不能借用上市日补造历史。

#### Scenario: Market semantics await verification
- **WHEN** 某行情来源可读取但其价格或会话口径尚未核验
- **THEN** 采集原始数值文本和源端浮点字节，批次保留 partial 和覆盖限制，不进入标准化事实及数据集清单

#### Scenario: Confirmed unadjusted daily prices
- **WHEN** 按用户最终更正的不复权契约接入 stock_daily
- **THEN** 系统 SHALL 使用既有 raw 价格类型直接保存 OHLC，股/元保持原单位，adj_factor 仅保留原始证据而不参与换算；缺值或超精度隔离，未知公开时间不能由行情日期补造

#### Scenario: Stable final daily bars and late arrival
- **WHEN** 按用户确认的收盘后稳定日线契约接入 stock_daily，或后来新增的日线位于已提交游标之前
- **THEN** 系统 SHALL 按终稿分页、去重和失败续读，不要求修改/删除日志；从窗口起点补扫能补入迟到行，旧解释及首次采集不变，矛盾内容不能覆盖旧证据

#### Scenario: Exploratory daily-close anchor
- **WHEN** 稳定日线缺少准确公开时刻，只能以会话收盘作为探索性锚点
- **THEN** 该时间 SHALL 标为 unverified，仅在明确选择 exploratory 时参与历史流程复核；strict_live 仍按实际接收，historical_public 不能因此取得资格，探索性结果禁止研究有效性主张

#### Scenario: Confirmed regular-session daily scope
- **WHEN** 按用户确认的正常开盘时段量额契约接入已核验规则区间的日历
- **THEN** 系统 SHALL 使用正常竞价会话，含集合竞价、午休间隔及当地 15:00 结束，不纳入盘后或大宗交易；日线还须满足实际可用时间条件

#### Scenario: Missing calendar date
- **WHEN** 所请求窗口内 tradingdays 缺少日期，或 tradingdays 既非该日期也非 NULL
- **THEN** 系统 SHALL 报告来源能力或字段错误，不用星期推测、不把失败标成成功空日历，失败批次的 exhausted 为 false

#### Scenario: Current security status has no historical interval
- **WHEN** 当前证券表只提供现状，且显式声明 validity_from_capture
- **THEN** 当前状态有效起点等于该原始版本首次持久化时间，并发或重复捕获复用此时间，不回填到上市日

### Requirement: Synthetic provenance isolation

系统 MUST 区分 source 和 synthetic 来源，固定测试时钟只允许测试入口使用，合成夹具不能证明 G0-B。

#### Scenario: Fixture-only dataset
- **WHEN** 数据集全部来自 TEST.* 合成记录
- **THEN** 数据与报告明确标记 synthetic，不能标记真实来源接入完成
