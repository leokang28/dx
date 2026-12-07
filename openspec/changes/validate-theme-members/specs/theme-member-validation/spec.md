## ADDED Requirements

### Requirement: Freeze discovery and prior validation membership
系统 MUST 从封存关联生成发现池，并将严格早于冻结时点的已确认成员作为独立验证池；保存精确来源与选取规则，不允许当期新成员参与证明同一窗口题材强度。

#### Scenario: New candidate and old confirmed members
- **WHEN** 当期新增候选且存在较早成员运行
- **THEN** 新候选只进入发现池，原验证池及参考权重不变

#### Scenario: No initial confirmed members
- **WHEN** 原群体只有候选且独立未来窗口足够
- **THEN** 可使用单列bootstrap的事先冻结同伴进行响应检验，不能称其为已确认池

#### Scenario: Foreign origin or future predecessor
- **WHEN** 来源身份不同、前序运行未封存或其时点不早于冻结时点
- **THEN** 拒绝上下文冲突，不合并题材或倒填成员

### Requirement: Separate independent facts from hints
系统 SHALL 分开记录独立业务/事件事实资格与交易响应资格；当前名称提示、仅提及、反证和未兑现事实不得自动授予核心。

#### Scenario: Auditable independent source
- **WHEN** 有时点有效业务事实，或明确主体的已报道订单/业绩/产能产品事实满足注册条件
- **THEN** 保留核心资格、来源引用和有效期，新资格仅能进入后续验证池

#### Scenario: Hints and contradiction
- **WHEN** 只有名称提示、计划、否认或同一来源存在相互矛盾表述
- **THEN** 保留候选及原因，不根据当日上涨改写为核心事实

### Requirement: Exclude the evaluated security from strength benchmarks
系统 MUST 使用冻结正式参考池的等权留一基准，保留分母和原始数值；人数或观测不足输出unknown。

#### Scenario: Self dominated apparent strength
- **WHEN** 待评价股票大涨且自身属于参考池
- **THEN** 计算基准时排除它，不能用自身上涨证明群体强度

#### Scenario: Missing frozen peer
- **WHEN** 留一后不足3只或任一必需参考价格变化缺失
- **THEN** 明确unknown及缺失成员，不删去失败成员重归一

### Requirement: Confirm response only after an independent window
系统 SHALL 在冻结日之后完整20交易日窗口，以固定参考和候选家族执行注册相关及最大统计量块置换检验；新确认时间不得早于评估截止。

#### Scenario: Immature or unavailable window
- **WHEN** 窗口未结束或所需日期/残差不在固定输入内
- **THEN** 返回waiting_window或incomplete，不借用后来滚动窗口补成通过

#### Scenario: Completed response and bootstrap
- **WHEN** 独立窗口和999轮对照完整，相关及尾部满足注册条件
- **THEN** 追加responsive及正式/bootstrap证据，原发现日状态和旧收益不变

#### Scenario: Interrupted statistical control
- **WHEN** 置换超工作预算、超时或取消
- **THEN** 保留未完成诊断，不提供有效尾部或晋级成员

### Requirement: Publish immutable auditable member results
系统 MUST 使用现有持久worker和追加表，固定输入hash、封存及检查点原子提交，提供CLI/API和可读证据；M0/M1及关联证据原结果保持不变。

#### Scenario: Retry and expired owner
- **WHEN** 重复同意图、部分批次恢复或过期所有者尝试完成
- **THEN** 相同内容幂等、不同内容冲突，旧所有者不能发布，不完整结果不作为正式结果查询

#### Scenario: Bounded history and no eligible members
- **WHEN** 按原上下文分页查询或没有合格成员
- **THEN** 游标绑定运行/集合，无遗漏重复；空成功、数据不足与任务失败分别呈现
