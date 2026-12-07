# M4 实验登记验收记录

[register-research-experiments](../../openspec/changes/register-research-experiments/tasks.md)已完成38/38。最终构建760项统一测试通过，完整来源、不可变登记、worker恢复、CLI/HTTP/中文报告及真实1644候选/13批运行、重复导出和备份恢复全部验收。生产仍M2/schema22；真实36已知/1608未知、训练为空，保持insufficient_data，不宣称已拟合或预测有效。M4基准模型、统计验证和成交模拟继续分别实施；下文保留历史过程，末节为最终证据索引。

`m4-experiment-v1`注册完整容量及请求：明确历史前缀选择、完整候选并集人群、共同/检测器轨道、十项收益类和三项固定池观察目标、H1/3/5/10、连续/二元响应、精确十进制阈值、四段时间边界、显式交易日隔离和全部64位种子。种子以16位小写hex保存，不经过JSON大整数或浮点；规范化业务hash排除intent/retry，保留来源声明次序并排序追加版本ID集合。应用层之后必须恢复验证完整历史context与实际来源日期，不能把selector查询时钟当作来源区间。

12项针对性领域测试通过（`.local/m4-research/request-tests-fixed.log`），fmt及锁文件all-target Clippy通过（`format.log`、`request-clippy.log`）。首轮11通过1失败保留在`request-tests.log`：Serde内部标签的unit variant会忽略额外字段，已把Continuous改为同JSON格式的空struct variant，原反例保留，合法连续响应和其他枚举的未知字段行为同时验证；没有删断言。

规划审查另明确两点：检测器覆盖只描述声明并集，缺并集外分母不能宣称全证券覆盖/漏报；B4/B5/B6继承B2的行业/风格缺口，即使附加证据齐全也不升级为完整supported。完整样本、能力计算、标签选版/隔离、持久化、接口及真实实验均未实现。后续基准、统计校准/发布门槛、成交模拟和M4阶段集成继续保留。

2026-11-25接续：候选入册与四段分配代码及过程日志已存在，能力模块文件尚未接入Rust模块树。已完成审阅、接入并实际验证：40项领域测试（规则/请求12、完整候选11、能力12、四段5）及锁文件all-target Clippy通过，证据`.local/m4-research/domain-20261125.log`、`clippy-20261125.log`。原始观察逐项覆盖、Business范围外留册、无映射、未来结果不参与入册；能力矩阵真实名称及B4—B6继承缺口；左闭右开边界及空段均有正反例。任务1.2—1.4勾选完成，标签可见版本及精确阈值仍在验证，来源SQL和实验执行继续等待M3完整区间门槛。

1.5已验收：完整前驱链、pending/迟到completion、更正累计knowledge_floor、精确截止、未知非负例、三种固定池指标及28位小数阈值通过。46项研究领域测试与Clippy通过，日志`labels-and-contracts-20261125.log`、`labels-clippy-20261125.log`；首轮时钟夹具失败保留，修正为只包含截止前发布的报告，产品时间约束未变。样本隔离1.6正在实施，来源与实验任务尚未交付。

1.6已验收：实际信息区间闭端点purging、四阶段显式交易日embargo、周末跳过、日历不足拒绝、未知/范围外样本留册，以及标签hash/触发时点/读取截止的绑定均通过。52项研究领域测试及锁文件all-target Clippy通过，证据`isolation-all-domain-20261125.log`、`isolation-final-clippy-20261125.log`。隔离的partition_eligible只表示可进入探索性拟合的时间/政策资格，不等于研究有效性或样本充分。1.7依赖分组正在实施。

1.7已验收：冻结登记快照及完整祖先闭包，缺父、额外未来节点、跨链/政策/构建和错误父身份拒绝；谱系、证券、时间块分开留证并计算保守合并组，不称为已证明统计独立。未知及范围外样本仍保留，独立于标签值和既有特征。时间块覆盖已知实际信息区间，以冻结日历首日锚定，末块显式保存实际日数；未知终点不造未来，已知终点超出日历明确缺能力。证券和时间块以成员索引保留关系，不展开平方数量样本对。

本轮复核先证明“只按触发日分块”会漏掉跨块共同冲击（`dependency-interval-red.log`），再修复并通过相同回归（`dependency-interval-green.log`）。首轮另有一个测试夹具只移动触发而未移动标签终点，提前触发了正确的区间倒序校验，已修正夹具且保留`dependency-clock-fixture-failure.log`，未改变产品时间约束。全部62项领域测试及锁文件all-target Clippy通过：`dependencies-final-domain-20261125.log`、`dependencies-final-clippy-20261125.log`。容量新增完整谱系65536节点、2000000父引用及2000000时间块引用，仍属于尚未持久交付的m4-experiment-v1合同；M0—M3规则不变。

当前仅第1组7项领域任务完成；完整实验来源、真实PG持久执行、CLI/API/报告与真实验收仍待实施，不能以领域模块完成宣称M4交付。M3冻结源码接续比较当前仅domain/mod.rs、application/mod.rs、infrastructure/mod.rs及tests/episode_runs.rs因新增M4模块/测试注册变化，其余归档文件完全相同，冻结包及二进制SHA256核对通过；相关记录为`m3-source-separation-20261125.json`及`.local/m3-history/artifact-integrity-20261125.log`。

实施前将原来源2.1拆成固定前缀索引、候选/祖先、结果/能力、实验批次装配四项（2.1a—d），总任务改为19；已完成仍是7项。拆分使每项具备独立的真实PostgreSQL验收，不改变设计范围。

2.1a的纯应用合同已完成首部分：显式selector与完整HistoryReadContext绑定、注册M3规则组合、实际Shanghai逐日次序/重叠拒绝、保留部分前缀和来源原构建、252日容量。4项应用层测试与Clippy通过（`history-index-contract-20261125.log`、`history-index-clippy-20261125.log`）。初次编译的slice Sized错误仅在新调用处增加引用，未修改共用M3编码器，失败日志保留。真实SQL来源与完整索引装配尚未进行，2.1a保持未完成；纯合同不证明源正文存在，也不解除M3真实门槛。

本轮收尾：`cargo fmt --check`和锁文件all-target Clippy通过；`cargo test --locked --lib research`共68项通过（62项研究领域、4项新应用合同及2项既有研究资格回归），日志`all-research-contracts-20261125.log`。这不是全工程统一测试，不以此替代后续数据库与阶段集成。

2.1a工程装配已补齐：只读PostgreSQL适配器在一个REPEATABLE READ事务内解析全部显式前缀，限定60秒总读取、5秒statement及3秒lock等待；复用M3固定前缀查询，不嵌套获取连接。专用全新PostgreSQL的3项synthetic集成测试通过（`history-index-pg-20261125.log`，30.23秒），覆盖单连接/默认只读、后续日提交不改变原前缀、错hash、未发布日、缺父/缺日、两个独立父任务真实日期重叠。all-target锁文件Clippy通过；首轮仅有新测试slice clone风格错误，失败日志保留并按建议改为借用，未降低检查。测试库由统一脚本清理，未连接真实研究数据。

真实M3全部候选验收仍在运行，因此2.1a按其阶段依赖保持未勾选；工程测试通过不授予真实来源准备或实验执行资格。后续原始候选/祖先2.1b、标签/能力2.1c及实验整体装配2.1d仍未实现。


2026-11-26候选读取工程增量：新增research_candidate_day只读适配器，从全部显式前缀选择某个日序号，同一连接核验完整来源/日结果/计划、封存EpisodeStep、每个实际快照行、完整M2原始观察正文及总清单。无映射保留；未来结果与状态是否supported均不参与入册。按128行读取原始观察，先查正文大小；快照元数据有21024数量上限，单日结果仍遵守M3原预算。原始候选证据与后续特征证据分开：此步骤只读取link的完整身份/hash清单以核对M2总hash，不声称已核验未使用的link正文；特征读取必须另外逐条核验正文。

现有history_day_detail抽为同事务内部helper，公开入口、失败行为及预算保持；改动前后相同3项真实PG查询测试通过，日志history-detail-before-20261125.log、history-detail-after-20261125.log，差异history-detail-extraction.diff。冻结M3归档、二进制及正在进行的真实验收仍使用原产物；工作树这次有明确的helper提取及测试fixture可见性变化，不能继续声称只改了模块注册。

新增3项候选PG测试与既有3项前缀PG测试合并6项通过（candidate-and-prefix-pg-final-20261125.log，41.15秒）。覆盖完整原始ID集合、无映射/有映射同册、同一只读连接、后续日提交/查询时钟不改样本身份、非法日序号、正文变化、局部重算hash仍与封存总清单冲突、快照缺行/正文/身份错误、原始行缺失。补充实际SQL的超大单条观察和整日EpisodeStep损坏路径后，3项候选测试再次通过（candidate-body-budget-pg-20261126.log，22.17秒）。首轮只是测试将已有invalid_schema写成invalid_input，失败日志candidate-reader-error-code-fixture-failure.log保留，未改变产品错误合同。

定向cargo test --locked --lib research共69项通过（62领域、4应用、2既有资格及1来源累计预算测试），日志candidate-contracts-20261125.log。最终fmt和锁文件all-target Clippy通过（candidate-format-20261126.log、candidate-final-clippy-20261126.log）。OpenSpec两个相关变更strict通过。尚未运行包含全部M4新增代码的全工程阶段检查，69不是完整测试套件数量。

2.1b仍未完成：递归祖先闭包适配、范围外Business的真实PG路径及完整装配的累计传输还需验收；2.1a仍等待M3真实门槛。状态保持7/19，来源工程局部通过不等于实验持久执行交付。下一步先完成祖先来源及其缺父/错上下文反例，再做结果版本/能力2.1c和批次装配2.1d。


2026-11-26祖先来源工程完成：新增research_day_sources，在同一个REPEATABLE READ事务内读取完整当日候选及递归祖先，并共享2GiB来源传输预算、120秒总期限、5秒SQL和3秒锁等待。按明确(run_id,snapshot_id)读取物理父，批次128，先检查正文大小；父边证据与已核验的子快照内父证据逐项相等并重算边hash。祖先节点检查自身指纹、实际行hash、封存来源/前驱及上下文。不会为缺失的物理父寻找其他等价行或latest。规范化快照只保留一次，物理来源与实际父引用全部留证；不同物理来源会改变来源清单hash，但不会改变候选样本身份或凭空增加规范化祖先数。

新增3项应用合同证明：两个拆分分支引用同一祖先的两个物理副本时只计3个规范化节点、保留4个物理来源；缺物理副本不能由另一个同snapshot_id的行补位；根正文绑定及65536物理来源上限独立校验。统一research筛选72项通过（62领域、7应用、1来源预算和2既有资格），日志lineage-contracts-20261126.log。这里的alias正例是新来源选择；已登记实验不得根据新边重新选择，持久封存/复读比较由2.1d和2.2验收。

5项新的专用PG集成测试通过（lineage-source-contract-pg-final-20261126.log，21.18秒）：独立递归SQL核对完整物理闭包、默认只读单连接、重复/晚查询身份不变、缺父边/边证据改变/父正文缺失/错上下文、2MiB异常父正文在传输前拒绝、显式等价物理副本与额外孤立来源拒绝，以及Business来源完整入册且明确范围外。此前6项前缀/候选PG验证仍单列；不能把累计11项当作全工程数据库套件。最终fmt和锁文件all-target Clippy通过（lineage-format-final-20261126.log、lineage-clippy-final-20261126.log），OpenSpec strict通过（lineage-spec-20261126.log）。

Business验证过程保留三个证据边界：首轮M0 Synthetic记录未启用fixture store被正确拒绝；之后明确启用fixture store后，M3仍正确拒绝将Synthetic业务数据混入Source格式日线，该场景保留为独立负例，不修改来源隔离规则。正常路径另建标注synthetic_source的Source格式模拟输入，仅在sqlx专用测试库运行，用于验证现有生产格式合同，绝不作为真实业务来源证据；数据库实际接收时间用前后数据库时钟断言，不回填到模拟发布日期。失败日志分别为lineage-business-fixture-mode-failure.log、lineage-business-mixed-provenance-failure.log；一次测试政策类型名拼写错误和初轮Clippy bool写法也有独立失败日志，已修正测试/写法，未削弱产品校验。M3既有投影/隔离未修改。

2.1b前缀之后的完整候选/祖先工程已就绪，仍等待2.1a的M3真实门槛和实际来源复核，所以总清单保持7/19。下一项为2.1c结果版本与证据能力；2.1d跨日/跨批整体累计预算、持久化、worker和入口继续待实施。真实M3父30dd696d-9b6d-4f29-82e2-c45f4db5f4c9已完成第1日，00:26查询为第2日outcomes、5936微步骤、attempt2；这是过程快照，终态和全量复算/导出/备份仍待检查。

2026-11-26结果版本读取增量：2.1c的结果部分新增research_outcome_inventory，以完整固定历史日outcome引用及显式追加ID为根，追溯全部实际前驱。核验封存请求、输入正文与hash、原计划正文及行身份、来源明细、结果正文、规则/构建、可见时点和累计更正知识下限。追加版本不属于已选触发计划时拒绝。完整链验证后按触发所属阶段选择版本，保存目标值、实际窗口、原始状态及资格；区间外保留来源/坐标，不编造标签截止。这里只是来源索引和标签投影，实验持久封存仍属2.2；没有重新执行全部M3结果计算，也没有把该端口当作全实验候选/能力装配。

同一只读REPEATABLE READ连接，120秒整体、5秒SQL和3秒锁等待；正文传输前检查大小、共享2GiB累计预算，完整版本闭包不超过65536，保留索引不超过128MiB。来源原构建保留，不要求旧结果以当前M4构建重算。M0—M3既有公共读取和规则均未修改。

3项新增专用PG集成测试最终在同一次命令全部通过，日志outcomes-pg-final-20261126.log（71.39秒）：显式completion/correction及精确知识截止、未选后继不改变旧读取、完整中间前驱正文强制存在、来源明细/输入/计划/结果/运行元数据损坏拒绝；固定前缀、默认只读单连接、晚提交不变、无关追加/缺ID拒绝、区间外留册及未知状态/分母保留。先前全组2通过1失败及固定前缀单项修复通过的日志保留，最终统一运行取代它们作为完成证据。失败夹具错误断言所有非空池均pending，而原M3还包含anchor_pending；修正后逐项核对实际M3状态、分母、样本数，并断言未知无值且不合格。不适用、普通未成熟及锚点未成熟继续保留各自语义。

