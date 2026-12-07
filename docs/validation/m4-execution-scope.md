# M4成交模拟：实施前范围与来源复核

2026-12-01。依据[总体设计](../../design.md)§12、[实施计划](../implementation-plan.md)M4-D1—D3、[M4阶段设计](../m4-design.md)和[数据源契约](../data-source-contract.md)。本记录核对后续开发必须满足的行为及现有可复用边界；独立[成交模拟设计](../../openspec/changes/simulate-daily-execution/design.md)及[47项任务](../../openspec/changes/simulate-daily-execution/tasks.md)已准备，均未实施。代码顺序仍为基准比较、统计验证、成交模拟。

## 必须交付的范围

| 规划项 | 可观察的完成条件 | 必须保留的限制 |
|---|---|---|
| M4-D1 历史交易限制与成交资格 | 绑定原决策时点、历史交易日及实际证券范围；逐笔保留允许、拒绝、未知和原因；明确一字板、开盘涨停买入及跌停卖出的处理 | 有日K不等于知道历史ST或所有买卖资格；未知制度、限价或成交路径不得默认成交 |
| M4-D2 费用、滑点和容量 | 冻结有依据的历史费用版本及模型假设，精确核算实际模拟成交、费用、现金和持仓，限制可使用的成交量容量 | 不以当前费率回填历史；日总成交量不能证明某一日内时点必然可成交；因子变化不能替代公司行动账本 |
| M4-D3 统一执行比较 | 各原基准采用同一声明执行规则、成本和资金约束，分别报告研究收益与模拟执行结果，并保留完整候选、失败及范围差异 | Common与Detector分母仍分开；不支持模型或未成交样本不能被删除以改善结果；模拟成功不授予预测或实盘资格 |

产品范围保持盘后日线与新闻，不增加分钟、逐笔或盘口前置。日线模拟只能表达明确注册的假设和受支持范围，不能展示无法从日线识别的日内路径。

## 已核实的代码边界

| 现有能力 | 代码证据 | 后续使用边界 |
|---|---|---|
| 不复权OHLC、股数和人民币量额的来源映射 | [market_source.rs](../../src/infrastructure/market_source.rs) | `SourceDaily`保存nullable字符串，`map_daily`沿原不复权契约；不要使用复权坐标作为模拟成交价 |
| 有界原始读取与实际采集时钟 | [direct_market.rs](../../src/infrastructure/direct_market.rs) | 原只读快照、原始投影指纹、来源键、拒绝记录和真实读取时间可以复用 |
| 持久直读输入清单 | [direct_inputs.rs（领域）](../../src/domain/direct_inputs.rs)、[direct_inputs.rs（仓储）](../../src/infrastructure/direct_inputs.rs) | `CapturedUnit::from_daily`和`direct_input_member`保存主键、指纹及拒绝事实；不保存每行完整OHLC正文，不能把清单hash当作行情数值 |
| 按原清单复读实际正文 | [direct_sources.rs](../../src/infrastructure/direct_sources.rs)、[DirectSource端口](../../src/application/direct_inputs.rs) | `reread`使用原证券/日期键，逐行比较原始正文hash及接受/拒绝结果；缺行返回`source_record_missing`，变化返回`source_changed` |
| M1分析用行情投影 | [market_series.rs](../../src/domain/market_series.rs) | `MarketObservation`只有close、amount、adj_factor与来源引用，不能直接满足完整OHLC/volume成交判断 |
| M3结果用行情投影 | [outcome_inputs.rs](../../src/domain/outcome_inputs.rs) | `OutcomeQuote`为raw_close、adj_factor、amount_cny及证据；无开盘、高低价及股数，不能从结果摘要补出这些字段 |
| 公司行动及特殊估值的明确缺失 | [outcome_sources.rs](../../src/infrastructure/outcome_sources.rs) | 当前实际适配器将`actions`、`special`设为`None`；这不是“无公司行动”或“可正常估值”的证明 |
| 单锚点份额的研究核算 | [outcome_holdings.rs](../../src/domain/outcome_holdings.rs) | 可以参考其受检算术和缺失语义；`OutcomeHolding`不是有限现金、交易份额、结算和多批持仓的模拟组合，不应直接冒名复用 |

上述结论来自当前实现和既有来源契约，本轮未重新查询源库，也未发现或接入新的历史制度、公司行动或费用来源。

## 接入时必须解决的具体问题

1. **完整数值从何而来。** 对明确选中的原输入单元优先复用`DirectSource::reread`；原来源键、正文指纹、规范化和拒绝结果必须核对。仅有旧分析投影时，不能填造open/high/low/volume。已具备完整封存正文的路径可以直接核验该正文，但必须先证明它实际存在。
2. **保存什么才能复算。** 首次执行前冻结模拟实际使用的最小完整输入及原来源引用；不要求镜像全部历史源库。保存hash不能恢复未保存的正文，来源缺失/变化不能悄悄换成最新值。源库读取应在目标库短写事务之外完成。
3. **哪些时钟不能混用。** 决策只能消费原触发时点可见的模型、成员和信号；后续行情用于执行结果评价，必须独立冻结评价截止和实际可用时间。后来得到的执行结果不能倒流选择历史仓位或参数。
4. **有限资金与重叠归属。** 模拟设计须明确资金、持仓、成交单位、结算、重叠候选中的同一证券、手续费分摊及固定退出规则；不能把多次独立满仓研究收益相加成一个组合收益。
5. **未知如何影响账本。** 缺历史制度、公司行动、价格或回收依据必须留下可识别状态及完整分母。未成交、没有触发、模型不可用和估值未知不能都显示为零收益；未能卖出也不能按期末价格默认已经清仓。
6. **如何验证统一规则。** 支持路径用标记synthetic的完整规则/行情夹具独立手算；实际来源按真实能力验收，保留拒绝和缺口。并发、原子记账、接管、取消、重复、导出和恢复复用现有M1任务边界，以专用PG验证。

成交价规则、资金分配、退出/结算、费率证据格式和联合工作量上限已写入独立OpenSpec设计，须在各任务实现和验收时落实。本记录不预设未经核验的费率或历史制度，也不将上述准备登记成完成。原“约18—30个小任务”由实际拆分的47项修正，新增明确了完整账本、持久恢复与交付验收粒度；功能依据仍为M4-D1—D3。
