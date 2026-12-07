# M0 真实来源验收 G0-B（已声明日线范围通过）

日期：2026-11-18。两个 PostgreSQL 来源已只读接入，**G0-B 已在稳定新闻、不复权日线、来源逐日交易范围与探索性回放范围通过**。完整来源名单与本地局部采集分开核算，补录不改变旧快照；严格历史研究资格、历史制度属性和全量导入未被宣称通过。最新证据见本文末尾“逐日交易范围验收”；逐项状态见 [P0 完成审计](p0-completion-audit.md)，来源依据见 [来源审计](../data-source-audit.md)。较早记录按时间保留。

## 终稿确认前的新闻接入证据（v1 历史记录）

新闻连接只读、单连接、有超时。执行 Rust 命令 `source-news`，窗口为 2026-11-17 00:00 至 2026-11-18 00:00（Asia/Shanghai），单页 4 行：

| 操作 | 批次 ID | accepted / duplicate / quarantined | 状态 |
|---|---|---|---|
| 首页 | `8e6167b8-045d-410b-85a0-7ec1c18a5932` | 4 / 0 / 0 | partial，未耗尽 |
| 重复首页 | `3ef64465-b7ea-4c67-b6b5-57bc9c01d0ec` | 0 / 4 / 0 | partial，原版本复用 |
| 按首页批次续页 | `aec79206-277b-4404-8aca-8c452949a73b` | 4 / 0 / 0 | partial，未耗尽 |
| 2010-01-01 至 01-02 的当前表空查询 | `9059d142-e823-41a6-879a-8e753b876d43` | 0 / 0 / 0 | partial，exhausted=true；不证明历史新闻为空 |

以下为终稿确认前的 v1 验收，保留用于追溯，不代表当前适配器资格。该次本地库共有 8 个真实新闻来源版本。SQL 逐字段核对：title、body、source_url、原文发布时间与保留原始投影一致；逐版本 publication_trusted=false、first_seen_trusted=false、source_order=NULL；本系统采集时间晚于原文时间。原始 JSON 原样保留，包含上游文章身份、内容哈希及 change_sequence/first_sequence，未将后两者猜成可靠修订顺序。重复拉取没有新增事实版本。

每批明确记录 `current_rows_only_revision_deletion_and_coverage_unverified`。严格模式只能从本系统实际接收起使用；没有当前正文版本公开时间证据，因此 historical_public 不具备资格。不能把这 8 条新闻解释为原日期系统实际见过的输入。

最初在容器中照用宿主机回环 endpoint 的两次连接失败，已按 failed/transport 保存，未当作成功空数据。核实地址属于宿主机回环后，改用 `scripts/source-news-local.sh` 在宿主机运行 Rust 读取器，目标仍为本项目 Docker 数据库。没有修改用户 `.env`、没有发布额外端口或向上游写入。

## 终稿新闻契约验收（v2，当前有效）

用户于 2026-11-18 明确每条新闻为稳定终稿，不考虑新闻发布、变更流程。`news-final-row-v2` 使用 `user-confirmed-final-news-v1:2026-11-18:published_at` 记录依据，以 published_at 作为终稿公开时间；修订/撤回日志和其序列保证不再是本来源 P0 条件。

| 操作 | 批次 ID | accepted / duplicate / quarantined |
|---|---|---|
| 原窗口首页，追加 v2 解释 | `07311407-77ee-4bac-bf55-e081ce7977ea` | 4 / 0 / 0 |
| 重复首页 | `05641023-1885-4074-a18a-c4867c88295b` | 0 / 4 / 0 |
| 按首页批次续页 | `d52ea477-804c-4156-bfa0-3da8f551dd94` | 4 / 0 / 0 |

SQL 核对：仍为 8 个原始来源版本；v1 与 v2 各 8 个派生解释；v2 的 8 个 publication_trusted=true 且公开时间均等于原始 published_at；8 个 first_seen_trusted=false，范围内缺 v2 解释的原始版本数为 0。新解释复用原始版本首次 ingested_at，没有伪造过去已收到的记录。重复批次完全复用 v2 revision_ids；旧快照哈希保持不变。

这些终稿具备按 published_at 加冻结非负延迟进入 historical_public 的时间资格；strict_live 保持真实首次采集边界。批次现在使用 `final_news_window_coverage_unverified`，partial 只表示来源窗口覆盖尚未整体核验，不再表示缺新闻修订或撤回日志。

数据库测试还验证失败批次不前进、重连后按批次续读、晚入库终稿从窗口起点补扫并去重，以及旧解析内容/首次采集不被升级修改。任务 9.4.3、9.5 已完成；整体 G0-B 仍需行情、历史参考数据和政策验收。

## 证券当前状态接入

`source-security --limit 4` 使用独立只读来源连接，写入本项目应用库：

