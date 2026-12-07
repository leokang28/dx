## ADDED Requirements

### Requirement: Bind all roles to immutable explicit inputs
系统 MUST 绑定封存成员运行、原评估上下文、冻结范围及行情版本，拒绝未来/未封存/冲突和超预算输入。

#### Scenario: Future confirmation or changed source
- **WHEN** 输入包含未来确认、错误评估上下文，或原源库发生变化
- **THEN** 前两者拒绝；原源库变化不改变封存角色结果，查询不新增任务或改写数据

### Requirement: Rank first daily response with ties
系统 SHALL 在声明的已结束窗口中按首次显著异常日提供先行候选，保留方向、并列和缺失。

#### Scenario: Same day and missing earlier observation
- **WHEN** 两股同日首次异常，或某股之前缺有效观测
- **THEN** 同日同排名且无盘中顺序；缺早期证据的股票不声称首次，输出unknown

### Requirement: Use completed conditional leading samples only
系统 MUST 用冻结留一同伴及已结束后续窗口比较异常组与中性对照，保留样本、参考种类和混杂限制。

#### Scenario: Unfinished future response or dominated peer
- **WHEN** 下一日未结束、同伴缺失、参考只含自身或事件/对照样本不足
- **THEN** 不使用未来值、不补分母，输出不足原因；巨量自身不能进入同伴基准

### Requirement: Separate elasticity liquidity and trend
系统 SHALL 分别提供正向异常弹性、精确金额流动性代理与残差持续趋势，不合成主观总分。

#### Scenario: Negative moves exact amounts and sparse history
- **WHEN** 全负向异常、超过浮点精度的金额或窗口缺数据
- **THEN** 负向异常不成为正弹性，金额排序保持精确，缺数据不填零；完整非合格与unknown分开

### Requirement: Require prior core identity for resilience
系统 MUST 在真实已发生负向冲击及完整后续观察上计算韧性，仅使用冲击前已知且仍有效的独立核心及固定正式参考。

#### Scenario: Later core or unfinished repair
- **WHEN** 股票事后成为核心或冲击后3日尚未结束
- **THEN** 不回填核心、未结束事件不产生修复评分；群体与个股修复分开

#### Scenario: No qualifying shock
- **WHEN** 数据完整但无注册负向冲击
- **THEN** 返回not_applicable，不把缺事件当零韧性或失败

### Requirement: Deliver repeatable auditable role reports
系统 SHALL 提供有界CLI/API/报告，六类证据各有窗口/可用时刻/样本/规则/独立排名，同分并列并显式限制未知能力。

#### Scenario: Repeated request and incomplete export
- **WHEN** 同一请求重复执行，或服务响应缺成员/角色/计数
- **THEN** 固定输入hash一致且不写业务数据；不完整响应导出失败，不发布成功摘要
