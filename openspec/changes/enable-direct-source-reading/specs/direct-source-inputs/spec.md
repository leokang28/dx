## ADDED Requirements

### Requirement: Explicit bounded source read

系统 MUST 接受明确日期/证券范围和 as_of，以版本固定的投影只读读取来源；超限、非法身份或未结束日线必须明确失败。

#### Scenario: Closed window without import
- **WHEN** 请求已结束的两日全市场行情且本地没有原始数据副本
- **THEN** 直接查询源库并返回标准化记录/源键/指纹与计数，不写来源或本地原始事实表

#### Scenario: Invalid or excessive window
- **WHEN** 日期/证券范围非法、行数或字节/时间超过预算
- **THEN** 返回结构化错误，不截断后声称完整

### Requirement: Consistent multipage unit

每个有界扫描单元的所有页 SHALL 使用同一只读一致性事务、唯一排序和有界内存；不同单元及两个源不声称共享全局快照。

#### Scenario: Concurrent insertion
- **WHEN** 读取首页后来源提交位于后续页的记录
- **THEN** 该单元仍保持开始时快照；另一新单元可以看到该记录

#### Scenario: Interrupted source transaction
- **WHEN** 来源事务中途断开或查询超时
- **THEN** 未完成单元失败且不能封存；重试重新读取整个未提交单元

### Requirement: Exact and classified rows

系统 MUST 保留原始数值表示证据并独立校验字段；缺值、非法值和零值不得合并。

#### Scenario: Invalid price with valid key
- **WHEN** 一行主键合法但价格缺失或超精度
- **THEN** 输出包含主键/源指纹/字段原因的 rejected 项，计入 scanned 而不进入合格输入

#### Scenario: Source failure versus empty
- **WHEN** 查询失败或成功返回零行
- **THEN** 前者返回失败，后者记录实际查询范围的空成功

### Requirement: Immutable input references

系统 SHALL 封存准确源键、业务内容哈希、投影/解析版本、首读时间和读取单元，禁止将源键冒充 M0 revision_id。

#### Scenario: Repeat after supplementation
- **WHEN** 旧清单封存后源库追加同日期记录
- **THEN** 旧清单重放只回查原主键集合，忽略新增成员，原输入/结果不变

#### Scenario: Source violates contract
- **WHEN** 旧成员消失或业务投影内容变化
- **THEN** 返回 source_record_missing/source_changed，不重建旧载荷或覆盖原清单

### Requirement: Stable time and backward compatibility

系统 MUST 保留真实首读时间与既有模式规则；M0 数据、接口和已封存哈希保持兼容。

#### Scenario: Unsupported historical timing
- **WHEN** 缺可信发布时间却请求 historical_public
- **THEN** 明确拒绝相应来源能力，不自动降级或伪造公开时间

#### Scenario: Old sealed input
- **WHEN** 旧 M0 数据集用新版本读取
- **THEN** 原政策 JSON、输入成员和快照哈希保持不变


