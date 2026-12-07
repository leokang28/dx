## ADDED Requirements

### Requirement: Frozen daily candidates

系统 MUST 保存两个路径的触发输入、规则、成员与价格上下文，包括无映射/无响应/失败候选。

#### Scenario: Repeat frozen report
- **WHEN** 同一输入清单、规则和数值环境重跑
- **THEN** 候选身份、成员与业务结果相等，不混入新来源记录

#### Scenario: Future response
- **WHEN** 后来观察到股票上涨或验证成员
- **THEN** 不能倒改该日报的候选资格或成员

### Requirement: Durable typed discovery jobs

系统 SHALL 持久化 M1 意图、尝试、所有权和进度；单元结果与检查点同事务，旧 M0 回放保持兼容。

#### Scenario: Crash or stale owner
- **WHEN** 工作进程在提交前后退出或旧租约持有者恢复
- **THEN** 重做或复用已提交单元，不重复业务事实且拒绝过期所有者写入

#### Scenario: Cancellation and source failure
- **WHEN** 用户取消或来源查询失败
- **THEN** 取消持久化并阻止后续提交；来源失败不被记录为零候选成功

### Requirement: Honest report status and access

报告 MUST 区分执行状态、各路径能力、数据质量和研究资格；历史接口显式要求时点与版本。

#### Scenario: Partial capability
- **WHEN** 新闻可用但收益/群体未获得必需证据
- **THEN** 报告标为 partial 并展示各原因，不能声称完整 M1 或预测有效

#### Scenario: Wrong historical context
- **WHEN** 请求缺 as_of 或与固定运行上下文冲突
- **THEN** 返回参数/上下文错误，不读取最新报告替代

### Requirement: Real end to end acceptance

M1 SHALL 用真实来源范围验证双路径、完整零结果/失败处理、跨日重复与容量，不以合成数据证明来源能力。

#### Scenario: Source validated run
- **WHEN** 完整实现四个变更并完成真实端到端
- **THEN** 附输入引用、规则、运行/报告和检查证据后才标记 M1 完成

#### Scenario: Only first slice implemented
- **WHEN** 仅直读或单一路径通过
- **THEN** 记录该任务完成，M1 其他任务仍未完成