| 操作 | 批次 ID | accepted / duplicate / quarantined |
|---|---|---|
| 首页 | `43594985-49b6-41db-b8a5-4b17b33ea2f9` | 4 / 0 / 0 |
| 重复首页 | `7db51103-cae9-42d7-935d-5f4cae67b915` | 0 / 4 / 0 |
| 续页 | `424d756f-68bf-475a-be01-a44a62a3f116` | 4 / 0 / 0 |

SQL 核对 8 个 source/security 版本的 valid_from 均等于各自首次 ingested_at，8 个 suspended 均为 NULL；重复批次复用原版本 ID。原始字段完整保存，状态不从 list_date 起回填，updated_at 不视为可靠公开时间。所有批次为 partial，限制 `current_security_only_history_and_suspension_unverified`。

## 行情原始证据采集

`source-market-raw --from 2026-11-16 --to 2026-11-18 --limit 4` 按来源本地日期和 `(time,code)` 读取。这些批次生成于时段确认前，当时未设置 price_basis 或会话终点；目前正常交易时段已确认，原始记录保持不变：

| 操作 | 批次 ID | accepted / duplicate |
|---|---|---|
| 首页 | `ba2267e6-0828-4f4f-b567-3cb4a033a756` | 4 / 0 |
| 重复首页 | `cf3397ff-f3d2-4612-af7a-139c8253c699` | 0 / 4 |
| 续页 | `53712ff2-4225-4b40-95a0-2b60b78f80e0` | 4 / 0 |

本库 8 行原始证据的 SHA-256 重新计算均匹配，均包含 float8_bits；重复首批的 capture_ids 完全相同。真实标准化 market_bar 数量仍为 0，说明未核验的原始值没有冒充可研究行情。所有批次为 partial，限制 `raw_only_price_session_and_revision_history_unverified`；非完整变更日志，未声称能捕获两次查询之间被覆盖或删除的版本。

迁移 0014 仅新增独立的原始证据/批次/成员表；未改动旧事实或政策。更新后的 Docker `/health/ready` 为 ready。旧运行 `56fa5b31-538f-440f-8b23-cba582bd3d26` 在 `2026-01-05T07:00:00Z` 的快照哈希仍为 `6a6bd7ff27c3c3a1413e32f0d4d987187ddbccfa027ae179339a6ce361e42c38`。

## 正常交易日历接入（当前有效范围）

用户确认日线量额为正常开盘时段二级市场成交，不含大宗交易；依据正常交易时段范围排除盘后交易。契约 `user-confirmed-regular-auction-v1:2026-11-18` 已写入规则证据，正常竞价会话以当地 15:00 结束，未借此推断复权方式或数据实际发布时刻。

`source-calendar --from 2026-11-13 --to 2026-11-17` 只读查询 tradingdays：

| 操作 | 批次 ID | accepted / duplicate / quarantined |
|---|---|---|
| 4 日期×沪深北首次导入 | `9cbb9ffc-08e7-4782-88d8-e0905770cafa` | 12 / 0 / 0 |
| 重复窗口 | `7826a4dc-06fe-4c27-a2d8-f0ef1477d9b0` | 0 / 12 / 0 |

SQL 验证：6 条开市日历各含 4 个正常竞价时段，末端均为 Asia/Shanghai 15:00；6 条休市日历无时段；全部 publication_trusted=false，未把来源 updated_at 冒充公告时间。原始日期行、规则 URL、规则版本与来源范围约定可追溯；两批均为 partial，限制 `regular_calendar_publication_and_exception_history_unverified`。

适配器按已核验规则支持 2026-07-06 至 2026-12-31，单次最多 7 天，不外推更早制度或历史临时停市。范围内接入已完成（9.7.1/9.7.2）；历史公告时间证据和模式资格仍由冻结政策判断。新行情原始批次 `ed632743-ba7c-46f3-ac21-005df3f2e948` 已使用 `raw_only_price_and_revision_history_unverified`，重复的 4 行全部复用，不再声明成交时段未知；旧不可变批次保留原标记。

全量 70 项测试通过。新增回归还证明缺日期时失败，且数据库中失败批次 exhausted=false；修复了此前公共批次落库仍使用输入 exhausted 标记的问题。合成时点测试证明 14:59:59 不能读取当日完整日线，15:00 仍须通过实际可用时间检查。

## 不复权日线验收（最终价格契约）

用户最终更正 OHLC 为不复权，覆盖此前前复权说法。`stock-daily-raw-row-v1` 使用既有 raw 类型，价格不乘除 adj_factor；量额为股/元。使用来源只读连接，保留原始 round-trip 文本及浮点字节，未增加前复权专用迁移，也未写入任何前复权真实事实。