另保留初次类型/脚本调用、SQLx静态SQL约束、模拟未封存行未同时清空结果/hash导致CHECK拒绝及Clippy嵌套if的失败日志。修正测试/调用后保留原数据库约束和业务校验。72项定向单元再次通过outcomes-final-unit-20261126.log；最终fmt、锁文件all-target Clippy及OpenSpec strict通过（outcomes-format-final-20261126.log、outcomes-clippy-final-20261126.log、outcomes-spec-final-20261126.log）。7份文档64个文件引用无缺失，未检查锚点（outcomes-doc-links.json）。最终差异outcomes-vs-m3.diff已审阅；与冻结M3源码的既有文件差异仍只有6个，均为原helper提取/测试fixture可见性及M4模块注册，无新增M3行为变化（outcomes-m3-source-separation.json）。2.1c的实际证据能力读取和2.1d全量装配仍待实施，register保持7/19；M3真实验收已推进第3日，未终态，生产仍M2/schema22。


2026-11-26行情能力工程验收：新增research_market_evidence，仅提供PriceHistory、TurnoverHistory、MarketProxy和历史行业/风格/概念六类证据。以固定历史日为入口，在同一个只读REPEATABLE READ连接内核验日报、原M1请求/构建、全部证券特征正文及完整输出清单；全部证券入册，不按candidate或qualified筛选。每页128行，沿用单页正文预检/8MiB预算；输入和来源继续共享2GiB累计预算、120秒总期限、5秒SQL及3秒锁等待。完整图边/群体及新闻上下文hash参与总清单，但本步骤不宣称读取过其未使用正文。

新增research_receipts核验实际封存输入计划、scope、计数、解析版本、真实采集时刻和完整分页hash，再重算采集单元及输入总hash。使用的当日/前一交易日价格引用另查实际输入主键、accepted、来源hash、证券和日期。它没有重读所有原始行情，也不声称hash可恢复已消失正文。M1仅保存当前/前一日价格与因子、当日成交额和部分历史统计，后续基准须从显式选中历史日建立序列，逐样本检查回看长度、证券缺口和因子；不足保持insufficient_data，不以单日收益代替动量/波动。MarketProxy绑定收益政策及市场规则，仍须逐样本检查覆盖，不是指数总回报。received_at使用实际市场采集时刻，known_at明确Unverified；行业/风格/概念保持Missing。

3项新增专用PG测试全部通过（market-evidence-pg-final-20261126.log，45.62秒）：单连接默认只读、完整证券/hash及独立SQL计数、真实采集时间不回填、后续日发布不改变旧前缀；采集时刻/页hash/实际主键hash破坏拒绝；特征正文变化与局部重算hash仍受封存总清单约束，原构建变化拒绝。测试均使用明确synthetic来源格式和sqlx专用库，不作为真实来源能力证明。首轮3项已通过market-evidence-pg-20261126.log；随后为MarketProxy补充市场规则绑定，最终整组重新通过。

72项research筛选单元通过market-evidence-unit-20261126.log；最终fmt和锁文件all-target Clippy通过market-evidence-format-final-20261126.log、market-evidence-clippy-final-20261126.log。初轮Clippy仅报filter/next_back和多余into_iter两项写法，原失败日志market-evidence-clippy-20261126.log保留，按建议修正，没有关闭检查。OpenSpec strict通过market-evidence-spec-20261126.log。最终差异market-evidence-vs-m3.diff已审阅；对比冻结M3，既有文件差异由6个增为7个：新增state_sources::SourceBudget的接收/读取剩余预算方法，原构造/扣费行为不变，其余为之前的helper提取、测试可见性和模块注册（market-evidence-m3-source-separation.json）。冻结M3归档和运行二进制未改，生产未部署。

2.1c仍缺新闻、异常群体、动态关联、成员、状态五类实际证据读取及完整十一类矩阵；2.1d全量批次装配和后续持久执行也未交付，保持7/19。M3真实父30dd696d…在本轮查询为checkpoint2/3、attempt2、11928微步骤、outcomes，仍等待全链终态；这只是运行快照，不能据此勾选M3验收。


2026-11-26新闻能力工程增量：新增research_news_evidence，读取固定日报绑定的完整新闻run，核验结构化候选内容及完整M1总清单、全部稿件的实际输入/采集时间、每个候选的聚合成员与锚点。重新投影新闻为M2观察，并与完整M2观察正文及封存清单比对。未分类、仅标题、无映射不删除；被拒绝数量及相似聚合预算限制保留。真实空扫描提供明确零观测；全部稿件被拒绝则Missing，不能当作没有新闻。单稿公开时刻按实际输入主键核验，聚合known_at保持Unverified，received_at为真实采集时间。原文章全文、未使用URL和增长中的全局事件成员不参与该读取；不能声称恢复了原新闻归档。

代码复核确认只比较稿件投影与输入主键不足：二者被一致更改而旧来源hash未变时，新读取初版错误接受。news-input-page-red-20261126.log真实PG复现该缺陷；随后逐页重算新闻输入全部主键/来源hash/accepted/拒绝记录，绑定原1024条分页hash和已经核验的采集单元及manifest根，同一反例通过news-input-page-green-20261126.log。保留红测和成功修复证据，M0—M3封存协议未修改。

最终新增6项PG同一次命令全部通过（news-evidence-pg-final-20261126.log，82.05秒）：默认只读单连接、独立SQL完整候选与稿件计数、真实采集时间、晚提交和源fixture原表删除后仍读取同一封存结果；候选正文损坏、局部重算hash、超1MiB规范正文、成员计数错误拒绝；实际输入时间/主键和M2锚点摘录变化拒绝；原始页的一致改动红测回归；空扫描与全拒绝分别构造真实M1/M2/M3产物；1055有效稿件、1拒绝及1051成员候选跨128行/1024条页，成员hash与独立SQL一致，拒绝记录被改同样失败。初版4项通过news-evidence-pg-20261126.log仅为过程证据，最终6项才覆盖补强后的完整实现。夹具仍为sqlx专用库的synthetic来源格式，不是M4实际来源能力验收。

同一只读REPEATABLE READ事务，120秒整体、5秒SQL/3秒锁等待；逐页正文预检，2GiB全流程预算与128MiB返回索引不变。候选规范1MiB、PostgreSQL正文2MiB、每128候选页8MiB；新闻输入页按字段实际字节预检，原始全文没有传输。逐页丢弃非锚点稿件，只保留固定页hash和实际锚点；原M1新闻格式本来不含构建hash，本读取不凭空补造它。market/candidate两个M4内部helper仅开放同模块可见性以复用既有核验，没有改公共M3行为。与冻结M3的既有文件差异仍7个（news-evidence-m3-source-separation.json），最终差异news-evidence-vs-m3.diff已审阅。

fmt及锁文件all-target Clippy通过news-evidence-format-20261126.log、news-evidence-clippy-20261126.log；严格OpenSpec通过news-evidence-spec-20261126.log。完整实验仍7/19，剩余异常群体、动态关联、成员、状态四类证据及最终矩阵、跨日装配和持久执行未交付。M3主任务刚成功3/3，全部子结果复算与后续导出/恢复仍在进行，不能提前解除真实门槛。

72项research筛选单元亦通过news-evidence-unit-20261126.log，仍为62项研究领域、7项应用合同、1项预算和2项既有资格检查；不是全工程测试数量。

2026-11-26前置更新：M3已完成完整隔离验收，区间15/15；1644全部候选、6682子结果独立复算、完整重复导出和备份恢复通过，见[M3阶段索引](m3-stage.md)。前文等待M3的记录为当时状态；现在可继续2.1a/b真实来源验证，7/19保持至本变更自身证据通过。完整实验及余下四类来源能力仍未交付。

## 2026-11-26固定前缀、候选及祖先真实验收

2.1a/b已完成。此前6项前缀/候选、5项祖先/业务PG及72项定向单元证据继续有效；M3阶段通过后，新增专用只读真实验收在27.70秒内通过。父30dd696d-9b6d-4f29-82e2-c45f4db5f4c9使用原构建1a00c1ce，M4读取构建230348e9343c747fd055200c7a98fbcd6f11742353c7726e7a031f0588c1973f，没有改写来源构建或执行新实验。

三日670/356/618、总1644候选全部入册，未映射642/346/592仍保留；各日原始观察与物理快照逐条独立SQL核对，物理祖先闭包与独立递归SQL相同，完整重复和首日前缀不变。实际数据无父边，真实正向合并/拆分没有得到证明，对应工程路径由synthetic PG反例及正例覆盖。单连接默认只读、入口MVCC及有界超时；错误hash/不存在日期拒绝，任务数量及11876项已有产物hash前后不变。

源码、专用验证二进制、请求、摘要及日志保存在`.local/m4-research/real-sources-20261126/`。该实证程序只在本地独立验收执行，不进入正常测试套件，也不引入运行时依赖。register当前9/19，余下能力/矩阵/完整装配和持久实验继续实施。

2.1c细分后，行情2.1c2与新闻2.1c3已逐项完成：既有3项行情PG、6项新闻PG、72项定向单元及fmt/Clippy通过；新增真实三日逐日重复读取在78.32秒通过。行情完整证券清单5586/5585/5586逐项等于独立SQL；新闻候选669/355/617，实际稿件662/349/604，拒绝均0，全部来源/输入页/聚合及M2投影核验通过。实际采集日期仍为11月18日，不回填到11月13/16/17日；历史行业/风格/概念继续Missing，观测点不宣称完整回看序列。程序和结果为real-sources-20261126/research_real_evidence.rs、evidence-run.log、market-news-summary.json。前文的空扫描/全拒绝、跨页、损坏反例仍由专用synthetic PG证明，真实数据没有这些反例不影响其保留。

## 2026-11-26结果版本真实验收与执行构建

结果来源2.1c1完成；register现12/26。对相同已验收M3父及完整请求，release读取3339个实际版本/前驱、1644个标签位置，与独立SQL所有根ID完全相同；首次55.32秒，第二次完全一致，两次共111.34秒，36个标签有值，全部research_eligible=false。完整版本、未知和原分母没有筛除。该结果仍是来源索引/标签投影，不是持久实验、基准拟合或预测增益。

性能失败如实保留：未优化test构建先通过行情/新闻，随后全量结果读取触发端口原120秒上限，evidence-debug-timeout.log与evidence-exit-status=101保存。对照仅使用项目既定release编译优化，源代码、数据库、请求、全部断言、样本范围及120秒上限不变；两项真实验证通过，evidence-release-exit-status=0。release行情/新闻18.62秒；旧debug为78.32秒。运行采样表明CPU消耗较高，但没有逐函数归因；未凭猜测加缓存或改查询，也不声称debug已达到该全量性能。较大范围仍须遵循实际超时/容量限制，后续2.1d全量装配单独测量。

正式实证入口为`.local/m4-research/real-sources-20261126/verify-evidence-release.sh`，源码research_real_evidence.rs、release二进制、evidence-release-build.log、evidence-release-run.log、outcomes-summary.json与market-news-summary.json保留。reader构建fd624b8d4fc29062b7539fdf78cd6fba5a281b20c1a1a5366ce89b237069afe7，原M3构建保持1a00c1ce；11876项已有产物hash前后相同。构建输入298个文件摘要见build-inputs.json，正常测试目录中的临时验收入口已移除。完整实验、余下四类能力、最终矩阵及跨日累计预算仍待实现。

## 2026-11-26异常群体证据

2.1c4完成，register当前13/26。新增[群体来源DTO](../../src/application/research_groups.rs)、[群体读取](../../src/infrastructure/research_groups.rs)及[PG验证](../../tests/common/research_groups.rs)。复用同一事务内的行情根证明，再读完整群体正文和物理成员；逐项绑定行身份/hash/统计状态/成员数及完整证券范围，重算M2群体投影并核对全部观察与市场摘要。每群体原始限制说明保留，包括名称未核验、非因果和非独立成员验证；价格统计十进制字符串不换算。未读取单条图边正文，不将本次核验说成重新执行图计算或零假设。

群体/成员按128行分页，群体正文先校验M1既有64KiB上限，共享2GiB累计来源预算；端口单连接只读REPEATABLE READ、120秒总期限、5秒SQL及3秒锁等待。Complete零群体为发现数0/通过检验数0；Partial的发现数可知而通过数未知；Unavailable两者均未知，不能填零。群体helper接受同事务已核验行情对象，后续2.1d可复用该证明而不重置总预算。

7项新增专用PG全部通过（groups-limitations-pg-final-20261126.log，41.69秒）：超过128成员跨页、原统计状态和采集时间、单只读连接/重复/后移读取时钟稳定、Complete空/Partial空/Partial有候选/Unavailable四类语义，以及缺成员、行状态、正文和局部重算hash的拒绝。专门构造M2观察及完整清单根一起改写、再由M3正常冻结的反例：行情和候选读取可通过，新群体读取仍以research_group_projection拒绝，证明不只比较自报hash。synthetic图输出明确仅验证封存来源协议，不宣称这些夹具证明统计校准。初次编译误用ThemeObservationRow不存在的hash字段，按既有content_hash(&row.content)合同修正，失败日志groups-check-20261126.log保留。

72项定向单元通过groups-unit-final-20261126.log；锁文件all-target Clippy通过groups-clippy-final-20261126.log，fmt与严格OpenSpec见groups-format-final-20261126.log、groups-spec-final-20261126.log。测试接入已有episode_runs及统一scripts/check.sh，当前没有CI。

真实支持区间2026-11-13、16、17的全部群体均已只读核验，各1群体、386/406/453成员；Complete且通过注册零假设的数量均为0，候选及未通过状态完整保留。组/成员/M2观察与独立SQL相同，重复逐项一致；release17.26秒，reader构建c1ab142ec42793b1a9908ce81286d61669087acc80d5372fdd8f7e576cbe3b8b。11876项原产物hash前后相同。源码/验证程序/完整JSON/摘要及日志位于`.local/m4-research/groups-real-20261126/`；实际来源仍是已验收的M3父30dd696d-9b6d-4f29-82e2-c45f4db5f4c9，没有创建实验或修改生产。

冻结代码groups-source-final.tar.gz、300个构建输入摘要及groups-vs-m3.diff可复核；原M3文件差异仍为既有7个，仅模块/测试注册、原helper提取、SourceBudget和fixture可见性，冻结M3归档未改。后续继续2.1c5动态关联、c6成员、c7状态、c8最终矩阵及整体装配/持久实验；不因本来源完成宣布完整M4交付。

## 2026-11-26动态关联证据

