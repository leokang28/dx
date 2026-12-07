# M1 复权因子代码证据

日期：2026-11-18。用户指定只读检查 `/home/ksleo/code/touyan/touyan-be`；未修改该项目、未运行其业务或迁移。

## 已观察到的合同

- source registry 的 stock 条目指向 stock_daily 且 hasAdjustmentFactor=true。
- external-market-data.service.ts 的 mapDailyPrice（当前 1942 行起）要求当日 adj_factor 为有限正数，将当日 OHLC 分别乘该因子；mapWideMetricPricePoint（1775 行起）使用同一规则。
- strategy-risk-price-fact.entity.ts 明确标注后复权价格为 close/settle × 当日 adj_factor，逐日冻结。
- 2026-10-04 设计说明分析指标使用 raw×factor；前复权展示须另外冻结末日因子；不能把展示坐标写回成交事实。

## 本项目采用范围

ReturnPolicy 将采用版本化的 source_back_adjusted_close_change：P_t=C_t×F_t；r_t=P_t/P_prev−1。币种 CNY，F 为无量纲正数；每行使用自己的当日因子，缺失/非正/非有限/超精度或不连续交易日拒绝收益。价格和因子从精确原串解析；原始 OHLC 不变。该公式用于同一已确认来源的探索性研究，不等于独立公司行动账本核验，也不冒称可成交或已计费用收益。

外部源码证据说明现有消费者契约；后续还须在 market 1.2/1.5 核对真实因子变化日期、数值参考和边界，再标记这些任务完成。行业及股本单位仍未由此获得历史资格。

## 读取文件指纹

- `src/infrastructure/persistence/external/external-market-data.service.ts`：`b06cab7398602321b7ea9842ff6e312cf9061d1edf987d0f52a5dd514508fb5a`
- `src/infrastructure/persistence/external/external-market-source.registry.ts`：`f8651bd1d9c2d6f6ede09d693687aed2c4dbda752032751c07f7bef18e9d067b`
- `src/domain/entities/strategy-risk-price-fact.entity.ts`：`2103a8d02ee76ff41303bc4efd2f8fd3a35b15b3517403610ed103c717f7610a`
- `openspec/changes/archive/2026-10-04-align-etf-allocation-backtest-methodology/design.md`：`cee471bf18edccde441994a4ef0180982f9ddf933eb2f50ebac226121967f7cb`


## 真实数值参照（2026-11-18）

使用只读、固定窗口查询 13 只证券 2026-06-01 至 2026-11-18 的 1495 行，发现 19 对相邻来源行的因子变化；不是全市场公司行动审计。夹具为 `tests/fixtures/m1-factor-jumps.json`，由独立 Python Decimal（80 位）按上述公式生成 12 位 half-even 参考值，后续 Rust 核对使用同一原始字符串，绝不覆盖原价。

示例：000001.SZ 的 2026-09-23 收盘 11.6、因子 159.4481980278；次日收盘 11.3、因子 162.9459164058。原价变化 -0.025862068965…，来源因子调整后的价格变化 -0.004492996212。此样本证明因子不能忽略，不凭因子数值推断具体分红金额或独立确认除权事件；来源消费者契约与来源数值计算分别留证。
