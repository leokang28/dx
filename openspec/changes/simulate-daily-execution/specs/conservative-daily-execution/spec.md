## ADDED Requirements

### Requirement: Immutable complete execution experiment
系统MUST冻结完整原主折、research/comparison/统计发布、轨道、执行政策、成本情景、资金和日历，保留全部B0双控制及B1—B6组件。

#### Scenario: Equivalent intent and changed policy
- **WHEN** 等价精确请求重试或同intent改变资金、成本、持有期、来源或任一情景
- **THEN** 前者返回原实验与首次时钟，后者冲突；不能改写原实验或静默删除失败折/模型

#### Scenario: Unsupported component and overlapping folds
- **WHEN** 原模型不可用或多个主折的日期重叠
- **THEN** 原组件和折全部保留，独立组合分别记账；不把不可用组件当现金零收益，也不相加重叠组合收益

#### Scenario: Execution policy registered after original test exposure
- **WHEN** 执行政策在原最终Test已曝光后才首次登记，或外部盲测事实不可核验
- **THEN** 继承原曝光证据并标记retrospective_execution，冻结本次情景不成为历史预注册；原统计资格不能自动授予执行资格

### Requirement: Decision time signals without outcome selection
系统MUST按原触发决策、冻结成员及原模式的知识截止形成订单，未来标签和执行结果不参与发单或分配。

#### Scenario: Label changes or later member confirmation
- **WHEN** 只改变未来标签、后来Core/角色或结果侧行情
- **THEN** 原信号、成员、预算和执行参数不变，结果行情只改变实际模拟成交与估值

#### Scenario: Historical computation and source availability
- **WHEN** 今天计算历史exploratory模型或缺当时可见来源
- **THEN** 保留实际计算/接收时钟与未核验限制，不将历史模拟称为当时实际执行或严格实时可用

### Requirement: Frozen complete raw daily inputs
系统MUST核验并保存实际使用的最小不复权OHLCV正文、原来源键/hash、接收时钟和拒绝事实，不用不完整研究投影补造行情。

#### Scenario: Original source row changed or disappeared
- **WHEN** 复读原清单时实际行缺失、正文变化或规范化结果冲突
- **THEN** 拒绝当前冻结单位且进度不推进，旧输入保持；不换用latest或把hash当正文

#### Scenario: New result date and incomplete quotation
- **WHEN** 后续执行会话尚无旧清单，或新取得日线缺open/volume
- **THEN** 经原只读适配器实际采集后封存来源；缺字段明确限制对应判断，不从close/amount推造值

### Requirement: Evidence based historical execution rules
系统MUST从可信适配器核验历史资格、价格/股数/结算、费用和公司行动覆盖；模型假设与来源事实分开。

#### Scenario: Missing history or caller asserted capability
- **WHEN** 只有当前ST/费用、因子不变、空查询，或请求自报verified事实
- **THEN** 不能生成历史Verified规则；无接入的实际族保持Missing/Unsupported，调用方不能提升资格

#### Scenario: Explicit absence and synthetic fixture
- **WHEN** 来源证实某区间无行动，或隔离测试给出完整synthetic制度
- **THEN** 前者保留实际完整覆盖证据，后者保留synthetic边界，均不因空列表默认取得真实能力

### Requirement: Finite cash budgets and frozen order timing
系统SHALL用决策时可用现金、原触发候选数和完整成员等分冻结预算，至少下一会话尝试买入。

#### Scenario: Unknown member and competing candidates
- **WHEN** 同日多个候选竞争资金且一个成员缺规则或无法成交
- **THEN** 总预算不超过原可用现金，未使用份额留现金且不重分配，原成员/拒绝分母保留

#### Scenario: Next day price and unfilled entry
- **WHEN** 次日开盘跳空或容量只允许部分买入
- **THEN** 按原现金预算求合法股数，不追加资金；该日未成交余额解除且以后不追买，不用触发日收盘成交