2.1c5完成，register当前14/26。新增[关联DTO](../../src/application/research_links.rs)、[关联读取](../../src/infrastructure/research_links.rs)和[冻结业务来源核验](../../src/infrastructure/research_business.rs)，并在原新闻/群体读取内部复用原规则投影。完整关联按128条分页，验证原M2意图/构建、实际正文、查询列、观察身份、原截止可见性及完整封存根；重新生成应有的新闻/交易/业务关联，整份M2根自洽也不能绕过实际来源比较。三类观测关联数分别保留未知与零；支持/反驳/不确定、原统计质量、有效期及真实采集时间不变。M0业务数据集完整成员、正文、政策和批次ID根在同一个只读事务核验，再调用既有业务选择规则。未提供业务数据集不读取当前资料补齐，不把关联当作因果或独立成员验证。

[PG场景](../../tests/common/research_links.rs)新增8项：跨128页完整关联/只读单连接与原始源表删除后重复一致；未检验群体不提升；缺群体/业务保留未知；物理查询列/正文/缺行与超大正文保护；新闻和交易关联方向分别在整M2根自洽后仍被拒绝；实际M0冻结成员/根核验和损坏拒绝；未来业务修订不进入原截止。全部为专用数据库中的synthetic或synthetic_source夹具，不能当作真实业务来源证据。复用群体/业务夹具并回归新闻、群体和谱系，共26项；links-regression-final-20261126.log原整组25通过、1项失败，失败原因是追加的超限夹具被原theme_link_content_check先拒绝。修正该场景为断言23514且原结果不变，links-capacity-fixture-exact-final-20261126.log单项1/1通过11.67秒。没有修改或关闭该CHECK；全部26项验收条件满足，不把原整组失败日志改写成成功。

此前夹具提取的双重借用编译错误、错误限制名称，以及封存保护55000/外键23503先于缺数据模拟生效的失败均保留于links-pg*.log。最终测试先断言原封存保护及外键拒绝，仅在sqlx所有的可丢弃测试库中关闭触发器模拟已损坏存储。定向复验首次因缺完整模块名过滤到0项的日志也保留且不计通过；修正命令明确执行1项。统一必要检查：72项研究定向单元通过（links-unit-final-20261126.log，2.08秒），最终锁文件all-target Clippy（links-clippy-verified-final-20261126.log）、fmt（links-format-verified-final-20261126.log）及OpenSpec strict均通过。未用冻结M3的527项测试次数替代本次验证，也未宣称执行完整M4阶段检查或CI。

真实验收复用已验收M3三日专用副本及同一完整请求，只读单连接逐条对照独立SQL并完整重复。新闻关联506/345/507条，交易关联386/406/453条，总计892/751/960＝2603条；业务状态Unavailable，观测业务关联数均为未知。每条关联仍满足原截止，新闻和群体能力摘要与此前读取完全相同，原M2全部计数及业务摘要一致。release用时21.47秒，reader build为81c00763e1f610bf9e0769db7df30b983cab85e8b76e162fc61940eebdba9b53；11876项旧产物hash前后相同。证据目录为.local/m4-research/links-real-20261126，含程序/固定请求/逐日结果/summary、原产物证明、完整日志及exit-status=0。真实没有业务资料，因此业务正向及未来版本反例由上述synthetic PG验证，不编造真实业务关联。

最终代码冻结于links-source-final.tar.gz，303项构建输入核对不变；临时真实测试入口在编译后删除，其源码/二进制留在本地证据目录。links-vs-groups.diff审阅范围为13个代码/测试文件，原M3文件差异仍只有前序7个集成文件，无新增M3算法/迁移变更；前一次超限夹具修正前归档另留存。摘要见links-artifacts-final.json。阶段仍待成员/状态来源、完整能力矩阵、全量装配、持久实验及后续基准等任务；生产仍M2/schema22，本次未部署。

## 2026-11-26成员清单与实际前驱

2.1c6分为完整清单c6a和独立来源/能力c6b，任务26→27，范围不减。c6a验收完成，register当前15/27。新增[成员清单DTO](../../src/application/research_members.rs)、[成员根/前驱读取](../../src/infrastructure/research_members.rs)及[物理行核验](../../src/infrastructure/research_member_rows.rs)。只读取M3日明确选中的成员run及其实际previous_member_run_id闭包；完整保留候选、确认和先验记录，不按role/passed过滤。逐项核验原请求/构建、正文hash与查询列、全部观察和关联引用、完整冻结池/结果分母及MemberOutputManifest。前驱必须封存、同origin/mode、hash相等且严格早于后继冻结时点，不能用当前构建身份替换原构建。

同一只读REPEATABLE READ连接、120秒总期限、5秒SQL及3秒锁等待；物理池/结果按128行分页，先预检大小并共享2GiB来源/128MiB保留清单/2000000成员引用预算。每个run也消耗引用，空池不能形成无界前驱遍历。本步骤未重算原统计、独立参考池或确认资格，DTO刻意不产生ValidatedMembers能力；原Core/Responsive标签只作为完整封存记录保留。

[专用PG测试](../../tests/common/research_members.rs)8项全部通过（members-inventory-pg-final-20261126.log，119.98秒）：跨128行完整池/单只读连接/删除实时源后重复稳定；空选择；已选无映射run的零池及非空观察；已确认Core和实际先验确认保留；旧构建身份与原意图绑定；物理结果/正文/局部重算hash及冻结池篡改拒绝；缺关联引用/错物理证券拒绝；完整前驱、缺父和错时点拒绝。全部为synthetic PG，旧构建场景是明确构造的旧构建形状，并非重新执行旧数值环境。最初7项已单独通过；之后补Core正例，最终完整8项再次通过。初次9处SQL类型推断编译错误及修正证据保留于members-inventory-check-20261126.log，没有据失败编译标记完成。

研究定向单元74项通过（members-inventory-unit-20261126.log，4.27秒），包含新增跨run累计来源/保留量/引用预算及单行预检反例；fmt、最终锁文件all-target Clippy和OpenSpec strict通过（members-inventory-format-final、members-inventory-clippy-final、members-inventory-spec-final-20261126.log）。测试接入episode_runs和既有统一scripts/check.sh；本次未重跑完整阶段检查，当前无CI。

真实验收沿用M3已接受的三日专用副本，独立SQL逐日核对M3冻结来源和明确成员选择，单只读连接完整重复0.52秒通过。三日selected_runs均为空，全库sealed_member_runs也为0；结果明确no_selected_member_validation_runs，不宣称已验证零成员或缺少有效成员。真实正向成员能力没有证据，留待c6b按实际来源派生。11876项旧产物hash完全不变。证据目录`.local/m4-research/members-real-20261126/`含固定请求、程序/二进制、逐日完整JSON、summary、原产物核对及exit-status=0；reader build为0dbff7c29e1e7673c098950a90993dc64de6f5ba83d4cd6a4ca8d27c58573435。未创建实验、未修改来源或生产。

最终源码归档members-inventory-source-final.tar.gz（SHA256 be6e751be9de5adb20c84cbb5849a3d84287b0c33ef609f4f86b69ca071cc022），306项构建输入核对相等；相对c5差异仅9个代码/测试文件，无M0—M3算法或迁移改动。diff和摘要见members-inventory-vs-links.diff及members-inventory-artifacts-final.json。下一项c6b核验实际冻结/评估行情、独立参考池/窗口与确认来源，再继续状态、矩阵及完整实验；生产仍M2/schema22。

## 2026-11-26成员实际行情输入（c6b部分）

c6b已完成实际冻结/评估行情输入，独立参考池、窗口重建、强事实/响应确认链及最终ValidatedMembers能力仍未实现，清单保持15/27且c6b不勾选。新增[行情输入DTO](../../src/application/research_member_market.rs)和[成员行情读取](../../src/infrastructure/research_member_market.rs)。按当前及全部实际前驱run的原UUID选择日报，核验原上下文、数值环境、收益政策/残差合同/日历、完整日报/市场输出根、实际采集和价格引用；不要求该日报曾被M3选入或存在M2题材run。按日报合并证券需求，保存全部市场特征hash分母和所需正文，明确列出缺失证券，并核对每个冻结池原freeze/evaluation_feature_hash；原始十进制字符串不换算。

复用[完整行情根核验](../../src/infrastructure/research_market.rs)，提取前后相同3项原行情PG分别通过（member-market-before、member-market-extraction-verified-20261126.log，43.38/52.37秒）。提取的独立源码快照另留存。新端口保持单只读REPEATABLE READ连接、120秒总期限及5秒SQL/3秒锁等待，沿用2GiB累计传输预算；完整成员清单和所需行情输入共同限制128MiB，在保留特征前扣减编码字节。原M0—M3算法、请求执行检查及迁移不变，旧数值环境不替换为当前环境，也未重新计算原统计。

[新增PG场景](../../tests/common/research_member_market.rs)7项覆盖跨128行/单连接/删除实时源后重复、实际较早前驱日报、不带M2/M3的独立冻结日报、空选择、显式空池仍核验完整市场、池外正文一致重算hash及采集页损坏拒绝，以及000999.SZ有新闻而无行情特征的明确缺失。正向成员样本均为synthetic。与原行情3、群体7、关联8、成员清单8、新闻6项组合，共39项验收条件全部满足：首组member-market-regression-final-20261126.log运行中收到SIGTERM，以143终止，24项已通过、没有最终测试汇总；进程不存在，专用PG仍正常且无客户端，未查明信号发起来源。只续跑未完成的15项，member-market-regression-remaining-20261126.log全部通过204.85秒，按精确测试名核对两组不重叠且合计39；不把中断组说成一次39/39。中断说明和组合证据保留，遗留专用测试容器已清理。

75项定向单元通过（member-market-unit-final-20261126.log，4.54秒），含保留量按UTF-8/转义后的编码字节累计的边界验证；最终锁文件all-target Clippy、fmt及严格规格校验通过。临时真实验收程序的4处机械替换变量错误和后续1处多余借用Clippy错误均已修复，失败build.jsonl及member-market-clippy-final日志保留；正确的最终检查为member-market-clippy-verified-20261126.log，未关闭规则。原提取借用错误也保留原日志。

真实支持三日仍没有明确选中的成员run，完整空选择读取与重复符合该事实，不宣称真实正向成员验证；同时完整市场5586/5585/5586只证券的证据hash与此前c2输出完全一致，再读一致。c6a原成员清单摘要及11876旧产物hash也全部不变。最终release验收19.03秒，reader build为b9a2ff4cc3ac06c30988d182bd6dbba40d2b710e7df20ab2b6d1f76fa30dfc6a；证据目录`.local/m4-research/member-market-real-20261126/`（exit-status=0），前一次成功验收及修正前程序在initial-run/保留。未创建实验，生产仍M2/schema22。

最终源码member-market-source-final.tar.gz（SHA256 697836b57d9fab1c52a17de973d7b2d6cfbb9638a42884a714699ea87467f892）与当前文件逐项相同，308项构建输入相同；member-market-vs-inventory.diff审阅范围为10个代码/测试文件。完整组合验收在member-market-acceptance-proof.json。设计与规格补明：bootstrap响应不能通过后来的先验参考池标记自动获得独立资格；后续将沿实际确认链验证，保留原role/参考池/统计，不删掉不合格参考后冒充原检验。此规则尚待c6b后续代码与验收。


## 2026-11-26历史成员规则复核（c6c）

原c6b同时包含行情输入、规则复核、实际事实来源和独立确认链/能力，进一步拆为c6b—e，范围不增减，任务总数27→30。c6b按上一节已完成的行情验收勾选；c6c本节验收完成，当前17/30。c6d实际新闻/业务来源和c6e独立能力仍未完成，不把拆分视为完整成员能力交付。

新增[历史规则复核](../../src/domain/research_member_verification.rs)及[原统计绑定检查](../../src/domain/research_member_statistics.rs)。共享原M2领域规则，重建发现/先验池、完整分母、精确成交额排序、参考排名、固定窗口、强事实资格、相对强度和确认；即使池、窗口或确认被改后重新计算完整成员清单hash，也须通过实际输入派生的比较。历史入口保留原数值环境和构建，新任务的执行入口继续要求当前环境。响应确认用原业务hash生成，不能随当前构建变化。

相关系数与999次置换最大值沿用原封存记录，复核完整检验族、自排除与缺口、输入hash、注册控制、计算完整性、精确尾部秩及通过判定，不重跑旧环境的拟合/相关/置换。取消、未成熟和缺参考仍无有效尾部；bootstrap标签原样保留。领域复核接受的给定来源还需c6d做实际数据库证明，确认的独立祖先由c6e核验；当前没有产生ValidatedMembers能力，也没有修改原记录。

新增12项领域测试（[来源/身份场景](../../src/domain/research_member_verification_tests.rs)、[统计场景](../../src/domain/research_member_statistics_tests.rs)及原状态模块的确认身份测试）：原Core正例、旧构建/环境与新执行隔离、池/排名/窗口/确认的整体重hash反例、缺失/迟到/计划性新闻、完整先验分母、正负/常量序列、完整20交易日响应与原确认指纹、固定检验族/自排除/尾部篡改、取消/部分/未成熟/缺口及bootstrap不升级。旧环境场景为synthetic身份形状，不声称重新运行旧binary；全部不代表真实来源正向成员验证。

验证记录位于`.local/m4-research/`：提取前后原51项成员测试分别通过（member-verification-before、member-verification-extraction-20261126.log）；增加11项后62项通过（member-verification-tests-20261126.log），最后完整响应场景1项通过（member-verification-full-response-20261126.log）。扩大库内检查时，399项通过、3项因没有DATABASE_URL无法启动（member-verification-all-unit-20261126.log，保留失败）；仅在专用test-db入口补跑这3项，全部通过（member-verification-lib-pg-20261126.log）。加上最后新增1项，库内403项验收条件分批满足，不声称原整组一次通过。既有成员worker/封存/存储11项PG通过（member-verification-m2-pg-20261126.log），API及实际HTTP导出2项通过（member-verification-m2-entry-20261126.log）；均由scripts/test-db.sh新建可丢弃数据库，生产未触及。

最终锁文件all-target Clippy通过（member-verification-clippy-final-20261126.log），fmt与OpenSpec strict通过（member-verification-format-final、member-verification-spec-20261126.log）；较早fmt检查发现新增表达式换行后已修正，原失败日志保留。没有新增CI，测试已在既有scripts/check.sh覆盖。代码冻结于member-verification-source-final.tar.gz，SHA256 9b7bcdcf85edfffaa3aa98c0c8067d7c82cc2084058bbdb531ec52c0489ab099；相对行情输入基线共14个领域代码/测试文件改变，无数据库迁移或接口改动。差异与精确测试名索引分别为member-verification-vs-market.diff、member-verification-acceptance-proof.json。生产仍M2/schema22；本节未新增真实数据运行，不能沿用上一节真实验收次数宣称当前独立成员能力完成。

