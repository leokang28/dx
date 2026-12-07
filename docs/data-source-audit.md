# M0 来源审计（进行中）

核验时间：2026-11-18。凭证来自本机 `.env`，不记录连接地址、账号、密码。仅执行只读查询；连接设置 `default_transaction_read_only=on`、查询/锁超时。工程迁移与测试不使用来源连接。

## 新闻来源

已连接 PostgreSQL；仅检查 `public.news_*`。可见表：`news_article`、`news_ingestion_state`、`news_ingestion_attempt`、`news_history_state`、`news_history_attempt`、`news_scan_task`。

`news_article` 有 `source/source_item_id` 唯一约束、稳定 `public_id`、title/content、published_at/source_modified_at/created_at/updated_at（均 timestamptz）、content_hash、change_sequence/first_sequence。索引支持 `(change_sequence, public_id COLLATE "C")` 和 `(published_at DESC, public_id COLLATE "C" DESC)` 的有界扫描。

| 能力 | 当前状态 | 证据与限制 |
|---|---|---|
| 终稿正文与身份 | supported（当前约定） | 用户于 2026-11-18 确认每条新闻均为稳定终稿；来源身份唯一约束、正文及原始字段保留已实测 |
| 终稿公开时间 | supported（用户确认的业务契约） | news-final-row-v2 使用 published_at；source_modified_at/updated_at 不改写正文公开时间 |
| 系统接收时间 | supported（本项目接入后） | 本项目数据库赋值；来源 created_at 不替代过去已收到的证据 |
| 发布/修订/撤回流程 | 不适用（当前终稿源） | 用户明确无需考虑，不再作为 P0 阻塞项，也不伪称来源有这些日志 |
| 有界遍历与恢复 | supported（已实现范围） | 按 published_at/public_id 键集分页，批次续读、重复去重、失败保留游标；迟到终稿通过同窗口从头重扫补入 |
| 采集覆盖 | partial | 仅声明当前查询窗口及实际采集证据；分页耗尽不证明全市场覆盖或未来不会再补入该窗口 |
| 证券范围/日历 | unsupported（news_* 范围） | 当前新闻表不提供权威证券状态或交易会话 |

终稿假设的依据是用户业务确认，证据标识为 `user-confirmed-final-news-v1:2026-11-18:published_at`。historical_public 按终稿发布时间加冻结延迟读取；strict_live 仍从本系统真实首次采集起使用。事件发生时间缺失继续保留未知，不借其推断公开时间。

旧 news-current-row-v1 的“不具备历史公开资格”是确认前的保守解释，保留原记录用于复现；新解释以新 parser_version 追加。当前不使用 change_sequence/stream_epoch 做增量控制，相关修订序列保证不再是验收条件。整个 G0-B 仍取决于行情、参考数据与政策的独立条件。

## 行情来源

已连接 PostgreSQL/TimescaleDB。首次读取配置漏看转义注释导致认证失败；按用户说明将 EXTERNAL_DB_PASSWORD 中 `$$` 解码为一个 `$` 后连接成功，凭证本身无需修改。接入配置加载须显式遵循这条来源约定，不对其他密码擅自转换。

确认有 `stock_daily`、`stock_minute`、`stock_info` 和 `tradingdays`。日线/分钟表 `time` 是无时区 timestamp，OHLC/amount 为 double precision、volume 为 bigint；没有逐版本发布时间/接收时间列。证券表是当前状态，含 list_date/delist_date/status/updated_at，没有历史 ST/停牌版本。日历仅有 days/tradingdays/updated_at，没有交易所或交易时段列。

结构本身只证明可读取行情；时区、单位、正常交易范围及不复权价格已由下述用户最终约定确认。不得将数据库 double precision 当作可恢复的原始精确十进制；需要保留来源类型及表示证据，内部字符串精确校验不能消除源端既有误差。历史版本与完整覆盖仍有限制，G0-B 未通过。

## 待完成

2026-11-18 用户确认：time 使用 Asia/Shanghai；amount 为元、volume 为股；tradingdays 为沪深北共用交易日。价格经历口头更正，最终明确“价格是不复权，说错了”，覆盖此前前复权说法。当前 price_basis=raw，状态 supported（用户确认来源契约）；不再要求额外证明才能实施日线映射。OHLC 原样接入，不乘除 adj_factor，因子保留为未解释原始证据。

初次有界样本日线日期为 2026-11-17，交易日表包含未来日期及非交易日 null；证券表有“在市”“退市整理”等当前状态。来源列没有注释。分钟标签对应区间起点还是终点仍未确认，首期只接日线。正常会话时段已按下文公开规则核验并接入；历史临时变更证据仍需独立补齐，不能把共用交易日自动扩展成完整历史会话证据。