窗口为 `[2026-11-16,2026-11-18)`，每次 4 行：

| 阶段 | 标准化批次 | 接受 / 复用 / 隔离 |
|---|---|---|
| 首页 | `80f437e6-db56-469e-8f81-997368460229` | 4 / 0 / 0 |
| 首页重复 | `b6819ba9-c325-4287-bafb-576f0cb96f00` | 0 / 4 / 0 |
| 续页 | `3e16c4dd-14cd-497a-a7ea-8d785a20756a` | 4 / 0 / 0 |
| 封存后的下一页 | `1310872e-55d0-4b6f-b07f-4726ca674752` | 4 / 0 / 0 |

12 条均为 raw、factor_version=NULL；SQL 对照全部 12 条的 OHLC/volume/amount 均等于原始行，12 条均保留浮点字节。示例 000001.SZ 的 open=12.06、close=12.3、volume=217012966、amount=2645742573.89；原 adj_factor=162.9459164058 只留证据。区间为 2026-11-16 当地 09:15–15:00，实际首次标准化采集为 2026-11-18T09:54:55.505992Z，没有回填到行情日。

这些页尚未耗尽来源窗口，且均声明 `daily_publication_and_revision_history_unverified`；partial 不表示价格仍未知。缺值和超精度隔离、失败游标保持、迟到/变化窗口补扫、旧版本不改写已在独立 PostgreSQL 测试中验证。73 项测试、fmt/Clippy 通过；源库没有进行写入测试或变更。

## 真实采集上下文与重复读取

`examples/m0_source_check.rs` 只访问本项目数据库，调用现有封存/时点读取/快照函数，不访问外部库。冻结上下文用于 strict_live 采集验收：来源解析器明确固定，日历绑定实际导入版本；证券范围为未知，quality=null，不编造覆盖分母或生产阈值。延迟字段为 0 仅表示该采集验收不叠加模拟延迟，strict_live 仍由实际采集边界决定；这不是历史来源延迟测量。

- 数据版本：`1796a938-352d-48bb-af70-e006cbf1665c`，36 个真实版本（新闻 8、行情 8、当前证券 8、日历 12）。
- 固定读取时点：`2026-11-18T09:58:00.125150Z`；16 条新闻/行情观测。
- 输入内容哈希：`38095e824d0cd35c35a67558555a082460736833223d2da4d58ada2dce1b0a19`。
- 清单内容哈希：`5947919a6cadde1a0ab5d56758c92107d8b9f078a15eab81d9a9b130c6092b0b`。
- 追加上表最后 4 条行情前后，两次独立进程重读得到相同完整快照及输入哈希。
- 质量结果：`unknown`、`research_blocked=true`，原因是 `missing_quality_policy`、`unknown_universe`，provenance=source。

证据文件位于 `.local/source-capture-check/`：seal.json、dataset.json、context.json、snapshot.json、verified.json。已完成 9.8.1/9.9.1。此处是已采集真实输入的固定时点复核，没有创建日收盘回放运行，也不声称重建采集前的历史输入；历史 G0-B 仍按下表验收。

## 日 K 完整性确认前的门槛（历史记录）

| 任务 | 未完成原因与下一步 |
|---|---|
| 9.6.3 历史证券范围 | 用户已确认没有其他历史 ST/停复牌/退市数据；当前态不可补造历史，现有硬门槛仍未过 |
| 9.8.2 真实研究政策 | 采集验收上下文已冻结；历史研究的延迟、覆盖分母和质量阈值尚缺依据，quality=null 不冒充已验收的生产政策 |
| 9.9.2 真实历史回放 | 当前采集时点已完成真实快照复核；尚未具备历史公开时间/证券范围和研究政策，不能将采集前的历史输入重建标为通过 |

该轮 M0 保持未完成。后续用户确认日 K 不漏日，逐日交易名单与质量核算提供了新的可验证范围，当前结论见本文末尾；M1—M5 尚未开始。


## 稳定日线 v2 与未知证券范围回放（保留证据）

用户确认稳定日线不修改/删除后，当前接入使用 `stock-daily-final-row-v2`，不要求变更日志。准确公开时刻仍未知；收盘锚点标为 unverified，仅供 exploratory。20 个 v2 行情解释均未将该时间升为 trusted，其中 12 个复用原 v1 的来源版本与首次采集，旧解释保持不变。

| 阶段 | 批次 | 接受 / 复用 / 隔离 |
|---|---|---|
| 11 月 16 日旧证据追加 v2 | `61fc5c87-6c96-4ec2-9b0e-245fb89a2992` | 12 / 0 / 0 |
| 相同页重复 | `fa29eae3-da2d-45b8-926c-3db782489455` | 0 / 12 / 0 |
| 11 月 17 日日线首页 | `7a859961-6c97-48f6-98a5-7f2f3880242e` | 4 / 0 / 0 |
| 日历补齐至 11 月 17 日 | `9f4143ba-761d-49dd-ae68-06638a894c8a` | 3 / 12 / 0 |
| 回放 A 后的日线续页 | `46afa7db-be0a-423f-901d-4494b3fcdbbb` | 4 / 0 / 0 |