## 2026-11-26成员实际新闻与业务来源（c6d）

c6d验收完成，register当前18/30；c6e独立确认链及最终能力尚未交付。新增[实际事实DTO](../../src/application/research_member_facts.rs)、[事实来源读取](../../src/infrastructure/research_member_facts.rs)和[所选观察/关联正文核验](../../src/infrastructure/research_member_fact_rows.rs)。按当前及实际前驱成员的原M2证据UUID合并题材需求，原日报可以早于当前M3日；复用独立来源坐标的完整M2根和原请求/构建检查，不制造HistoryDaySource。新闻完整核验原候选、稿件成员、输入页和M1根，再保留实际引用的结构化候选；业务完整核验冻结M0数据集和原截止选择，保留实际修订。所选新闻/业务关联必须与实际来源重新投影相同。交易关联绑定原M2根与实际正文，但不充当强事实，也不在本步重跑群体统计。

[原新闻材料读取](../../src/infrastructure/research_news_material.rs)、[原M2来源坐标](../../src/infrastructure/research_theme_source.rs)由既有读取提取；原公开DTO/错误合同保持。所选正文分页128行、预检大小，完整成员清单和事实输入共享128MiB保留量、2GiB累计传输、单只读REPEATABLE READ连接及120秒总期限，SQL5秒/锁3秒。保留真实采集时点和原公开/有效期，后来业务修订不能替换历史事实。该输入端口不生成ValidatedMembers能力。

[新增7项PG](../../tests/common/research_member_facts.rs)全部通过（member-facts-pg-final-20261126.log，104.57秒）：较早新闻/实际前驱去重、单只读连接和实时源删除后稳定；空选择与明确无映射零池；跨128页交易关联不制造强事实；新闻局部重hash/缺来源拒绝；实际业务修订及完整数据集根；后来的业务版本隔离；多个题材共享原run时完整保留新闻与业务事实。既有新闻6、关联8和候选3共17项PG回归全部通过（member-facts-legacy-pg-final-20261126.log，131.23秒）。这些正向成员场景是synthetic专库夹具，不是实际市场成员证据。

多题材测试首轮栈溢出保留于member-facts-mixed-pg-20261126.log；GDB在测试夹具创建M3历史任务时捕获，尚未进入新事实读取。栈帧测量累计2094296字节，记录在member-facts-stack-gdb和member-facts-stack-frames-20261126.log；Future值大小仅27840/24784/9136字节，不能据此忽略poll调用栈。修正只在该复合测试中让夹具作为独立Tokio任务执行，继续使用默认线程栈并保留所有断言，未提高RUST_MIN_STACK、改release绕过或修改生产worker。初次编译误用TradingGroup枚举及CandidateContent不存在的字段等失败日志也保留，按实际Group/business_signature合同修正。

86项研究定向单元通过（member-facts-unit-final-20261126.log，2.14秒）；锁文件all-target Clippy、fmt及OpenSpec strict通过（member-facts-clippy-final、member-facts-format-final、member-facts-spec-final-20261126.log）。提取前原新闻6项及提取后中间新闻/关联14项也曾通过，但最终验收采用上述17项全变更后回归。测试进入既有scripts/check.sh；没有新增CI或声称完整M4阶段验证。

真实验收复用已验收M3三日专用副本，单只读连接完整重复27.59秒通过。三日没有选中的成员run，全库封存成员run也是0，结果保持no_selected_member_validation_runs；正向事实场景仅由synthetic PG证明。原新闻669/355/617＝1641候选、662/349/604稿件，以及892/751/960＝2603关联的摘要均与前次实际读取相同，逐日完整再读一致；11876旧产物hash前后相等。reader build为6a6447da67169f34b1534d85249e42479e0e36258780621e3e09e92ffc5fa3f4，证据在.local/m4-research/member-facts-real-20261126（exit-status=0），包含独立SQL计数、完整输出、摘要与原产物证明。临时程序首次副本检查因复制早于cargo fmt完成而拒绝，已保存格式化前副本、核对仅排版差异并保留最终编译源码；临时测试入口随后删除。

最终源码member-facts-source-final.tar.gz的SHA256为d77a42256cb284be92d920262b1911e2b13be61469c663a88e136d368838cc3a，448文件；相对c6c基线15个代码/测试文件变化，原M0—M3算法/迁移无变更。317个构建输入摘要一致。差异、逐测试名证据见member-facts-vs-verification.diff与member-facts-acceptance-proof.json；生产保持M2/schema22，未部署。

## 2026-11-26成员独立确认链与能力（c6e）

c6e验收完成，register当前19/30，成员c6a—e全部完成；状态证据、完整能力矩阵与实验持久执行仍待交付。新增[独立确认链](../../src/domain/research_member_independence.rs)和[成员能力装配](../../src/application/research_member_evidence.rs)。按实际评估时点拓扑遍历原前驱闭包，在原构建下复核池/排名/窗口/强事实/原统计绑定及确认；继承确认必须匹配实际前驱的证券和确认正文，保留最初run/hash。原bootstrap响应即使后来成为PriorValidated参考也保持非独立；当前评估才新增的事实不能进入冻结前参考池。保留全部原参考与原最大统计检验族，不筛掉不合格参考重算。

当前Core由原新闻/业务强事实支持；响应由原完整20交易日窗口、999次完整注册控制及全部原参考的独立祖先支持。报告单列事实确认、独立响应通过/未通过、未知原因，强事实可以成立而响应仍未知。未成熟、取消/部分控制、缺失价格、bootstrap和无先验不填零；只有完整独立检验执行后可记录未通过。能力允许明确部分覆盖，并保留所选run的完整成员记录分母、未知数和部分限制；跨题材同一证券分别保留，不声称不同证券数或独立样本数。空选择与明确空池分别为Missing，完整确认数保持无值。

实际行情和事实读取提取为可复用同事务的借用helper，原独立端口DTO/hash不变；组合端口只保留一份成员清单，共享2GiB传输和128MiB保留预算，包含最终证明，不相加多个端口上限。单只读REPEATABLE READ连接、120秒总期限、5秒SQL/3秒锁等待不变，原run之间主动让出执行；未改M0—M3算法、数值环境执行检查或迁移。完整来源hash、原始角色和统计值保留，不以成员能力宣称因果或预测有效性。

[新增5项领域场景](../../src/domain/research_member_independence_tests.rs)覆盖实际Core而响应未成熟、当前事实不进入先验、完整bootstrap响应经实际前驱成为PriorValidated仍未知、原Core事实在冻结后到期但完整响应仍有合法独立参考、完整检验零通过与取消/未成熟区别，以及缺前驱/错UUID/hash/时点/origin/确认拒绝。使用原M2实际规则和计算构造确认，不直接替换标签为成功。首轮5项因夹具冻结日历延伸到评估日而触发“calendar must end on scoring session”，已修正为各自截止并重算日历hash；未放宽产品校验，失败member-independence-domain-20261126.log保留，修正后5/5通过。最终研究定向单元91/91通过（member-independence-unit-final-20261126.log，2.09秒）。

[数据库读取场景](../../tests/common/research_member_evidence.rs)新增7项：实际Core及继承确认的只读单连接/源表删除后重复/旧根不变，空选择、明确空池、超过128成员的完整未知群体、旧构建身份、缺市场特征不制造响应，以及一条Core一条未知仍保留完整分母和部分能力。[完整响应链场景](../../tests/common/research_member_response.rs)新增2项，在专用PG中封存明确synthetic的M1残差，M2实际执行20交易日/999次控制：bootstrap父→PriorValidated子仍为未知；Core父→原事实到期后的响应子全部4条独立通过。完整读取及再次读取相同。这些残差是工程夹具，不是从原始日线拟合的实证，不证明统计校准。日历版本初次复用导致两个PG场景被原policy.version约束拒绝，修正为不同内容使用独立版本；初始失败日志保留，未关闭约束。

新增PG分批证据：member-independence-pg-20261126.log的7/7含6个新场景和原多题材联合场景（65.99秒）；member-independence-response-pg-20261126.log中新增部分分母1项通过、上述日历版本2项失败，原失败不改写；仅修正两项后member-independence-response-calendar-fixed-20261126.log的2/2通过（15.02秒）。原行情7项和事实7项完整回归member-independence-input-regression-20261126.log的14/14通过（113.96秒），含加强后的多题材业务/新闻能力共同证明；合并去重为23个PG验收场景，不声称单次23/23。最终锁文件all-target Clippy、fmt及OpenSpec strict通过；原测试仍进入scripts/check.sh，没有新增CI。

真实验收使用已接受M3三日专用副本，debug构建b0a28ed86968daca662316ba27a9a8b1a601d0f7e61c8063f81748deafa847f9、单只读连接完整读取/重复9.32秒通过。三日明确成员选择及全库封存成员均为空，ValidatedMembers为Missing/no_selected_member_validation_runs，未声称验证后零成员；正向成员证明仍仅来自上述synthetic PG。原c6a清单、c6b行情输入和c6d事实输入hash逐日与原验收相等，11876旧产物hash完全不变。证据目录.local/m4-research/member-independence-real-20261126含精确程序/二进制、固定请求、SQL源核对、逐日结果/summary与exit-status=0；临时test入口已移除，320个构建输入核对不变。

最终源码member-independence-source-final.tar.gz包含453文件，SHA256为8e0460be28a579a0bbca97ac837480645b8f9df6fdc612661c004deec2b9eb46；相对c6d为14个代码/测试文件变化，无原M0—M3算法或迁移改变。完整diff与逐测试名索引见member-independence-vs-facts.diff和member-independence-acceptance-proof.json。生产仍M2/schema22；下一项c7状态来源和冻结窗口证据，完整M4尚未交付。


2026-11-26 状态来源实施中：原c7拆成c7a完整封存清单、c7b输入投影/能力两项，范围不变。完整原请求、冻结输入、逐日快照及物理源行已实现；同一只读事务内沿原跨窗口前驱核验，不使用最新状态。5个新增PG场景已通过（四场景74.98秒、非空冻结池10.99秒），91研究单元2.27秒及最终fmt/Clippy6.86秒/strict通过。跨21日窗口实际前驱仍在验收，c7a尚未勾选。

真实三日完整3340个选中状态run（670/1026/1644）、5706个窗口快照记录（670/1696/3340）已逐项读取及全量序列化重复一致；均保留insufficient_data，冻结成员池均为空。debug全程266.44秒、各有界端口未超过原120秒限制，原11876项产物hash不变，证据`.local/m4-research/state-inventory-real-20261126/`。这只证明封存清单，尚未授予状态能力或有效预测。原构建保留；新读取构建a82687e9015cac69ec750536e671a5d1593364123c12cac84e9a93f6b2e7fb2a，323个构建输入核对不变。

读取审查发现原M3窗口增长会合并日历证据，其source_hash包括完整日历；因此新run较早帧的hash不能与原日末条快照直接相等。实际只读核对4104对一日/两日同片段窗口，帧内容全部相同而日历/来源hash均不同。M4改为绑定每个原日的实际末条快照和原窗口选择，完整窗口仅追溯当次计算，不回填旧状态；未修改M3产物。初轮4PG的1通过/3失败记录保留（2项该口径误判、1项预期错误字段），修正后4/4通过。首个跨窗口测试的重复新闻未形成持续21日同片段，完整22日执行后测试假设失败；当前改用永久有效合成业务关系，未放宽21日规则。另一次准备命令因删除临时真实验证target与cargo fmt并发而失败，未运行PG；最终fmt/Clippy在target移除后通过，原因独立保存在state-inventory-preparation-note.json。


c7a完成（2026-11-26）：更正后的持久业务关系夹具通过实际22日M0—M3流程与跨21日窗口/实际前驱损坏拒绝，343.71秒；日志state-inventory-rollover-business-pg-20261126.log。此前重复新闻夹具的完整执行结果保留，不将其当成产品回归。共6个不同PG场景与91研究单元满足验收（97个条件分批运行，并非一次全阶段统一检查）。当前20/31，c7b仍未完成。代码新添应用清单、状态物理记录和历史窗口读取模块，既有M0—M3算法/迁移未改；生产M2/schema22未部署。现有scripts/check.sh覆盖永久测试，无新增CI。

最终源码封存state-inventory-source-final.tar.gz及state-inventory-artifacts-final.json，457个文件、相对c6e的9个代码/测试文件改动已审阅；97条件和真实重复/旧hash证据索引state-inventory-acceptance-proof.json。真实读取构建323个输入与当前生产代码源一致；真实临时target删除前与保存的已编译源码精确核对，源和binary仍保留。本项只提供实际封存清单；状态原投影、实际输入及独立成员限制将在c7b校验，不能由清单存在授予能力。

后续实施拆分：为保持每项独立验收，剩余c7b拆为行情输入c7b、片段/成员输入c7c和规则/能力c7d，当前20/33，范围不变；先完成实际行情及原观测投影，不提前授予能力。


c7b工程验证（2026-11-26，尚未完成真实验收）：实际状态行情读取复用完整M1根/采集页/特征核验，按原report UUID合并所有冻结池证券并保留明确缺失；空池仍检查完整市场分母。原M3行情投影提取为共享纯函数，核对每条原始价格/量额/残差观测及合并日历，真实接收时刻与exploratory报告时点分开。此输入证明不验证成员来源或授予状态能力。

提取前7项成员行情PG和1项状态来源PG分别101.81秒/17.50秒通过，提取后同8项116.76秒通过，封存state-market-extraction-source.tar.gz。新4项PG57.18秒全部通过：完整双日/单连接/源表移除后读取、非空池及原投影/日历、实际缺失证券保留原分母1、池外特征局部重算hash及采集页损坏拒绝。144研究/状态单元3.27秒、all-target Clippy38.45秒通过；真实三日完整窗口和原M1输入重复仍在运行，task c7b继续未勾选，当前20/33。日志state-market-inputs-*及state-market-real-20261126/。

c7b真实三日验收已通过（475.11秒），完整重复、原清单hash及11876旧产物均相同；正在补充原任务要求的实际21日窗口切换行情覆盖验证。c7c进一步按片段输入c1、成员输入c2拆小，范围不变，当前20/34；两项仍未完成。


c7b完成（2026-11-26）：[状态行情输入](../../src/application/research_state_market.rs)及[实际来源读取](../../src/infrastructure/research_state_market.rs)已通过验收。完整行情根/实际采集页、原冻结池所需观测、明确缺失及合并日历均核验；所有输入共享2GiB传输、128MiB保留和单只读事务/120秒端口期限。成员来源与最终状态能力仍单独验收。