有界样本字段对照、时间语义/覆盖核验、真实适配器、增量恢复测试、证券和日历验证、生产政策冻结及重复回放。第 9 组任务不因本文件存在而自动完成。

## 2026-11-18 补充只读核验

查询使用来源现有索引、LIMIT 1 及 5 秒 statement_timeout。以下是当前表边界，不证明边界之间全覆盖，也不证明这些历史数据在过去已被本系统获得。

| 项目 | 实测结果 | 使用限制 |
|---|---|---|
| 新闻最早/最晚发布时间 | 2021-01-01 00:01:32 至 2026-11-18 15:02:06（+08） | 最新正文的原文日期范围，非完整修订历史 |
| 日线 time 边界 | 2020-01-02 至 2026-11-17 | 无逐版本公开/接收时刻，不能用日期替代历史可用时间 |
| 分钟 time 边界 | 2026-01-05 09:30 至 2026-11-17 15:00 | 起止标签语义未核验，暂不启用 |
| stock_info 当前状态 | 在市 5451、ST 127、*ST 139、退市整理 15 | 可识别当前标签，不证明历史 ST/停牌或已退市证券全集 |
| tradingdays 边界 | 2000-01-01 至 2026-12-31；9862 日期行、6543 非空 tradingdays | 非空计数不是已核验的会话数，仍需检查列含义及会话规则 |
| 行情分页键 | daily/minute 的 (time, code) 主键，另有 (code,time DESC) 索引 | 可做有界键集遍历；行原地修订不会自动变成历史版本 |
| 新闻采集状态 | news_ingestion_state 有 stream_epoch/change_sequence/checkpoint_sequence 等 | 不能只凭字段名假设与文章游标的事务保证；无需写入上游任务状态 |

复权辅助核对（volume=股、amount=元由用户确认）：000001.SZ 的 2020-01-06 / 2024-01-05 收盘为 17.07 / 9.27，对应 amount/volume 为 17.143701 / 9.302265，落在当日 low/high 内；000002.SZ 同两日收盘为 31.51 / 9.99，对应均价为 31.493167 / 10.025176，也在当日价格区间内。该样本结果与用户最终确认的不复权口径一致；接入依据是最终业务契约，不是单凭均价推断。因子方法和公司行动独立核验，当前不参与价格换算。

新闻来源是 PostgreSQL，只读页查询有连接/语句超时和有界条数；未观察到 HTTP 式限流协议，不能虚构 429/Retry-After。当前无来源负载配额证明，采用单连接、手动触发的有界读取，不做无界全库扫描。行情价格已确认不复权；历史参考数据仍限制相应验收。终稿新闻不再要求修订/撤回保证；已收到 endpoint，后续不再重复索要。

## 继续推进：当前采集与最终能力分开

证券当前表已实现 Rust 只读适配；原始行保留 code/name/symbol/exchange/type/industry/status/list_date/delist_date/updated_at。状态生效时间以本库首次接收为准，上市日不冒充当前状态历史起点。真实 8 条样本、重复复用及未知停牌标记见 [G0-B 记录](validation/m0-source.md)。历史能力仍为 partial。

行情已实现 stock_daily 原始页采集，数值读取为 PostgreSQL round-trip 字符串；所有 double precision 字段额外保存 float8send 十六进制字节。这保存的是数据库已有值，不是恢复供应商写库前的十进制。原始证据、批次、游标原子追加；独立原始区不会直接进入标准化行情或研究清单。真实 8 行和重复/续页验证已完成。价格和量额范围确认后，新增 source-market 标准化入口，复用同一原始投影；正常日线按不复权映射，历史可用性仍按实际采集证据判断。

同工作区 `/home/ksleo/code/stocks-strategy/README.md:14` 明确将 stock_daily OHLC 解释为原始价格，并使用 raw_price × adj_factor 计算后复权；`src/market_data.rs` 实现与之相符。`/home/ksleo/code/touyan-be/docs/integrations/external-market-database.md` 将这一表族描述为 iFinD 数据。它们是下游消费约定与 schema 快照，仅作为旁证；本来源 price_basis=raw 的 supported 状态依据用户最终确认。

### 会话规则核验（2026-11-18）

