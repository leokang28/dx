## ADDED Requirements

### Requirement: Frozen bounded historical source range

系统 SHALL 按注册规则接受显式、连续、按交易日排序的封存M2来源、成员选择、前驱及日历，冻结身份/hash/政策/模式/构建，不选择最新版本。每次1..63日、最多200000触发和2000000微步骤；超界 MUST 拒绝而不采样。

#### Scenario: Missing trading day or incompatible source
- **WHEN** 区间跳过已开市日，或来源hash、模式、政策、前驱/日历不兼容
- **THEN** 系统拒绝建立可执行区间并保留原来源，不能把非连续输入称为完整回放

#### Scenario: Capacity includes complete candidate set
- **WHEN** 全量候选需要超过注册容量
- **THEN** 系统明确报告容量不足，不删除未知、无映射或失败候选以完成任务

### Requirement: Complete daily causal episode processing

系统 SHALL 先封存当日片段，并完整枚举当前frontier及首次expired片段；仅使用截至当日的来源和谱系。完整候选中的无响应、无映射与未知 MUST 保留，区间未完成不得发布整体成功。

#### Scenario: Future source perturbation
- **WHEN** 修改后来日期的成员或结果输入，而此前封存输入保持相同
- **THEN** 早期片段和状态hash不变，后来的标签不参与早期判断

#### Scenario: Absent or expired episode
- **WHEN** 片段当天缺席或首次过期
- **THEN** 系统按既有覆盖规则处理并记录最后状态/终止原因，不能仅因没有当日快照漏掉它

### Requirement: Explicit state window prefixes

系统 SHALL 使用固定窗口首帧的连续逐日前缀计算状态，最多21帧；换窗重新冻结先验成员并引用上一状态，记录窗口身份。缺先验成员 MUST 保留不足，不用当日或未来确认回填。

#### Scenario: Prefix and next window
- **WHEN** 一个片段跨越22个连续交易日
- **THEN** 前21帧使用同一窗口起点，下一日开启新窗口并引用前一日状态；两窗口的价格锚点和持续计数分别解释

#### Scenario: Confirmation arrives later
- **WHEN** 片段首日没有先验池，后续提供成员确认
- **THEN** 后续确认单列为动态证据，不能改变已开始窗口的原分母

### Requirement: Independent outcome maturity schedule

系统 SHALL 为每日每个候选快照建立独立冻结计划，初版在触发日，后续在已知H1/3/5/10终点及区间末追加补齐，重复时点合并。同一计划 MUST 串行绑定实际已封存父版本，并保留原事实、候选和权重。

#### Scenario: Unfinished tail
- **WHEN** 区间末未到H10或计划缺少未来日历
- **THEN** 结果保持pending或calendar_pending及原因，不猜日期、不填负标签

#### Scenario: Coincident horizon and range end
- **WHEN** H1终点恰为区间末
- **THEN** 只建立该时点一个后继，全部四窗口和连续观察均保留

### Requirement: Durable micro progress and idempotent children

系统 SHALL 在子任务注册之前封存确定性工作键/请求/hash，并在每个有界微步骤提交游标与generation收据。日checkpoint只在全部预期工作封存后推进；旧owner MUST 无法提交、扩展或终结任务。

#### Scenario: Child published before parent acknowledgement
- **WHEN** 子任务已创建或封存，而父进度提交前进程退出
- **THEN** 恢复复用同一子意图/结果，只补父级确认，不产生第二条结果链

#### Scenario: More than one thousand children
- **WHEN** 一日有超过1024个合法微步骤
- **THEN** 微进度可逐项恢复，M1固定日总数不改变，单日不能依赖一个超过300秒的大循环

### Requirement: Dependency waits preserve execution capacity and retry budget

history任务 SHALL 在具体依赖未终态时进入专属waiting并释放执行槽；仅在依赖可处理时恢复。正常等待 MUST 不消耗失败尝试、不刷新全局deadline、不用空轮询伪造进度；现有任务kind的语义保持不变。

#### Scenario: Single worker dependency chain
- **WHEN** 仅一个worker运行且父级需要子任务完成
- **THEN** 该worker能够执行子任务并恢复父级，不因持有父租约死锁

#### Scenario: Repeated normal waits
- **WHEN** 区间出现多次正常依赖等待，次数超过max_attempts
- **THEN** 父任务仍能成功；真实失败重试和全局期限仍受原预算限制

### Requirement: Cancellation and failed dependencies preserve history

系统 SHALL 区分父级专属子任务和外部已封存来源，取消时停止新登记并停止未完成专属子任务，保留已封存产物。失败/取消依赖 MUST 明确传播，不能把terminal任务隐式重开。

#### Scenario: Cancel races with publication
- **WHEN** 父取消与子结果封存并发
- **THEN** 事务决定唯一合法结果，已封存数据不删除，过期owner不能继续发布父进度

#### Scenario: Source task is shared
- **WHEN** 请求引用用户已有的封存M2、成员或前驱运行
- **THEN** 父取消不会取消或修改这些来源任务

### Requirement: Complete range reads and export

系统 SHALL 提供CLI/HTTP任务、取消、日进度和完整封存区间分页，绑定运行/hash/范围，逐日记录全部子引用、窗口和限制。报告 MUST 验证完整数量/顺序/字段并保留旧报告；部分日结果明确标记为部分。

#### Scenario: Incomplete or mixed page
- **WHEN** 导出缺页、混入不同运行/hash或缺少状态窗口/结果资格字段
- **THEN** 导出失败，旧完整报告保持不变

### Requirement: Integrated M3 acceptance evidence

系统 SHALL 用确定性synthetic场景及专用PostgreSQL证明全链路、恢复和防泄漏，并以声明真实支持区间完整候选执行与重复核对M3全部编号。工程通过 MUST 与真实来源能力/研究有效性分开记录，保留M0—M3旧产物hash与备份。

#### Scenario: Real sources lack independent membership and corporate actions
- **WHEN** 区间输入缺历史先验成员、完整公司行动或真实指数
- **THEN** 完整区间仍记录所有候选及能力不足，不伪造确认、总回报或预测资格；M4仍须独立验收