在前述8项提取回归及4项新增PG之外，[22日窗口夹具](../../tests/common/research_states.rs)补充实际第22日新窗口读取全部21日前驱行情、22份报告去重和原完整根核验，通过339.50秒（state-market-rollover-pg-20261126.log）。合计13个不同PG与144定向单元＝157个验收条件，分批运行，未声称一次统一阶段检查。最后fmt及锁文件all-target Clippy7.03秒通过（state-market-inputs-format-verified、state-market-inputs-clippy-verified），规格严格校验通过；永久测试已在原scripts/check.sh覆盖，无新增CI。

真实副本三日全部3340状态运行、5706窗口快照关联的原M1报告均核验，完整市场5586/5585/5586证券；每个日选择只保留1/2/3份去重报告，空冻结池也校验全部行情根。原c7a清单hash与逐日完整序列化重复一致，真实接收时间仍晚于历史分析日，原数值环境保留。debug总计475.11秒，各端口原120秒限制未变，11876项旧产物hash相同，目录.local/m4-research/state-market-real-20261126（exit-status=0）。reader为8f1e68493d9dc46a8d939f6187a7df95bb59deaa9ae4647e6efcce434c1690d2，327个构建输入与当时源码核对一致；临时验收入口在与保存的编译源码逐字核对后删除，原source/binary/请求/完整输出均保留。实际冻结池全为空，正向成员和缺失证券场景仅由synthetic PG证明。

构建指纹准备校验首次按字符串排列路径，误报与Rust PathBuf分量排序的差异；修正排序后同一个已编译binary指纹精确相等，无产品重建或数据运行失败。verify-preparation-failed.log和preparation-note.json保留原准备失败。最终源码state-market-source-final.tar.gz的SHA256为508e3065d2275d748497d8eb2f9330573456a4bae79d33d32dcf038c06eaf81b，462文件、相对c7a的15个代码/测试文件差异已审阅；索引state-market-artifacts-final.json、state-market-vs-inventory.diff、state-market-acceptance-proof.json。源码封存在下一项片段读取改动前，不能用本节检查代表后续代码树。当前21/34；M4未完成，生产M2/schema22未部署。


c7c1工程验证已通过（2026-11-26，真实验收进行中）：[片段投影核验](../../src/application/research_state_episodes.rs)按原窗口逐日检查候选、覆盖和完整发现名单；窗口首日无观察时，沿明确物理前驱分支核验最近实际观察。实际读取完整原EpisodeInputs和EpisodeStep根、原请求/构建及全部物理快照，并核验原M2总根/原始观察归属和M1报告根，复用原覆盖规则；不重新计算M3匹配，也不以片段发现名单授予成员或状态能力。

原片段step读取提取到独立来源坐标helper，原候选接口/错误与序列化保持；覆盖计算仅提取已有纯规则。提取前3项候选PG21.39秒、提取后候选3项及原状态来源1项共4项20.74秒通过。首次测试命令把两个过滤名放在cargo参数位置被拒绝，未启动测试，失败保留state-episode-extraction-command-failure-20261126.log；修正为测试程序参数后通过。

新增4项PG20.89秒通过（state-episode-inputs-pg-20261126.log）：完整双日/单只读连接/实时源删除后重复，范围外原观察与相同规范快照的其他物理分支隔离，原输入和局部hash一致修改仍被完整step拒绝，以及原祖先物理快照与局部hash一致修改被拒绝。部分覆盖采用已核验SQL来源上的明确synthetic投影对照，原候选false改为未知后才匹配；该纯函数对照不宣称改变后的来源得到物理证明。动态发现非空而原冻结池为空时，池仍为空。144定向单元3.04秒、all-target Clippy39.78秒通过，新增临时真实验收入口后fmt/Clippy0.48秒及strict也通过。真实三日完整重复正在运行，c7c1继续未勾选。


c7c1完成（2026-11-26）：真实三日全部3340状态运行所用的原片段根、冻结输入、完整物理快照及发现投影通过，逐日原片段快照670/356/618，来源按UUID去重为1/2/3份。原新闻覆盖Complete、市场Partial、业务Unavailable均保留；原片段构建1a00c1ce64620441791e47bcdbc7632e884dc481830d70ab480112d619968e13保持，原c7a状态清单hash不变。完整序列化重复350.70秒通过，11876旧产物hash相同；各端口120秒、单SQL5秒和锁3秒限制未变。目录.local/m4-research/state-episodes-real-20261126（exit-status=0），新读取构建6ec04dba1f4f34955d49e225641f57f469cba4c8dd297d09871d66a3969c1766，331项构建输入核对一致。临时真实测试在与已编译源码精确匹配后删除，source/binary/请求/逐日完整结果与原产物证明保留。

工程验收合并去重为8个PG及144单元＝152个条件，逐测试名索引state-episodes-acceptance-proof.json；提取前后的step读取函数体和覆盖计算函数体完全相同，机械对照保存在state-episodes-extraction-review.json。最终源码state-episodes-source-final.tar.gz的SHA256为9e445143c4e2c377069cb170bb7827ef9b6c8907bae3ab40207d6d7694fd5185，467文件、13个代码/测试差异已审阅；manifest与diff为state-episodes-artifacts-final.json和state-episodes-vs-market.diff。没有迁移或原M3算法改动。当前22/34，实际成员资格和状态能力继续由c7c2/c7d核验；本项不建立独立确认或预测有效性，生产仍M2/schema22。

c7c2工程验证（2026-11-26，真实复核进行中）：[成员投影核验](../../src/application/research_state_members.rs)及[组合来源读取](../../src/infrastructure/research_state_members.rs)在同一只读快照核验原状态行情、片段、冻结前和当日成员、实际前驱闭包、实际事实及独立确认。共享原2GiB传输/128MiB保留预算和120秒期限；完整重建原冻结池、排除和当日确认，保留原M3标记，另行记录仍有效的独立确认。不把成员run在原评估日的独立标记直接沿用到状态冻结日；所有原分母和未知成员保留。

共享成员闭包、行情/事实输入、确认链证明及片段读取的提取，前31项PG118.64秒、后35项PG132.10秒通过（后者增加4项原片段回归），冻结提取源码与diff为state-member-extraction-source.tar.gz及state-member-extraction.diff。新增5项PG分批通过：空选择/单只读连接/原摘要与全量重复、当日Core不回填冻结池、范围外原成员及缺行情分母/物理结果删除拒绝、自举成员保留但无独立资格、原Core在冻结前过期后不能提升仍有效的自举响应。最后一项通过真实M1/M2/M3合成流程产生混合确认，而非直接伪造成员DTO。原2项响应链回归14.89秒再次通过；147项研究/状态单元3.14秒通过。

首轮新增4PG有2通过/2测试准备失败（state-member-inputs-pg-20261126.log）：额外历史新闻窗口使整体跨度超过原七天限制，删除冻结池行被原外键拒绝。测试改为显式单个历史24小时新闻窗口、删除无后继引用的实际成员结果行，未放宽产品窗口/约束；仅重跑失败2项18.00秒通过（state-member-inputs-pg-fixtures-fixed-20261126.log）。过期Core场景17.99秒通过（state-member-expired-core-pg-20261126.log）。真实三日组合读取采用release执行，源与二进制绑定333个构建输入；当前c7c2仍未勾选，等待真实重复、原摘要与11876旧产物核对结束。完整状态规则和能力仍归下一项c7d，生产保持M2/schema22。


c7c2完成（2026-11-26）：真实三日全部3340状态运行和5706窗口快照的原成员输入复核完成，完整序列化重复97.62秒通过（应用计时97.56秒）。原c7a清单、c7b行情材料与c7c1片段材料hash逐日相同，11876项旧产物hash未变。实际三日均未选择任何状态成员来源，证明清单为空、latest_member_received_at为空；不能宣称真实独立成员或验证后零通过。正向/过期/自举证明来自明确synthetic的PG场景。该字段只表示成员来源接收时间，不代表状态全部来源的最晚接收时刻。

验收目录.local/m4-research/state-members-real-20261126（exit-status=0）保留固定请求、完整逐日结果、原产物证明、精确程序与release二进制；读取构建4d8303563102a6608477e563e5885f4a1fa00b2b9f1179f8856f0cf6e5da17cf的333个输入均核对一致。组合读取沿用原120秒/SQL5秒/锁3秒和共享预算；采用release是基于此前debug完整组合读取成本，无放宽期限或减少来源。临时验收入口在最终Clippy通过及源码精确比对后移除。

本项合计40个不同PG与147单元＝187个条件，分批验收，索引state-members-acceptance-proof.json；fmt及最后锁文件all-target Clippy7.51秒、OpenSpec strict通过。源码封存state-members-source-final.tar.gz（470文件，SHA256 006ae8c2fa52c1b59c00bf972f97ff9bd0c079f5c75b3ea6f4d5c1639dedd3a5），相对c7c1的14个代码/测试文件差异已审阅，完整manifest/diff为state-members-artifacts-final.json与state-members-vs-episodes.diff。没有迁移或原M3算法变化；永久测试由原scripts/check.sh覆盖，无新增CI。当前23/34；下一项c7d核对原注册状态计算及实际能力，完整M4和持久实验仍未完成。
# 2026-11-26 状态原计算与独立能力 c7d 已验收

[原计算复核](../../src/domain/research_state_calculation.rs)使用每个原 run 登记的 v1/v2 精确十进制规则、原完整窗口及实际前驱，比较完整结果；指标、分母、状态或持续天数即使局部重算 hash 后自洽，仍不能绕过计算验证。M2 原浮点统计未重新拟合，旧构建、M3 算法与迁移未改变。

[状态证据](../../src/application/research_state_evidence.rs)把独立固定池的连续指标与状态标签资格分开。成员独立确认逐原窗口日校验有效期，保留全部原池，不删除不合格成员后重算。单个独立成员的可用连续指标可以保留，但不足最低成员数的状态不能升级；完整四 Core 来源可支持原 Emerging 标签，同时不完整新闻发现下的 NewConfirmed 仍为 Unknown。Unknown、WaitingWindow、NotApplicable 分别计数，均不填零；Candidate/IndependentEvidence 标记本身不授予状态能力。后续 B6 只能使用明确合格的指标及标签，不能把原始字段存在当作资格。

[同事务适配器](../../src/infrastructure/research_state_evidence.rs)复用已核验的实际行情、片段和成员材料，核验全部原报告采集单元，包含历史范围外祖先新闻及成员来源；实际接收边界不回填。原单只读 REPEATABLE READ 连接、120 秒期限、SQL 5 秒/锁 3 秒、2GiB 来源及128MiB保留预算不变。取消计算返回失败，不返回部分成功。

工程验证共9个不同PG和152定向单元＝161个条件，分批通过，逐测试名索引 `.local/m4-research/state-evidence-acceptance-proof.json`。6项成员/状态场景24.44秒；实际22日跨21窗口前驱通过（state-evidence-window-pg-20261126.log，组合执行351.24秒，另一个夹具当时失败）；窗口内过期1项30.61秒；完整正向标签1项14.17秒。152单元3.28秒、最后fmt、锁文件all-target Clippy19.86秒及OpenSpec strict通过。永久测试由已有scripts/check.sh覆盖，未新增CI。

准备与夹具失败完整保留：首次缺测试类型限定名导致编译失败，未运行PG；过期场景先遇日历版本冲突，随后单日替代窗口及群体合并使目标双日窗口不存在，改为明确synthetic行情选择隔离群体后通过，未改变生产规则；正向测试最初错误期待NewConfirmed可用，实际原发现覆盖不完整，修正为断言Unknown且合格状态并存。原失败日志均保留在上述索引，未关闭约束或弱化业务条件。正向价格/残差及新闻是工程合成夹具，不证明实际市场统计或预测有效。

真实三日完整3340状态运行、5706窗口快照复算及全量序列化重复110.44秒通过（应用计时110.378840658秒），原c7c2输入hash逐日相等，11876旧产物hash不变。实际原冻结池为空，所有States能力为Missing，合格指标及状态标签数均0，未宣称实际独立状态成立。原不足状态、未知指标和真实接收时间完整保留。目录 `.local/m4-research/state-evidence-real-20261126` 的exit-status=0，含固定请求、完整输出、精确源码和release二进制；读取构建3b6587a941f9a8532b16ecf8ddb64583e295cd44fc8a3b962f4d18126d92ca05绑定336项输入，临时入口在最终检查完成及源码逐字比对后移除。

最终源码state-evidence-source-final.tar.gz含474文件，SHA256为5a24ada63fa4f6e72264de194e2b011ee036400c44c4643123a9f07de40ce38d；相对c7c2的14个代码/测试文件差异已审阅，manifest和diff为state-evidence-artifacts-final.json及state-evidence-vs-members.diff。实验登记当前24/34，下一项c8完整十一族能力矩阵；完整M4和持久实验仍未交付，生产仍M2/schema22。

# 2026-11-26 十一族能力矩阵 c8 已验收

[日级组合合同](../../src/application/research_capability_sources.rs)及[实际来源装配](../../src/infrastructure/research_capability_sources.rs)已接入全部明确选中历史日，在同一只读快照核验十一族来源及交叉引用，保留各原读取结果hash和完整/未知计数，再复用原B0—B6矩阵规则。新闻/群体/关联借用已核验对象，成员与状态组合复用原证明流程；不授予模型实现、训练充分性或预测资格。

4项新增PG覆盖完整双日/单只读连接/固定前缀与原六类读取摘要/删除实时源后全量重复，完整独立状态仍继承缺行业风格，混日或局部重算DTO拒绝，以及统计未知与物理状态损坏区别。受影响的关联、成员、状态23项原PG86.17秒通过；152定向单元2.88秒通过。首批4项25.29秒、预算修正后4项40.47秒，去重共27 PG +152单元＝179条件；最终fmt、锁文件all-target Clippy50.92秒及strict通过。初次借用hash移动及测试闭包生命周期编译失败均保留，均未启动PG。

真实首轮56.68秒因capacity_exceeded/state_bytes失败，证据位于 `.local/m4-research/capability-matrix-real-20261126/cumulative-scratch-failure`，含当时源码、构建、二进制、请求和原日志。问题在新组合循环将已释放的逐日临时材料永久计入128MiB索引预算；原三日成员输入序列化大小分别18,271,768、38,072,726、70,319,170字节，加其他临时来源后超过累计上限。修复为完整索引持续累计，日内材料只使用该时刻剩余空间，且最终日结果与来源共存时仍检查额度；作用域结束实际释放后才复用空间。来源传输仍全请求累计2GiB，128MiB上限不变，设计和规格已同步。首轮前后11876旧hash不变，未修改旧来源。