### Requirement: Shared security parent orders and attribution
系统MUST将同组合/证券/会话的候选买入合为母订单，共享容量和最低佣金，原预算比率只作内部归属。

#### Scenario: Overlapping candidates and minimum commission
- **WHEN** 多个候选同日买入同一证券
- **THEN** 母订单只扣一次对应最低佣金，真实股数只记一次；各归属现金/费用合计守恒且不突破原预算，不制造可独立卖出的分数股

#### Scenario: Exit and new entry target the same security
- **WHEN** 同证券当日有原到期卖出意图和新买入信号
- **THEN** 卖出按原固定顺序处理，新买入明确opposing_order_blocked；不内部净额抵消隐藏换手

### Requirement: Conservative daily price and lock constraints
系统SHALL按冻结的下一会话开盘不利模型判断成交，使用实际历史tick/涨跌停与完整OHLC，日线不能证明队列成交。

#### Scenario: Single price or touched directional limit
- **WHEN** 日线为单一价，或买入日high触及涨停、卖出日low触及跌停
- **THEN** 按固定保守规则拒绝对应成交，开盘封板包含在内；不能猜测日内开板或队列顺序

#### Scenario: Price outside observed range or unknown regime
- **WHEN** 滑点/冲击/tick后的价格超出实际高低或历史制度未知
- **THEN** 分别判为不可行或unknown，不能裁剪到有利价或假设普通制度成交

### Requirement: Complete shared daily volume capacity
系统MUST按实际股数和冻结参与率限制每组合/证券/日的买卖总量，保留全部请求、成交和拒绝。

#### Scenario: Repeated signals exceed capacity
- **WHEN** 多候选或多个到期批次争用同一证券日量
- **THEN** 容量只计一次，固定顺序分配，未满足量和原因保留；独立模型组合分别报告容量，不能合并称真实资金

#### Scenario: Missing volume or nonlinear affordability
- **WHEN** 日量缺失/零，或冲击、最低佣金、tick与合法股数共同限制数量
- **THEN** 缺失和零分开，有界整数搜索找最大可行股数，算术失败不伪装无成交；不逐股无界扫描

### Requirement: Exact fees and no duplicated price cost
系统MUST按冻结历史方向、基础、最小收费和舍入规则精确计算实际成交费用，滑点/冲击已包含价格时不得再次扣现金。

#### Scenario: Zero fill or missing fee evidence
- **WHEN** q=0或历史费用依据缺失
- **THEN** 前者没有成交费用，后者不默认零费率；不得生成没有依据的净收益

#### Scenario: Component rounding and partial exits
- **WHEN** 费用分项舍入、分摊或同一批次多次部分卖出
- **THEN** 母订单和全部归属行列金额一致，剩余成本留在未卖批次，最后清仓释放完整成本；无重复滑点扣费

### Requirement: Exact settlement and corporate action ledger
系统MUST区分可用/预留/待结算现金和可卖/未结算股份，按证实行动时序处理份额、现金应收、实际支付和特殊回收。

#### Scenario: Holiday and sale proceeds
- **WHEN** 建仓或卖出后跨节假日，且现金/股份尚未达到可用会话
- **THEN** 按冻结交易日与历史限制结算，卖出款至少下一会话复用；不按自然日或先花后结算

#### Scenario: Split dividend or unknown action
- **WHEN** 发生有证据的份额/现金行动，或缺必需覆盖、碎股/税额/回收事实
- **THEN** 前者精确更新原受益持仓及实际可用日期，后者记accounting_incomplete并冻结受影响交易；因子不得补造现金或股数

### Requirement: Fixed holding period and bounded unfilled exits
系统SHALL在建仓后第H个交易所会话开始退出，保留原到期日期并在有限尾期逐会话重试。

#### Scenario: Partial exit or repeated lower lock
- **WHEN** 退出仅部分成交或连续跌停阻止卖出
- **THEN** 原残量、成本和到期日期保留，不重置持有期；尾期结束为未平仓，不按期末收盘强制清仓