通过 `examples/m0_source_replay.rs` 固定探索性模式、来源解析器、日历、未知历史证券范围及显式质量政策；实际向 Docker HTTP 服务提交并由持久 worker 执行：

- 数据版本：`561a753a-8ac0-401d-b863-a0725294290d`，47 个真实版本（新闻 8、行情 16、证券 8、日历 15）。
- 回放 A：`42547c7d-1e9b-486f-9572-88444681240f`；回放 B：`f2384e58-e989-48f1-95d4-dc611820fbb0`；均 succeeded，checkpoint=2/2。
- 2026-11-16T07:00:00Z：12 条观测，哈希 `755b89f094d0a2902d40ced52e33a97b80221cdc4c97995b1c35717446c3bb8c`。
- 2026-11-17T07:00:00Z：24 条观测，哈希 `d7077b81bbd32d76d5cb84143002478c1c28733f6d81bf8a0665eea80a2bfec5`。
- A 后追加 4 条真实行情再运行 B，两个时点的完整快照内容与哈希相同；质量均 unknown/research_blocked=true，provenance=source。
- 证据：`.local/source-replay-final-daily/` 的 dataset/job/run/status/snapshots/comparison JSON。

质量政策并非缺省空值：冻结了 86400 秒新闻窗口、完整性 100% 要求和必需正文；未知历史证券范围仍为 NULL，不以已返回行情数量当分母。没有历史状态的证券不会被回填成正常；准确公开时间不足也没有获授 historical_public 资格。这证明真实探索性流程可执行、不可变和可复核，当前严格历史研究资格门槛仍未通过。


真实负向验收：将同一回放请求的模式分别改为 strict_live / historical_public，保持 2026-11-16 的计划时点，HTTP 均返回 422 capability_missing（calendar）。当前捕获不能冒充当时已知，未核验公告时间不能取得公开历史资格；没有创建虚假成功运行。结果保存在 `.local/source-replay-final-daily/unsupported-modes.json`。

## 逐日交易范围验收（当前有效，G0-B 通过）

用户确认日 K 不漏日后，独立只读扫描来源 11 月 16/17 日完整证券名单，得到 5579/5580 证券；最新行情日为 2026-11-18。查询不按 stock_info 当前状态筛选，因而不会排除当前已停止交易但在历史日期有行情的证券。最后交易日期仅作诊断，不生成退市日、停牌或 ST 属性。

- 原始名单证据：`.local/daily-coverage-by-exchange-20261118.json`，含来源、查询时间及完整逐日交易所名单。
- 封存版本：`2b7d4429-ddd1-4cad-b5ca-3f74b030c1e9`，51 个输入版本，冻结 observed_daily 策略和显式质量政策。
- 运行 A：`3aed3fe3-2993-4fd1-86c9-90aec1220d94`；运行 B：`7ef1d942-edf5-49bc-87a5-86fd8a878f6a`，均通过真实 API/worker 执行，2/2 时点成功。
- A 后实际追加批次 `4a30ce4f-19f8-4f99-97ce-d436418f6d8d`（accepted=4、duplicate=0、quarantined=0），再执行 B；两个时点的完整快照内容及哈希相同。

| 时点（Asia/Shanghai） | 合格本地日线 / 完整来源名单 | 行情质量 | 输入哈希（A=B） |
|---|---|---|---|
| 2026-11-16 15:00 | 12 / 5579 | insufficient | `e3570385b30bcb931239ac588af5e3a0028d147baa0da818f737d5f35201dc2c` |
| 2026-11-17 15:00 | 8 / 5580 | insufficient | `8a9b38c6de3af22b40ceffd6780839c14c241353d017f353a7d38c03b1e3cb44` |

来源完整不等于本地已全量导入。本次小范围验收正确显示本地缺行，research_blocked=true；探索性模式即使采集完整也不取得严格研究资格。真实请求改为 strict_live/historical_public 后仍为 HTTP 422 capability_missing(calendar)。旧 36 版本 strict_live 采集快照使用当前代码复核，完整内容仍相等，哈希为 `38095e824d0cd35c35a67558555a082460736833223d2da4d58ada2dce1b0a19`。

全部运行/质量/比对/负向响应保存在 `.local/source-replay-observed-daily/`。这些证据完成当前 9.6.3、9.8.2、9.9.2；历史状态、实际公开时刻与历史公告不足继续限制相应功能，不再成为基础系统交付的整体阻塞。
