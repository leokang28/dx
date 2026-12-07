## ADDED Requirements

### Requirement: Preserve registered statistics while expanding capacity
系统 SHALL 保留全部合格候选、固定全总体置换和注册筛选阈值，缓存优化不得改变12位相关、有效样本、常数判断及最大统计量结果。

#### Scenario: Complete and sparse samples
- **WHEN** 对完整或带不同缺失掩码的残差序列计算相关
- **THEN** 共同样本数量和12位结果与原逐对参考算法一致，不填充缺失或复用错误的均值

#### Scenario: Maximum quantization
- **WHEN** 同次置换包含正负、近阈值、近1或常数相关
- **THEN** 最后量化最大值与逐对量化后最大值相同，常数序列不产生边

### Requirement: Bound work and preserve unavailable results
系统 SHALL 按注册候选、成对乘积、时间预算执行，长循环可停止；不以半图、未完成零假设或截断候选冒充完整结果。

#### Scenario: Over 256 candidates within new capacity
- **WHEN** 真实候选为471且新规则预算足够
- **THEN** 全部471个候选进入图计算，999次零假设完成或明确记录实际耗尽原因

#### Scenario: Stop during observed or null computation
- **WHEN** 观察边或一次置换的成对循环中触发停止
- **THEN** 有界检查及时终止，结果明确不可用，未完成置换不参与有效尾部检验

#### Scenario: Hard capacity exceeded
- **WHEN** 观察候选超过新注册上限或统计预算耗尽
- **THEN** 保留可诊断数量和原因，不返回静默Top-N结果

### Requirement: Version rules and verify real capacity
系统 MUST 使用新规则身份发布扩容，沿用原始数据和筛选口径；真实三日性能、完整日报、重复一致与旧报告读取须提供证据。

#### Scenario: Version conflict and historical compatibility
- **WHEN** 同版本不同参数或读取旧报告
- **THEN** 前者继续拒绝冲突，后者返回原冻结内容，不被新参数重算覆盖

#### Scenario: Real predeclared dates
- **WHEN** 在2026-11-13、16、17执行完整全市场日报
- **THEN** 记录群体/零假设状态、数量、耗时和内存；容量验收要求完成声明图计算，零群体合法，未通过研究门槛不能冒充通过