#### Scenario: Evaluation cutoff has not reached exit
- **WHEN** 评价截止早于原到期或尾期所需数据
- **THEN** 保留pending而非失败/成功；H=1表示建仓后下一交易所会话，停牌不暂停计数

### Requirement: Honest valuation and separate research returns
系统MUST分列原研究收益、模拟已实现/未实现结果、完整净值与已清仓现金，未知估值不删除持仓。

#### Scenario: Missing mark and later valid price
- **WHEN** 某日缺估值，后来价格恢复但历史行动仍不明
- **THEN** 原未知日不回填，行动不明不因有价恢复；只有完整后续事实才能恢复可定义估值

#### Scenario: Known no trade versus unavailable strategy
- **WHEN** 完整策略没有成交，或模型/执行事实不可用
- **THEN** 前者可保留现金零收益，后者收益不可用；不能用初始现金掩盖策略未知

### Requirement: Complete risk turnover and scenario comparison
系统SHALL保留全部折/组件/情景的收益、日回撤、双边换手、容量与候选/订单分母，披露未知和条件人群。

#### Scenario: Missing NAV inside the path
- **WHEN** 期间有未知净值或不完整折
- **THEN** 完整回撤/换手或全折比较明确不完整，已知连续段只能作诊断，不删除缺口后宣布稳定增益

#### Scenario: Adverse costs and unsupported baseline
- **WHEN** 预注册不利成本情景使收益恶化或必需对照不可用
- **THEN** 保留全部结果和范围限制，不挑最优情景、不借研究p值授予执行收益显著性

### Requirement: Joint bounded chronological work plan
系统MUST冻结全部输入页、折/情景/会话和8组件单位，联合限制行数、字节、来源访问、时间与总1024单位。

#### Scenario: Empty day or combined capacity exceeded
- **WHEN** 某日无信号，或各单项合法但联合单位/空间超预算
- **THEN** 零日仍有完整会话发布，超限明确拒绝；不能删日/折/成员/模型或拆成多个隐式资金重置任务

### Requirement: Atomic balanced daily publication
系统MUST在一个短事务中提交原会话的现金/股数/订单/成交/费用/状态与receipt/checkpoint，约束真实来源、所有权和前驱。

#### Scenario: Lost response concurrent commit and takeover
- **WHEN** 提交成功后响应丢失、同单位竞争或旧owner恢复
- **THEN** 等价重试返回原完整事实，无重复扣款/收费；旧owner拒绝，收据失败整日回滚

#### Scenario: Same root corruption and missing predecessor
- **WHEN** 原正文被改但hash未变，或缺明细/前驱/实际引用
- **THEN** 恢复和提交拒绝，不以hash或末条余额冒充完整账本

### Requirement: Durable bounded execution worker
系统SHALL复用原M1任务的领取、心跳、围栏、取消、总期限和首未提交单位恢复，不新增调度服务。

#### Scenario: Process killed during a day
- **WHEN** 实际进程在计算或提交边界被终止后新owner接续
- **THEN** 从首未提交会话恢复，原完整前缀不变，未提交资金效果不存在，成功重试没有新交易

### Requirement: Fixed complete interfaces and export
系统SHALL提供规则/规范化、运行管理和固定结果CLI/HTTP、完整中文账本报告及有界原子导出。

#### Scenario: Partial cancelled prefix and output failure
- **WHEN** 读取部分/取消后发布或导出尾页损坏、网络/本地输出失败
- **THEN** 固定上下文和全部未知/未成交保持，失败不替换旧报告，公开响应无owner凭据；输出失败不回滚或重复已提交交易

### Requirement: Separate synthetic and actual acceptance
系统MUST以独立手算和专用PG验收完整支持路径，并用实际来源验证全部原范围、缺口、重复、旧行保持和备份恢复。

#### Scenario: Synthetic profit and actual missing history
- **WHEN** 合成完整交易获利而真实规则/费用/行动缺失
- **THEN** 合成只证明工程契约，真实净收益保持不可用；报告不能宣称真实交易价值或预测资格