修复后真实完整三日首读65.16秒、两次全量序列化重复共130.83秒通过，每次端口仍遵守原120秒期限。六类原读取结果hash逐族与既有验收相同，完整十一族及历史索引无遗漏，11876旧产物hash不变。最终矩阵46,288字节，保留全部来源计数与限制。B0/B1仅来源合同Supported，B2/B4/B5 Degraded，B3/B6 Unsupported；真实States全Missing使B6缺必需族，不能误记为只有降级，更不表示已有可训练或有效预测。首轮预算修复后的验收脚本曾错误期望B6降级，在全部来源核对通过后被该断言拒绝（65.13秒）；按已注册规则更正为Unsupported及明确缺States，未改变产品规则。失败源码/二进制/原日志保存在expected-baseline-failure，完整矩阵和原产物证明保存在capability-matrix-real-20261126（exit-status=0）。

原双日PG加强缺States时B6必须Unsupported的断言，单项24.70秒通过；仍为27不同PG+152单元＝179条件，不重复计数。最后fmt、锁文件all-target Clippy7.90秒、strict通过。真实读取构建8ee739aaa422080d436940452d55568e51c2b18ee88fef16c0ca962d8c0be075的338个输入全部核对一致，精确程序和binary保留，临时target在检查结束及逐字比对后删除。没有迁移或原M0—M3算法变更。

最终源码capability-matrix-source-final.tar.gz含477文件，相对c7d的12个代码/测试文件差异已审阅，SHA256为9c3a0c70bf8b48dd8e01458ae3ec49ceadaa04e47e426b3cc0e444ee99b3c107；manifest/diff/逐测试名索引为capability-matrix-artifacts-final.json、capability-matrix-vs-state-evidence.diff、capability-matrix-acceptance-proof.json。实验登记当前25/34，继续2.1d完整索引和固定样本批次装配；持久实验、模型及完整M4仍未交付，生产仍M2/schema22。



## 2026-11-26：d1完整来源索引工程增量（未验收）

完整来源索引已联合固定历史、完整候选/实际物理谱系、十一族能力、结果版本/标签和原始日历。同一只读REPEATABLE READ事务与累计来源/保留预算贯穿组合读取；规范快照跨日去重，全部物理别名及父边保留。候选使用借用快照重建原完整hash，原候选/独立能力/标签读取合同保持。研究日历保留原证据，裁取触发、实际标签终点及显式embargo所需连续日期，缺口、冲突和必要区间超过400自然日均拒绝。

首轮3新增PG通过，随后增加日历边界和历史摘要局部一致篡改反例。摘要的selected_days可与原前缀不符的缺陷先在`source-index-prefix-shape-red-20261126.log`复现，再通过保存完整原HistoryView并从其重建ResearchHistoryIndex修复；没有削弱断言。修复后15项相关PG（含3新索引、5祖先、3结果及4矩阵）和153项研究/状态单元通过，日志`source-index-regression-pg-corrected-20261126.log`、`source-index-domain-20261126.log`；新增预算单元证明共享正文只占一次空间，实际物理别名仍消耗同一余额，一字节不足不能成功。首个多过滤命令参数位置错误日志保留，未执行测试不计入通过。

真实三日完整组合首次120.02秒超时，故d1保持未完成，清单25/35。失败源码、请求、二进制、构建输入和日志完整保存在`.local/m4-research/source-index-real-20261126/initial-timeout/`；11876项原产物hash前后完全相同。当前正在测量各组合阶段的耗时与剩余预算，以定位重复工作；未提高120秒期限、128MiB保留或2GiB传输上限，未删减来源。最新源树最终检查及真实完整重复仍待完成，M4实际实验、模型和成交模拟均未交付。


## 2026-11-26：d1完整来源索引验收完成

同一只读快照下完成原历史前缀、1644个候选及1644个规范快照/物理来源、3339个完整结果版本和1644个标签坐标、十一族能力及实际日历绑定。独立旧候选/祖先整体指纹和全部c8每日能力证据相同，完整输出两次逐字节一致；12649838字节，原始观察1644、成员引用1306、36个标签有数值，但不授予研究有效性。实际选中1644个结果日历引用共用1份原正文，研究日历为[2026-11-13,2026-11-18)。真实首读115.609秒、包含旧读取对照和全量重复总231.380秒，11876旧产物hash前后相同；生产M2/schema22未改。

原120秒组合超时经测量定位：能力约66.6秒、全部候选/祖先约1.2秒，结果输入存在重复嵌套完整校验。去掉source中已验证data的再次validate，以及PreparedOutcomeInput→Version→Data→Contexts链上两次相同数据验证；委托入口仍先做完整原校验，计算、错误条件、数值和hash格式不变。原114结果单元在修改前通过，修改后263研究/状态/结果单元、18结果来源/存储/接口及新索引PG通过；连同此前关联范围合计27不同PG+263单元=290验收条件。临时材料空间复用和永久索引累计扣减保持，120秒总期限、SQL5秒/锁3秒、128MiB保留及2GiB传输上限未提高。

两次原超时保存在真实目录`initial-timeout/`、`instrumented-timeout/`。首次优化已返回完整索引，但验收程序误将候选hash与旧候选+祖先整体hash比较，失败保存在`wrong-candidate-proof/`；修复验收程序为分别核对原整体及候选指纹后，新构建全部通过，没有改变生产判断来迎合断言。前缀摘要红测、Clippy map_entry和错误测试命令日志同样保留。

证据：`.local/m4-research/source-index-acceptance-proof.json`及`source-index-real-20261126/summary.json`；最终release构建`f8a65e383d84101693a7b232e186e0a4859cae4be7264437fcb9ed5b731b08ab`，341个runtime构建输入；完整源码481文件、14项相对c8改动，`source-index-source-final.tar.gz` SHA256 `b9c69a7a0cb3a02abce6758648f68ef4b0a443ac15460b30689183bec483f1ad`，manifest/diff已保存并审阅。最终fmt、锁文件all-target Clippy、OpenSpec strict和132项文档链接检查通过；临时真实程序精确保存后移出测试树。清单26/35，d2样本隔离/全局依赖/固定批次以及实验持久执行继续逐项实施，完整M4尚未交付。


## 2026-11-26：d2全样本与固定批次工程增量（未验收）

已将完整来源索引接入四段分配、实际标签信息区间隔离和全局谱系/证券/时间块依赖；按稳定sample_id排序后保存定位符、每样本hash和固定128批计划。读取批次时物化完整候选/原结果标签/分区/隔离原因/全局依赖，验证批准备根和每行正文；跨批共享组仍使用全局身份，未知和范围外样本不删去。冻结前检查单样本1MiB及含完整JSON包络/分隔符的实际批次128MiB，完整冻结对象也受128MiB限制。

3项新PG完整通过（`sample-batches-contract-pg-20261126.log`，24.55秒），覆盖完整两日、未知、serde/重复、实际业务范围外、全部区间移后后的零合格留册、改组/丢行/错定位及局部重算hash拒绝。补充的跨日实际父边保持同谱系组断言通过（`sample-batches-lineage-pg-20261126.log`，23.76秒）；100研究规则单元、最终fmt和锁文件all-target Clippy通过。当前真实三日首轮完整准备已形成13批（12批128、末批108），全部1644样本保留，跨批证券/时间块共享关系已核对；第二遍全量来源/准备/逐批字节复核及旧产物保持仍在运行，d2保持未勾选，进度26/35。


## 2026-11-26：d2完整样本与固定批次验收完成

真实三日完整1644样本均保留，按稳定身份分13批（12×128+108），四段数量与全局谱系/证券/时间块依赖在分批前冻结。两次完整来源读取、准备对象及每批序列化均逐字节一致；4个跨批证券共享组和1个跨批时间组未被拆开。36个标签有值、1608未知，全部位于校准段，训练/调参/测试段均零；不宣称可训练或有效预测。全局准备对象15,762,160字节，首次完整准备117.383秒（其中来源116.440秒），两轮总233.591秒；原120秒来源端口与128MiB冻结、单样本1MiB容量保持。11876项旧产物hash前后完全相同。

新增3项PG及100研究单元均通过；跨日父边共同谱系、完整全局分母、范围外及零合格留册、局部一致篡改和缺行拒绝已有直接断言。最终格式与锁文件all-target Clippy通过；验收程序和release二进制精确保留，342个runtime构建输入核对一致，临时target精确比对后移出测试树。构建fd3ea25dc5ecec9e2fe2e55e7b2e33fdcc3085d8000d6a5387445973dff29878，二进制SHA256 24f323a1f54bc7e358d693379ce6cbd9979e1916630d0dbd953b7278033dcad9。

相对d1仅4个代码/测试文件变化，全部差异已审阅；483文件源码包sample-batches-source-final.tar.gz SHA256 d32fc3816c886fb251fb34b7686cf909be5e14e29923389beaa6e3133485d1b8。证据为`.local/m4-research/sample-batches-acceptance-proof.json`、sample-batches-artifacts-final.json、sample-batches-vs-source-index.diff和sample-batches-real-20261126/summary.json。d2完成，清单27/35；持久实验、执行器及用户入口仍待实施，生产仍M2/schema22。


## 2026-11-26：2.2a不可变登记工程增量（未验收）

持久化任务拆为登记/来源2.2a及批次/汇总2.2b，总数36、已完成27。新增schema28追加研究意图和逐日实际来源关系，复用M1唯一intent_key/真实created_at/构建与retry身份；来源读取和全局准备在短写事务前完成。任务、完整冻结准备及来源关系原子创建，缺意图/缺来源、混入其他日、不可变内容更新/删除均由SQL拒绝。读取先检查JSONB传输大小，再复核完整原业务hash、冻结输入、全局派生与物理来源清单；批次实际持久提交尚未接入。

4项登记PG条件全部通过：首组3通过，另一项并发归并已通过但后续retry差异夹具将默认86400加1，先被合法的配置上限拒绝；保留原失败日志registration-pg-20261126.log及原夹具，改为合法86400减1并先validate，单项完整20.14秒通过（registration-concurrent-corrected-20261126.log）。覆盖并发首次登记、原真实时钟/输入、后续来源变化不替换、业务/retry/跨kind冲突、缺来源事务回滚、混源、不可变、损坏读取拒绝，以及带M1—M3产物从schema27升级并重跑迁移后原hash保持。最终fmt与锁文件all-target Clippy通过；既有M1任务回归及真实副本全量登记仍在进行，2.2a保持未勾选。

真实写验收另从M3已验证备份恢复独立M4容器及持久卷，恢复的11876原产物hash与备份完全相同，不迁移M3已验收副本和生产。恢复证据位于`.local/m4-research/registration-real-20261126/`，当前仍需新构建执行登记、重复/冲突/取消保留及最终旧hash核对。


## 2026-11-26：2.2a不可变实验登记验收完成

新增4项PG及原M1任务6项回归通过，共10不同条件；后者覆盖claim/owner、原子checkpoint、取消、心跳、期限/进展/重试和耗尽批量回收。fmt、锁文件all-target Clippy、strict及135文档链接检查通过。schema27带已有M1—M3产物升级及重复迁移保持全部原hash，数据库约束拒绝缺意图、缺来源、混日及更新/删除，异常读取明确失败；原retry超限夹具失败与修正证据保留，没有更改产品规则。

真实M4独立持久副本从M3已验证备份恢复后升级schema28，生产M2/schema22和已验收M3/schema27副本均未修改。完整1644样本、13批计划、3个实际来源日已原子登记为14单元任务；真实registered_at为2026-11-26T00:54:17.622876Z，未回填到行情日期。首次来源读取/准备/登记115.148秒，含完整重读、旧d2证明对照、重复/冲突、不可变和取消保留的验收共118.663秒。完整冻结登记15,764,160字节，两次重读完全一致；任务仅登记后取消，全部输入保留，不声称样本批次已提交或实验已完成。仍为36有值、1608未知、训练段为空。11876项旧产物hash完全相同。

最终构建29d3b3f33c55b0073d5b0dffd215b2a5a7e6cac8a2b049bf1ed12b348b20bc4a，345个runtime输入逐项核对；二进制SHA256 1bca860bfb01e8137dc01102672c498a2e03f1dfee43dd065652fa5d1d0daef0。相对d2共7项源码/测试变化，487文件归档及完整diff已审阅；源码SHA记录在registration-artifacts-final.json。证据为`.local/m4-research/registration-acceptance-proof.json`、registration-real-20261126/summary.json、registration-source-final.tar.gz及registration-vs-sample-batches.diff。临时真实程序精确保留后移出测试树。清单28/36，接续2.2b批次与汇总封存，完整M4仍未交付。


## 2026-11-26：2.2b批次与汇总工程增量（未验收）

新增schema29样本/批次/结果追加迁移和独立研究持久端口。批正文逐行重算并绑定原冻结批计划/定位，单批128样本与M1 receipt/checkpoint原子提交；SQL延迟约束拒绝缺行、缺receipt和越过未提交批的进度。每行保留实际来源日、样本身份、阶段、人群和资格字段并与正文绑定。最终封存前完整重验登记和全部实际批正文，再在当前owner/期限下原子保存汇总、末receipt及任务成功；四段任一合格样本为空则insufficient_data，始终不声明拟合模型或研究有效性。既有领取白名单补入研究任务，但自动执行分支仍为2.3。

6项新增PG已完整22.11秒通过（batch-storage-pg-claimable-20261126.log）：完整批和汇总、旧owner/失败receipt整批回滚、正文损坏及缺行拒绝、SQL缺输出不能前移进度、schema28已登记输入升级保留，以及实际空来源零批/单汇总。补充的并发同批提交、SQL直接拒绝旧owner、局部重算hash仍不能声明model_fitted两项21.90秒通过，仍是6不同测试而非8项。锁文件all-target Clippy89秒通过，最终回归/真实副本全部13批验收尚在进行，2.2b保持未勾选，进度28/36。

过程失败保留：首轮仅因测试动态SQL不满足SQLx静态安全合同而编译失败，改为静态语句；随后迁移CASE表达式缺括号被真实PG解析拒绝，原SQL保存为batch-storage-migration-syntax-failure.sql；修正后6项测试均到达领取阶段，发现新kind未列入原领取白名单，按真实生产领取路径补入后通过。未绕过SQL安全检查、手工伪造lease或放宽原预算。相关失败日志为batch-storage-pg-20261126.log、batch-storage-pg-static-20261126.log、batch-storage-pg-migration-fixed-20261126.log。


## 2026-11-26：2.2b批次与汇总验收完成

