## ADDED Requirements

### Requirement: Frozen idempotent job creation

系统 MUST 持久化任务意图与冻结配置，含模式、封存数据版本、时钟网格、策略版本及代码构建标识。请求幂等身份受数据库唯一约束保护。

#### Scenario: Retried creation
- **WHEN** 两次提交相同幂等键和相同规范化请求
- **THEN** 返回同一任务，不创建两次运行

#### Scenario: Conflicting request
- **WHEN** 相同幂等键携带不同时间范围或版本
- **THEN** 返回 409，不修改既有配置

### Requirement: Bounded work with atomic checkpoints

系统 SHALL 以固定时间网格中的一个时点或有界子批次为工作单元，在同一短事务中写入结果与单调检查点，结果业务键唯一。

#### Scenario: Crash after commit
- **WHEN** 快照和检查点提交后进程退出但响应未发出
- **THEN** 重试不会重复生成快照或跳过后续时点

#### Scenario: Crash before commit
- **WHEN** 写结果事务提交前进程终止
- **THEN** 该工作单元结果和检查点都不提交，接管者可重做

#### Scenario: Different result under same key
- **WHEN** 同一运行时点重算得到不同内容哈希
- **THEN** 报 invariant_violation 并保留已有结果，不执行覆盖更新

### Requirement: Durable ownership and fencing

任务领取 MUST 使用数据库时间、所有者令牌、递增代次和租约；心跳、结果、进度、完成、失败、取消均验证当前所有权。

#### Scenario: Concurrent claim
- **WHEN** 两个工作进程同时领取同一可运行任务
- **THEN** 只有一个取得有效所有权

#### Scenario: Stale worker resumes
- **WHEN** A 租约过期后 B 接管，A 又尝试提交或续约
- **THEN** 拒绝 A 的结果、检查点、完成和心跳，不影响 B

### Requirement: Bounded retries and progress

系统 MUST 区分心跳与业务进度，冻结超时、重试次数、退避和总时限；确定性失败和非前进检查点不能无限重试。

#### Scenario: Retry budget exhausted
- **WHEN** 暂时性错误超过冻结预算
- **THEN** 任务进入 failed，记录最后错误和尝试历史，不重置预算

#### Scenario: Alive without progress
- **WHEN** 心跳持续但超过业务无进展时限
- **THEN** 按规则终止或转入有界重试，记录 stuck_progress

#### Scenario: Unsupported capability
- **WHEN** 请求未支持的分钟来源或预测模块
- **THEN** 返回能力错误，不排队无限重试

### Requirement: Shutdown and cancellation recovery

工作进程 SHALL 停止新领取后完成或释放当前有界单元；强制终止由租约恢复。取消必须持久化并阻止后续未提交工作单元生效。

#### Scenario: Forced process termination
- **WHEN** 工作进程被强制结束且无法清理内存状态
- **THEN** 租约过期后可接管，从最后提交检查点恢复

#### Scenario: Cancellation races with completion
- **WHEN** 取消与工作单元完成并发
- **THEN** 通过同一所有权/任务状态校验确定唯一结果，不出现取消后继续推进的检查点

### Requirement: Explicit empty success

系统 MUST 将成功空输入、质量不足、执行失败和未执行分开保存；不能仅凭快照事实数量判定任务状态。

#### Scenario: Valid empty interval
- **WHEN** 冻结时间网格合法且来源确认该范围没有记录
- **THEN** 保存空快照及质量，任务可成功完成，结果不被当作从未执行

### Requirement: Minimal API time contracts

API SHALL 提供健康、创建/查询任务、历史输入快照和质量查询；历史查询强制时点和版本上下文，不返回未来时点的快照。数据库故障不得返回成功空数据。

#### Scenario: Future snapshot requested through past clock
- **WHEN** 某快照时点晚于请求 as_of
- **THEN** 历史响应不包含该快照

#### Scenario: Database unavailable
- **WHEN** PostgreSQL 不可用
- **THEN** readiness 失败，依赖数据库的请求返回服务错误而非空成功

#### Scenario: Unimplemented market analysis
- **WHEN** 客户端请求 M0 尚未实现的题材或风险分析
- **THEN** 不返回占位成功或虚构模型输出

### Requirement: Separate engineering and source acceptance

系统 MUST 用独立 G0-A 与 G0-B 记录验收，Docker 可重复启动和真实 PostgreSQL 测试属于工程证据；真实来源验收须有实际 endpoint 数据及审计。

#### Scenario: Engineering passes without endpoints
- **WHEN** 合成夹具、并发恢复及容器工程检查全部通过但真实来源未接入
- **THEN** 仅 G0-A 可完成，G0-B 和总体 M0 保持未完成

#### Scenario: Source audit reveals a gap
- **WHEN** 真实接口缺所声明范围必需的证据，例如历史证券范围；当前已确认终稿新闻不要求修订/撤回日志
- **THEN** 报告缺口与允许的降级范围，不能宣称未证实的严格历史或全市场能力

#### Scenario: Real daily capture acceptance with missing security attributes
- **WHEN** 真实终稿新闻、不复权稳定日线、正常会话日历已接入，完整来源逐日交易名单已冻结，质量核算及探索性重复回放通过，补录不改旧运行
- **THEN** G0-B SHALL 按该声明范围验收；保留历史 ST/停复牌/退市、准确发布时间和历史公告的限制，P0 完成不得授予严格历史研究资格或声称全量导入