- 上交所 [2026 年修订通知](https://www.sse.com.cn/lawandrules/sselawsrules2025/stocks/exchange/c/c_20260424_10816482.shtml) 载明自 2026-07-06 施行；已核对附件 1 和暂缓附件 3。[正文](https://www.sse.com.cn/lawandrules/sselawsrules2025/stocks/exchange/c/10816482/files/e3a3b98e36894edca77841837936e006.docx) §2.4.2 区分开盘集合、连续、收盘集合竞价；§3.7.2 的盘后固定价格时段为 15:05–15:30，§3.7.10 规定其量额在结束后计入日总量。暂缓附件不包含该盘后章节。
- 深交所 [2026 年规则正文](https://docs.static.szse.cn/www/lawrules/rule/trade/current/W020260424690713155663.pdf) §3.6.3 同样列出 15:05–15:30，§3.6.10 说明盘后量额计入日总量。[发布通知](https://www.szse.cn/lawrules/rule/trade/current/t20260424_620190.html) 经直接读取核对，施行日期为 2026-07-06；该通知没有上交所式的暂缓附件。
- 北交所 [2026 年发布公告](https://www.bse.cn/jygl_list/200028217.html) 则明确将 §3.7.1–3.7.10 的施行时间另行通知；不能因为正文存在盘后时段，就认定已经启用。后续公告与历史规则仍需按研究日期核对。

上述为确认前的规则核验。用户随后于 2026-11-18 明确日线量额仅包含正常开盘时段二级市场交易，不含大宗交易；结合对正常开盘时段的确认，当前来源范围排除盘后交易。该项现为 supported（用户确认的来源契约），不再要求写入端另行证明是否含盘后/大宗量额。正常竞价会话结束采用 15:00；实际发布/接收时间独立记录。

已实现 calendar.postgres/calendar-regular-row-v1，读取 tradingdays 的显式开休市日期，按沪深北各自 2026 规则生成正常竞价时段（含集合竞价与午休间隔）。接入限定在已核验的 2026-07-06 至 2026-12-31，每次最多 7 天；不会将当前规则外推到 2020 年。原始日期行、规则 URL 与用户范围约定共同保存。来源 updated_at 尚不证明历史公告时间，批次明确保留历史公告/临时调整证据限制；这与已解决的量额成交时段口径分开。


## 稳定日线及历史状态最终确认（2026-11-18）

用户确认 stock_daily 为收盘后发布的稳定日线，不会删除；按所回答的完整问题约定，历史行不再修改或删除。当前接入不要求行情变更日志/CDC/删除补偿，验收采用分页、去重、失败续读及迟到窗口补扫。准确发布时间仍未知，未把收盘时刻升为可信发布时间。

使用 `examples/source_capability_audit.rs` 再次对两库执行有界、只读的关系/列/触发器/发布配置检查，原始元数据证据在 `.local/source-capability-audit.json`。行情库只发现当前 stock_daily/stock_minute/stock_info/tradingdays 及港股同类表，未找到历史 ST/停复牌版本、历史行变更日志，四张 A 股表没有用户触发器或逻辑发布。另一库的相关元数据未补足上述能力；未读取其他业务表的记录。用户进一步确认没有其他历史 ST、停复牌或退市状态来源，因此这些能力明确为 unsupported，不能通过当前字段推断历史。

stock-daily-final-row-v2 追加终稿解释，原始哈希身份、首次采集和旧 v1 解释不变。exploratory 可使用明确标记 unverified 的正常竞价收盘锚点进行流程复核；strict_live 和 historical_public 的可信时间要求保持原规则。

## 日 K 完整性补充与最新行情实查（2026-11-18）

用户确认“数据不可能缺某天的日 k”，并指出有行情可证明当日未退市。接入将此作为来源完整性的业务约定，不再因缺历史证券状态阻止 P0；当日行情证明当日交易，但最后交易日期不等于法律或制度上的退市日期，也不直接推断 ST/停牌。

`cargo run --locked --example source_daily_coverage -- .env .local/daily-coverage-by-exchange-20261118.json 2026-11-16 2026-11-17` 已完成只读查询：最新日线为 **2026-11-18**（表中午夜标签）；11 月 16 日和 17 日完整日线名单分别为 **5579、5580** 证券。早先审计的最新日期 11 月 17 日是当时结果，本次已观察到新交易日。

| 证券 | 当前表标签 | 最后一条日线日期 | delist_date |
|---|---|---|---|
| 000001.SZ / 000002.SZ | 在市 | 2026-11-18 | NULL |
| 000010.SZ | *ST | 2026-11-18 | NULL |
| 000016.SZ | *ST | 2026-10-22 | NULL |
| 000005.SZ | ST | 2024-04-25 | NULL |
| 000023.SZ | ST | 2024-08-30 | NULL |
| 000004.SZ | 退市整理 | 2026-07-13 | NULL |
| 002731.SZ | 退市整理 | 2026-11-12 | NULL |

这说明当前标签和空退市日期不足以替代交易事实。范围应逐日从 stock_daily 取得，不按当前标签排除历史股票；已不再有行情的股票仍可出现在其历史交易日名单。两个日期的完整名单、交易所划分和实际查询时间保存在上述本地证据文件，随新运行政策冻结。没有更改来源库或用户 env。