6项新PG、6项原M1任务及8项登记/历史所有权回归全部通过，共20不同条件；并发同批、旧owner直接SQL拒绝及伪造已拟合汇总反例也通过。fmt、锁文件all-target Clippy、strict及136文档链接检查通过。此前失败记录保留，最终源码11项变化/493文件已逐项核对与审阅；归档SHA256 f4f6337974a231d20c949e120885fb1a646bcb1ead4bf6fa1751879462a3d865。

真实独立M4副本从schema28升级29，旧登记逐字节保留；1644样本全部13批提交，每批128条、末批108条。在checkpoint6释放后第二个实际owner接续，旧owner提交被拒绝；每批重复提交/实际正文重读一致，完整14个receipt及最终汇总原子封存。登记114.07秒、持久执行17.53秒、整体132.70秒；结果insufficient_data（36有值、1608未知，train/tune/test为空），model_fitted与research_eligible均false。11876项原M0—M3产物hash完全相同。

构建166d9ab12cfbaaf51016ebb5aa1bd44588e6ffb5559515fb4ae6cd1f83acf553，350个runtime输入逐项核对；二进制SHA256 a6cae32b604c61629d92ebb3adc843b4d95894533528cd9e6fc367314ceb4685。证据：`.local/m4-research/batch-storage-acceptance-proof.json`、batch-storage-real-20261126/summary.json、batch-storage-artifacts-final.json及batch-storage-source-final.tar.gz。临时真实程序精确保留后移出测试树。清单29/36；本次验收持久端口，worker/公开入口仍分别待2.3/第3组。原M3副本schema27和生产M2/schema22未改动。

## 2026-11-26：2.3 worker工程增量（真实验收待运行）

已接入原M1执行循环，完整冻结登记在每次attempt首单元核验一次，固定批次物化使用有界CPU任务并保留全程心跳；提交/最终汇总继续复用2.2b端口及所有权隔离。7项新增真实PG验证94.72秒全部通过：完整样本封存且不读原始上游、已提交前缀租约过期接续/旧owner拒绝、读取阻塞时心跳保活及退出释放、取消保留、单元超时重试不改原输入/期限、冻结输入损坏确定性失败、总期限到达保留前缀。期间6/7已返回但末项仍运行，检查等待状态前该测试正常完成，未重启或重跑获取通过。

原M1任务6项、历史worker2项及批次存储6项回归全部通过，共21不同PG条件；实际空来源也已通过worker封存零批单汇总。fmt、锁文件all-target Clippy及strict通过，137文档链接有效。真实验收程序将运行全部13批，在checkpoint至少6后强制中断实际worker future，依靠3秒真实租约过期接手并验证原14个receipt与全部1644样本；程序已准备，尚未执行。2.3仍未勾选，当前29/36。


## 2026-11-26：2.3 worker验收完成

21不同PG（7新增worker、6原M1、6持久化、2历史worker）及fmt、锁文件all-target Clippy、strict全部通过；原真实空来源经过worker封存零批单汇总。相对2.2b仅6项源码/测试变化，495文件已核对与审阅；最终归档SHA256 6003a3fbb5a3452b27493bf87536a5b493a55d06786916887b20b155e2eb4b24。

真实独立M4/schema29副本完成全部1644样本13批任务。在checkpoint6强制abort实际worker future，没有调用end_m1释放；3秒租约自然过期后新generation从6接续，旧owner被拒绝。最终14receipt、2attempt、全部实际批正文与冻结计划一致，终态再次调用worker不新增attempt，原登记/结果和11876项M0—M3旧hash保持。登记117.31秒，含自然租约等待的执行12.32秒，整体验收138.21秒。结果仍为insufficient_data，36有值/1608未知和训练空段如实保留。此中断证据是实际worker future强制取消，不冒称整台主机断电。

构建7297caaa36b9a6664214492c87653c8e0a592cf6c714077f71350f40593b220a，351个runtime输入完整核对；真实程序二进制SHA256 791dc15be68cb3657b5ee60212f1d07d53d0d4ef5197e7cbd059b01bf415b4cb。证据位于`.local/m4-research/worker-acceptance-proof.json`、worker-real-20261126/summary.json、worker-artifacts-final.json及worker-source-final.tar.gz；临时真实程序精确保留后移出测试树。原M3/schema27副本和生产M2/schema22未修改。3.1分为固定视图/结果与样本/排除分页两个独立验收项，当前30/37；公开入口、报告及完整M4仍未交付。

## 2026-11-26：3.1a固定实验视图工程增量（真实验收待运行）

实现固定上下文视图与结果读取：read_as_of按真实登记、批次receipt及汇总可见时间过滤，保留原目标/四段训练截止、完整预期/已提交数量、能力和原构建。前缀固定批数并绑定结果是否可见，原空/部分前缀不会因后来执行完成而改变；任务运行状态独立。读取使用完整已验证冻结登记及REPEATABLE READ发布清单，单连接、120秒总限额、发布SQL5秒/锁3秒；逐项校验批/receipt/样本数量，结果正文与原登记重派生完整比较。本项不代替下一项样本页逐行正文验证。

4项新增真实PG全部53.24秒通过，包含登记前拒绝、批/结果精确时刻、空/部分/终态原前缀稳定、原训练截止/标签不升级、跨实验/目标/构建/重算根拒绝、容量/未知字段、取消保留、单只读连接和实际缺行/伪造结果拒绝。实际零样本的原持久化用例补入最终视图验证后4.88秒通过，共5不同PG条件。首轮GDB定位为嵌套M1—M3夹具创建与新增测试断言共享线程栈（尚未进入查询），改为独立异步夹具任务，在默认栈通过；日志query-view-pg-20261126.log、query-view-stack-20261126.log及修正夹具保留。零样本测试最初误用纳秒Utc::now，被原微秒时间合同正确拒绝，改为真实数据库clock_timestamp后通过，失败未抹去。

Clippy/fmt/strict进行最终复核；真实只读程序将以新构建读取上一worker构建的完整13批/1644样本视图，核对精确时刻、6批前缀、重复、较晚查询与11876旧产物。当前仍30/37，3.1a未勾选。


## 2026-11-26：3.1a固定视图与结果验收完成

5不同PG（4新增查询、1零样本流程补强）及最终fmt、锁文件all-target Clippy、strict和138文档链接检查通过。GDB夹具栈溢出及纳秒测试时钟失败的证据和修正均保留，未放宽产品时间/容量合同。相对worker7项源码/测试变化、498文件已核对与审阅；归档SHA256 fa11641a2c3f9be7a8c80da100699daef359f24a09e83733328d5300f1c8bea5。

真实单只读连接以新构建读取上一worker构建已封存的13批/1644样本；独立SQL逐批数量一致，6批/768样本固定前缀、精确receipt/汇总可见时刻、登记前拒绝、混构建上下文拒绝、完整重复和较晚查询不改标签全部通过，13.10秒。原登记和结果逐字节保持，11876旧产物hash不变。工程结果仍insufficient_data，未授予训练或预测有效性。

新构建3e4964e412945d2c03e5501b1d09da5852095d9e7ea554249dd2df2d97352817，原构建7297caaa36b9a6664214492c87653c8e0a592cf6c714077f71350f40593b220a；353个runtime输入逐项核对，二进制SHA256 95a3c6149f3b8c495b12b20d7e0f974a0ea2f276df4f76752a43e96ebef2d8c5。证据为`.local/m4-research/query-view-acceptance-proof.json`、query-view-real-20261126/summary.json、query-view-artifacts-final.json及query-view-source-final.tar.gz。临时程序精确保留后移出测试树。当前31/37，继续3.1b完整样本/排除分页；生产仍M2/schema22。

## 2026-11-26：3.1b样本与排除分页工程增量（未验收）

新增固定样本页、排除投影及流式完整性收集器，实际正文沿原128条批计划逐行校验；投影保留完整partition/label/isolation/dependency，不能把缺失或未知填成零。完整导出将投影与实际样本页对照，独立投影不能证明未漏项；收集器只保留固定进度、最后身份和四段计数，失败页不推进。零排除条目的next_batch直接继承原样本批游标，终止依据原批数；样本零批另行明确拒绝不存在的第0页。

4项新增真实PG38.16秒全部通过：单只读连接完整样本/排除/计数、缺页/重复/混上下文/局部重算正文和删减排除拒绝、封存后旧部分页完全相同、实际存储正文损坏拒绝。原实际零样本测试补入收集和拒绝page0后3.77秒通过，共5不同PG；fmt、锁文件all-target Clippy及strict通过，139文档链接检查通过；真实13页完整重复待执行。当前31/37，3.1b未勾选。


## 2026-11-26：3.1b样本与排除分页验收完成

5不同PG（4新增分页、1零样本回归）及fmt、锁文件all-target Clippy、strict和139文档链接检查通过。相对3.1a共7项源码/测试变化，501文件已核对与审阅；归档SHA256 3bd4ed750a958cc1d5d2d98d4674189e5c88ffcf8dfb3e04eaafcb4679c29377。实际正文、原批计划/分母和完整排除来源共同核验，流式收集拒绝漏页、重复、混上下文、重新计算局部hash和删减投影；失败不推进进度。

真实单只读连接完整读取13页1644样本及1608排除，两轮各页和排除hash完全一致，第一轮32.90秒、共65.03秒；全局顺序、四段计数、原训练/标签截止与旧固定视图均保持，11876项旧产物hash不变。真实数据没有空排除页（0页），不宣称该真实正例；该分支经代码复核：from_samples的扫描数和next_batch无条件继承完整样本批，独立于过滤后的条目数，完整收集也按固定原批数结束。真实零样本的零批收集与不存在page0拒绝另有PG执行证据。

构建d3acbf652788613e851169e3a3807de1ad5541cc4918876e77011d5e2de19222，355个runtime输入核对；二进制SHA256 a43938b18100be1a9464d121ea2c791907c681c0a837815ba185b55cb9d5ebda。证据为`.local/m4-research/pages-acceptance-proof.json`、pages-real-20261126/summary.json、完整sample-pages.jsonl/exclusion-pages.jsonl、pages-artifacts-final.json及pages-source-final.tar.gz。临时程序精确保留后移出测试树。当前32/37，接续3.2 CLI，随后HTTP、中文报告和阶段统一检查；生产M2/schema22未修改。


## 2026-11-26：3.2 CLI验收完成

新增规则/参数校验、登记/单次执行、状态/取消及固定视图/结果/样本/排除命令，复用8MiB JSON输入、已有worker及持久端口。未完成--run返回非零及可读取进度，重试保留输入/期限，状态与取消拒绝其他kind。2项实际二进制PG测试44.10秒、2项原历史CLI/HTTP回归35.88秒全部通过；fmt、锁文件all-target Clippy、strict及142文档链接检查通过。

真实独立M4副本使用发布CLI完成登记、全部13批1644样本及完整1608排除分页，登记116.35秒、完整命令链167.00秒；终态重复及固定视图逐字节相同，旧构建结果/取消输入保留，11876旧hash不变。结果仍insufficient_data、四段不足如实保留，未拟合模型或授予研究有效性。CLI中断/重试接续和新任务取消由上述PG执行证据证明，真实数据命令链仅验证终态重复和旧取消幂等。

构建71efab119f3089a655a3d8a7f937ee7f011d34c6bc89b1f9f839dd1526699316，356个runtime输入及503永久源码文件核对，5项源码/测试变化审阅；发布二进制SHA256 ffc41140c17fc323c3aad87003446ada750bccbfe3c42a486b8f9116d6b25cb0，源码归档SHA256 d44a826a891dd0efa84b7102050df0e539f894eb4d5be2269db201afe00fd17e。证据`.local/m4-research/cli-acceptance-proof.json`、cli-real-20261126/summary.json、逐命令JSON、cli-artifacts-final.json及cli-source-final.tar.gz。操作说明见[实验用法](../m4-research-usage.md)。当前33/37，继续3.3 HTTP及3.4中文完整报告；生产M2/schema22与原M3/schema27未改动。

## 2026-11-26：3.3 HTTP工程增量（真实TCP待验收）

已增加实验规则、登记/状态/取消、固定视图/结果/样本/排除路由，复用原登记与读取端口。登记8MiB、上下文8192字节，结构化413/409/404与请求ID；仅研究登记和读取使用330/130秒HTTP期限，底层120秒来源与300秒准备预算不变。其他路由保持原行为，HTTP登记不驱动M1 worker。

3项新增真实PG路由测试76.92秒全部通过；2项历史CLI/HTTP47.94秒及3项基础创建/状态/健康接口回归通过，共8不同PG条件。取消后原页/输入保留、损坏正文拒绝、完整分页/原标签截止、跨实验与错误kind拒绝均实际执行。测试初稿在编译前自查修正错误码预期（现有合同为invalid_schema）和未实现PartialEq的比较方法，初稿http-tests-initial-20261126.rs保留；测试执行没有失败。fmt、锁文件all-target Clippy55.37秒、strict及146文档链接通过。真实完整TCP登记/分页程序已准备，发布构建进行中；3.3保持未勾选，当前33/37。


## 2026-11-26：3.3 HTTP验收完成

8不同PG、fmt、锁文件all-target Clippy、strict与146文档链接检查通过，源码相对CLI5项变化/505文件核对与审阅，归档SHA256 45d9f46330e2fb996dfee8a5cee350f59449b735474dd3225bbb2b02211a6f6a。真实服务以实际TCP接收完整登记，111.67秒成功202（超过旧15秒，保留120秒来源上限）；随后现有CLI worker完成13批1644样本，全部样本及1608排除经TCP读取与完整分母核对。原空前缀在执行后完全保持、最终视图重复一致，原CLI构建结果/旧取消仍可读取，混上下文409与超大正文413均实际拒绝。全部链路160.91秒，11876旧hash保持，真实结果仍insufficient_data。

构建b7947f29680e0102531c96fa06c2dd4f55f782a9374ab49dbd6070f405557da6，357 runtime输入不变；发布二进制SHA256 92cfe7f865816d63b063ba867a3335629c342e0377f938503720486181aa8d03。证据`.local/m4-research/http-acceptance-proof.json`、http-real-20261126/summary.json、逐响应JSON/请求ID和服务日志、http-artifacts-final.json及http-source-final.tar.gz。验证服务已正常退出；生产M2/schema22及原M3/schema27未改动。3.4拆为离线完整核验/中文渲染及TCP导出/原子发布，总数38，当前34/38；按独立行为继续验收。


## 2026-11-26：3.4a离线完整核验与中文渲染验收完成

离线research-check-view/research-render复用固定视图及完整分页收集器，逐页核验样本/排除正文，保持全局身份、四段原分母、精确标签和旧构建。报告包括全部样本、完整/部分范围、七基准/十一族能力、原训练截止、未知与排除；现有50类来源限制和5类标签原因以中文解释，原码保留JSON。1GiB输出、2GiB累计输入、128MiB视图/160MiB每页预算及普通文件预检生效。离线stdout仅暂存，发布由3.4b完成。

3不同PG通过：完整/部分/未提交范围与精确值、缺批/混页/局部重算hash/删排除/容量/FIFO拒绝、真实零样本完整封存；2新增测试最终50.95秒，零样本3.79秒，展示字符补强19.63秒（同一测试重跑不重复计数）。synthetic展示来源含HTML/链接/换行，报告正确转义而原字段保留；该额外展示夹具没有写入来源库。最终fmt/锁文件all-target Clippy10.04秒/strict及147文档链接通过。尝试抓取旧FIFO阻塞时二进制已重建，实际返回普通文件拒绝1而非预想timeout124；过程日志与note保留，不记为修复前红测。

真实验证离线读取先前HTTP验收的27个文件，完整1644样本/1608排除、36已知精确值及1608未知；两次报告逐字节一致，原文件hash不变，旧空前缀0样本正确、缺页拒绝，共1.08秒，未连接数据库。初稿人工审阅后将密集原因码改为中文，初稿产物保存在report-render-first-real-20261126；最终报告822016字节，SHA256 c4b7be27a1b2ea2c40266f48d82fc2bbe08c147298a3971d6fda60cc020d4651，路径`.local/m4-research/report-render-real-20261126/ledger/summary.md`。

构建abc95f5d2a031790caadef1a49d69c4441d74dfd1f03441aa215239cf410f1c0，358 runtime输入/507永久源码文件核对，6项源码/测试变化审阅；二进制SHA256 26c21b1be35abb17ca52dd43a16688ba4cc69c1ee53977b77b74727d1481acdf，源码归档SHA256 1382e0f70d3e05d169088f11f4ecc34f43ecccc559db942dfb1c52c8d0ef9d7b。证据report-render-acceptance-proof.json、report-render-artifacts-final.json、report-render-source-final.tar.gz及真实目录。当前35/38，继续3.4b TCP导出/原子发布；生产及旧M3副本未改动，不宣称完整M4交付或真实研究有效。


## 2026-11-26：3.4b完整TCP导出与发布验收完成

新增scripts/research-report.sh，沿用curl/jq/flock及暂存目录，下载固定视图与每个完整样本/排除批后调用Rust离线核验，成功才将summary.md作为完整发布标记。目录绑定原请求/首次固定上下文，旧部分报告不会因任务后续完成而升级；已有完整报告逐文件比较，任何失败均不覆盖。2GiB下载/1GiB产物/3600秒/1026响应上限，微秒末尾零规范化、显式include_result=false和零批处理均保留。脚本语法检查已接入统一scripts/check.sh。

2不同PG通过：实际TCP全流程26.66秒覆盖原部分前缀、完整导出/重复、缺行/混上下文/删排除/HTTP失败、不同请求拒绝及读取第一实际页后终止本测试导出进程组（旧报告逐文件保持）；真实零样本TCP导出4.04秒通过。首次未含进程中断的相同测试25.88秒也保留，不重复计数。fmt、锁文件all-target Clippy9.82秒、strict、脚本语法及148文档链接通过。

真实旧HTTP构建实验由当前发布二进制通过TCP导出31个文件，13批1644样本/1608排除全部核验；首轮35.51秒、重复36.75秒、全链72.66秒。报告与3.4a离线产物逐字节相同，SHA256 c4b7be27a1b2ea2c40266f48d82fc2bbe08c147298a3971d6fda60cc020d4651；两轮所有文件一致。关闭实际测试服务后连接失败exit7，旧文件不变且暂存目录清理；11876项旧M0—M3产物hash保持。生产和原M3副本未改动。

358 runtime输入与3.4a相同，复用构建abc95f5d2a031790caadef1a49d69c4441d74dfd1f03441aa215239cf410f1c0及二进制SHA256 26c21b1be35abb17ca52dd43a16688ba4cc69c1ee53977b77b74727d1481acdf，不虚构新的构建；5项脚本/测试变化及509永久文件核对审阅，源码归档SHA256 43e193a9a83078e6f10bcf306518cb9d04bee2b3f6742f49797256efa2fbb77b。证据report-export-acceptance-proof.json、report-export-real-20261126/summary.json与manifest.json、published/完整报告、report-export-artifacts-final.json及report-export-source-final.tar.gz。当前36/38；接续3.5真实完整当前构建实验/备份恢复及3.6统一检查，再继续其余三个M4变更。


## 2026-11-26：3.5当前构建完整实验及备份恢复验收完成

以最终发布构建abc95f5d2a031790caadef1a49d69c4441d74dfd1f03441aa215239cf410f1c0，在独立M4/schema29副本新建意图，完整登记1644候选、13批并由现有worker封存14单元。登记112.85秒、执行9.89秒、两轮TCP导出33.79/33.64秒，全链191.60秒；终态重复不再执行，31个产物逐文件一致，报告SHA256 e7caa493cbfbb141e2d06dfa5ab143cbc9729edabf53ea9b66f84d24baf1a290。原11876项M0—M3产物hash保持；生产M2/schema22及原M3/schema27没有迁移。

完整四段结果：calibration登记1644、已知36、未知1608、分段合格36；train/tune/test均0。合并依赖组1、时间组1、谱系组1644、证券组1628；不能将1644条记录称为1644个独立研究样本。B0/B1 supported、B2/B4/B5 degraded、B3/B6 unsupported，limited_scope=true，结果insufficient_data，model_fitted和research_eligible均false。能力不表示已经拟合模型或具有预测增益。

完整数据库自定义备份378011389字节，SHA256 e64328c9e40ee44535e6a2a72b21e0ddcbc2dd7a4577aba0cef9ff98054cd301；恢复到新建专用PostgreSQL17容器后，11876旧hash及8426项实验/任务/迁移完整行hash与备份前一致。恢复后同一发布CLI读取视图逐字节一致，实际TCP重新导出的全部31文件也一致（恢复后应用核验84.61秒，此耗时不含dump/restore）。源库和恢复库核验后的完整行hash均未变化，备份checksum通过，临时恢复服务及容器正常清理。

证据：`.local/m4-research/stage-real-acceptance-proof.json`、stage-real-20261126/summary.json与published/完整报告、stage-backup-20261126/summary.json、backup.sha256、validated.dump及前后完整行hash。358 runtime输入和509永久源码与3.4b冻结归档相同。当前37/38，3.6统一锁文件检查仍运行；尚未宣称整个实验登记变更或M4全部交付。


## 2026-11-26：3.6统一检查首次失败与定位（验收未完成）

以RUST_TEST_THREADS=2运行scripts/check.sh，脚本摘要、fmt/锁文件all-target Clippy及417库测试通过；随后episode_runs中的history_sources_freeze_all_relation_pages_and_preserve_old_selection_after_late_append发生默认栈溢出，完整命令exit101、444.57秒。原始check.log/summary.json保留于stage-check-20261126，未将部分通过当统一成功。

专用新数据库、同一测试二进制经GDB重现SIGSEGV，轮询栈明确包含history→outcome→state夹具和M1 worker，以及约600KiB的SQLx测试future帧；尚在夹具数据建立阶段。history_sources::fixture改为独立tokio任务调用下层fixture，保留实际SQL、数据和全部断言，不提高RUST_MIN_STACK、不忽略测试。仅tests/common/history_sources.rs变化，358 runtime输入与已验收abc95f构建完全一致；针对性验证进行中。栈证据history-relations-stack.log、原测试history-sources-before.rs及final-code.diff均保留。

基准比较的proposal/design/specs/tasks已写入compare-research-baselines，通过strict；37项均未勾选，实施仍依赖本变更完整通过。静态审计明确统计单元最多256样本、预测128样本，最大256+7+512+1=776工作单元，保持65536样本和原M1 1024上限。此为后续设计，不作为本阶段运行验收。


## 2026-11-26：统一检查第二次失败及worker分发修复（重新验收中）

第二轮统一检查在另一条research_member_facts_keep_no_selection_distinct_from_selected_unmapped_news测试发生栈溢出，exit101、776.77秒；先前历史来源修复位置及大容量历史测试已通过。单项/小组GDB运行未复现这次溢出，单项实际测试通过但诊断脚本在进程正常退出后尝试读取寄存器而exit1，该日志不作为通过验收或新的栈证据。

第一轮可复现栈显示共用M1 execute分发分支的轮询帧约392KiB，叠加嵌套夹具后越过默认栈。将普通execute_step也按已有research/history分支方式Box::pin，保持同一所有权future，不spawn或分离业务任务，超时/取消仍直接drop当前步骤。撤回仅针对history夹具的临时绕过，使用原始测试和断言验证共用边界；业务源码实际变化为src/application/m1_worker.rs一个分发调用。源代码快照m1-worker-before.rs、两轮完整失败、GDB日志及不轮询/不连接数据库的future布局探针均保留于stage-check-20261126。

这是runtime变化，旧abc95f构建的3.5证据仍保留但不能代替新构建；3.5重新未勾选，当前36/38。须完成针对性worker/来源回归、重新发布构建、当前构建真实全实验/重复/备份恢复及最终统一检查。生产和原M3副本继续未改动。


worker分发修复定向复核（2026-11-26）：原始3项history_sources、7项成员事实、7项研究worker及2项历史worker共19项真实PG全部通过（220.14秒，含并行发布构建期间运行）；6项原M1任务10.29秒通过，合计25个不同条件。fmt和锁文件all-target Clippy39.54秒通过。默认线程栈、原测试和原断言均保持；测试层临时改动已完全撤回。布局探针不连接数据库也不轮询future，测得owned future16928→6408字节、worker future17248→6728字节；这是对象布局，不宣称测得实际栈峰值。唯一永久源码变化仍为分发处Box::pin。新发布构建145秒完成，真实新意图验收正在独立副本运行；3.5/3.6保持未勾选。


## 2026-11-26：worker修复后3.5重新验收完成

新构建c35d8848bd29d330e32753b534c32cc7b690f072556890b8e0dc2a4e1c35a5c9（358 runtime输入核对，发布二进制SHA256 b101b5277e6d28ef3d34ae7fb0aa29a30ee3736d1fc4531a4565a20f3dac6514）在独立M4副本以新意图完整登记1644候选/13批、封存14工作单元。登记114.30秒、执行9.92秒、TCP导出34.30/63.76秒，全链223.75秒；第二轮导出期间同机启动统一检查编译，此次耗时不是性能基准。全部31文件和终态重复一致，11876旧产物hash保持。报告SHA256 56681906bb4ad7b87aeefde659e5a06936ec8c33842611560739dcd63dfe101c，位于stage-dispatch-real-20261126/published/summary.md。

四段数量和能力与原版本完全一致：1644均在calibration，36已知/1608未知，train/tune/test为空；B0/B1 supported、B2/B4/B5 degraded、B3/B6 unsupported，结果insufficient_data，model_fitted/research_eligible=false。新job为1dce5338-26af-45f8-a22f-6ddd596775d0，实际登记2026-11-26T06:04:16.333728Z，未回填历史日期。

新备份383254774字节，SHA256 97705ce9d756a679f40635bf2d8240e718e3e3cbcb2a3b72245316dffecaa61e；在新建独立PG17恢复后，11876旧产物及10104实验/任务/迁移完整行hash与备份前相同，实际CLI视图和TCP导出全部31文件逐字节一致。恢复后应用核验40.09秒（不含dump/restore），前后源库及恢复库完整行保持，checksum通过，临时恢复容器与服务已清理。

证据stage-dispatch-real-acceptance-proof.json及stage-dispatch-real-20261126、stage-dispatch-backup-20261126完整目录；原abc95f真实验收和两次统一检查失败原样保留。3.5重新勾选，当前37/38，第三轮完整统一检查check-after-dispatch-fix.log仍运行，不能提前宣称3.6通过。生产M2/schema22和原M3/schema27未修改。


## 2026-11-26：3.6最终统一验收与M4-01/02索引

最终运行 `RUST_TEST_THREADS=2 bash scripts/check.sh` 成功退出0，2141.47秒；760项测试通过，无失败、忽略或过滤，包含187项片段/研究真实PG集成测试和全部既有模块回归。统一入口同时执行shell语法、报告摘要、fmt、锁文件all-target Clippy和专用数据库测试。两次栈溢出失败与GDB定位均保留；最终只改共用worker分发的owned boxed future，原测试、默认栈、所有权及取消边界保持。另有25个不同PG定向条件通过；这些不重复计入760。当前未配置CI，不声称CI运行通过。

358个运行时输入、509个永久源码/测试/脚本与最终构建逐项核对，源码归档SHA256为591cfefe0cedd8f4b42041391c510cda9a19fbd15815c5e45bb4d049cf9f9fec。原有13个M0/M1示例另存清单和归档，临时布局探针不在examples内。归档辅助脚本最初误断言examples必须为空，修正时遗漏tarfile导入再补齐；两项仅为辅助脚本错误，未改产品或重算测试为成功，记录proof-finalization-failure.json保留。相对已验收3.4b的最终源码差异确认只有m1_worker分发处变化，所有原测试一致。

| 规划项 | 已验收行为 | 证据与边界 |
|---|---|---|
| M4-01 | 完整候选并集、十一族来源能力、B0—B6支持/降级/不支持、Common/Detector原轨道及全样本账本 | 任务1.1—1.3、2.1及3.5；真实1644样本、11876旧hash保持。实际特征共同交集和模型成绩由下一基准比较变更验收，不以能力索引代替特征正文。 |
| M4-02 | 四段时间分配、成熟/未知标签、固定原结果版本、purging/embargo及谱系/证券/时间依赖 | 任务1.4—1.7、固定读取和完整分页；真实36已知/1608未知，训练/调参/最终测试为零，全部局限保留。 |
| 持久执行与交付 | 不可变登记、固定批、租约接续、CLI/HTTP、中文完整报告、TCP重复与恢复 | 任务2.2—3.5；1644样本/13批/14单元，31文件一致，恢复11876旧产物及10104实验/迁移完整行一致。 |

最终证据位于 `.local/m4-research/stage-acceptance-proof.json`、stage-artifacts-final.json、stage-source-final.tar.gz、stage-examples-final.json及stage-examples-final.tar.gz；统一日志stage-check-20261126/check-after-dispatch-fix.log和summary-after-dispatch-fix.json；实际运行与恢复见前节stage-dispatch-*目录。16项OpenSpec严格校验、218处本地引用和最终差异核对通过，本项勾选；实验登记38/38，继续compare-research-baselines，M4整体仍未完成。生产M2/schema22与原M3/schema27均保持。
