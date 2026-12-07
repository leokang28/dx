# M4 基准比较实施记录

[比较任务](../../openspec/changes/compare-research-baselines/tasks.md)85/85已完成当前构建的实现、真实集成、恢复及统一验收；实验登记38/38已完成。下一[统计验证](../../openspec/changes/validate-research-results/tasks.md)0/71，随后保守成交、M4集成和M5。真实训练/调参/测试为空，保持未拟合/未选择，生产仍M2/schema22。

2026-12-01阶段验收进行中：冻结747个源码/测试/脚本及示例文件，相对4.6的734项产品实现没有变更，另纳入原有13个示例。当前构建在原schema37隔离库登记新意图并完成1644样本、13输入页、28/28执行单元，登记169.643秒、首次执行681.964秒，attempt=1；相同原始/规范化请求及成功后重试保持同一任务。原101张表的2172334条完整行保持，新增185行；成功重试后的2172519条完整行一致。Train/Tune/Test仍为空、36个已知标签及1608个未知标签均保留，不授予拟合或研究资格。

初始验收驱动遗漏现有`guard_history_owned_job`触发器生成的一条`m1_intent_reservation`，在计算成功后停止；已对照0027迁移、实际任务身份及唯一新增行摘要，确认正常预留行为。只修正本地验收脚本并从已成功原任务接续检查，未重新登记、计算或修改产品；初始非零退出和日志保留。证据为`.local/m4-comparison/stage-real-20261201/compute-proof.json`和`.local/m4-comparison/stage-20261201/intent-reservation-evidence.json`。实际TCP全量导出/重复与统一锁文件检查尚未全部结束，4.7a/4.7b/4.8均未提前勾选。备份恢复脚本已准备，尚未创建恢复容器；接续进程及准确状态以`stage-20261201/continuation.json`和原进程为准。首轮实际HTTP导出已成功（1804.636秒、40文件），独立核对35响应根、1644样本、11508模型行、13152组件、53376计数表行和29628候选行通过；同一原进程正在第二轮完整导出，尚未获得最终4.7a验收。

## 2026-11-26：1.1请求与规则

应用直接复用原ResearchReadContext，禁止覆盖原目标、轨道、种子和四段；来源形状与实际已封存完整视图资格分开核验。完整insufficient_data保留全部样本，queued/cancelled/所有样本批已写但未封存结果均拒绝，原标签/时钟/构建保持。比较构建可不同于原构建，双方均纳入身份；intent/retry不改变业务hash，不等于已经实现数据库并发幂等。精确阈值最多28位小数，只规范化尾零，不经浮点；二元原目标不得被额外事件定义覆盖。

注册容量65536样本、128/256预测/统计批、776单位、48特征以及字节预算；训练32行/3个保守combined组、调参8行/2组，数值政策、候选惩罚和残差门槛在拟合前固定，见[规则](../m4-baseline-rules.md)。这些不是统计充分性，B0非空统计另行处理。

7项新增单元和1项原精确比较回归全部通过；2项SQLx专用PostgreSQL场景25.26秒通过，使用实际M1—M3封存synthetic实验和原研究仓储，原产物保持。fmt、锁文件all-target Clippy59.51秒及OpenSpec strict通过；测试输出中187过滤为定向运行，不算全部189集成测试通过，也不把上一冻结构建760测试沿用到本树。

证据目录`.local/m4-comparison/request-20261126/`：unit.log、pg.log、clippy.log、fmt.log、openspec.log、source.diff、source-final.tar.gz及acceptance-proof.json。相对已验收登记源码，只有3个模块注册文件和4个新增请求/规则/测试文件变化；原运行逻辑、数据库迁移和已有测试保持。后续完整来源与并发注册分别按3.1—3.5验收，本项不启动生产任务。


## 2026-11-26：1.2a特征单元与来源引用

原1.2按独立边界拆为单元/来源1.2a和全母集账本1.2b，总数43→44，范围不变。本项保留observed、known_absence、not_applicable、missing及明确原因；字段表未注册编码时不制造模型输入，missing永不填0。covered/expected保留完整原核验分母，未知expected不是0，未覆盖完整不得声称已观测/完整无事件。

来源引用保留原key、根、正文、分析/可用/实际接收时间及source/synthetic身份。原有exploratory能力不升级；未来来源、未知时间供有效数值、重复/缺失/变化引用和错误来源族均拒绝，局部重算hash不能绕过时点。具体source正文存在性和实际字段表仍由后续任务验收，不接受调用方自由JSON特征授予能力。

11新增测试及8既有相关单元共19项通过，含28位精确数值、超浮点整数、单位约束、四状态、未知/缺口分母、未来时点及保留晚接收、来源身份、字段维度/重复、大小与微秒边界；fmt及锁文件all-target Clippy49.06秒、strict通过。纯领域改动未运行新PG，不把上一项PG或原760项统一检查写作本次全量通过。

证据`.local/m4-comparison/features-20261126/`包含unit.log、clippy.log、fmt.log、openspec.log、source.diff、source-final.tar.gz、acceptance-proof.json。相对1.1只新增两个领域文件和一处module注册，无旧算法/存储/接口变化。当前2/44，继续1.2b全样本绑定。


## 2026-11-26：1.2b完整原样本账本

应用逐页复用ResearchPageProgress，在同一原完整上下文下绑定全部样本与特征，保留原partition/outcome/isolation/dependency、完整成员数/清单hash和原样本hash。schema固定字段顺序，纯feature_hash排除未来标签/依赖；行和账本总根仍绑定完整原样本，不能将后来标签伪装为原结果。实时JSON字节计数和原128样本批保持有界，拒绝不推进已接受前缀。

新增1项UTF-8/JSON精确预算单元及全部20项定向单元通过；3个新增SQLx真实PG场景与原完整零样本场景追加断言共4项31.74秒通过。覆盖完整重复、未知、业务范围外、全部分区外、完整零样本、缺行/乱序/重复/混字段表/原页局部重算hash/成员分母变化拒绝，失败后仍能接受原页。原source产物保持；这些PG使用实际封存synthetic研究页，特征值明确标为synthetic_not_extracted，不能作为实际特征接入证明。

fmt、锁文件all-target Clippy53.60秒、strict及110处本地引用检查通过；没有宣称192项episode_runs全部运行，本次过滤188。证据`.local/m4-comparison/ledger-20261126/`的unit.log、pg.log、clippy.log、fmt.log、openspec.log、links.json、source.diff、source-final.tar.gz及acceptance-proof.json。源码517文件冻结；相对1.2a新增应用账本与测试、两个module注册，原零样本测试只追加新断言，其余旧断言保持。当前3/44，继续B1实际字段与计算，生产M2/schema22保持。


## 2026-11-26：1.3 B1价格与成交特征

冻结四字段表并实现：5/20交易日分析坐标动量、20相邻收益总体方差、当日成交额/前20交易日平均成交额。每证券先计算再对原完整成员等权，缺任一必需成员/日/正因子时对应字段Missing，原expected和完整covered保持；5日已足可以单独保留数值，不能因20日不足缩窗。空成员不是0，当前成交额0可观测，历史额分母0保持Missing。

原raw_close×当日正adj_factor精确形成分析坐标，原价与因子不改；派生除法/方差按登记12位ties-to-even，非总回报。成交比使用amount_t×20/sum历史额避免先舍入均额损失极小有效值。只用明确选中的原日，实际来源日须匹配观测日，不能取较晚日报previous-price补早日；未知时间不能供有效值，非法十进制、受检溢出和来源损坏明确错误，不掩成样本不足。规则详见[字段表](../m4-baseline-rules.md)。

11新增测试和全部31定向单元通过；手算单证券方差0.000475、两成员等权0.0002375，证明不先平均证券收益再算方差；不同历史成交额基数下比率平均1.5，不是合并额后的4/3。另覆盖因子变化、28位价格刚跨12位舍入边界、极小成交额、完整/缺失分母、短窗口/未选日、零值、非正因子、未来/后来来源、未知时间、损坏/溢出和容量。首轮编译在重复行夹具有Rust E0502借用冲突，改为局部clone，原日志保留；无失败断言被删除或放宽。

最终fmt、锁文件all-target Clippy25.52秒及strict通过，纯域无SQL改动未新跑PG。`.local/m4-comparison/b1-20261126/`保留unit.log（首次编译失败）、unit-fixed.log（最初10项通过）、all-unit-final.log、equal-weight-final.log（最终31项）、clippy-final.log、fmt-final.log、source.diff、source-final.tar.gz及acceptance-proof.json；源码519文件。实际M1正文接入和完整真实特征运行仍按3.1/3.4验收，不能把synthetic计算测试当成实际拟合或预测证明。当前4/44，下一1.4a B2市场代理，生产保持M2/schema22。


## 2026-11-26：1.4a B2实际市场代理

登记并实现三字段：共同市场代理5/20日累计变化和20日收益总体方差。输入保留原当日observed_daily完整名单、失败收益状态、封存observed_rows/valid_returns计数和来源；M1特征全集还可能含其他日出现的证券，不能用其总数代替当日分母。实际原名单/正文和计数核验仍由3.1完成，本项不把hash形状当成已接入证明。

固定至少100合格收益且覆盖率>=90%，完整失败行保留；局部扫描expected未知，完整空名单expected=0且Missing。日均值来自原M1已封存的12位adjusted_change，按完整有效收益等权，完整证券分母单独保留；不复用个股leave-one-out因子。逐日证据另保存名单hash、来源和资格原因，特征coverage按固定5/20个代理日计算。必须有6/21个明确选中相邻交易日，缺日前日、未知时间和后来日报不能补足窗口；所有数值受检，不用浮点，原输入不改。

12项新增测试及43项比较定向单元、12项原能力矩阵回归通过。包括手算+5%/-5%代理累计-0.25%及方差0.00025、90%边界与增加失败行、100/99和空名单、未知分母、短窗口/缺日/未选前日、零/负收益、来源身份/未来时点/未知时间、名单损坏/容量和算术溢出。完整synthetic计算仍保持B2 degraded、实际名B1+market_proxy，不能供缺失历史行业/风格或授予研究有效性。

首轮43项中1项累计舍入夹具失败：原预期0.220190039948对应最后仅舍入一次；独立80位Decimal逐步复核证明注册的每次相乘后12位ties-to-even结果为0.220190039947，代码已符合政策。仅修正精确预期并说明差异，未改算法、放宽断言或删测。unit.log和rounding-reference.json保留失败与独立复算，unit-fixed.log记录最终43通过，capabilities.log记录12回归通过。

fmt、锁文件all-target Clippy48.17秒及OpenSpec strict通过，纯领域无新SQL/PG检查；不沿用登记阶段760项统一检查。证据`.local/m4-comparison/b2-20261126/`另含source.diff、source-final.tar.gz、links.json及acceptance-proof.json；521源码文件冻结，仅新增两个B2文件及domain模块注册。当前5/44，继续1.4b静态概念时点合同；真实来源装配、拟合、预测与持久比较仍待各自任务，生产M2/schema22保持。


## 2026-11-26：1.4b B3静态概念合同

登记四个固定维度的静态成分结构字段：原成员概念覆盖、最大概念覆盖、平均所属概念数、不同概念总数。原完整成员为分母，逐证券完整概念列表明确区分null未知与空数组无概念；缺一成员全部四项Missing，不删成员后归一。完整无任何关系才编码known_absence=0，空候选仍Missing。按关系累计有界处理，不枚举证券对或按未来名称形成动态词表；具体能力边界见[规则](../m4-baseline-rules.md)。

历史快照须有historical类型、覆盖触发的半开有效区间及独立来源可用证据。current类型即使把时间写早也不授予历史资格，未知时间/区间不覆盖保持Missing；未来可用、来源身份/正文hash错、重复/乱序及矛盾区间显式拒绝。输入合同不证明实际正文存在，不能提升原实验能力矩阵。现有来源读取器继续固定HistoricalConcept Missing，真实B3 unsupported；synthetic字段支持不等于源接入或已拟合模型，组合拟合另按2.6验收。

9新增和52比较定向单元通过：可手算四指标、完整无映射/缺行/null/空候选、有效期含左不含右、当前分类与未接入、未来重算hash/未知时间、原分母精确比率、重复/乱序/损坏/容量。12项原能力矩阵回归通过；原research_market_evidence_reads_complete_features_in_one_readonly_snapshot_and_preserves_receipts在脚本创建的专用PostgreSQL通过（19.03秒），证明原封存来源仍不伪造历史行业/风格/概念，原收据及后续读取一致。该PG是既有synthetic数据库回归，不声称真实历史概念已接入；191项过滤未算通过。

fmt、锁文件all-target Clippy49.90秒及strict通过；无本项失败。证据`.local/m4-comparison/b3-20261126/`的unit.log、capabilities.log、pg.log、clippy.log、fmt.log、openspec-final.log、links.json、source.diff、source-final.tar.gz及acceptance-proof.json。源码523文件；相对B2只新增概念领域与测试两个文件及domain模块注册，其余存储/来源/接口/测试保持。当前6/44，继续1.5新闻字段；生产M2/schema22保持，阶段尚未交付。


## 2026-11-26：1.5a B4原文事实与方向

原1.5含事实语义与完整窗口两个独立行为，实施前拆为1.5a/b，总数44→45，新闻范围未减少。注册m4-news-fact-direction-v1：使用原StoredCandidate、原M2投影及原来源引用，重新投影核对一致，按每证券的全部原事实输出具体性、positive/negative/mixed/unknown、匹配规则与原quote/span。合格映射只用明确代码/已核验历史名；当前名称提示、同句多公司、歧义另留未知和候选证券，不制造独立业务证据。实际来源正文/根存在性仍由3.2a核验，不能把领域hash校验当成已接入证明。

“强事实”操作化为具体报道事实：完整非标题片段、合格唯一证券映射、明确已报道/订单取消状态及相应可解析量化依据；不证明真实性或后续价格影响。方向采用注册经营指标/订单词法，独立于M2事实支持/反驳；计划、预测、否认、截断、未解析方向均保持unknown。完整quote的数字、数值、单位、范围和原UTF-8位置通过既有数值提取器复核，局部改值/改原始字串/移位即使重算投影仍拒绝。全部比较逻辑在新模块，原M1/M2输出与算法不改。

13新增及65比较定向单元通过，另13原M1新闻解析和4原M2新闻投影回归通过。测试用实际M1解析/映射/M2投影生成synthetic夹具，覆盖量化订单、带符号业绩、明确亏损变化、扭亏/转亏、订单取消、多指标mixed、known+unknown、零变化/范围、计划/否认/未获中标/反事实、当前名/历史名/歧义/多公司、标题/截断、数值/映射损坏、未来和未知来源时间、预算及原输入不变。

失败与修复保留：unit.log首轮63通过1失败，因夹具仅“营业收入”不被原M1归为Earnings；改为真实可抽取形状，并补测原unclassified不被新规则提升。partial-regression.log为新增断言时局部变量遮蔽函数导致E0618；修复测试后partial-regression-compiled.log实际复现“净利润增长+未注册现金流下降”被误作positive，现整体unknown且已识别证据保留。forecast-regression.log复现原reported的“业绩预告”被误判已实现；新增明确预告/预测排除，旧M1事实不改。最终另验证同句取消并重新签订保持unknown，避免只选一个动作；这些断言均保留，未放宽。

最终unit-compound-final.log为65通过，news-regression.log/projection-regression.log为17原新闻回归，fmt-final.log及锁文件all-target clippy-final.log25.98秒通过（之前48.98秒检查也保留），OpenSpec strict通过。纯领域未新跑PG，没有声明真实新闻特征或拟合结果已交付。证据`.local/m4-comparison/news-facts-20261126/`含所有失败/修复日志、source.diff、source-final.tar.gz、links.json及acceptance-proof.json；源码526文件，相对B3只新增方向规则、原文解释与测试三个文件及domain模块注册。当前7/45，继续1.5b完整窗口/去重/聚合，本次未改生产部署。


## 2026-11-26：1.5b B4完整新闻窗口聚合

冻结九字段：相关事件数、去重稿件组数、具体报道事实及正/负/mixed/unknown事件占比、事件存在标记、窗口内最近事件的首次公开年龄。全部比例使用完整相关事件数，不删除未知；年龄从事件在原窗口内最早稿件计算，后来转载不重置。一个稿件抽成多个事件类型时仍只有一个稿件组，另存物理来源稿件数；未分类稿件不能因为business_signature相同而误合并。

只用原报告窗口、原EpisodeObservation完整成员及原M2明确代码/已核验历史名映射。新闻原点重建实际M2观察ID、全成员和遗漏提示计数，错误或缩水拒绝；无映射新闻原点仍保留本事件，方向未知，非新闻原点无成员则Missing。原完整扫描、候选顺序、每单位稿件、完整去重成员、锚点及投影均核验，部分重叠去重组和孤立稿件拒绝。当前名/歧义保留全量计数，不赋予已建立关联。

没有扫描单元、扫描缺口/未完成、未知可用时间、任意被拒绝来源行均不能编码为“没有相关新闻”。完整无匹配仅在冻结映射范围内给计数0，其比例和年龄为显式not_applicable=0并配套has_event=0。未来/窗口外稿件、缺行、错序、损坏锚点/原投影及错误来源时间是错误，不吞成缺失。每窗原700000稿件/10000候选/2000000成员引用、20m累计entity×fact、128MiB输入及1MiB单样本输出预算保持，超限明确失败而不截断。

20项新增和85项全部比较定向单元通过，另13原M1新闻和4原M2投影回归通过。覆盖手算四方向/具体性完整分母、100转载一个事件/一组/100原稿且年龄不变、同稿多类型、同签名未分类不同组、canonical重复不重复计数/不同kind拒绝、空扫描与缺扫描、拒绝行、原观察/成员绑定、名称提示/歧义、多公司、未来重算/微秒边界、清单损坏、累计工作和输出预算；重复结果一致且原输入不变。

失败证据：unit-first.log为测试对ComparisonFeatureValue误调用Cell编码方法的E0599，修正调用对象；unit-second.log记录首16通过，unit-all.log记录增补容量后的84通过。empty-scan-regression.log新增断言复现“有声明窗口但没有任何扫描单元”被误当context_conflict；现按扫描不完整保留Missing和expected=None，断言未删改。最终unit-final.log为85通过。fmt-final、锁文件all-target Clippy47.97秒及OpenSpec strict通过；本项纯领域无SQL变更未新增PG，不把旧760统一检查沿用到当前树。

证据`.local/m4-comparison/news-window-20261126/`含上述失败/最终日志、news-regression/projection-regression、clippy、strict、links.json、source.diff及acceptance-proof.json。529源码文件归档SHA256为`620cb82bf75a49dc47bf500a3dd97cb2684dd2b7d50340b4fc4fa10ba2d508cc`；仅新增窗口验证、聚合和测试三个文件及domain模块注册，原M1/M2解析、来源、存储及测试保持。真实源正文读取仍3.2a，数值冻结仍3.4，B4拟合仍2.7；当前8/45，下一1.6群体字段，生产M2/schema22保持。


## 2026-11-26：1.6 B5完整群体匹配与字段

登记八字段并实现原报告群体特征：匹配群体数、原成员并集覆盖率、群体等权原密度/最低边残差相关、完整组内abs(z)均值再群体等权、原通过标签比例、未完成统计对照比例及匹配存在标记。使用原完整EpisodeObservation成员与原群体交集，不从后来名称或确认结果匹配；MarketGroup原点复建M2观察ID并核对完整成员。嵌套/重叠群体按原ID保留，统计未通过者不被删除，不能把它们视为独立样本。

原source/report/market run/规则/群体清单及全量M2投影绑定核验；按原session/rule/members重建group_id，并检查图计数、成员边界、密度原公式和完整统计状态。成员特征正文若提供，必须包含所有原群体成员并集，少行/多行/重复/错序/日期错拒绝；每群体保存原正文/成员/特征hash、实际匹配成员及残差覆盖。强度使用全部原成员的原z；当前残差/拟合不足则强度Missing，不能取已知成员均值或用前日窗口点补当日。无关群体缺残差不影响已有完整匹配群体的强度，但原资料仍完整核验。

完整无匹配按已注册存在标记/0/不适用编码处理；原图不可用、清单未完成、空目标成员和未知来源时间保留Missing。通过标签占比与未完成对照占比分开：未执行是显式原状态而非检验失败，也不授予显著性或独立成员资格。空匹配也保留原MarketCapabilities限制。原已保存近似分析数值保持，通过精确Decimal聚合；仅密度复核沿原M1有界整数到浮点分析的相同公式，不转换源价格/金额、不重做边和随机检验，实际正文根仍须3.2b独立验收。

18项新增及103项全部比较定向单元通过，另19项原行情计算及3项原M2群体投影回归通过。手算嵌套群体强度=(4+2)/2=3，区别于合并证券后的4和仅交集成员的1.5；覆盖原S为2/3、群体最低相关均值0.775、密度按12位ties-to-even为0.833333333334。另验证零残差、缺特征/缺当前点、未执行与完整未通过、完整空/缺清单、原观察和全成员、名称不提升关联、未来来源/训练时钟、损坏图/投影、容量及数值溢出，重复输出一致且输入未改。

首次unit-first.log为14新增通过。最终审阅新增complete-capacity-regression.log，实际复现候选1025已超原图上限却声明complete且groups为空时误返回已知0；现拒绝矛盾摘要，原失败断言保留。另补not_evaluated不能隐藏已完成轮次、无关群体缺残差不删匹配组和原分析舍入/有符号零回归，unit-final.log记录最终103通过。fmt-final、锁文件all-target Clippy49.54秒及OpenSpec strict通过。纯领域无SQL改动未新跑PG；不把原760统一检查作为当前树的验收。

证据`.local/m4-comparison/groups-20261126/`含失败/最终日志、market-regression、projection-regression、clippy、strict、links.json、source.diff和acceptance-proof.json。532源码文件归档SHA256为`065934523cb0ebb5af2c13ea80dd207a8d4eacd88f3e8179c0eb8e92ce16f588`；相对上一冻结树仅新增输入验证、群体聚合及测试三文件和domain模块注册，原其他528文件hash不变。当前9/45，下一1.7动态关联/成员字段；实际来源接入3.2b、B5拟合2.8及后续持久比较均待对应任务，生产M2/schema22保持。


## 2026-11-26：1.7a动态关联九字段

原1.7按动态关联和独立成员确认拆成1.7a/b，总数45→46；本项完成后10/46。字段和分母先在[规则](../m4-baseline-rules.md#b6动态关联字段表17a实施前登记)登记。按候选原报告的完整M2观察/关联、原business_hash和封存manifest核验，重建原origin下全部观察ID、成员和遗漏提示数，再匹配全体原成员。新闻/交易/业务保持不同身份；同一事件多个实体、事实或重复观察不放大关联对，不合并不同事件。业务同target多条原证据只记一对；原支持、反驳、冲突和未知全部留在分母，极性不代表价格方向。

九字段包含三类对数、新闻事实定位/支持/反驳/冲突比例、原交易通过标签比例和业务证据成员覆盖。CurrentNameHint不产生合格对，仍保存完整提示统计。业务缺失/部分核验、扫描计数未知、全清单不完整及源时间未知保持Missing；完整零、比例不适用和未执行统计分别编码。原exploratory时间规则保留：业务公开时间未知时可沿实际接收边界，不伪造公开时刻，也不擅自给该模式加来源延迟。未来、过期、尚未生效及原正文/质量矛盾拒绝，即使调用方重算局部hash。

17项新增、全部120项比较单元、10项原M2关联/投影和2项原时间回归通过，fmt及锁文件all-target Clippy47.35秒通过。新反例先复现无事实新闻提及可被改成Supports的问题，随后加上原新闻提及和交易链接必须Uncertain的校验，保留失败日志和四种篡改断言。重复事件完整观察、100实体引用、统计未执行/发现不可用/完整零、业务部分与未知、重算hash下的时点与来源冲突均覆盖。夹具为明确synthetic原M2类型，按真实manifest合同封存；不声称真实来源或预测效果已验收。

证据`.local/m4-comparison/links-20261126/`含unit-first.log、support-regression.log、unit-final.log、theme-regression.log、time-regression.log、fmt-final.log、clippy.log、openspec-final.log、source.diff及acceptance-proof.json。源码归档535文件，SHA256 `2c3c3a8c29b85d8e2f46e45e9473d68185380bdcc3d76dd643e1b998abd5d956`；只新增三个关联特征文件及domain注册，531个其他原源码文件不变。本项无SQL或持久化改动，未新增PG测试；物理来源存在性和实际M1/M0重投影由3.3a验证，B6拟合由2.9验证，独立成员下一项1.7b继续。生产和原隔离数据库未改动。


## 2026-11-26：1.7b可选独立成员

成员比例使用原历史选择的同origin、同触发评估时点的完整原验证池，包含discovery和prior_only；候选映射成员数另列，不混作分母。复用原verify_recorded_members和assess_independent_members，核对原构建、完整正文/统计及实际前驱成员和确认链。证明对象无反序列化入口或公开可写字段，不能靠原Core/Responsive标签或自行传入布尔值生成独立比例。独立Core可以在响应尚未成熟时成立；bootstrap及其后继仍未知，原未知成员不删除，完整独立失败也占分母。

唯一可选列member_independent_fraction先在[规则](../m4-baseline-rules.md#b6可选独立成员字段表17b实施前登记)登记。全部成员资格已知才能计算比例；3通过1失败得0.75，完整零通过为observed=0，部分未知/空池/无选定run为Missing。范围级字段表复算并绑定完整原能力矩阵：全范围无成员能力则省略，部分有能力则固定保留该列，缺失日期/候选不能临时删列或填0；原B6实际名称和States必需性保持，不因该比例可算就授予模型资格。

18项新增及全部138项比较单元、16项原成员验证/独立性/统计与12项原能力矩阵回归通过；fmt和锁文件all-target Clippy50.35秒通过。真实M2领域构建使用明确synthetic夹具，覆盖原全池/前驱保留成员、完整与部分失败、原旧构建、原根/正文篡改、重算hash后提前确认、未来触发、错误origin与可选字段范围。该项没有SQL改动，未新增PG测试；物理来源存在和原M3实际选择仍由3.3b证明，B6模型组合和拟合继续1.8/2.9。

失败证据保留：unit-first.log为测试夹具误用字段和时间枚举的编译错误；unit-second.log暴露原候选类别只选择相关事实，测试改为同类planned事实保留4个发现成员；unit-third.log暴露改变新闻文本会改变默认事件身份，前驱保留成员场景现显式声明synthetic M1 canonical-event选择，未放宽原origin校验。receipt-regression.log先复现汇总接收时间可早于所供原新闻接收，后补下界校验；实际行情接收仍由源读取提供，不能从feature哈希猜时钟。以上均不改原M2业务算法或削弱原测试断言。

证据`.local/m4-comparison/members-20261126/`含unit-final2.log、member-regression-final.log、capability-regression-final.log、fmt-final.log、clippy.log、openspec-final.log、source.diff与acceptance-proof.json；源码538文件，归档SHA256 `1cdbccacdc2afddab8501814d8dcce3d04b6ba14f4ea2a6e7e4349d8c96d8c91`。新增三个领域/测试文件及module注册，原成员测试夹具开放复用并保留原4成员断言，其他532原源码文件hash不变。当前11/46，继续1.8；生产M2/schema22和隔离数据库保持。


## 2026-11-26：1.8a模型维度与共享字段预算

实施状态字段前发现原maximum_features=48同时限制单模型和完整多模型字段清单。B3独有概念字段与B6字段需要同时留册；单模型未超限时，共享清单仍可能超过48列。新增失败反例先复现52列账本被误拒绝，再以比较规则v2分开注册单模型48维和共享64列；所有字节、样本、批次和776工作单元上限保持。原1.8拆为容量、状态、模型组合三项，总数46→48，本项后12/48。

旧v1缺少新增字段时只恢复原48语义，validate、规范化及业务hash均报version_mismatch，不自动转成新规则。v2显式缺字段也拒绝；省略整个rules对象仍沿原接口约定使用当前默认。旧JSON原文不变，不声称新增字段后的序列化可复原旧字节。当前比较尚未部署或持久化，没有旧生产比较任务迁移；旧代码不能执行v2规则，回退须保留v2原文和产物并拒绝执行，不允许混用版本继续同一任务。

4项新增及142项比较单元通过，覆盖共享64/65、单模型48/49/52/64、完整互斥字段并集及版本/身份。专用真实PostgreSQL的1项新增与5项原请求/全样本账本回归共6项、37.11秒通过；52列完整账本两次读取原封存研究结果一致，缺列失败不推进前缀，未知/范围外样本和原分母保持，旧产物hash不变。新增数值均明确synthetic缺失占位，只证明容量/完整性；状态字段、实际来源、模型选列及拟合尚未据此交付。fmt及锁文件all-target Clippy33.53秒通过，无SQL或生产迁移变更。

证据`.local/m4-comparison/feature-budgets-20261126/`含union-regression.log、unit.log、pg.log、clippy.log、fmt-final.log、openspec-final.log、links.json、source.diff及acceptance-proof.json。源码归档538文件，SHA256 `338a7b86bc69ab62706bd981345e771d87b7c6ec2f51d42349c3226f8810b808`；仅规则/字段校验及对应请求、字段、PG测试五文件变化，其余533原源码hash不变。生产M2/schema22和原隔离数据保持，继续1.8b状态特征。


## 2026-11-26：1.8b1复用原状态资格计算

状态特征前置按规则复用与特征/证明拆为1.8b1/b2，总数48→49，本项后13/49。原状态资格计算移入domain/research_state_qualification：完整冻结池每个原日的确认有效性、当前成员完整性、前驱标签资格、连续指标资格、原run末条快照和原限制保持。四个纯数据类型随规则移动，原应用公开路径重导出兼容；整日来源读取、原计算复核、祖先顺序、预算和汇总仍由应用编排。内部资格入口不是可反序列化的证明，不给调用方自填独立性授予真实来源资格。

结构审阅按原函数正文做显式参数替换后核对，资格逻辑、错误字段、检查顺序和四类型字段/序列化顺序一致；规则常量不变，无SQL、原M2/M3计算或哈希算法修改。原8项状态计算/成员投影单元前后均通过（1.38/0.50秒），相同8项专用真实PG前后均通过（35.18/29.85秒），包含完整独立池、跨全窗口过期、bootstrap、当天确认不能回填、实际缺失/损坏、取消与预算边界。没有为重构复制机械单元测试，也没有用编译通过替代业务回归。

另对原验收封存的完整真实三日材料离线重放，原成员/状态输入分别18271768、38072726、70319170字节；逐日完整输入和预期输出先自检hash，再按旧/新实现分别复算全部3340状态记录和5706窗口快照。前后127.15/126.87秒均通过，完整输出JSON字节和hash与原封存一致。此为真实正文的计算兼容验证，未重新连接真实源库或历史副本，不声称新增真实行情能力。原空池及States Missing保持；完整非空资格分支由专用PG测试证明。

fmt、锁文件all-target Clippy47.83秒及OpenSpec strict通过。首次本地重放工具误读receipt.as_of导致E0609，已改为按原selected child定位其原run末帧时钟，失败日志保留；业务测试断言和原规则未放宽。临时重放工具已归档至证据目录，不在普通CI中依赖本地大型材料。

证据`.local/m4-comparison/state-qualification-20261126/`含pg-before/after.log、unit-before/after.log、replay-before.log、replay-before-fixed.log、replay-after.log、replay.rs、archived-replay-inputs.json、extraction-review.json、source.diff和acceptance-proof.json。源码539文件，归档SHA256 `bcef6c896a789b0cecf6dd8dd0bd31da6adc2cf871ca768e16216396fbd56e4e`；新增一个领域文件，仅原两个应用模块和domain注册变化，535个原源码文件hash保持。比较专用状态字段/来源证明1.8b2及固定模型组合1.8c继续，生产仍M2/schema22。


## 2026-11-26：1.8b2状态14列及运行时来源证明

字段已先在[注册规则](../m4-baseline-rules.md#b6状态字段表18b2实施前登记)落盘，再实现四项连续值与十状态one-hot：原冻结池活跃比例、平均残差、平均成交活跃度、原窗口价格延伸及十状态标签。直接保留原精确状态值，不换算或再舍入。所有16项原指标、原分母/扩散/状态及支持状态保留于完整快照审计；另列原构建、规则版本、窗口首时点与交易日数。窗口价格延伸不叫固定20日收益或可执行回报。

ComparisonStateProof没有Deserialize或公共字段构造入口。构造时验证原request/preparation/result、原行情/片段投影，绑定完整M2成员正文与已经过原计算/独立祖先核验的ComparisonMemberProof，复用原状态成员投影及1.8b1唯一资格规则。跨窗口必须提供原实际前驱证明，其run/末帧时间/完整快照与原准备相等；前驱标签未核验时不能升级后继。原候选完整EpisodeSnapshot与证明末日原候选相等，较晚窗口的早帧不能替代原日。原构建不改为当前构建，原规则v1/v2分别复算。

固定14列和原完整能力矩阵绑定，States仍必需；其他日期有能力不能授予本日。连续指标和标签分别判断，原Provisional保留而不升Supported，未知/等待/不适用保留Missing，完整真实0为Observed。原冻结池4人与当前候选映射1人分开，缺一人保留4人分母，不重归一。当前确认不能回填空冻结池；bootstrap或全窗口中独立确认过期不授予连续资格。原Concentration在完整零成交下保持NotApplicable，未被模型列选择也保留完整审计。

完整M0报告接收凭据显式参与证明，核对report/manifest身份与根；时间下界取所有已提供报告单位（包括新闻）、行情、成员和实际前驱的最大值。新full-receipt-regression.log先复现完整新闻接收晚于行情一天却被忽略的问题，修复后源引用早于完整接收时间会拒绝。引用重算局部hash、错误来源族、提前/较晚时钟、原成员正文变化、原窗口来源不符或状态数值一致性篡改均不能获得证明；预算/取消在产出证明前检查。物理DB存在和原历史真正选中记录仍由3.3c读适配独立证明，不把运行时计算核验当作数据库存在证明。

21新增及全部163比较定向单元通过；8原状态计算/成员投影单元与8原状态/成员专用真实PG回归33.26秒通过。正向完整路径使用明确synthetic夹具，以原M2实际算法构造成员token再计算M3状态；M2使用原交易所标识，因此该跨层夹具沿Source命名空间合同，所有intent/source/material与测试说明标明synthetic，不声称真实来源获能。覆盖手算0.5/0.005/2.5/0.05、因子变化0.25、完整零、缺成员、原前驱、部分标签、原M3两版本、原矩阵、容量、取消和完整接收时钟。

真实缺能力路径另外读取原验收的三日完整封存行情/片段/状态正文及完整能力矩阵，各选一个实际候选、每例重复两次；最终50.19秒通过。三例原构建、原末帧和完整资格结果保持，14列均Missing、冻结分母0，输出每例19706字节且重复一致。此为三个候选的离线冒烟，不是全部1644候选或新数据库/新源读取验收；3.3c与3.4a仍待完整来源接入。旧封存输入文件按archived-inputs.json核对未变。

首次unit-first.log是夹具冻结日早于原新闻来源日期的失败，改为原真实类型夹具的11月17日后时点；unit-second.log保留TimeEvidence错误枚举编译问题；unit-third.log保留M3 synthetic命名空间与原M2标识不符的问题，未放宽产品命名空间规则；unit-fourth.log记录两项错误状态预期：原规则可以直接Supported，窗口首日可因变化指标不足而InsufficientData。夹具现显式制造等待窗口来验证Provisional，后继不足断言保留原限制。原业务规则、原回归断言未删改；完整接收反例另行保留。最终unit-final3.log为163通过，fmt和锁文件all-target Clippy46.80秒、OpenSpec strict通过。

证据`.local/m4-comparison/state-features-20261126/`含上述失败/最终日志、state-regression.log、pg-regression.log、real-smoke-final.log、real-smoke-summary.json、三候选完整输出、archived-smoke.rs、archived-inputs.json、source.diff及acceptance-proof.json。源码543文件，归档SHA256 `223f2d53ddcfd5cb06cc0cff00e9a22c99ce9e2ecd9933c2cd25c6c80684757d`；新增4个状态字段/证明/测试文件，原模块注册、只读成员getter的crate可见性、测试夹具复用和实际52列容量断言变化；532原源码hash保持，无SQL或生产改动。当前14/49，下一1.8c固定模型字段组合，随后共同样本及拟合。


## 2026-11-26：1.8c固定模型字段组合

新增纯领域`comparison_models`，从复算一致的完整原能力矩阵冻结B0—B6。各模型的列索引是共享表有序子集，完整字段语义和顺序必须相等，B3概念四列不能混入B6。共享并集51/52列，B6为47/48列；成员仅全范围Missing时省略，部分日期可用固定保留，状态14列始终保留。Unsupported模型同样完整留册，原实际名、能力、缺失/部分来源和限制逐字段保持；构造对象不可反序列化为自授能力。

审计补足：当前版本没有注册历史行业/风格的数值列，若输入原矩阵声称其Available，返回capability_missing并要求新字段版本，避免沿用完整因子名称却只算市场代理。当前真实来源这两族Missing，现有降级路径保持，不修改原能力算法或历史数据。组合版本和固定列先写入规则与OpenSpec，再实现。

12项新增测试及全部175比较定向单元、12原能力回归通过；测试覆盖每模型精确列、互斥扩展、全缺/部分能力、B0两个控制命名、完整矩阵按原公式重算hash后的篡改、字段公式/单位/编码/顺序差异、未知行业/风格与旧规则拒绝。首次测试11项通过，随后补全全缺路径和按原公式重算hash的反例后175通过；最终差异审阅补充封存hash后的字节预算检查，再跑12项组合验证通过，无产品测试失败。fmt、锁文件all-target Clippy40.75/最终25.95秒及OpenSpec strict通过。

真实核对仅消费已封存的三日ResearchCapabilityInventory（46288字节），验证原完整根并重复组合，两次完整输出一致；B2 degraded、B3/B6 unsupported、全部七模型原名称/限制及原文件字节保持。该离线验收不重新读取源库，不生成1644行数值或模型结果。无SQL/并发/接口改动，未重复运行PG；后续实际正文仍3组、拟合仍2组。

证据目录`.local/m4-comparison/model-schema-20261126/`：unit-first.log、unit-final.log、capability-regression.log、real-matrix.log、real-schema.json、归档临时核对程序archived-smoke.rs、fmt-final.log、clippy.log、openspec-final.log、links.json、source.diff、source-final.tar.gz及acceptance-proof.json。源码仅新增领域组合/测试两文件及模块注册，旧543文件中542不变。当前15/49，继续1.9；生产保持M2/schema22。


## 2026-11-26：1.9a逐样本Common/Detector选择

1.9按独立验收拆为领域规则a和完整原实验/母集绑定b，总数49→50。本项新增纯领域`comparison_cohorts`，固定七模型，Common只在原非Unsupported集合取共同特征交集，空交集不删模型；Detector各自选列但同时保留共同交集审计。所有缺列和排除原因保留，数值齐备不能升级原Unsupported能力。

预测输入资格、标签已知和标签使用资格分开：未知标签仍可满足预测输入；原purge/embargo不删除该输入，但阻止拟合/计分使用标签。原population与四段外留册并排除本实验预测输入，Train输入明确in_sample。该资格还须等待模型拟合/选择，不是已经生成预测。完整原isolation原样保存，特征选择根排除标签和隔离材料，完整结果另绑定原标签hash/隔离，未来标签数值或已知状态变化不能改变输入选择。KnownAbsence/NotApplicable只用固定编码，Missing永不填0。

14项新增规则测试、189比较定向单元、5原隔离及7原标签回归全部通过；fmt、锁文件all-target Clippy51.78秒及OpenSpec strict通过。测试标签由原未来结果计算/选择/投影生成，隔离由原isolate_samples生成；数值列明确synthetic，仅验证选择规则，不声称完整状态来源或真实特征。原闭区间purge触边及真实交易日embargo规则均保留；范围外、未知、缺字段、Unsupported和预算超限都有独立断言。

首次13项失败来自测试夹具把所有分区label_read_as_of设为11月30日，违反原`end <= cutoff <= next start`。第二轮修正截止后，夹具末日日报仍晚于提前的结果计算时刻，被原outcome_report_context拒绝；对照现有标签测试修正synthetic末日日报时点，第三轮14项及最终回归通过。两份失败日志完整保留，无原规则/算法放宽。

证据`.local/m4-comparison/cohort-rules-20261126/`：unit-first.log、unit-second.log、unit-third.log、unit-final.log、isolation-regression.log、label-regression.log、fmt-final.log、clippy.log、openspec-final.log、links.json、source.diff、source-final.tar.gz及acceptance-proof.json。仅新增领域选择/测试及模块注册，旧545源码中544不变，无SQL或实际来源读取变化，本项未运行PG或宣称全母集验收。当前16/50，继续1.9b专用PG全量绑定与汇总；生产M2/schema22保持。


## 2026-11-26：1.9b完整母集绑定与汇总

应用`ComparisonCohortBuilder`绑定完整已封存原View、ComparisonRequest、数值账本、原能力矩阵、固定模型表及构建。逐页复用原出版页进度和特征行完整验证，保存所有原行、标签/隔离引用、原依赖及七模型选择，缺行/乱序/改标签/改隔离/改依赖即使局部重算hash仍拒绝。失败页不推进前缀，最终只在全页数、全样本和原计数一致时封存；零样本保留完整固定模型及四段结构。

汇总同时报告Common及每模型的全体、四段和四段外计数，数值可用、预测输入、标签使用与in_sample分开。原known/unknown只计四段内标签，四段外没有标签读取截止，另列而不伪造未知结果；原population分母保持。Detector保留共同交集审计和自身可用行，并明确不代表共同样本增量。所有结果仍未拟合/未验证，原degraded/Unsupported名称和限制逐项保持。

特征与选择账本的组合JSON共用原128MiB封存预算。复用原流式JSON计数，逐行1MiB及128行批有界，页接纳前精确计入元数据、累计行、逗号与封存hash；最终再比对实际编码。新增预算单元核验UTF-8、0/1/2行、计数9→10、恰好上限/差1字节及usize溢出。

5项新增专用PostgreSQL场景135.98秒通过：实际完整原实验两轨道、单只读连接、原根/标签/隔离/依赖及当前数值列绑定，局部重算篡改拒绝，部分/错误构建/字段/来源拒绝，业务范围外和四段外保留，以及132条新synthetic原始订单经M1—M3真实流水线生成超过128行的原分页。跨页失败后恢复、重复第一页拒绝、缺最后页不能封存和完整重复一致通过，原产品hash及原实验登记正文保持。

另7项原请求/完整特征账本及真实完整零样本PG回归25.80秒通过，共12个不同PG场景；加强两轨道测试后再跑1项21.94秒，确认原已知/未知标签都非空，Detector B0具有非零标签使用样本。190比较定向单元（含1新增预算测试）通过；最终仅调整测试模块位置后该预算测试再次通过，fmt/锁文件all-target Clippy33.68秒及strict通过。

首次集成测试编译因测试辅助闭包使循环内借用逃逸而E0597，改为逐次构造；首次Clippy发现测试模块位于实现之前，将模块移到文件末尾，保留检查规则。pg-first.log与clippy.log完整保留，没有通过放宽断言或关闭lint过关。

证据`.local/m4-comparison/cohort-ledger-20261126/`：pg-second.log、pg-regression.log、pg-positive-scope.log、unit-final.log、budget-unit.log、budget-final.log、fmt-final.log、clippy-final.log、openspec-final.log、links.json、existing-source.diff、source.diff、source-final.tar.gz及acceptance-proof.json。仅新增应用选择/集成测试两文件，原5处改动为模块注册、复用大小函数/测试辅助函数可见性和追加零样本断言，旧547源码中542不变。无新SQL/迁移或生产读取；PG数值为明确synthetic，只证明选择绑定，实际B1—B6正文仍由3组核验。当前17/50，继续2.1；生产M2/schema22保持。


## 2026-11-26：2.1a训练专用缩放

2.1先拆为a缩放、b统计批（50→51项），只拆验收行为，原776工作单位上限保持。新增`comparison_scaling`领域模块，沿原1.9选择规则接纳Train已知/原隔离合格行，固定原模型列和Common/Detector范围，保留Unsupported、完整空训练和B0零列。仅存在缩放不表示达到32行/3组或二元类别等模型门槛。

按实施前注册公式保存精确min/max/range及`min + Q12(range/2)`中心；变换`Q12((x-center)/range)`，恒定列固定0，后续越界按原值独立标记、保留外推，不截断或重新拟合。原28位值保持，极小非零范围不折成常量，受检溢出为numerical_failure。合格训练样本及模型字段参与纯parameter_hash；完整schema/原能力根另参与content_hash来源审计。已核验后续数值/标签变化不影响训练参数，原来源审计根改变仅改变审计身份；原上下文/标签正文仍由完整账本绑定。

每次最多256行、总65536行，序号连续且sample_id唯一；失败批的行身份、极值、训练根和计数均不推进，缺行不能finish。借用原完整行逐条验证，暂存仅本批ID/少量极值，批编码受128MiB约束。此处没有新增统计后台单元或数据库读取。

验收：13新增领域场景，203比较单元全过（8.70秒），6原state_numeric精确算术回归通过；fmt、锁文件all-target Clippy45.03秒、OpenSpec strict和引用检查通过。覆盖手算区间中心/训练均值区别，常量28位中心、1e-28范围、signed ties-even、正负极大溢出与外推溢出，未知标签/embargo/缺字段/原总体外排除，两轨道、Unsupported/B0/零样本、257行跨批合并等价、重复/乱序/坏值失败原子性和来源时点损坏。全部数值夹具明确synthetic；沿原算法构造标签/隔离，未连接实际库或声称真实拟合。

证据`.local/m4-comparison/scaling-20261126/`：unit-first.log（12项首验）、unit-final.log（追加参数/审计身份回归后203项）、numeric-regression.log、fmt-final.log、clippy-final.log、openspec-final.log、links.json、existing-source.diff、source.diff、source-final.tar.gz、acceptance-proof.json。构建首次短暂等待目录锁后正常完成，无失败检查。旧549源码中546不变，仅增加两个领域/测试文件、模块注册及原测试夹具可见性/Clone/保留原能力对象；原14选择测试断言和业务代码保持。当前18/51，继续2.1b训练/调参统计；生产M2/schema22不变。


## 2026-11-26：2.1b有界充分统计

新增`comparison_statistics`领域计算，按实施前登记的固定256原行/单位产生完整sample_id及输入根；最后短批、零样本、不支持和空训练保持。Train/Tune分别保存合格行数、可缩放实用行数、原combined依赖组并集及`sum_x/sum_y/sum_xx/sum_xy/sum_yy`；不增加隐式截距列，后续2.2据此计算中心化正规方程。原dependency的sample/snapshot、三轴/combined组与partition资格核对，完整原祖先和来源真实性仍由3组绑定，单个域hash不证明物理存在。

连续标签保持原值，二元按原精确measurement/阈值核对positive后编码0/1；sum_y不按12位提前截断，乘积先受检精确计算后Q12、累加不另舍入。只对Train/Tune原合格行执行缩放和矩阵运算；校准/测试的极值即使会导致乘法溢出，也不会进入此步骤。无训练变换的合格Tune行保留eligible计数，used为0，不生成默认尺度。所有数值失败明确numerical_failure，未冒充样本不足或有效概率。

合并检查固定上下文/批序/长度/全ID/根、矩阵维度/对称/规范精确值、计数和组；按原固定批序求和，跨批同组只计一次。缺批、重复ID、乱序、错误目标/依赖、超限和损坏均拒绝；训练合格数必须与缩放登记相同才完成。先计算两段的新矩阵，再提交计数/组/批根，合并溢出不推进。此处是纯领域前缀原子性，数据库receipt/checkpoint及崩溃恢复仍待3.6/3.8。

验收：13新增场景，216比较单元全过（15.39秒），6原state_numeric回归通过；fmt、最终锁文件all-target Clippy30.95秒和strict/引用通过。首批10测试12.13秒通过；补验非对角负相关矩阵、两批各自合法但合并溢出的原子拒绝，以及固定训练数/257行超单批，随后完成216项。首轮Clippy发现新测试中两处多余引用，保留clippy-first.log，修正后对应非对角测试0.24秒及Clippy通过，没有关闭检查或改变断言。

手算证据：训练x=-0.5/0.5，y=1/3时，sum_x=0、sum_y=4、sum_xx=0.5、sum_xy=1、sum_yy=10；调参x=0.25/y=2独立得到0.0625/0.5/4。反向两列交叉项-0.5保持符号和对称；257行矩阵与手算一致，combined组仅3个。标签1e-13累加保留2e-13，逐乘积ties-even与末次舍入不同；1e-28平方不能精确表达时明确失败，不靠量化填0。所有数值与依赖引用为synthetic工程夹具，不宣称真实拟合/统计有效性。

证据`.local/m4-comparison/statistics-20261126/`：unit-first.log、unit-final.log、numeric-regression.log、off-diagonal-final.log、fmt-final.log、clippy-first.log、clippy-final.log、openspec-final.log、links.json、existing-source.diff、source.diff、source-final.tar.gz及acceptance-proof.json。新领域/测试两文件，旧551源码中548不变；原缩放schema检查仅抽取共用、测试辅助函数复用与module注册，原缩放公式/参数hash不变。无SQL/真实库读取或部署，生产保持M2/schema22。当前19/51，继续2.2确定性受检求解与残差；基准比较尚未整体完成。


## 2026-11-26：2.2受检L2数值求解与残差

新增`comparison_l2`纯领域求解器，实施前登记m4-baseline-l2-solver-v1的中心化正规方程、主元选择、每步12位ties-to-even与残差算法。使用原Train充分统计，复用2.1b的矩阵/计数/规范数值校验，不从Tune或未来段构造方程。A为训练均值协方差加lambda对角，c为训练协方差响应；lambda只接受原三档规范值，截距不惩罚。求解输入、原A/c、均值、主元原行序、系数、截距和残差证据全部保留。

高斯消元仅换行，绝对值最大主元同值时按原方程行号；回代固定列序，所有乘积先受检精确表示再Q12。系数必须通过原A/c的无穷范数残差边界（含等号），不能只验证消元后的矩阵。零主元、超精度/溢出、超容差分别返回numerical_failure，无默认系数。空训练为insufficient_data，0列B0不走该内核；最大48维/65536训练数与既有预算保持。

私有构造、Serialize-only的结果区分parameter_hash与绑定完整训练统计的content_hash；更改组审计信息不改变纯数值参数，重复逐字节一致。当前只证明数值算法，32行/3组、二元单类、来源能力、调参选择及预测仍由后续模型任务验收；小样本手算通过不是实际可训练性或研究有效性。

验收：15新增测试首验0.51秒通过；231比较定向单元15.86秒、6原state_numeric回归通过。首轮Clippy发现消元内层循环的needless_range_loop，按不重叠行切片改写并保持原计算顺序；最终15项求解复测0.48秒通过，fmt、锁文件all-target Clippy45.56秒及strict/引用检查通过。没有关闭lint或改变断言。改写仅影响新增求解器，旧216测试对应代码/断言保持。

手算：x=-0.5/0.5，y=1/3时，lambda=.001/.01/.1得到beta=1.99203187251/1.923076923077/1.428571428571，b=2；移动x到0/1后lambda=.1的截距为1.285714285714。重复整组样本不改变mean-loss惩罚或参数；两完全共线列仍各接近5/6，常量列经方程得到0系数，截距仍保留训练均值。主元测试实际发生先换到原行2、第二次同值选择原行0。48列正交合成矩阵保持列序与有界输出。原统计计算路径上修改Tune/Calibration/Test数值和标签，训练系数/产物完整相同。残差绝对/相对边界及超出1e-12、奇异/溢出、28位输入和原值未改写均覆盖。

证据`.local/m4-comparison/solver-20261126/`：unit-first.log、unit-final.log、numeric-regression.log、unit-solver-final.log、fmt-final.log、clippy-first.log、clippy-final.log、openspec-final.log、links.json、existing-source.diff、source.diff、source-final.tar.gz、acceptance-proof.json。仅新增领域/测试两文件；旧553源码中550不变，原统计只新增共用校验方法/测试辅助可见性及module注册，原统计/缩放输出和hash算法保持。全为synthetic纯领域验收，无新SQL/PG、实际来源读取或部署。当前20/51，继续2.3 B0；生产M2/schema22保持，基准比较整体未交付。


## 2026-11-26：2.3 B0训练控制与固定随机对照

新增`comparison_b0`领域模块，从核验后的原能力矩阵重建原模型表，继承原16位hex种子/B0名称/能力/限制并核对目标response，不修改原schema身份。完整原行依序接纳、每批最多256/总65536，复用Common/Detector及Train/label_use资格；已知训练响应按sample_id排序保存原label_hash/精确值，未知、范围外、embargo或共同交集失败不进入池，所有原行仍参与完整计数与审计根。失败批不推进原前缀、池、计数或根，缺行不能完成。

同时保留历史发生率/均值和独立随机控制。历史值受检求和后Q12除以n，空训练两者no_training_data；二元单类明确single_class但仍保留实际率及随机分数，不使用B1的32行门槛。每个控制独立保留Available/NoTrainingData/NumericalFailure/InputExcluded和错误；均值溢出不填0、不丢弃合法随机值。来源能力、训练池存在与模型/研究有效性不混同。

随机使用注册JSON/SHA-256(seed,sample_id)前64位u；二元Q12(u/2^64)，连续floor(u*n/2^64)在稳定排序池中取原值，保存熵根/索引/训练ID。没有浮点往返、运行时随机数或未来标签选参。未知本行标签仍可输出分数，Train按原stage标in_sample；范围外/缺共同输入不给分数并保留排除。parameter_hash只绑定训练/规则/种子与目标语义，模型content_hash另绑定完整原行和来源审计；未来段修改、来源审计变化或批切分不改变纯参数与分数。

实施前同步了B0与统计单位的执行边界：B0训练/抽样不需要y*y，后续3.4b/3.6/3.8须对B0统计记not_applicable并在原单个B0模型单位计算独立池，保留原全量身份和776上限。通用零列统计API原行为保持，主动调用的失败不吞掉；1e-28标签的平方不能精确表示时该统计仍失败，但B0均值/抽样可独立合法保存。这不代表持久worker执行已完成。

验收：21新增单元，252比较定向单元全过16.49秒，6原state_numeric回归通过；fmt、锁文件all-target Clippy46.89秒、strict及引用检查通过。首18项测试8.15秒通过，随后补全整行ordinal字节边界、原阈值规范化/审计区分及训练类别分布不影响均匀随机的3项，形成最终252。全部检查一次通过，构建短暂等待package cache锁后正常完成，无失败检查。

独立参照由开发期Python hashlib/90位Decimal生成（未引入运行时依赖），seed=0123456789abcdef、sample_id=64个0时，散列为561e7417caa778e006288674042ec53feb2fe0db4ff2bcf19b5038401a9458a5，u64=6205524982096165088，二元值0.33640218335，三项池索引1、257项池索引86。连续池1/3/8同时输出均值4与抽样3；二元28位阈值边界正确得率0.5。常量1e-28标签均值按Q12为0，但抽样及原池保持1e-28；两条Decimal::MAX导致均值明确失败，随机原值仍保留。完整257行不同批大小/训练排列得到相同排序池和参数，原排列审计另变；超批、重复、错序、坏标签、来源未来和seed/target伪造拒绝。整行含ordinal超1MiB拒绝，修正到精确边界后同一builder可继续。

证据`.local/m4-comparison/b0-20261126/`：unit-first.log、unit-final.log、numeric-regression.log、fmt-final.log、clippy-first.log（一次通过）、openspec-final.log、random-reference.json、links.json、existing-source.diff、source.diff、source-final.tar.gz及acceptance-proof.json。新增领域/测试两文件；旧555源码中553不变，仅复用原响应核验函数可见性及module注册，旧统计/求解/缩放算法与输出保持。全为synthetic领域验收，无新SQL/PG、实际来源读取或部署，当前21/51，继续2.4 B1；生产M2/schema22保持。


## 2026-11-26：2.4 B1完整候选拟合与预测

完成原四列B1到三个固定λ候选的领域路径：重新核验原能力/schema/目标，完整统计与scaler/全样本数绑定；32条合格Train行、3个原combined组及二元两类与数值求解分开。原unsupported、空训练、数量/组不足、单类保存全部适用原因；三个候选逐个保留参数或numerical_failure，全部not_selected，不能抢先选择默认λ。实际名称和来源限制沿原能力，未知本行标签仍可预测，Train保留in_sample，二元分数不裁剪或称为概率。

预测从截距开始按冻结列序累加Q12(beta*z)，精确乘积和加法受检；缩放失败、拟合失败、点积失败与输入排除分别留证。可用预测保留原缩放/外推记录，未来段变化不影响纯训练参数；完整原统计/标签/来源审计仍可变化。充分统计字段收紧只读，只能由完整构建器生成；两项compile_fail验证禁止外部改字段/反序列化，已有序列化字段顺序和hash公式保持，旧L2/B0路径回归通过。共用目标规范化从B0移到规则模块，算法不变。

17新增测试、269比较单元23.60秒、6精确算术回归及2编译期约束通过；fmt、锁文件all-target Clippy47.72秒、OpenSpec strict及本地引用检查通过。完整21交易日/原成员行情实际计算四项特征，32训练+3未来段+1未知Train样本走完整路径；另有三档手算系数/分数和独立90位Decimal参照、31/32及2/3组边界、单类、共同交集/Detector、257行跨批、来源/目标/schema替换拒绝和数值失败场景。首次编译暴露测试访问原公开字段、枚举名称和借用结束顺序问题，修正后全通过，失败日志保留；没有关闭检查或改变算法适配预期。

证据目录`.local/m4-comparison/b1-fit-20261126/`，与1.3特征验收的`b1-20261126`分开保留：unit-first.log、unit-second.log、unit-final.log、numeric-regression.log、doc-test.log、fmt-final.log、clippy-first.log、hand-reference.json、existing-source.diff及最终源码/验收索引。clippy-first.log为本次一次通过的最终检查。仅新增线性候选模块/测试，旧六文件为只读统计接口、目标规范化移位、模块注册及测试访问/helper复用；原统计计算、求解器、特征算法、SQL和生产均未改。所有新增路径为synthetic工程验收，实际原来源/固定人群物理绑定与持久执行仍属3组；不沿用旧760项作为本树全阶段检查。当前22/51，继续2.5 B2。


## 2026-11-26：2.5 B2七列市场代理扩展

B2公开入口限定原B2 schema/scaler/完整统计，保留四项价格/成交及三项市场代理固定顺序，复用与B1相同的训练门槛、变换、L2三候选、受检预测及not_selected。原B1+market_proxy、degraded与历史行业/风格缺口完整继承；成功拟合不升级来源/研究资格，缺任一必需来源时保留七列/三个不可拟合候选，不回退冒名B1。未经注册的历史行业/风格Available仍明确拒绝。

提取共用核心前559个源码文件逐一核对与B1验收构建相同；提取后原17场景13.88秒先通过，原hash表达式及返回结构保持。再接入B2，首10新增9.40秒通过；复核时把两个轨道的无关字段变动夹具分别重新初始化，避免第二轮没有实际变动，并加入完整100证券/99有效收益的来源门槛场景。最终11新增/280比较单元27.72秒、6精确算术回归、fmt、锁文件all-target Clippy26.94秒、OpenSpec strict及引用检查通过，没有失败检查。

完整synthetic路径先由21日行情计算原B1四列，再由20个完整100证券名单计算三项代理；同一天所有候选共享同一代理，追加常量代理列与B1数值结果一致。另以明确synthetic数值设计点逐列证明七列均进入相同求解器，不把按候选变化的数值夹具冒充真实当日市场序列。99条有效收益低于原100门槛时，保留100完整分母和实际覆盖，B2来源能力仍degraded而输入Missing/训练为空，B1 Detector可继续拟合。其余覆盖市场字段影响B2但不影响B1、无关字段/未来段隔离、Common缺列交集、任一字段/来源缺失、入口/样本数替换、二元单类和数值失败。

证据`.local/m4-comparison/b2-fit-20261126/`：before-proof.json、b1-refactor-regression.log、unit-first.log、unit-final.log、numeric-regression.log、fmt-final.log、clippy-first.log、existing-source.diff及最终源码/验收索引。只有共用线性模块、原测试helper复用及新B2路径测试变化；原特征/来源/统计/求解/SQL代码保持。没有新PG、真实来源重读或部署声明；原物理来源和完整冻结人群仍由3组接续，当前23/51，下一2.6 B3能力组合与unsupported。


## 2026-11-26：2.6 B3历史概念组合与当前来源限制

B3限定入口复用同一学习核心，固定原B2七列与四项历史概念，共十一列；原行业/风格缺口、三λ及not_selected不变。原矩阵缺HistoricalConcept时，即使数值单元完整也保持unsupported、十一列及三个不可拟合候选，不回退B2；Common仍跳过unsupported模型的不可定义交集，可支持但行缺概念时则约束共同交集。

完整synthetic支持路径让价格和概念使用同一四成员分母，21日行情、完整逐日市场名单及历史快照实际计算后进入拟合；四成员映射[A,B]/[A]/[C]/[]得到0.75/0.5/1/3，常量概念追加后原B2数值参数/分数保持。Current、未来生效、失效边界、缺快照、未知/漏成员清单保留Missing和原分母；完整空清单为known_absence=0并可训练。未知Train/未来段预测、in_sample、原能力/上下文绑定、每个概念列的数值设计点、B3变化不污染B2及未来隔离均验证。可信公开时间已存在但实际采集较晚沿exploratory允许且保留真实采集时钟；公开时间晚于触发，即使重算来源hash仍被拒绝。

8新增、288比较单元33.91秒、6算术回归通过；首轮7/8，失败为未来比例夹具填100违反[0,1]，改为合法0.25并保留100拒绝断言，未放宽规则。两项SQLx专用PostgreSQL场景23.41秒通过：原行情完整证据读取回归，以及扩展的完整两日能力矩阵/单连接只读重复，后者把实际读取矩阵传入新B3入口，保持原HistoricalConcept Missing原因、unsupported、十一列和三个不可拟合候选。该PG使用synthetic M1—M3封存来源；模型入口的零行设计仅验收能力门槛，不称为完整比较执行或真实训练。fmt、锁文件all-target Clippy31.07秒、strict及引用通过。

证据`.local/m4-comparison/b3-fit-20261126/`：unit-first.log保留比例失败，unit-final.log、numeric-regression.log、pg.log、fmt-final.log、clippy-first.log、existing-source.diff及最终源码/验收索引。实际来源适配器、概念/价格/市场计算、统计/求解与SQL迁移未变；仅增加B3入口/测试、必要测试helper及原PG测试的B3门槛断言。没有查询外部高权限库、升级历史概念能力或部署；当前24/51，继续2.7 B4新闻扩展。


## 2026-11-26：2.7 B4独立新闻扩展拟合

新增B4限定入口复用原学习器，固定B2七列与九项新闻列，按model.columns映射共享表中的非连续列；不误纳B3概念。实际名称B1+market_proxy+news、degraded及行业/风格缺口、原新闻能力和全部三λ/not_selected保持，缺News或任一B2必需族仍unsupported/十六列，不改成B2。

完整synthetic原文先经原M1发现/证券映射及M2投影，再聚合完整窗口并进入拟合。五条原文得到五事件、四具体事实、两方向未知，九字段5/5/0.8/0.2/0.2/0.2/0.4/1/7196；未知方向继续占事件分母。完整21日价格与逐日市场代理同步接入，32Train加Tune/Calibration/Test与未知Train预测保持，常量新闻追加后原B2参数及分数不变。单稿与100转载去重后纯参数相同，原转载覆盖使完整审计根不同。

完整空扫描或无相关稿件才使用known_absence/not_applicable编码0；无窗口、未完整扫描、拒收行、无扫描和未知来源时间保留Missing及已知/未知覆盖，不产生训练数据。九列另用明确synthetic数值设计点逐列证明正确系数映射；合法新闻变化影响B4但不进入B1/B2/B3的Detector参数，其他扩展或未来分区的合法数值不进入B4训练。Common缺群体列仍限制固定交集，避免把Detector独立性错误扩大到共同人群。替换B2/B3统计和未来新闻来源/发布时间拒绝。

9新增首验12.70秒及全部297比较单元39.67秒、6算术回归通过；fmt、锁文件all-target Clippy26.78秒和strict/引用通过，无失败检查。证据`.local/m4-comparison/b4-fit-20261126/`含unit-first.log、unit-final.log、numeric-regression.log、fmt-final.log、clippy-first.log、existing-source.diff及最终源码/验收索引。只加B4入口/测试及必要测试helper：新闻工厂允许传原时点，旧固定时点/算法保持；原新闻聚合、特征、统计、求解和SQL均未改。无新PG/真实来源读取或部署声明；3.2a/3.4继续实际正文与冻结母集验收，当前25/51，下一2.8 B5群体扩展。


## 2026-11-26：2.8 B5独立群体扩展拟合

新增B5限定入口复用相同学习器，固定B2七列和八项群体字段共十五列，通过model.columns跳过概念/新闻列。实际B1+market_proxy+abnormal_groups、degraded及行业/风格缺口保持；原群体限制、三个λ与not_selected不因拟合成功而提升。缺AbnormalGroups或任一B2必需族仍unsupported、十五列和三个不可拟合候选，全样本保留，不回退B2。

完整synthetic路径以相同四成员的21日行情、完整市场代理、原M1保存群体/成员残差与真实M2投影算法计算十五字段。四成员群体和三成员子群体均保留，成员并集4/4、成员引用7、群体内完整强度再等权得到3；八字段2/1/0.833333333334/0.775/3/0.5/0/1。32Train、3个原combined组没有因重叠群体变成更多样本或组；原通过/完整未通过各1，另独立核对全部未检验和全部完整未通过。两者passed_fraction都0，但untested_fraction分别1/0，原状态、原因和capability限制保持，不能将原passed比例展示为成功概率。

完整空清单/无匹配才使用known_absence/not_applicable编码0；缺窗口、原清单不完整和未知时点保持Missing。没有成员正文、缺一个成员当前残差或只有前日残差，均保留两个群体/七引用/四成员分母，强度Missing，其余七项可知字段保持；不能只用有值的三成员重新计算。原清单删成员行则拒绝。常量群体扩展保持原B2数值系数/分数，未知Train标签仍预测且in_sample；八列独立synthetic数值设计点逐一核验非连续映射。群体数值影响B5而不进入B1—B4；新闻和合法非依赖字段/未来分区不进入B5参数，Common缺新闻仍约束共同人群。

9新增首验12.70秒、306比较单元45.73秒、6算术回归，fmt、锁文件all-target Clippy26.52秒及strict/引用均通过，无失败检查。证据`.local/m4-comparison/b5-fit-20261126/`含unit-first.log、unit-final.log、numeric-regression.log、fmt-final.log、clippy-first.log、existing-source.diff及最终源码/验收索引。仅新增B5入口/测试与必要测试helper，旧群体fixture继续原固定时点，原特征算法/M1-M2统计/求解/SQL不变。无新PG/外源读取或部署；真实正文和冻结母集继续3.2b/3.4，当前26/51，下一2.9 B6动态关联/成员/状态完整组合。


## 2026-11-26：2.9a B6固定组合与能力交集

2.9按可独立验收的模型组合/门槛和原独立证明到拟合拆为a/b，总数51→52，范围不变。本项新增B6限定入口，复用同一缩放、统计、求解和候选预测；固定7基础+9新闻+8群体+9动态关联+可选1成员+14状态，共47/48列，不含B3概念。原实际名称、行业/风格缺口、来源限制和not_selected保持，任一Price/Turnover/Market/News/Groups/Links/States必需族整体缺失时，数值字段齐全也保持unsupported、全部列/原样本/三个不可拟合候选。

当前成员全范围缺失固定47列，状态14列仍在；部分可用固定48列，某行成员Missing不会自行改为47列，保留全注册32与实际训练31/不足原因。来源可支持但新闻/群体/关联/成员/连续状态或状态标签任一必需列Missing，仍为输入不足而非整体unsupported；状态有连续指标不意味着标签可用。合成完整数值路径验证32训练/3依赖组、Tune/Calibration/Test及未知Train预测、in_sample和重复一致，常量扩展保持B2系数/分数。概念及未来段不进入B6训练，Common仍被可支持B3的缺概念列约束；B3整体unsupported则从不可定义交集排除但保留结果。

48列独立手算：64行Walsh 0/1正交设计，原y=100+Σ(j+1)x_j；缩放后的协方差为I/4，lambda=.001时beta_j=250(j+1)/251、截距688。90位Decimal独立计算的48个系数逐项相等，包含跳过共享表概念列后的正确映射，原第0行受检预测102.342629482071。该设计明确是数值接线证明，状态旗标列不是语义完整one-hot来源，不能据此授予独立状态能力。单独改变新闻/群体影响B4/B5及B6；动态关联、成员与状态只影响B6，B2保持。未来来源即使重算引用hash仍拒绝。

9新增首轮7/9，两个失败是测试引用link_news_pair_count而原表注册dynamic_news_pair_count，按原表修正并保留unit-first.log；没有改业务字段、放宽断言或规则。最终315比较单元72.55秒、6算术、fmt、锁文件all-target Clippy27.23秒和strict/引用通过。证据`.local/m4-comparison/b6-model-20261126/`包含独立参照、首失败与最终日志、existing-source.diff及源码/验收索引。仅B6入口和测试、B5测试helper可见性变化；原模型学习器/来源/SQL未改，没有新PG/外源或部署声明。当前27/52，2.9b继续原动态/成员/状态证明到拟合与当前缺口，3组继续物理来源/完整冻结母集，不能将本项当作B6全部交付。


## 2026-11-26：2.9b原证据生产者到拟合

动态关联、成员和状态各自从完整原正文/运行时证明生成字段，进入B6缩放、训练、重复及未知本行结果预测。每条路径保持自己的原触发时点和证券命名空间；其他族是明确的合成数值控制，32行/3依赖组仅证明工程门槛，不是独立真实样本。跨族共同原实验的实际装配/绑定仍在3.4，没有把不同原时点的证明拼成一个虚构实验。

新增可指定原OutcomePlan/分区的测试工厂，仍用实际合成日线结果计算、不可变结果版本选择、标签投影和原隔离规则生成训练输入，不直接改label/proof的日期或重新标记资格。原固定11/13夹具继续相同行为；状态原证明使用Source证券命名空间，新的目标也使用相同证券/时点，不把TEST代码强行换进原运行时证明。15项cohort及10项outcome输入在抽取前后通过，最终324比较和10结果输入覆盖最终实现。

动态原窗口保留三种关联、冲突及未知极性，九字段4/5/2/0.75/0.25/0.25/0.25/0.6/0.5原样进入训练边界。业务来源未知的两列Missing阻止拟合；完整空业务数据集明确0则可用，不能混同。成员原独立Core池4/4可用；仅1独立/3未知仍保留四成员分母、整列Missing。bootstrap及继承bootstrap保留未知，缺父证明先拒绝。原独立完整失败4/4是已知0可训练；取消控制4未知不能补0。当前候选映射1与原成员验证池4保持不同分母。

状态从原历史独立确认链/冻结池和实际M3计算复核得到四连续值0.5/0.005/2.5/0.05及十个独立合格one-hot标签，当前候选映射1与冻结池4分别保留。原状态完整16指标、构建、原记录的较晚接收时钟和材料根不改；当前成员附加列省略后仍须验证状态自己的历史链，47/48两路径都通过。只有连续指标可用但标签未知时B6不拟合；当天确认不能回填无历史冻结池。缺原父记录/证明、后来状态run替代早期候选均先拒绝，原正文hash不变。

9新增最终4.99秒、324比较单元72.98秒、10结果输入及6算术回归，fmt和锁文件all-target Clippy26.63秒通过。首次cohort过滤误写复数导致0测试，纠正后实际15项通过；domain-first中两个15:00来源的目标夹具错误地写14:30已接收，原outcome_anchor_evidence正确拒绝；修正后proof-first又拒绝首报告仍硬编码16:00的outcome_trigger_report。工厂改为候选真实触发时点，旧16:00夹具保持，原校验未放宽。初次抽取的未使用import警告已移除；失败/警告和最终日志均保留。

专用真实PostgreSQL场景21.32秒通过：完整两日来源矩阵单连接只读/重复的原测试新增B6门槛，原States Missing及全部14状态列/三不可拟合候选保持，原B3与来源断言不改。另对之前真实三日已封存ResearchCapabilityInventory离线复算原fingerprint与新B6门槛，0.09秒通过，原47列/unsupported/三个无系数候选重复一致、原文件逐字节未变。这两个零行设计只证明原能力不能被新入口升级；不是重新读取外部高权限库、真实拟合或完整比较执行。

证据`.local/m4-comparison/b6-proof-20261126/`包含前后回归、domain-first/proof-first失败、proof-final/unit-final、结果/算术、fmt/Clippy、PG、archived-smoke.rs/real-matrix.log/real-model.json及最终源码/验收索引。离线临时integration test已按内容核对后清除；永久9新增测试留在统一cargo检查中。业务计算/来源验证/SQL迁移未变，变更为证据接线测试与必要工厂参数化、原PG附加断言。当前28/52，下一2.10仅调参段选择；生产M2/schema22保持。


## 2026-11-26：2.10 仅Tune候选选择

固定三个训练候选保持不可变，新增独立选择产物；B1—B6使用同一规则，B0两个控制不择优。原完整统计上下文及每个256行批的序号、完整sample_id/输入有序根和批指纹重新核对，缺批、部分行、乱序、替换及局部重算hash均拒绝，失败批不推进。抽取原统计输入指纹计算供两条路径共用，矩阵、原序列化及指纹算法保持；原13项统计测试先验通过，最终全部比较回归再次覆盖。

只有原Tune且label_use_eligible行计分，保留原Common交集或Detector字段范围，未知、缺字段、隔离排除及总体外行留在完整注册分母。至少8条可用行/2个原combined组，数值不足、不支持、训练失败或全部候选损失失败均不选择；校准/测试即使有足够样本也不能补Tune。Tune可以改变选择，但不改变原Train变换、系数和纯参数hash；未来段变化只影响完整审计根。

按[注册算术](../m4-baseline-rules.md#仅tune选择210实施前登记)复用实际预测分数：精确减法/乘积后Q12逐行平方损失、受检求和，同一完整分母下比较精确累计值。独立90位Decimal算例中实际损失0.446216903081，而已舍入矩阵展开为0.446216903082，验证不能用矩阵近似代替。另一算例两候选累计值0.000297174065/0.000297174066，展示均值同为0.000037146758，仍选择真正较小损失；仅精确同分选更强λ。二元分数不裁剪成概率。

任一候选的某行失败保留成功/失败数及首个ordinal/sample_id/结构化错误，禁止删该行重算较小分母；其它完整成功候选继续比较。累计溢出和逐行损失失败分开，Q12均值无法表示时保留已完成累计值与summary_error、候选数值失败，不丢整份结果或用默认值。选择只能读取绑定的原候选，不能与后来模型混用。

18新增/342比较单元75.27秒、13项统计改前回归12.21秒及最终6精确算术通过，fmt与锁文件all-target Clippy47.17秒通过（进程墙钟47.464秒），OpenSpec strict和本地引用检查通过。新测试覆盖完整257行跨批、恰好2组、空调参/有未来段、非空B1—B6、原求解失败及选择后参数不变。首编译使用错误测试字段名，第二轮14/15因隔离夹具的早期分区起点超出原日历失败；改用原日历覆盖的起点并重算原隔离后16定向通过，再增加两项边界测试进入最终342。最初计时命令缺少/usr/bin/time未启动Clippy，随后使用shell计时正式通过。全部失败日志保留，未放宽生产合同。

证据`.local/m4-comparison/tune-selection-20261126/`包含独立数值参考、所有检查、差异、源码归档和acceptance-proof.json。本项纯领域计算，无SQL/迁移/实际来源重读，未执行新PG或阶段完整统一检查；真实物理装配与持久任务仍3组，扫描在原模型单位内进行，776单位上限不变。当前29/52，继续2.11固定阈值触发，生产M2/schema22保持。


## 2026-11-26：2.11 固定阈值逐样本触发

按[预注册合同](../m4-baseline-rules.md#固定阈值逐样本触发211实施前登记)新增不可变触发策略与逐样本产物。精确gt/ge/lt/le只规范化阈值尾零，28位小数不被模型Q12舍入；二元分数不裁剪，连续分数沿原单位。B1—B6绑定原Tune选择及原模型重新预测，保留全部候选原始分数和选择根；未选择不能默认取最弱/最强λ。B0历史均值/发生率与固定随机控制同时保留，两组件可以各有不同触发或独立失败，不择优展示。

触发triggered/not_triggered/unknown与结果positive/negative/unknown/not_applicable独立。缺模型、缺字段或数值失败的已知阳性，仍保留完整母集事件评价资格；未知结果仍可以触发，不能算作负例。原population/分段/partition_eligible约束事件评价，原隔离排除不抹掉已知事实；原Train/in_sample、完整标签/时钟、命名空间、模型/轨道、原特征/标签使用排除及预测均保存。连续无预注册结果事件时不制造阳性，二元只能沿原目标measurement与threshold复核positive，额外事件定义即使相同也拒绝。

原请求validate_original改为复用同一领域策略校验，避免入口与实际执行对二元事件覆盖有不同口径；实际完整原实验验证顺序和原请求业务hash保持。四段外无标签时仍绑定策略与模型目标；后来模型选择或未来来源即使局部重算hash也不能混用。当前领域只证明计算合同，原请求/模型与完整物理样本持久绑定仍由3组完成。

18新增/360比较单元83.54秒、6精确算术和fmt、锁文件all-target Clippy最终43.51秒（墙钟43.869秒）通过。两个原请求专用PostgreSQL场景23.14秒通过（编译另1分16秒），覆盖完整/部分/取消原实验、insufficient全分母、二元覆盖拒绝及原产物保持。首轮16/18中两项测试误用未注册H2，导致在构造错误目标策略时即被原规则拒绝；改为合法但不同的H3，再由模型绑定校验拒绝，最终回归通过。新测试的概念字段名在首轮编译前核对为concept_distinct_count；原字段合同未改。两次Clippy均通过，最终一次覆盖修正后的完整源码。

证据`.local/m4-comparison/trigger-20261126/`保存检查、差异、源码归档和acceptance-proof.json；570源码文件，相对上一验收仅8既有文件变化、2新增，其余560保持，旧求解/选择/预测算法及序列化未修改。OpenSpec strict和本地引用检查通过。未新建迁移、未重读外部源库或部署生产，未将定向检查称为阶段完整统一验收。当前30/52，接续2.12逐日覆盖/误报/延迟；生产M2/schema22保持。


## 2026-11-26：2.12a逐日完整检测计数

实施前把2.12拆为声明母集计数、物理原实验绑定和同片段相对延迟三项，52→54，范围不变。按[预注册口径](../m4-baseline-rules.md#逐日条件覆盖与误报计数212a实施前登记)固定B0两个控制和B1—B6共八组件，逐日/四段/段外分别保留完整分母、未知、输入排除和结果排除。全部声明来源日包含空日；跨Train/Tune/Calibration/Test只汇总计数，不输出混合绩效比率。声明ID/日期不冒充物理原实验来源证明，后者继续2.12b。

完整合格阳性分母不因缺模型特征/预测而缩小；未预测阳性独立记录，已有触发占比标记incomplete_predictions下界，不称已知漏报。另输出实际可预测子集覆盖，并保留Detector不同子集不可当作增益比较的限制。可手算Tune场景14行中，6合格阳性有4触发、1明确不触发、1无法预测，得到4/6=0.666666666667下界及4/5=0.8子集覆盖；1合格负例触发计误报，1未知事件触发及1隔离阳性触发分别保留。已知0、无阳性分母、模型不可用、unsupported和无预注册事件均分开，后四类不填0。

完整声明限65536行/252日、固定128样本批，逐样本七模型合计1MiB、批128MiB。所有行/模型/原标签/隔离/策略/选择根与顺序先验证，再统一推进计数和有序输入根；最后一行不符和超预算均不留下部分结果。129全未知跨批、零样本/空来源日、七模型联合超限、换模型/标签/轨道/目标等都保持完整分母或正确拒绝，重复结果一致。

首轮13新测试41.59秒通过；增加联合字节预算和合法不同模型混用反例后，最终14新增/374比较单元104.50秒、6精确算术、fmt和锁文件all-target Clippy47.11秒（墙钟47.411秒）通过，无失败检查。OpenSpec strict及本地引用通过。本项纯领域，无新SQL/迁移或新PG，未读外部来源或部署，也未声称阶段完整检查。

证据`.local/m4-comparison/detection-counts-20261126/`保存日志、差异、源码和acceptance-proof.json。573源码文件，相对上一验收5既有文件只增加只读getter/原因排序及模块注册，3新增，其余565不变；旧拟合/触发行为和序列化字段保持。当前31/54，接续2.12b原完整实验绑定及真实PG验收；生产M2/schema22保持。


## 2026-11-27：2.12b原实验检测绑定

原完整ResearchView、特征元数据/来源库存和实际封存样本页共同绑定。每页核验原ordinal、样本/片段/快照、完整标签、隔离与依赖，从原特征和固定模型重新预测七基准，保存八检测组件；原来源日作为逐日分母，零样本仍完整保留。触发页记录原页/特征行根与上一页根，汇总记录完整页序列；缺末页不能完成，失败不推进进度或计数，不在内存保留全量预测正文。

B0沿原能力/种子/目标及完整输入核验；B1—B6复核训练变换、原不可变统计批的完整输入根和模型统计/Tune选择根，不重新拟合或计算平方矩阵。即使没有Train且参数相同，未来/其他输入变化仍由全量统计审计拒绝。数量相同、局部重算hash或手写分数不能作为来源证明。特征/每模型证明按128MiB冻结预算、全部证明按原2GiB来源预算、触发页128MiB和联合单样本1MiB限额，原776单位不变；这是领域产物同源复核，持久模型和实际特征正文继续第3组。

共用原特征元数据校验函数，原cohort校验语义/错误不变；领域计数构造器持有有界声明并借用触发页，避免自引用生命周期或复制一整批预测。原5项cohort专用PG改前148.91秒通过；改后14检测领域39.63秒、374比较单元136.87秒及6精确算术通过，fmt/锁文件all-target Clippy通过（输出1分36秒，墙钟96.737秒，含构建锁等待）。4新增PG初轮42.82秒通过。

过程失败保留：直接执行无执行位的test-db.sh返回126，改为项目既定bash调用；初次B0误接缩放输入类型E0308，改为原专用ComparisonB0Input；首次fmt因模块插到文件级//!之前报E0753，恢复注释顺序。扩大15PG漏设此前使用的RUST_TEST_THREADS=2，两个场景在SQLx测试pool建立前PoolTimedOut；SQLx依赖源码证实master20名额和每子池5，恢复既定并发，未修改业务/数据库时限或断言。原日志与pool-diagnosis.txt保留。

最终15相关PG324.23秒及1零样本PG4.54秒均通过，共16不同场景，包含4新增/3扩展；完整跨128行实际封存页、两轨道、段外/业务范围外和零样本重复一致。默认并发失败轮13过/2初始化失败共368.56秒保留，恢复既定2并发后上述全部通过。真实测试为专用PG封存synthetic实验，数值特征明确synthetic；测试保留旧产物/原登记，未升级真实训练或来源能力。无新SQL/迁移/外部来源读取/部署，未执行阶段全量统一检查。

576源码文件：9既有文件变化为必要共用校验/借用所有权/内部审计可见性及测试接线，3新增，其余564保持。证据目录`.local/m4-comparison/detection-binding-20261126/`含全部失败/最终检查、差异、源码和验收索引。当前32/54，接续2.12c相对延迟，生产M2/schema22保持。

OpenSpec strict及本地引用检查通过；实际持久执行仍须按固定工作单元装配与恢复，当前同步领域产物核验不代替worker计划。


## 2026-11-27：2.12c同片段分段相对检测延迟

按[实施前口径](../m4-baseline-rules.md#同片段相对检测延迟212c实施前登记)消费完整不可变检测页，逐原episode_id保留完整并集候选与范围外行；参照为原片段最早范围内候选，每个实际存在的原分段独立保存八组件及完整原计数。训练触发不移入测试段，原事件标签不参与选取首次触发，合并/拆分关系不改写片段身份。应用核对完整有序页根和前驱，领域核对原触发行有序根；混页、缺页、重复或乱序拒绝，失败批不推进已接纳前缀。

延迟使用精确整数微秒字符串，已知0与缺失分开；同刻以原样本/快照身份稳定选取。首次已知触发前存在更早未知预测时明确标记观测上界，同刻未知只保留分母；无触发且有未知仍是unknown，全部明确未触发才为not_triggered。unsupported、模型不可用、无范围内行分别保留。当前原标签没有事件起点，event_lead_lag为空并保留no_event_onset_evidence，不能用结果窗口末时刻或新闻发布时间补齐；research_eligible保持false。

固定128行批、65536样本及原字节预算不变。只复制本批涉及的片段以保证失败原子性，不复制全量聚合表；累计保留内容和最终编码各自核对128MiB上限。复用原计数算法与审计根表达式，原计数字段/序列化和拟合、选择、触发算法保持。

9新增测试覆盖精确0/1微秒、跨周末259200123456微秒、超i64差值、负差拒绝、实际时序/同刻身份、早期未知、各不可用状态、Train/Test隔离、完整46行/45范围内分母、纯范围外片段、129未知跨批、零样本、缺页/重复/预算失败原子性。首9项37.82秒通过，补充同一混合场景断言后的最终383比较单元125.84秒及6精确算术通过。

专用PostgreSQL沿既定RUST_TEST_THREADS=2执行，4原绑定场景72.88秒、范围外17.96秒、实际跨128行完整页305.48秒、零样本4.44秒，共7不同场景全部通过；两轨道、其他账本混页、部分原实验和原产物保持同时验证。夹具数值明确synthetic，不据此声明真实拟合或来源能力。fmt及锁文件all-target Clippy通过（输出2分09秒，墙钟130.049秒含构建锁等待）；OpenSpec strict及本地引用检查通过。本项无失败检查、无SQL/迁移/外部源重读或部署，未运行阶段全量统一检查。

579源码文件归档SHA256为`6967680742ce379a0de95aa24ddca7bfc5cc8970daefd73b790860412b42feb7`；7既有文件为必要共用校验/内部可见性及测试接线，3新增，其余569原文件不变。差异已审阅，最终文件hash与通过检查时一致；证据目录`.local/m4-comparison/delay-20261127/`保存日志、差异、源码和acceptance-proof.json。当前33/54，接续3.1原实际行情特征正文读取；生产M2/schema22保持。


## 2026-11-27：3.1a完整原实验与B1实际行情窗口

3.1实施前按原成员窗口与全市场横截面的不同分母拆为a/b，总数54→55，范围不变。B1遵循[实际读取规则](../m4-baseline-rules.md#b1实际封存行情读取31a实施前登记)：原完整视图/结果和已核验登记只读取一次，逐批核对全部实际发布样本的原冻结位置/正文根，再读取当前候选原日历中截至触发日最多21个交易日与原实验选定来源日的交集。以后日报、未选定日期及后来日报的previous_trading_day不补早期窗口。

读取原当日全部候选的完整成员并集，包括范围外、未知标签与缺行情；实际值来自原封存SecurityFeature的current价格、原正/缺失因子和accepted行current_amount，全部保留字符串精度。原四字段公式直接复用，不拿原M1中位数/成交异常分数充当B1均值比率。缺物理行拒绝，原库存确实无成员或无当日价格则保留缺失；未知不缩小分母。窗口材料是不能从外部JSON构造的只读对象，引用绑定原market根、逐证券正文hash、原报告未核验锚点和实际接收时间；完整跨族冻结仍3.4。

复用原report/market_material/receipt读取器，完整逐证券库存均核验，非候选成员被局部重算正文hash仍失败。行情和全部发布批在同一只读REPEATABLE READ事务中验证，无嵌套池连接获取；原注册/视图读取在此前顺序完成并绑定不可变根。累计2GiB来源、128MiB保留与临时发布批空间、每条新增引用和最终编码均检查预算；原SQL5秒/锁3秒及整体120秒保持。没有新表/迁移/外部原始源读取。

原请求2项PG改前22.92秒通过。新4项PG最终65.04秒通过，证明单连接只读、完整原成员及实际值/因子/元额逐字段对照、未来日报不能补回看、缺当前行情、完整非成员篡改/删行、回执损坏、原实验不完整和发布样本局部重算hash拒绝，重复及原登记/旧产物保持。扩展原零样本PG9.41秒通过，仍核对原空报告而不制造样本或数值。

扩展原22日真实PostgreSQL夹具325.77秒通过：正常执行M1—M3和完整实验登记，最后一日准确读取第2—22日的21个交易日。恒定价格/因子/成交额的原业务候选四字段为0、0、0、1，覆盖分母1/1，完整重复一致；保留原状态前驱等旧断言。这里行情和全开日历明确synthetic，不冒充真实交易所21日观察或预测有效性。运行中读到日报22份、历史回放21/22的活跃进度，仅作等待证据，没有重启或放宽超时。

原请求改后2PG22.10秒、原分页4PG41.09秒通过，共12不同PG；383比较单元130.78秒、6精确算术及fmt、锁文件all-target Clippy通过（2分25秒含构建锁等待）。OpenSpec strict及本地引用检查通过。未执行当前阶段完整统一检查，不沿用旧760项检查结论。

失败证据：首check因Option<&Option<String>>误用flatten报E0599，改为正确借用可选值；首4PG两过两失败44.83秒，两个新测试误把现有source-shaped夹具证券当成TEST命名空间，按原state_fixture中000001.SZ/000004.SZ修正测试；后一次预算补验引用应用私有size导致E0603，改为已有基础设施retain和局部临时余额，相关PG/unit/Clippy编译失败日志均保留。原业务规则、时间/数值校验和断言强度未改变。

582源码归档SHA256为`5b25a354385e5e40a12acc29f7ad0df8586f697afd7e66c7f692c7bf46c4f610`；6既有文件只涉及模块注册、原视图返回已读登记供复用及旧测试接线，3新增，其他573原文件hash不变。最终差异已审阅、源码与通过检查时一致；证据`.local/m4-comparison/price-sources-20261127/`。当前34/55，接续3.1b完整市场横截面；生产M2/schema22保持。


## 2026-11-27：3.1b完整当日市场名单与B2接入

按[实际市场读取规则](../m4-baseline-rules.md#b2实际封存市场读取31b实施前登记)复用完整原实验和触发前选定窗口，只读取最近20日报横截面，前21个选定日用于相邻收益资格。物理输入单元逐页核验主键、接受/拒绝证据和原页根，再核验全部M1特征正文与封存根；当日拒绝记录仍占名单分母，多日证券全集中的missing_current不占当日分母。原coverage、原错误和价格引用逐项对照，不以有效收益人数重归一。原研究报告类型、序列化、数据库迁移及产物保持。

新闻输入页校验提取为共用读取器，行情读取增加消费逐页正文的入口，原消费者仍保留同样的选定完整正文。B2只保存当前日紧凑投影、全特征清单与来源引用，保留原2GiB累计来源、128MiB保留预算及单连接只读快照。before/after分别6新闻PG44.21/40.99秒、4价格PG44.39/45.95秒通过；新增4短PG最终47.00秒，扩展原发布1PG22.68秒、原空样本1PG5.76秒通过。385比较单元131.63秒（含2新增投影/预算）、6精确算术及1来源累计预算回归、fmt/锁文件all-target Clippy通过。

21日、160证券完整窗口首轮在521.45秒确认夹具断言错误：最后7日单元共1119行，拒绝的000002.SZ位于ordinal961，而非第二页。改为分别断言该拒绝行的真实位置和后续当日记录跨1024页界，保留159当日行/157有效收益、完整原根及原阈值。另一正在运行的非零夹具包含相同错误断言，确认进程身份后终止其测试子进程，由原脚本清理专库，未因观察超时重启。修正后的非零末日+10%完整窗口458.76秒通过，5/20日动量0.1及20日总体方差0.000475与独立手算一致；中间短窗口保持缺失、最后20横截面绑定21个选定日、完整重复和旧产物保持均通过。合计16个不同PG场景通过；最终测试修正后all-target Clippy11.03秒及fmt通过，385比较单元所覆盖生产代码未再改变。3.1b已勾选，当前35/55，下一3.2a。

证据目录`.local/m4-comparison/market-sources-20261127/`保存通过日志、首轮失败、明确终止记录、实时检查点和差异。全部新增PG数据与全开日历均为synthetic，不冒充真实外源21日验收；真实完整跨族读取仍按3.4验收，生产M2/schema22保持。

最终冻结586源码文件SHA256为`f176b9fb03a819fb5420393e289928f3c8a741a0113fc00f18158bfd83d88579`；7既有文件仅共用读取提取/接线和相关回归补充，4新增，575既有文件hash不变。相对预冻结源码只有新测试的分页断言更正，全部生产源码与已通过检查时一致。OpenSpec严格校验与本地引用完成，未执行阶段全量统一检查，不沿用760项旧检查数；证据见本项acceptance-proof.json及source-review.json。


## 2026-11-27：3.2a完整原新闻正文与B4接入

遵循[实际新闻读取规则](../m4-baseline-rules.md#b4实际封存新闻读取32a实施前登记)，先核验完整原实验和全部发布批，再只读取当前选定日报最多7自然日的原扫描。保留全部原候选EpisodeObservation、全部稿件证据、完整去重组成员、原候选事实及M2投影；九字段复用既有领域规则。范围外、标签未知、无映射及拒绝行不从原分母删除；完整空扫描、无相关事件、全部拒绝与正文损坏分别处理。

在原分页读取器增加可选完整正文保留，并抽取同一个ResearchNewsEvidence构造函数；原摘要、哈希表达式、校验和旧消费者保持。重新计算的完整News证据必须等于原实验能力清单的封存hash，因此不只校验候选根，也发现不影响锚点/候选根的非锚点标题摘录变化。新对象仅可由已核验来源构造，引用保留原公开/实际采集边界；单连接只读REPEATABLE READ、SQL5秒/锁3秒/整体120秒及2GiB累计、128MiB保留、1MiB样本预算保持。没有新迁移或外部原始源重读。

共用读取前后同6新闻PG44.77/48.93秒、7成员事实PG63.13/67.16秒通过。新增4PG最终43.51秒通过，包含1055篇完整扫描/1051篇转载跨128与1024页界、九字段手算、完整原观察与缺失分母、单连接只读、原外部表消失后的重复、非锚点元数据变化拒绝、局部重算正文hash/缺行/缺映射拒绝和旧产物保持。原标题与正文均有事实的原夹具保持合并方向unknown；明确断言正文positive、标题缺完整正文资格，未为测试更改方向规则。扩展原发布/部分原实验PG19.19秒与原零样本PG4.95秒通过，合计19个不同PG。385比较单元118.26秒、6精确算术、1来源累计预算、fmt/锁文件all-target Clippy26.63秒（含构建锁等待）及OpenSpec严格校验通过。

失败证据全部保留：首编译E0599为测试写错BusinessTarget枚举名；第二轮2过2失败46.70秒，为测试误将标题/正文合并方向预期为positive及故意删除原观察被实际外键拦截；第三轮2过2失败57.11秒，为删除新闻关系/观察仍被依赖外键拦截。损坏注入按原测试约定仅在各自一次性数据库的指定表关闭存储触发器，故意保留悬挂引用以验证读取器自身拒绝，生产约束和读取校验均未放宽；最后4场景全部通过。

589源码文件归档SHA256为`7681004e61f9e1e1242039778a946a0e7aead417d5dbb3a1ce986a0626fb9ea3`；8既有文件仅涉及必要共用读取提取/接线及原测试补充，3新增，578旧文件hash不变。差异已审阅，证据目录`.local/m4-comparison/news-sources-20261127/`含通过及失败日志、源码、差异与acceptance-proof.json。PG输入为明确synthetic，真实三日跨族全量接入仍3.4验收，未运行阶段全量统一检查或宣称预测增益；生产仍M2/schema22。当前36/55，下一3.2b群体实际正文。


## 2026-11-27：3.2b完整原群体正文与成员残差

按[B5实际读取规则](../m4-baseline-rules.md#b5实际封存群体读取32b实施前登记)读取完整原实验、全部实际发布样本及当前选定日报。现有ResearchGroupEvidence已经保存完整群体正文，直接复用原完整行情/群体/物理成员/M2投影读取器，不改其SQL、序列化或计算。原行情和AbnormalGroups证据hash均绑定原实验能力清单，窗口保留全部原候选观察、群体统计状态、规则和实际采集边界。

完整根核验后，在同一只读REPEATABLE READ快照按所有群体成员并集分页复读SecurityFeature残差，逐行核对原完整库存hash。只保留群体成员正文，不为本项保留全部市场残差；复读仍计入共享2GiB来源预算，128MiB保留、1MiB样本和原SQL5秒/锁3秒/整体120秒不变。原成员残差缺失与物理正文损坏分别为Missing和拒绝，不用后来日报补原日，不升级独立成员或统计显著性。

新6项专用PG55.06秒通过。跨页158成员、两个重叠匹配群体共161成员引用，计数2/成员覆盖1/平均密度0.339662447258/最弱相关均值0.7/群体等权残差强度3.018987341772/原通过比例0.5/未检验比例0/有匹配1，八字段与手算一致；完整并集不重复计成员，原通过和完整未通过各1。另验证缺一残差不缩小成员分母、未执行统计单独标记、完整空群体与图不可用分开、局部重算群体/成员hash及物理成员删行拒绝、原观察/能力hash绑定、单连接只读、外部原表删除后完整重复和旧产物保持。

测试夹具仅增加封存前可选构造回调，旧7群体场景使用同样无操作回调，改前41.12秒/改后42.00秒均通过；新夹具完整图/残差明确synthetic预设证据，不声称重新拟合原残差或校准原零假设。原发布/部分实验及局部重算样本拒绝20.36秒、原零样本4.75秒通过，合计15个不同PG。18群体单元0.05秒、9个B5拟合回归12.29秒及2预算单元通过；fmt与锁文件all-target Clippy通过（1分07秒含构建锁等待），OpenSpec严格校验通过。本项没有失败测试，未重复未受影响的全385比较单元或阶段全量检查，不沿用旧检查数。

592源码文件归档SHA256为`82c115102fb30aae1a3fba54a39198d4e1ee9894ff1322f5cb86f07a1433ee3f`；6既有文件仅模块/测试接线、夹具可选回调及原断言补充，3新增，583旧文件hash不变。差异已审阅；证据目录`.local/m4-comparison/group-sources-20261127/`保存日志、源码、差异与acceptance-proof.json。实际真实三日完整跨族核验仍3.4，持久比较和入口另验收。当前37/55，下一3.3a动态关联正文；生产M2/schema22未变。

## 2026-11-27：3.3a完整原动态关联正文与九字段接入

按[B6关联读取规则](../m4-baseline-rules.md#b6实际封存关联读取33a实施前登记)，完整原实验、全部发布批与原候选观察保持。在同一只读快照复用原行情/群体/新闻/关联读取器，重投影三类关联并验证实际M0业务事实、数据集成员及历史选择；四类证据hash均绑定原登记。原ResearchLinkEvidence已含完整链接，新增窗口保留原ThemeRun、旧构建业务hash和全部观察；引用分别绑定原M2根与既定material_hash。原观察函数仅增加模块可见性，原SQL、校验、序列化和数值规则不变。复读、重复正文及元数据共享2GiB来源/128MiB保留预算，原单连接、SQL5秒/锁3秒/整体120秒和1MiB样本限制保持。

原8关联PG改前49.07秒通过；最终7新增、8原关联、1原业务谱系、1完整发布与1零样本共18不同PG，123.86秒全部通过。验证跨128页的158交易关联对、原新闻多行去重为1对及事实/陈述支持比例、实际业务事实及数据库采集时间、原业务候选在范围外仍保留、业务有效期结束后的完整零、交易空/不可用/未检验区分、后来业务修订不能替换原选择、局部重算正文hash/时间列不一致/缺物理观察或链接拒绝、完整原批损坏拒绝、单连接只读及外部原表删除后重复与旧产物保持。19定向单元（17关联领域、2累计预算）0.22秒通过，fmt和锁文件all-target Clippy最终14.94秒（含构建锁等待）通过。

失败与诊断留存在同一证据目录：首次编译E0369为新构造校验误用未实现PartialEq的旧ThemeLinkRow，改用原标准正文hash比较，未改领域类型；首6PG中5过1失败46.30秒，测试误将原统计状态作为顶层提示文本断言，已直接核验原null_status。扩展批次中订单新闻预期误写为支持比例0，独立复现显示原两条reported事实共同支持1对，改为支持1/未知0并保留全文去重及极性断言，不将陈述支持解释为价格方向。

该扩展批次还在原发布组合测试中栈溢出中断，不能视为18项完成。GDB实测轮询链地址跨度2092848字节，最大测试帧608592字节；崩溃仍在registered夹具创建M3历史/结果任务，栈中没有新comparison_link_day。只将该测试的嵌套夹具作为独立且等待完成的Tokio任务执行，继续使用默认线程栈和全部断言，生产worker及读取器未因此修改。上述最终18项包含原失败场景，全部通过；诊断GDB退出0仅表示诊断程序结束，不计作业务通过。

595源码文件归档SHA256为`861aa342d23a7f99006f2caa98d72edab715876e9c61fc500459e752dd643982`；8既有文件为模块/测试接线、观察读取可见性和夹具可选回调，3新增，584旧文件hash不变。最终差异已审阅；证据目录`.local/m4-comparison/link-sources-20261127/`包含失败与通过日志、栈证据、源码、差异和acceptance-proof.json。以上PG均为专用数据库中的synthetic来源，真实三日跨族完整读取仍3.4；未运行阶段全量检查，未声称真实拟合/预测增益或部署。当前38/55，下一3.3b成员实际正文，生产仍M2/schema22。


## 2026-11-27：3.3b完整原成员、实际确认链与可选字段

按[B6成员读取规则](../m4-baseline-rules.md#b6实际封存成员读取33b实施前登记)，复用完整原成员/物理前驱、实际冻结与评估行情、新闻/业务事实读取器，复算原ResearchMemberEvidence并对照原实验hash。比较证明再次使用原领域验证和独立确认算法，每条结果须等于原证明；按原构建身份核验，保留原统计结果。旧manifest函数仅扩大模块可见性，运行时ComparisonMemberProof只新增Serialize，仍不可反序列化或由调用者伪造。

原完整候选及全部发布批保持，成员字段是否存在由原全范围能力矩阵一次确定。只有原显式选择且origin精确相同的成员运行进入候选特征，原完整验证池含未知和prior_only成员，不取与当前观察的交集；缺选择、完整空池、部分未知、自举和完整失败分别保留。引用绑定原成员根和完整运行时证明正文根，另外核验冻结/评估/发现报告全部输入单位的实际receipt，再取原事实与实际前驱的最晚时间；不将原market-only时间摘要改写成新摘要。来源2GiB、保留128MiB、逐样本1MiB及SQL5秒/锁3秒/总120秒预算与只读REPEATABLE READ、单连接约束保持。

原9个成员/响应PG改前57.43秒通过；新9PG首轮74.76秒通过。最终共21不同PG（9新、7原成员证据、2原响应、1实际业务、1完整发布、1零样本）146.22秒通过，验证158成员跨页全分母、实际Core的Observed=1、2成员中1已知/1未知不补零、完整空池/无选择分开、缺行情不制造响应、实际Core前驱与自举前驱独立能力区别、全报告时间晚于原行情摘要、旧构建/原统计保持、局部重算hash/缺前驱关系/receipt篡改及原发布损坏拒绝、实际M0业务根核验、单连接只读和原始表删除后重复。31定向单元0.65秒通过，含18成员特征、6原计算、5确认链及2预算；完整零失败Observed=0与取消未知由原领域场景验证，不冒充真实市场样本。

首次check因能力矩阵层级和PreviousMembership无Serialize而失败，已改为取原matrix及核算实际持有的前驱成员/身份，未修改旧类型。首次PG编译因测试用动态SQL触发sqlx静态安全约束而拒绝，改为两条固定字面SQL，未绕过安全规则；运行前失败日志保留。新9PG曾有未使用绑定警告，最终已修正；最终fmt、锁文件all-target Clippy43.93秒与OpenSpec严格校验通过。未运行阶段全量检查，也不沿用旧检查数量。

598源码文件归档SHA256为`d0c0ccae847a22487d5704ccd4fe75fe76869e67835a4e76af2c073bc7f1e7bd`；10既有文件为必要模块/测试接线、manifest可见性和证明序列化，3新增，585旧文件hash保持。最终差异已审阅，证据目录`.local/m4-comparison/member-sources-20261127/`保存成功及失败日志、源码、差异和acceptance-proof.json。PG来源明确synthetic，真实三日跨族完整读取仍3.4；没有迁移、生产部署或外部源写入。当前39/55，下一3.3c状态实际正文，生产仍M2/schema22。


## 2026-11-27：3.3c1状态完整实际来源、成员依赖与原证据

3.3c按[状态读取规则](../m4-baseline-rules.md#b6实际封存状态读取33c1c2实施前登记)拆为完整来源核验c1与比较证明/十四字段接线c2，范围不变，总数55→56。c1保留原完整候选快照，复核原HistoryView及所有原发布批，在一个只读快照读取完整状态窗口、实际跨窗口前驱、窗口行情、原片段及状态自己选定的历史成员。成员的完整物理祖先、冻结/评估行情、新闻/业务事实与独立确认结果都保留，不能由当天可选成员清单替代。

原状态成员读取器仅增加可选完整材料保留，旧入口仍丢弃正文并返回原摘要；状态清单增加共享保留预算入口，旧入口仍传原128MiB。SQL、原计算/资格算法、旧序列化和原根均保持。原状态receipt集合沿窗口/片段报告顺序核验，使用原derive_state_evidence重算并精确匹配原实验States证据hash；成员报告的全输入receipt独立保留，不改旧market-only摘要或旧状态receipt集合。来源2GiB、保留128MiB、SQL5秒/锁3秒/整体120秒、单连接和REPEATABLE READ保持；CPU核验沿既有spawn_blocking模式运行，取消标记在等待结束/超时丢弃时设置并由计算协作检查。

原8个状态成员/证据PG改前64.29秒通过；最终6新增、8原路径、1完整发布、1零样本和1跨窗口共17不同PG，459.75秒全部通过。新增场景覆盖原两日窗口及较晚窗口早帧不替换原日、完整候选/根、原始表删除后单连接只读重复、当天无成员选择但历史独立成员仍有效、独立连续指标与标签资格分开、完整4成员独立池/原Supported标签与4成员bootstrap未知分开、物理早帧/缺行/成员局部重算hash/receipt损坏拒绝。正常生成的22日合成来源中，末日1帧窗口保留原21帧前驱、22份行情与全部报告receipt，完整重复一致；它是实际SQL和正常生成路径验证，不是22个真实市场交易日。

28定向单元5.29秒通过（21原比较状态、5原计算、2预算），fmt及锁文件all-target Clippy44.54秒、OpenSpec严格校验通过。首次PG编译缺ResearchQueryRepository导入，随后取消回调按值移动后再次使用导致E0382（PG/单元各有日志）；已补导入并按引用传递同一取消回调。最终所有运行场景通过，没有放宽断言、线程栈、时间或容量上限。原计算取消/预算场景保留，本项不宣称新比较证明或十四字段物理接线已完成。

601源码文件归档SHA256为`ea84ebc01fc2ccd9d0ebb13700472cc09aa593c837017203a118a8bf26f4de73`；7既有文件为必要模块/测试接线与两个原读取入口，3新增，591旧文件hash保持，最终差异已审阅。证据目录`.local/m4-comparison/state-sources-20261127/`保留失败/通过日志、源码和差异。未运行阶段全量检查；真实三日跨族读取仍3.4，生产M2/schema22、原副本及外部来源没有写入。当前40/56，继续3.3c2。


## 2026-11-27：3.3c2实际状态证明与固定十四字段

在3.3c1完整材料上复用原成员核验，按实际成员前驱、状态前驱顺序构造不可反序列化的比较证明，分别核对原独立确认结果与原状态资格结果。保留原窗口、冻结池、失败/未知和旧构建/规则；每份状态证明只复制精确窗口、发现锚点路径及原选定成员，复制前核算同一临时预算。引用采集时钟包含对应成员全报告/事实及物理祖先和状态前驱，不使用全日无关较晚来源的时钟。

原完整能力矩阵固定十四列，当前可选成员族缺失不省略状态自己的历史确认链。仅原显式选择的同片段末帧进入候选；连续指标有资格不代表状态标签有资格，当前确认不回填冻结池，bootstrap和过期确认不升级，真实零与未知分别保留。新增只读比较日材料使用comparison-original-state-day-v2，原M3/M4根及旧成员材料序列化保持；没有新增SQL、迁移或外部写入。完整数据、证明及引用仍受原128MiB保留/1MiB样本预算，来源/时间/取消上限不变。

成员单运行核验抽取前后同11个PG分别83.22/85.70秒通过；新接线首6个状态PG62.60秒通过。正式定向批共30场景：29通过、1新增窗口对照夹具失败，耗时592.55秒；失败单独复现23.88秒后定位为任取的完整状态可能属于已不在当前候选中的片段，而新断言要求它具有候选字段。仅将该测试选取限制为两个原日实际都有的同片段，原末帧和后来窗口早帧不同、各自产物一致的断言全部保留；修复后该项27.18秒通过。业务源码和构建输入未变化，其他29个场景证据仍有效，因此记录为30不同PG分批通过，不将失败批次退出101记为全通过。

上述30项含8状态比较（6项扩展及2新增）、9成员比较、2原成员响应、3原状态证据、5原状态成员、1原发布损坏、1零样本、1正常22日/21帧跨窗口。验证了完整四成员Supported/Emerging的1与其余九列0、连续指标与标签资格分开、四成员完整负残差的breadth=0、确认在窗口内过期后未知、当前Core不回填空池、完整自举分母、成员实际祖先与全报告采集时钟、只读重复和损坏拒绝。长场景从正常合成来源生成22日状态，保留原21帧前驱与当前1帧、22份行情，字段与重复结果一致；不冒充22个真实市场交易日。

59定向单元5.52秒通过：21原状态比较、18成员比较、5原状态计算、6原成员计算、5独立确认、2原预算与2新复制预算。新预算测试验证超限/缺来源时未复制部分正文及跨次剩余额度。首次Clippy因测试模块位置失败，调整到文件末尾后锁文件all-target Clippy48.03秒通过；测试取样修复后的最终Clippy13.78秒及fmt通过。OpenSpec严格校验及本地引用通过。未运行阶段统一全量检查，也不沿用旧760项检查声明。

最终602源码文件归档SHA256为`56ad123d80ca80a849ce14a2389dbeb04cd7687b14c0201dc975995ee82b5eb2`；5既有文件修改、1新增、596旧文件保持。最终差异及共享核验的顺序/错误/序列化边界已审阅。证据目录`.local/m4-comparison/state-features-20261127/`保存抽取前后、首次失败与复现、修复结果、源码前后归档和acceptance-proof.json。当前41/56，下一3.4a完整跨族冻结及共同样本；真实三日1644候选跨族完整读取重复仍待该项，生产保持M2/schema22。


## 2026-11-27：3.4a1单日完整实际特征装配

新增应用只读端口`ComparisonFeatureRepository`和不可由外部反序列化构造的`ComparisonFeatureDay`。同一原日的价格、完整市场、新闻、群体、动态关联、成员及状态七类正文在同一个只读REPEATABLE READ事务内读取，逐族核对原完整上下文/候选日根、完整有序候选及来源时钟。固定51/52列使用既有数值函数与原成员/状态证明，七份原材料hash和完整引用随数值封存；历史概念四列Missing、可选成员列和原未知/不足分母保持。任何来源损坏、跨日/候选变化或预算失败均不返回部分Day。原登记/发布根只验证一次，旧七个公开单族读取入口及序列化保持。

共享来源2GiB计数传入各读取体；原登记/计划、累计字段/引用、当前材料与投影临时输入按规范化编码共享128MiB预算，原1MiB样本结果空间在剩余预算内预留。该计量不承诺进程RSS。逐族提取数值后释放原正文；大型材料以Box持有，保持默认测试栈。每SQL5秒/锁3秒、单日120秒及状态计算协作取消保持；当前端口只处理单日，跨日累计与完整账本由3.4a2验收。

验证证据在`.local/m4-comparison/feature-day-20261127/`：原9不同专用PG在抽取前8+1（91.65/18.69秒）与抽取后9（96.86秒）通过；新增装配8场景含6新增与2原零/损坏场景扩展，堆上持有材料前后115.29/108.98秒通过。合计15不同PG，不重复计入两轮运行。完整51/52列逐数值/覆盖/来源与七个原入口比对；158成员跨页、完整零样本、原完整发布损坏、实际独立四成员状态标签、原日重复、原始表删除后重复和旧产物hash保持通过。并发测试通过实际SQL锁等待同步，在第一族建立快照后提交后段关联的物理修改：同一读取仍得到旧完整hash，新读取拒绝损坏，证明七族共用快照，而非仅分别通过单族查询。

3项新增应用边界测试覆盖原上下文/候选/成员/范围绑定、族顺序/未完成拒绝及累计/临时材料共同预算；连同原成员/状态回归共46定向单元7.09秒通过。fmt、锁文件all-target Clippy最终93秒（含构建锁等待）、OpenSpec strict及264本地引用检查通过。未运行本树全量统一测试，不沿用原760项或M3冻结527项宣称当前全量通过；CI仍未配置。

失败保留：`assembly-pg.log`为新增测试对切片hash调用缺引用的E0277，`unit.log`为测试使用不存在的规则方法E0599；`assembly-pg-2.log`为4通过/2失败70.92秒，均因旧来源能力夹具的群体边数/密度不一致而被原数值规则拒绝，随后新增专库对照证明原入口也拒绝，并将正常场景改为已有数值夹具。未修改群体业务校验。初始Clippy发现大型枚举和多余引用，分别改为堆上持有与正确借用；所有失败及最终复核日志保留。

最终606源码文件中13旧文件修改、4新文件、589文件不变；其中旧变更为七族读取体抽取、模块接入和必要测试接线，迁移/旧领域算法/依赖保持。归档`source-final.tar.gz`的SHA-256为`f3ae40cafe18e62250ba9f814a431d4ddf609880e34032d61341d521e6dc88d1`，完整清单、差异与验收映射见同目录。当前42/58；生产M2/schema22、原M3与真实实验副本未修改。下一3.4a2完整区间特征账本/共同样本，3.4a3再做真实三日1644全量；尚未声称持久比较执行或真实拟合增益。

## 2026-11-27：3.4a2完整区间账本进行中，容量验收未通过

当前仍42/58。新增同一只读REPEATABLE READ事务内的完整区间入口：逐原日读取七类实际材料，保留全部日根，按原sample_id暂存数值，再沿原128样本物理发布页恢复全局顺序。原全局顺序可能交错日期，不能按日期拼接；两个页读取过程分别复用特征账本与共同/独立轨道选择账本，来源2GiB及封存128MiB继续共享，零样本日和完整排除母集保留。SQL正文读取前新增共存容量预检；现阶段未接入任务登记、worker或对外命令，不宣称完整比较可用。

首轮`range-pg.log`为7通过、1失败（490.11秒）：132候选的原分页夹具在完整区间装配触发超时。保留完成原实验后的合成数据库备份，SHA-256为`c2be575c431e81b385e1a7303d0491b72f848439dd2930191cfe651506247538`，恢复到本任务专用诊断容器，以只读连接独立测量同一份完整132候选。该数据是synthetic，不是实际市场1644候选。为取得已完成夹具而主动中止的`profile-pg.log`不算验收；gdb附加被主机ptrace权限拒绝，未更改主机安全设置。

诊断前完整读取约174.80秒才返回work_timeout；新闻投影80.80秒、关联投影64.30秒。已将反复完整编码的容量计量改为逐单元精确累计，每族结束独立完整编码核对，并在同步投影循环与区间阶段边界检查原截止时间。相同备份的首轮优化测量中，价格投影2161→263毫秒、市场4130→80毫秒、新闻80797→59839毫秒、关联64303→40915毫秒；完整流程仍在120.98秒返回超时，故不能勾选3.4a2。另以原请求支持的2秒预算验证，2.203秒返回work_timeout，93张专用库表完整行计数/摘要前后保持，没有返回部分范围产物。

当前源码的33定向单元和1项SQL正文预检PG合计34项通过（2.59秒）；包含新增UTF-8/转义/分隔符精确计量、超限无增长及取消边界验证。11项专用PG回归通过（154.48秒），覆盖原七族字段一致、独立成员/状态、两轨道跨日原序、后来原日损坏、同一快照、原拒绝行为、零范围、完整排除和原发布正文损坏。这些检查不包含尚未修复的132候选容量场景，不据此声明该场景通过。最终fmt、锁文件all-target Clippy（67秒含构建锁等待）及OpenSpec严格校验通过；Clippy首次因7处泛型参数多余借用失败，已改正且未放宽规则。本次没有运行阶段统一全量检查，不沿用760项旧计数。

下一步先分别处理同一新闻窗口的重复解释和关联窗口不变部分的重复校验，保持每个候选的成员/来源绑定、非匹配证据拒绝与未知分母。需继续复核共享暂存元数据预算，并在原120秒/300秒与完整母集下通过132候选、重复和受影响回归，之后才能验收3.4a2；真实三日1644全量仍单列3.4a3。没有等待用户补充数据，不提高预算、不缩减候选或用release结果替代当前失败场景。

证据目录：`.local/m4-comparison/feature-range-20261127/`，`progress-proof.json`明确标记in_progress_not_accepted。当前609源码文件相对3.4a1已验收归档为12旧文件修改、3新文件、594文件不变；`source-in-progress.tar.gz`的SHA-256为`0675b0090560354cefb20864256b4d1768967bc58eb704d0b58fc8c0acd10231`，完整清单与差异已保留。生产M2/schema22、原M3与真实实验副本未改动，没有部署或向外部源库写入。

## 2026-11-27：3.4a2完整区间账本与共同样本验收

当前43/58。完整区间入口在同一只读快照读取全部原日七类材料，按原全局128样本发布页移交实际数值，保留原候选、日材料根、未知标签、全部排除以及Common/Detector两轨道。来源2GiB、封存128MiB、单日120秒和范围默认300秒保持，两个原页扫描过程不重置来源额度。选择阶段额外持有的固定模型模式，以及旧/本批摘要共存空间均计入共享预算；原独立账本序列化和选择规则不变。

上节超时通过复用同一原日新闻窗口的不变校验/事实解释解决：准备对象只借用固定上下文、原窗口、来源库存与规则，字段封闭且不支持序列化重建；全部新闻仍经过原校验，无关损坏不能被跳过。每个候选继续独立校验其观察、成员和事件归属。实际复制前计量原输入，原1MiB结果空间与累计准备材料共用剩余预算，每条事实/候选检查截止回调。原单条新闻入口保留完整计算路径，不需要新增服务、缓存数据库或修改算法版本。动态关联进一步优化按后续容量证据决定，本次未扩展该范围。

最终源码73项定向单元通过（4.91秒），包括原新闻事实/窗口、固定模型/选择规则、精确编码、装配预算和取消回归；新增6项新闻复用测试覆盖不同观察、全部字段/审计根、无关坏证据、未知/拒绝/空窗口、严格时点、原观察绑定、共享空间和取消。此前新增2项计量/取消边界也在该集合。专用PG合计24不同测试分批通过：16项来源/跨日/原完整分页场景392.47秒，7项原账本顺序、完整分母及失败不推进回归147.96秒，1项SQL正文读取前容量预检0.64秒。原132候选跨128行分页测试本次完整通过；旧失败未被删除或缩减母集绕过。

同一保留的synthetic数据库备份进行了独立旧构建/新构建对照。原132候选新闻计算55.801秒；最终构建共享准备后7.666秒，保留准备材料188640字节。两份完整新闻材料与所有候选审计/字段共10813221字节逐字节一致，SHA-256为`3871105443b18ff068b69a10dbd2469c4c51a1b022a2d85dce95c163d478667b`。不是仅比较字段摘要，也不是实际市场研究结果。

最终冻结构建的完整区间运行两次分别81.311/81.414秒，均保留132候选、51列、132选择行和七模型。完整结果2935377字节逐字节一致，SHA-256为`a29abdb5f64a238d582b89a85a903e03ce0e8302c8b2445eb10543cc186e6d5d`，范围根`eefe8aa46d7008864c4b297b19dbe4527d47e9ab7335b0dcfb40c598421439b5`。每轮使用只读连接并核对93张表完整行计数/摘要保持；2秒预算在2.003秒返回work_timeout，不返回部分结果，93表保持。完成后仅清理本任务的synthetic诊断容器，原备份、源码和结果文件保留。

首次实现的编译错误（缺少只读context访问器、测试误用时间枚举名称）及39通过/5失败的容量预留测试保留：最初把整个128MiB批上限加结果空间作为预留，超过封存上限，现按实际借用输入编码在复制前检查，没有增加预算或弱化断言。前一轮完整超时、计量优化后仍超时的日志仍是有效历史失败，不能与本次通过混算。

最终fmt、锁文件all-target Clippy（32.95秒）、OpenSpec严格校验、引用与源码差异检查通过；未运行阶段统一全量检查，CI仍未配置。证据为`.local/m4-comparison/news-window-reuse-20261127/acceptance-proof.json`及同目录日志/完整结果。相对3.4a1已验收源码，611文件中17旧文件修改、5新文件、589文件不变；归档SHA-256为`8a082ed3d0ebfe43bcc38911f7cd2b4cd64a3410305f21cdb89429ad2ed44ade`。新旧正文、共享模式计量及最后的只读重复均对应该冻结源码。

下一项3.4a3验证真实三日1644候选；不能把本次synthetic容量验证当作真实全量或研究增益。固定统计/模型/预测计划、持久比较、worker及对外入口仍按后续任务实施。生产M2/schema22、原M3和真实实验副本未改动，没有部署或向外部源库写入。


## 2026-11-27：3.4a3真实全量首次验收与群体容量定位

当前43/59。原3.4a3按群体重复计算补强（a）与真实完整区间验收（b）拆为两项，范围及预算保持；两项均未勾选。源码611文件与3.4a2冻结清单一致，release构建成功，首轮在专用M4验收库以只读连接、原封存上下文运行。原1644候选/13发布批与已导出视图一致。首日670候选的价格/市场/新闻投影分别1.07/0.06/4.04秒，群体投影92.03秒，随后进入关联投影后于121.28秒返回work_timeout；默认单日120秒/范围300秒及容量未调整，没有返回部分范围。11876旧封存产物与10104实验/迁移完整行hash前后保持。

证据在`.local/m4-comparison/real-range-20261127/`。独立验收程序首编译误选Cargo构建依赖的无macros Tokio变体，已保留失败并明确选取产品运行时变体；未使用该错误运行时执行验收，后续编译成功。群体路径逐候选重复计量/复制同一窗口、重新校验全部残差与投影并重算不变正文hash；先保留旧构建的完整670候选输出，再实施同一不可变窗口内复用，完整成员与逐候选原观察校验继续保留。此处性能定位不构成3.4a3验收通过；生产仍M2/schema22。


## 2026-11-27：3.4a3a群体窗口复用验收

当前44/59。同一原日的完整群体/残差/M2投影只校验一次，保留原窗口/投影及完整群体成员正文hash；准备对象借用不可变输入、字段私有、不可反序列化，没有全局缓存。候选仍逐项核验原观察、成员、原事件/群体归属与完整输入容量，匹配、均值、缺失/完整零及原统计标签沿原规则。缓存编码和哈希临时空间都占原共享预算，逐群体/候选检查取消；原公开单条接口保留完整校验路径，原八列和所有审计字段不变。

改前18项原群体测试通过；改后24项（含6新增），最终55项群体/新闻/装配定向单元通过（5.16秒）。15个不同专用PG场景全部通过（383.41秒），包含完整七族对照、同一只读快照、跨日/损坏/成员状态、原群体来源以及完整132候选跨页回归。fmt、锁文件all-target Clippy（77秒含锁等待）、OpenSpec strict和9文档222引用检查通过。编译中Decimal未启用Serialize和测试对已借用输入整体修改的失败日志保留；用精确十进制字符串计量，不增加依赖或浮点转换，测试使用独立固定context。

真实原11月13日全部670候选/386群体成员：旧独立构建计算64.758秒，新冻结构建7.526秒，准备对象11538字节；完整材料、八字段、缺失/统计状态和审计hash共7043387字节逐字节一致，SHA256为`524649f7459465c75a10f031e62f728d88e722b3ce1a8471c5031a155913d6d4`。642缺目标成员、22完整无匹配、6有匹配完整保留，群体仍unvalidated_candidate。11876旧产物及10104实验/迁移行hash保持。

证据目录`.local/m4-comparison/group-window-reuse-20261127/`；最终613源码文件，5修改/2新增/606保持，归档SHA256 `1e6d1e1d01c6a2551c7be47cdc5c27d363f9466790d2d0bcd2ed66f85376cd19`；release构建指纹`79be66001e598a26ff8532e8bd3d6cc7a57c145c42589aa294d8af27a6b19700`。当前继续3.4a3b完整三日1644读取重复，目录`.local/m4-comparison/real-range-after-group-20261127/`；单族通过不代替全范围验收。生产仍M2/schema22，未部署。


## 2026-11-27：群体补强后真实全量第二轮

当前44/60。第二轮冻结构建中首日670候选的群体投影降为8.549秒，关联投影68.456秒，成员0.049秒；随后状态材料阶段触发原单日预算，完整操作121.223秒返回work_timeout，未返回范围结果。11876旧产物及10104实验/迁移完整行hash与首轮之前一致。证据在`.local/m4-comparison/real-range-after-group-20261127/`，该轮不通过且不覆盖原失败记录。

原3.4a3b继续拆为b1动态关联窗口复用与b2真实完整范围；两项均未完成。源码显示关联每候选重复复制窗口、核验全部观察/链接、重算原ThemeOutputManifest及material_hash；原观察绑定也在同一遍历，补强必须将全窗口校验与候选原观察/完整成员/名称提示数分别保留，不能仅缓存全局计数后跳过身份。已冻结当前613源码及旧release用于完整670候选对照，位置`.local/m4-comparison/link-window-reuse-20261127/`。单日120秒/整体300秒、2GiB来源与128MiB封存预算继续保持，生产仍M2/schema22。

关联补强改前证据已齐：17项原单元测试通过，旧release首日完整670候选输出（670观察/892链接）48.547秒，6514535字节，SHA256 `f7fe4f06a345f0f9d09e4b596151f1fb0de8f216de8378827f48034870deba72`。读取后11876旧产物及10104实验/迁移行再次保持；`baseline-proof.json`明确为baseline_recorded_implementation_pending，尚无关联复用实现或通过声明。


## 2026-11-27：3.4a3b1关联窗口复用实施中

当前仍44/60。本次将原完整校验体与逐候选绑定拆开：旧公开单条路径仍在原位置核对实际原观察，完整输出根/计数校验不删除；准备对象按实际origin保留全部原观察ID、非名称提示成员及提示数量。每次投影继续核对完整候选，原全局缺失→空目标→分类型缺失的优先级保持。准备对象只借用同一context/window/inventory/rules，不可反序列化，缓存按实际UTF-8编码增量计量并与最终完整编码核对；原九字段及审计计算复用，原阈值和预算不变。

原17项领域测试改前及拆分后均通过；新增6项后23项通过，原正常场景同时比较复用输出。最终78项关联/新闻/群体/装配定向单元（6.35秒）、fmt及锁文件all-target Clippy（54.43秒）通过。初次测试使用没有PartialEq的公开DTO导致编译失败，已使用完整规范JSON比较，不改生产DTO；日志保留。16不同专用PG及旧release真实670候选完整对照仍在验证，本项尚未勾选。源码冻结为615文件，归档SHA256 `13f0c3e89dd012c0d658a32b412e9508098039cffbc9b82d3818fdddc9ae603e`；证据目录`.local/m4-comparison/link-window-reuse-20261127/`。

该轮PG于347.59秒结束，15通过、1失败：失败在双轨道完整范围测试的夹具断言，它假设随机来源UUID参与生成的六个sample_id必然跨日交错；本次合法原全局顺序恰与逐日拼接相同，并非数值或来源核验错误。没有删除跨日重排验收：将原按ID移交循环原样提取为私有函数，以固定两日交错ID/不同单元正文直接验证两页完整顺序，另验证重复/缺失ID不返回部分页；真实PG改为核对实际原发布页顺序、全部日并集及原有完整数值、双轨道和重复。新80项定向单元（含2项固定顺序回归，6.30秒）已通过，3项完整范围/132候选PG续验及新release真实对照仍待完成。原失败日志和`order-fixture-diagnosis.json`保留，源码另冻结为616文件，归档`source-order-fix.tar.gz` SHA256 `f17148ec22b0ec586c2566adb118a9017b3ee104acb3464b0e21bd8a59017376`；不覆盖原615文件证据，不提高任何预算或改变业务规则。


## 2026-11-27：3.4a3b1关联窗口复用验收

当前45/60。最终80定向单元6.30秒、16不同专用PG分批通过：首批15通过/1随机夹具假设失败，固定顺序回归加入后3项完整范围/132候选续验347.42秒全部通过。fmt、锁文件all-target Clippy30.86秒、release构建59.62秒与OpenSpec strict通过。原字段聚合、逐候选身份、完整成员、名称提示、缺失优先级和预算保留；只抽取原按样本ID移交循环以直接验证固定交错，不改变原顺序规则。最终616源码文件相对改前7修改/3新增/606保持，归档SHA256 `f17148ec22b0ec586c2566adb118a9017b3ee104acb3464b0e21bd8a59017376`，release指纹`f9d6e50f7a24fe07ee14f8228e6cf4bd194078a1c7a62d4d5f64e3da46912967`。

真实原11月13日全部670候选、670观察和892关联的完整材料/九字段/审计共6514535字节与旧独立release逐字节一致，SHA256 `f7fe4f06a345f0f9d09e4b596151f1fb0de8f216de8378827f48034870deba72`；计算48.547→2.451秒，准备对象204847字节计入原共享预算。642空目标和28非空目标完整保留；非空目标新闻/交易可计算、业务来源仍不可用，不提升缺能力或统计状态。11876旧产物及10104实验/迁移行hash与改前保持。完整证明在`.local/m4-comparison/link-window-reuse-20261127/acceptance-proof.json`，失败和旧构建产物保留。

3.4a3b2在同一新冻结构建运行真实三日1644全量重复，单日120秒/整体300秒和容量上限不变；本项单族验收不代替b2。生产M2/schema22未部署。


## 2026-11-27：关联补强后真实全量第三轮与来源容量接续

当前45/61。3.4a3b2拆为来源容量补强（b2a）和完整范围重复（b2b），原业务范围不变。冻结release `f9d6e50f7a24fe07ee14f8228e6cf4bd194078a1c7a62d4d5f64e3da46912967`完成前两日全部七族，第三日618候选的价格/市场/新闻/群体/关联/成员均已投影；随后状态材料读取返回capacity_exceeded/state_sources，原因state source transfer exceeds registered read budget，整体214359毫秒。未返回部分范围或进行第二次重复。原11876旧产物和10104实验/迁移完整行hash前后保持。证据`.local/m4-comparison/real-range-after-link-20261127/`，原670关联完整对照和3.4a3b1验收保持。

现有共用错误兼用于累计来源扣费与单行限制，尚不能只凭错误文字断定具体超限位置。先添加逐族剩余来源预算和扣费失败调用点的结构化诊断（无凭证/正文），在新独立证据目录`.local/m4-comparison/source-transfer-20261127/`复现；不改变任何来源/保留容量或超时。诊断及后续补强须分别留证，完整正文、全部候选和旧产物核验继续保留。生产M2/schema22未变，来源容量任务尚未勾选。

诊断复现已完成（214.959秒，独立构建`ef39ab6cdc164cb03703679bd5b601efaf3c48d3a30a97066988d2fe77136601`）：实际在SourceBudget累计扣费失败，剩76098字节、下一报告请求1406949字节，并非单行超限。首日/次日完整读取后来源预算分别剩1689009184/984201339字节；第三日状态前剩321518184字节。B1价格三日分别消耗78627737/157350233/236314399字节，B2市场分别82318629/164754290/247413039字节；两路各自完整扫描同一原行情窗口，群体和关联另各自完整读取当日市场证据。结构化数据见`source-transfer-20261127/diagnosis.json`，原11876/10104行与所有先前基线一致，无部分范围。诊断改动仅两个基础设施文件的预算日志，616文件归档SHA256 `c2597855f58ce59942511c64c893eda47bcb92561906b2ce4289b016c9db7eb2`，fmt/锁文件all-target Clippy（34.67秒含锁等待）、release构建和strict通过；这是失败定位，不是容量修复验收。下一实施复用同一只读快照中实际已核验的共同读取，逐项证明原输出与预算保持，不能修改上限或跳过完整材料。

## 2026-11-27：3.4a3b2a价格与市场共同读取实施中

当前仍45/61。本次在同一只读快照内让B1/B2共用原报告的完整正文扫描，同时保留价格选定证券与市场完整接受/拒绝名单；B1最多21日、B2最多20日及独有最早日报路径保持。原独立读取入口继续可用，目标外证券、原receipt、完整输出根和名单损坏仍拒绝。价格投影期间尚未消费的市场材料计入同一保留预算，不提高2GiB累计来源、128MiB保留或120秒/300秒边界。

原9项装配/顺序单元与改后10项通过，fmt及锁文件all-target Clippy32.23秒、OpenSpec strict和263本地引用检查通过。首轮E0505借用编译错误已通过先移出选定正文再构造报告修复，日志保留。19个专用PG场景全部通过（763.14秒），包括原单独入口、七族组合、完整范围、132候选跨页、21日窗口及损坏拒绝。release构建58.46秒通过，指纹`3e2360f5e7f6eece473258f4e8af8d2fadb556028db0eea044029be53323b64c`；旧独立release三日完整价格/市场对照和新完整1644候选重复尚未完成，不能据此宣称容量修复通过。

证据目录`.local/m4-comparison/price-market-shared-20261127/`，冻结616源码文件，8修改/608保持，归档SHA256 `d769feefd7a03e50a31035af9ec43cbe7b9ad225da04f5aa9610bd2920c7e646`；改前release库独立保存在`before/libdx.rlib`，避免后续构建覆盖独立对照。完整范围新证据目录`.local/m4-comparison/real-range-after-price-market-20261127/`。任务b2a/b2b均未勾选，生产仍M2/schema22。

真实验证第四轮仍未通过：旧独立构建三日价格/市场完整输出已保存（670/356/618候选，共45755810字节，55.968秒）；新构建B1/B2共同读取较原诊断累计少扣472292369字节。前两日七族完成，第三日状态前仍余793810553字节来源预算；随后257.927秒返回capacity_exceeded/comparison_ledger_bytes，未进入状态数值投影或生成完整范围。与原累计来源耗尽不同，本次错误来自规范编码的保留空间检查；具体调用点继续诊断，不把运行时内存RSS与编码预算混同。11876旧产物及10104实验/迁移行hash再次保持，未执行第二次重复。

接续证据目录`.local/m4-comparison/state-retained-20261127/`；原release独立保存，新增诊断仅记录编码上限、已编码字节及失败调用位置，不输出正文，也不改错误、预算或时限。完整三日读取与容量修复仍待验收，当前45/61。

保留空间诊断复现257.303秒，构建`ea5d241f30ec8d75d6d54290bc5bc84251ff54a52a595023cf162e2ebe51b579`。失败位于StateSourceProofs::verify接纳新proof/reference的临时额度检查（当时`comparison_state_source_proofs.rs:246`），只剩2325字节；复制出的报告/片段/成员子集仍同时存活。3项预算/子集单元、fmt、锁文件all-target Clippy30.23秒及release构建通过。首次定向cargo命令把多个过滤词置于错误位置，修正为测试程序参数后3项实际执行通过；独立诊断编译首次误选host版serde_json，按release opt_level选择实际target产物后通过，原失败日志保留。11876旧产物及10104实验/迁移行hash再次保持。

原独立构建三日状态对照已保存：670/1026/1644状态证明、670/356/618候选，完整材料及十四字段分别46408244/66586368/116981284字节；包含完整校验、字段计算与写出分别32.345/59.790/120.215秒，来源读取仍遵守原120秒入口限制。全部原行hash保持，见`baseline-states-proof.json`。第三日完整StateDay编码约104760907字节，后续仍须验证它与范围账本同时持有时的总空间，不能由临时子集补强推断全范围已经通过。

所有权修复已实现：原校验函数和字段保持，窗口子集移交已持有正文，每次校验后完整归还；新增容器包裹占原临时额度，缺ID/空间不足在移交前拒绝，失败不发布部分材料。36定向单元6.23秒、fmt和锁文件all-target Clippy30.67秒通过；18项专用PG回归349.72秒全部通过；release构建通过，指纹`6c38314f5674b3f1c019adcbc9de3d117b334e374f530f7b2c4a922223c9e0ab`，新真实完整范围仍待完成。相对诊断版本仅两个应用文件变化，616源码归档`source-move.tar.gz` SHA256 `6669302dc4aff6c12a199457ccec631aff0fb6a6b996794eef589caae238be41`。新完整范围程序将核对旧价格/市场七字段和旧状态十四字段及完整材料根，目录`.local/m4-comparison/real-range-after-state-ownership-20261127/`；当前仍45/61，未部署。

## 2026-11-27：状态所有权修复后全范围失败与计算耗时定位

当前仍45/61。所有权修复release `6c38314f5674b3f1c019adcbc9de3d117b334e374f530f7b2c4a922223c9e0ab`在全范围253.712秒触发第三日work_timeout；本轮没有观察到保留空间错误，但未完成状态投影，不能推断容量已通过。原11876旧产物及10104研究/迁移行hash保持；失败证据位于`.local/m4-comparison/real-range-after-state-ownership-20261127/`，不重跑至偶然通过。

新增仅计时的结构化诊断将状态证明分为输入绑定、片段完整校验、投影核对、原计算和摘要五段；不改变预算、异常或业务结果，不输出正文。36定向单元5.89秒、fmt、锁文件all-target Clippy29.24秒及release构建通过。冻结616源码文件，仅两个应用文件计时变化，归档SHA256 `f1755b5e0920907fd5123f9119dabf769b7a9f8cf2dc2b4b9dbd40e45400df81`，诊断构建`7a0b9375d9e6e2d2a6dd892bdf06005a963bb5bf0b9610d9bd1c5099bf0919a7`。

专用只读真实三日独立状态入口全部通过：670/356/618候选、670/1026/1644状态证明；完整正文与全部十四字段分别46408244/66586368/116981284字节，与旧独立构建逐字节一致。三日耗时30.536/55.532/111.507秒（含入口后字段序列化/对照），合计197.760秒，入口仍为原120秒限制。3340次证明内累计输入绑定24.940秒、片段校验55.371秒、投影0.844秒、原计算7.722秒、摘要34.039秒；第三日证明总段73.061秒。下一步优先处理已测得的重复片段校验和不变正文摘要，完整来源/原根及逐run身份继续验证。

完整证据在`.local/m4-comparison/state-compute-profile-20261127/diagnosis.json`，源码清单核对616/616保持；11876旧产物与10104研究行完整hash仍与原基线一致。此次是诊断及独立状态对照，未完成七族完整范围；约100MiB状态材料与原范围账本的共同持有空间仍须处理，不修改单日120秒/范围300秒、2GiB来源和128MiB保留预算。任务3.4a3b2a/b继续未勾选，生产仍M2/schema22，未部署。

## 2026-11-27：b2a状态片段校验复用实施中

当前仍45/61。按上轮实际计时，将完整片段正文移交给私有所有者，全部源ID、上下文与快照一次校验后仅向状态证明提供不可变窗口。窗口移交不复制正文，正常/业务失败均归还；外部即使同ID或同字节的Map也不取得该窗口的资格。逐run未来时点、原实际前驱、发现锚点、报告/成员投影、原状态计算和资格及完整摘要继续核验；独立公开入口保留完整校验路径，原两次完整批编码检查也保持。

改后原36定向单元6.15秒通过；新增5项后41定向单元6.35秒通过（含四种成员状态的完整证明旧字节、原快照分配地址保持、缺失/空间不足/失败归还、全部快照损坏拒绝、外部正文冒用、取消和逐run未来边界）。新增测试首次缺BTreeSet导入编译失败已修正，原日志保留。fmt及锁文件all-target Clippy46.68秒（含编辑器构建锁等待）通过，18项专用PG与真实三日对照继续执行，不能据单元测试勾选容量任务。

证据`.local/m4-comparison/state-episode-reuse-20261127/`；冻结618源码文件，3修改/2新增，归档SHA256 `ce53e29f4d9ed58121e30c01e5f33a2062baf571f0ec2fd0872e1baa97689d3d`。无来源读取/SQL/序列化格式改动，无跨事务缓存、预算调整或生产部署。完整范围仍待3.4a3b2a/b，后续尚须处理原状态材料与范围账本共同持有空间。

本次冻结构建的18个不同专用PG全部通过（351.27秒），含132候选跨页完整范围、七族同一快照、原完整状态/历史成员及损坏拒绝；OpenSpec strict和78个本地引用检查通过。真实三日旧字节与耗时仍待本轮release验证，任务计数不变；native证据见`state-episode-reuse-20261127/progress.json`。

片段复用的真实三日独立状态对照已通过：冻结release `b77caac17b8cfc71b28f6d2b0832fa953d05a8b215c4f9d91b5a2b22e9f8acf5`完成全部1644候选/3340证明，完整材料与十四字段仍为46408244/66586368/116981284字节，逐字节等于旧独立构建；原11876/10104行hash保持。三日耗时23.124/41.150/77.663秒，合计142.124秒，原诊断构建为197.760秒；证明总段由17.151/33.686/73.061秒降至9.308/19.067/40.249秒。准备对象的首次完整校验计入总段，逐run重复片段校验只剩约0.006秒，不将这个局部数字冒充所有来源校验总耗时。完整证据`state-episode-reuse-20261127/state-reuse-proof.json`。

同一冻结构建继续真实七族三日1644全范围及重复，证据目录`.local/m4-comparison/real-range-after-episode-reuse-20261127/`；当前45/61不变，单族提速不替代最终共同空间与时间验收。

全范围验证程序首次被提前调用：独立rustc尚未完成，启动返回127/可执行文件不存在，未运行产品逻辑。原11876/10104行hash保持；已将该次启动全部日志保存在`real-range-after-episode-reuse-20261127/launch-before-compile/`，没有覆盖。编译进程随后明确exit0，实际二进制摘要核验后才重新启动；启动脚本补充可执行文件及摘要前置检查。这是验证编排错误，不计为产品验收失败或通过。

正式完整范围本轮204.343秒返回capacity_exceeded/comparison_ledger_bytes，未触发超时：前两日七族完成，第三日累计来源仍余793810553字节；状态证明计算记录到第1241份，但该份proof/reference接纳失败（`comparison_state_source_proofs.rs:285`），临时保留余额2919字节、编码前缀2912字节。最后这份计算日志不是已接纳证明。原完整状态材料、此前证明及已生成的当日其他族字段同时持有，剩余空间不足；没有完整范围或第二次重复。11876/10104原行hash保持，详见`real-range-after-episode-reuse-20261127/diagnosis.json`。

下一补强将调整生命周期：在其他族数值前先完成完整状态来源核验及原StateDay摘要，再消费已核验对象，释放不再使用的正文/原证据，只保留投影所需候选、原显式选择、证明和来源引用。紧凑对象仍由原完整对象产生，保持旧完整材料根、十四字段与固定最终列顺序；该对象在其他族读取/投影时占同一预算，不能因提前读取获得额外额度。当前尚未实施此步骤，3.4a3b2a/b仍未完成。

## 2026-11-27：b2a状态材料生命周期实施中

当前45/61。实际读取先完成States，在同一只读快照内核验全部原材料、原计算/资格和完整StateDay摘要，再消费为不可外部构造的紧凑投影。原候选、全部证明/来源引用和显式run→episode选择保留，原单独StateDay返回格式不变；字段计算抽取为共用函数，重复选择规则、十四字段及最终七族列顺序保持。

转换前预检完整对象及暂时移出的两个向量；先真实销毁后续不再使用的行情/片段/成员正文和原证据，再逐run移交原选择标识、销毁run正文后返还空间。临时选择项先按剩余空间检查，保守增量计数在结束时以完整剩余编码复核。所有其他族的SQL读取和字段投影都预留紧凑状态对象的空间，价格期间另外预留尚未消费的市场材料；构建器的初始前缀同样扣核该预留。不增加来源/保留/时间预算、不复制或重读状态正文来拼投影。

原41定向单元6.07秒通过；新增初始前缀/后续读取共同预留边界后42项通过，最终冻结版本42项6.63秒通过，fmt通过。当前618旧源码中4修改、1新增，共619文件，归档SHA256 `ebe3fb8f36812f9054842deb9c2f403e977fba318f84399d9b093805b1511c23`；证据`.local/m4-comparison/state-projection-lifetime-20261127/`。Clippy、18专用PG及真实三日完整范围继续验证，后者使用`.local/m4-comparison/real-range-after-state-projection-20261127/`；编译、摘要检查、运行按明确终态串行执行。生产仍M2/schema22。

本次冻结构建的18个不同专用PG全部通过（349.26秒），包含实际同一只读快照、完整七族对照、原独立/自举/过期/缺当前成员、原状态末帧、损坏拒绝及132候选跨页。Clippy40.37秒及OpenSpec strict、104本地引用检查通过；619源码文件与冻结清单一致。真实全范围仍在后续串行执行，native通过不替代该验收，当前45/61。

## 2026-11-27：容量补强及真实完整范围重复验收

3.4a3b2a与3.4a3b2b均完成，当前47/61，剩14项。冻结619源码及上节42定向单元、18不同专用PG、fmt和Clippy结果对应同一构建；release指纹`b9f69cbfdb46b190e922ace06210aba5a63a3f2acf2001966e8d7f777e3f8259`。源码归档SHA256为`ebe3fb8f36812f9054842deb9c2f403e977fba318f84399d9b093805b1511c23`，验收后619文件核对保持。

真实三日670/356/618候选、13原发布批及固定51列，两轮完整计算228.205/229.997秒，全部1644候选的40542479字节账本逐字节相同，文件SHA256为`2eae5fc7953973993137db9369c44a639e88e72b97e093c539709e02f221396e`。逐日完整价格/市场根和全部七字段、状态完整原材料根和全部十四字段均与独立旧构建匹配；13页原样本绑定及全部列的完整分母保持。来源2GiB累计额度、128MiB保留空间、单日120秒与区间300秒均未调整。

状态紧凑对象三日分别12936487/18255569/29354117字节，各额外预留7字节包裹；第三日全部族完成后仍余462768755字节来源额度。原完整状态正文核验完成后才释放不再使用的材料，最终完整根及选择不变。两轮前后11876旧产物与10104研究行hash保持，分别为`7311a89f49b2eedbf6c4f90b74746a64b8d6de6ddf058ea3df353ecd9c9bd15d`和`868751e69b64ab9dead675ea3a2272c0fab30033bd7a6d15bdbc86c95d55a93c`。

完整证明见`.local/m4-comparison/state-projection-lifetime-20261127/acceptance-proof.json`，两轮原始结果见`.local/m4-comparison/real-range-after-state-projection-20261127/`。历次失败证据保留；本次验收为全量比较输入准备完成，实际样本仍limited_scope、research_eligible=false，未拟合或验证预测。下一项3.4b固定统计/模型/预测工作计划；持久执行、接口与报告、后续统计验证和成交模拟继续逐项实施。生产保持M2/schema22，未部署。

## 2026-11-27：3.4b固定工作计划实施中

当前47/61，本项尚未勾选。计划从原实际完整范围构造，固定每128行输入页、至多两页统计单元、七模型、每页全模型预测及最终汇总；B0模型的统计依赖显式not_applicable，统计单元仅列B1—B6，两个B0控制仍由同一模型单位执行。原顺序、所有标签/缺失/排除和来源根不筛减，计划绑定请求/构建/范围及有序页；外部JSON不能构造授权计划，完整原输入只借用、不复制裁剪。计划与临时页根/单元向量共用原128MiB，零样本保留8单位，最大65536样本保持776单位。

3项新增单元覆盖0/1/128/129/256/257/65535/65536边界、完整行逐阶段恰好一次、B0独立、错序/缺页/容量/取消及确定性身份；前轮15定向单元和2编译期不可变约束通过，最终冻结树复测与4项实际PG原页场景继续执行。Clippy首次因测试页号向量类型推断失败，显式Vec<usize>后锁文件all-target检查39.94秒通过，失败日志保留。自查补计旧空计划与新单位向量同时持有的包裹空间，未改变任何预算。

冻结622源码文件，3修改/3新增，归档SHA256 `5e1df847c0e6c7a3e3d4775f48fd7c8a6bcc44ba3191a8681fb3e89ad3a52e1a`；证据`.local/m4-comparison/work-plan-20261127/`。真实1644样本计划与重复使用独立目录`.local/m4-comparison/work-plan-real-20261127/`，尚未验收。该任务不创建任务/receipt或拟合模型，持久执行仍由3.5—3.8接续，生产仍M2/schema22。

## 2026-11-27：3.4b固定工作计划验收

3.4b完成，当前48/61、剩13项。最终冻结622源码的15定向单元0.15秒、2编译期不可变约束、fmt及锁文件all-target Clippy39.94秒通过；4不同专用PG380.85秒全部通过，覆盖原页两轨道、实际132候选跨页、业务范围外/分段外样本和完整零样本。逐行原标签/隔离/依赖、全部失败与七模型保持；混请求/构建/范围、越界前缀、取消及确定性重复分别验证。没有新SQL或数据库迁移，PG复用实际原发布页作为计划输入。

release构建指纹`52d99850301a36fa8a98e160a96ada6b4e12256b71f845854868f7c6237c4513`；真实三日完整范围读取233.556秒，在原120秒单日/300秒范围、2GiB来源及128MiB保留预算内完成。全部1644行的原特征/选择正文及全部日来源根与此前独立冻结范围保持。新计划含13输入页、7统计/7模型/13预测/1汇总共28单位；两次计划构造各116毫秒，7613字节逐字节一致，SHA256 `457b6613d621eba74dfd50499a4e305eb7689942523ca15d64cc1fe8aac86061`。完整计划根为`3524b83b961c8c5e69340e44ecb3e4d46a1af039d25218385302fca15af31840`，独立脚本从原冻结行复算13页、28单位及计划摘要均一致。最大65536样本的776单位是计划边界证明，不冒充已读取65536真实候选；真实完整范围只读一次，计划重复两次，不把计划重复写成重复来源读取。

11876旧产物及10104研究行完整hash仍为`7311a89f49b2eedbf6c4f90b74746a64b8d6de6ddf058ea3df353ecd9c9bd15d`及`868751e69b64ab9dead675ea3a2272c0fab30033bd7a6d15bdbc86c95d55a93c`。源码622/622核对保持，证据`.local/m4-comparison/work-plan-20261127/acceptance-proof.json`。实际仍limited_scope、research_eligible=false；本任务只冻结工作与完整输入绑定，下一3.5比较意图/冻结输入持久化，之后3.6—3.8原子执行和恢复另验收。生产仍M2/schema22。

## 2026-11-27：3.5a冻结输入与恢复合同验收

原3.5已拆为冻结/恢复合同a与数据库登记/读取b，总数61→62，范围不变。本次3.5a完成，当前49/62、剩13项。完整实际范围消费为一份版本化头部和原128行固定页，保存原视图、字段/来源、逐日根、计划及全部数值/标签/隔离/选择；首建准备不可反序列化。解码仅得到未验证记录，恢复须绑定适配器提供的原视图及已登记头部根，重算完整计划、行选择及固定页根，不能由自算hash取得新来源资格。所有权移交避免另一份完整账本，冻结及恢复工作区沿原128MiB，来源和时间预算未放宽。

627源码冻结，7修改/5新增，归档SHA256 `16ec41627e7f04ca5c8f89c8c9fa7d260c738b2f7e5248d18ecf6d018d116ccb`；release指纹`831abde31c6b047b22db41dc529154407f2fe5362049ea24a7f32e7e35e3ebbd`。18定向单元0.12秒、5编译期约束0.11秒、4不同专用PG390.07秒及fmt、锁文件all-target Clippy39.08秒通过。PG覆盖两轨道、132候选跨页、业务/分段外和零样本；全部数值/选择恢复一致，缺页/乱序/重复、异请求/构建/根、单行超限和取消拒绝，失败不推进前缀。改变数值并重算行/选择/页全部局部hash仍在独立固定页根被拒绝。首轮Clippy因测试函数被变量遮蔽、Value与切片类型比较失败，修正测试辅助后通过，原失败日志保留；未放宽产品规则或断言。

真实只读副本完整三日1644候选、13页、28单位：实际来源范围229.141秒，冻结1009毫秒，头部4267233字节、头部加全部页40568785字节。保存后销毁首建对象，仅从记录及逐页物理原实验读取恢复，两轮18.573/18.570秒，完整结果逐字节相同。独立脚本从旧冻结范围核对全部原数值/选择及日根，再重算头部、13页、28工作单位及计划根；原计划序列化保持。此次实际范围读取一次、记录恢复两次，不冒充两次来源全量读取；冻结文件为验收产物，数据库比较登记仍由3.5b实施。

11876旧产物及10104研究行完整hash分别保持`7311a89f49b2eedbf6c4f90b74746a64b8d6de6ddf058ea3df353ecd9c9bd15d`和`868751e69b64ab9dead675ea3a2272c0fab30033bd7a6d15bdbc86c95d55a93c`，源文件627/627保持。完整证据`.local/m4-comparison/frozen-input-20261127/acceptance-proof.json`及真实目录`.local/m4-comparison/frozen-input-real-20261127/`。实际仍limited_scope、research_eligible=false，未拟合或验证预测。下一3.5b增加追加迁移、物理外键、短事务登记及有界读取，再逐项完成执行和入口；生产仍M2/schema22，无部署或源库写入。统一阶段全量检查仍由4.8执行，当前仅声明本项检查；尚无CI。

## 2026-11-27：3.5b数据库登记与读取验收

3.5b完成，当前50/62、剩12项。追加0030建立比较意图和固定输入页，通过原research_result、research_batch物理外键及逐页原样本绑定保存完整数值。实际来源读取移交同一原视图和范围，避免重置来源额度；预编码和其临时副本/SQL参数空间在写锁前按共享128MiB核验。短事务同时登记M1任务、头部和全部页，延迟完整性约束拒绝缺页提交；唯一intent保证竞争/提交后重试收敛到首次时钟与输入。原语义相同的阈值文本可重复，异请求/重试配置/原根拒绝，取消后重试保持终态，不创建新任务。

恢复从实际原实验重核头部及全部页目录，得到不可反序列化的登记对象；随后按固定页号，在同一只读事务核对原样本和冻结数值。逐页复用已验证头部，解码前检查实际JSONB体积和共同剩余空间，全部未知/失败/排除保持。缺页、列/正文不符、损坏头部及连同行/选择/页hash重新计算的数值修改均拒绝；后者仍由冻结工作页根发现。首建、原页读取与恢复支持单连接池，无连接递归获取。

冻结633源码，7修改/6新增，归档SHA256 `8d87546bd6c88ce936bf1b986be796976db7e945735a5ef74ba71a9393fb8c38`，release指纹`1875aedba56f73edf474a2bcdc5d099496ebbecd9a9719e8792bfe47dacca3a5`。19定向单元0.12秒、6编译期约束0.31秒、fmt及锁文件all-target Clippy30.71秒通过。9不同专用PG分两批61.17/76.88秒通过：4项新增验证并发/重试、原子完整/外键/不可变、损坏恢复和schema29升级/重复迁移；原零样本场景新增8单位登记验证，另4项旧范围/原登记回归通过。首轮未用变量、测试缺trait导入/动态SQL安全类型，以及随后测试模块位置的编译检查失败均保留日志；已按正常代码修正，没有关闭检查或弱化断言。新增测试已接入原统一测试入口，阶段全量检查仍留4.8，当前尚无CI。

真实M4自有隔离副本先保存schema29完整备份（SHA256 `ec4b9a4b932f85b8bd18570e54a080f6cd5618ad760ebec81a7198c4150e36f0`），再追加升级到30。完整1644候选、13原页、28单位登记232.443秒，读取登记1328毫秒、重复创建1338毫秒；双恢复9.795/10.379秒，逐页完整字节一致。数据库实际保存1个意图、13页、40568785字节，缺失/排除分母没有缩减；独立脚本核对全部原数值/选择/日根，并复算头部、页及28单位根。真实任务随后取消，重复请求仍返回原取消任务，头部及全部冻结输入保留。此验收没有运行模型单位，当前仍limited_scope、research_eligible=false，未拟合或证明预测有效。

11876旧产物与10104原研究/迁移行完整hash保持`7311a89f49b2eedbf6c4f90b74746a64b8d6de6ddf058ea3df353ecd9c9bd15d`及`868751e69b64ab9dead675ea3a2272c0fab30033bd7a6d15bdbc86c95d55a93c`；原迁移hash检查明确限定已有版本≤29，新增30单独确认，不把新增迁移行当旧数据删除。证据`.local/m4-comparison/registration-20261127/acceptance-proof.json`及`.local/m4-comparison/registration-real-20261127/`。本次保存升级前备份；完整比较的真实备份恢复仍在4.7b，不冒充本项已完成。旧程序ready会拒绝新schema，回退限制已写入设计；生产M2/schema22与行情/新闻源未改动。下一3.6统计批/模型持久端口及receipt/checkpoint原子性，再推进预测、worker和接口报告。

## 2026-11-27：3.5c输入页存储预算修复验收

复核3.6前置发现0030将请求8MiB上限用于单批输入页，canonical_bytes限制8MiB、JSONB文本限制16MiB，与已注册ComparisonRules单批128MiB及原读写器的共同空间校验不一致。真实专用PG分别复现两处23514拒绝，追加0031只将这两个CHECK纠正为128MiB/256MiB；原0030校验和、完整冻结128MiB、每样本1MiB、请求8MiB、来源2GiB及时间预算不变。原完整登记、来源/外键、不可变和恢复hash校验均保持。新增修复项令清单62→63，本项验收后51/63、剩12项。

两个新增边界测试复制实际表的CHECK/NOT NULL，独立证明大于旧8/16MiB正文被接纳、canonical128MiB边界及超界拒绝；这些synthetic包裹故意不具有合法研究输入资格，不能替代原实际来源登记路径。最终11不同专用PG136.35秒通过，另9项回归覆盖原完整登记/并发重试、缺页与损坏拒绝、外键/不可变、追加升级/重复迁移、零样本和原完整范围。首轮验证命令把多个过滤参数放在cargo参数段，退出前未运行测试；原日志保留，调整为测试二进制参数后运行11项，无断言放宽。fmt、锁文件all-target Clippy39.26秒和OpenSpec strict通过，新增测试接入现有统一入口，阶段全量仍由4.8执行，尚无CI。

冻结635源码，仅修改测试模块入口、新增0031及边界测试两文件；归档SHA256 `d6347563af9a313f2f9e80368fd74f5553cced6bdd2ec14137ab694b80233c86`，release指纹`71f4b9b9792f41cadf5a8261212553957918078cdddd6d8ad6ce30518f1a2171`。真实M4自有隔离副本升级前保存schema30备份（SHA256 `0f83fbcb24444f5e29f89370c53139aa067644a876602529c5e016a22bb49842`），在同一新构建上执行迁移两次，共427毫秒，从30升级31。之后使用只读连接，按旧登记构建验证原头部和全部1644样本13页，两轮11.829/11.574秒完整逐字节等于上一构建产物；原比较任务保持cancelled。该验收恢复已保存输入，不重新读取行情/新闻或创建新比较任务。

11876旧产物、10105原研究/迁移行（含30，明确版本≤30）及15比较/任务行完整hash均不变；新增31单独确认。证据`.local/m4-comparison/input-page-budget-20261127/acceptance-proof.json`及真实目录`.local/m4-comparison/input-page-budget-real-20261127/`。本次备份仅保存，完整比较备份恢复继续4.7b，不将输入读取称为数据库备份恢复。生产M2/schema22及源库未改动，实际仍limited_scope/research_eligible=false。下一3.6统计批/模型持久化，后续按原计划继续。

## 2026-11-27：3.6a完整冻结训练上下文验收

原3.6统计批/模型持久化先拆为完整训练准备a、统计批原子提交b、模型/Tune原子提交c，原功能与776单位上限不变，总数63→65。3.6a现已完成，当前52/65、剩13项。新应用用例从实际比较登记的不可变完整128行页按原序扫描，一次准备B1—B6全范围Train缩放，绑定任务、原头部、模型表、轨道和全部页根；准备对象不能反序列化。全部原页/分母完成后才返回；来源/顺序/缺页/上下文/取消错误使整个准备失败，只有领域numerical_failure独立保留在对应模型。NoTrainingData和Unsupported不合并，B0不参与缩放/矩阵。原领域公式、数据精度、轨道和标签时点未改。

六个构建器的已见ID、极值/临时状态、原登记、单页/原样本及最终hash的JSON对象和字节共同占原128MiB；只增加对已持有状态的只读计量，不改变计算结果。读取端增加调用方预留参数，在SQL正文读取/解码前扣除，并在原样本与最终页核验期间继续保持；旧零预留入口的完整输出不变。整体沿原单位期限并协作检查取消，每个模型处理后让出执行；没有新增持久工作单位、任务进度或模型行。后续b/c才验收事务和所有权，不能将本项只读准备当成持久执行完成。

冻结638源码，8修改/3新增，归档SHA256 `4df76a67614cb5a75d90e7883b3d60850f3afd058f414b502c287daa160f413f`；release指纹`c2620bffeedd57e0caeedb0f54c047852852141bf7fcdaddee01ba20ec595f5a`。最终25定向单元22.23秒、7编译期约束0.13秒、fmt及锁文件all-target Clippy32.40秒通过。5新增单元覆盖257行跨原页完整Train、未来段极值隔离、Common/Detector各模型训练分母、B6独立数值失败/其他模型保持、完整零/Unsupported和不完整拒绝；原13缩放、工作计划/记录及读取预算回归保持。首次编译发现测试枚举名及内部Decimal无serde支持，按原类型纠正并用有界极值容量计量；随后一个数值夹具误把负数放入Count字段，被comparison_feature_unit正确拒绝，改为已注册有符号state_frozen_residual_mean后溢出路径通过。失败日志保留，未放宽原数值或单位校验。自查补计hash临时JSON对象后在最终源码复验。

8个不同专用PG最终106.54秒全部通过（初次8项109.30秒也通过，非16个场景）：3项新增验证实际冻结全量重复/登记绑定、共享读取预留及途中取消、缺页不能返回部分结果；原损坏恢复测试补充准备路径拒绝，原完整零样本补充六模型状态，其余并发/原子性/外键/不可变/追加迁移回归保持。完整原输入、比较任务和原产物在只读路径前后保持。测试已接入现有统一入口，阶段全量仍由4.8执行，CI尚未配置。

真实专用隔离副本schema31，单连接且default_transaction_read_only=on；旧构建登记完整字节保持。全部1644样本13页两次准备13.895/14.014秒，完整训练结果逐字节相同，文件SHA256 `5d463dd07ed1e7556c9e8cb0abd7f7a2549ffc519fb3d5649d4e1f357dce097c`。独立脚本核对完整13页根、原头部/模型表/轨道、全部六模型及真实Train分母0，并复算准备根。训练段为空，支持模型保持NoTrainingData、原不支持模型保持Unsupported，未拟合或验证预测。脚本初次误用小写基准枚举名，已按原ResearchBaseline的B1—B6序列化修正并保留失败；产品输出未改。最后再完整读取原13页，与先前构建逐字节一致。

11876旧产物、10106原研究/迁移行（版本≤31）及15比较/任务行完整hash不变。证据`.local/m4-comparison/training-context-20261127/acceptance-proof.json`及`.local/m4-comparison/training-context-real-20261127/`。本项无新迁移、真实库写入或生产部署，生产M2/schema22保持。下一3.6b完整统计批、receipt和checkpoint原子提交，继而3.6c完整模型与Tune选择，再继续原完整目标。


## 2026-11-27：3.6b1完整统计批流式准备验收

原3.6b进一步拆为逐页完整统计计算b1与原子提交b2，业务范围及固定256行单位不变，清单65→66；b1现已完成，当前53/66、剩13项。领域新增增量矩阵，按原128行页接纳，同一批保留原样本身份顺序、每行输入链、Train/Tune矩阵和最终hash。抽取共用输入校验与受检累加，旧完整调用仍先核验全部原身份/标签/依赖，再进行数值计算；失败页不推进已接纳前缀，缺页不能完成。各行编码大小累计计入原整批预算，不以分两页扩大容量。

应用只消费实际不可变比较登记与完整Train准备，绑定原任务、头部、训练根、固定工作单位、原页根和全部六模型。逐页验证当前调用方持有的训练、矩阵/ID、事务临时副本、哈希对象及编码空间，保持原128MiB共享预算与单位期限。缩放失败、统计数值失败、无训练和Unsupported独立保留；模型失败也继续读取完整后续原页，缺页/损坏/取消使整个单位失败。零样本没有统计单位，B0原独立计划不变。结果不能反序列化取得执行资格，本项不写统计正文、receipt或checkpoint；这些仍由b2单独验收。

冻结641源码，6修改/3新增，归档SHA256 `4bb19163874066618117d4f417950aad538d67b4a50c3d970ed6c7c6c7fd4e58`，release指纹`36491f314b974e4af524288604b402c32c114dfa2396aadb1d1c75a71cdd7ae1`。改前42项旧统计/Tune/B1回归14.87秒通过；最终47项（5新增）68.72秒及8编译期约束通过，涵盖非零257行/六模型跨页对照、独立手算矩阵、不同页大小、错误页恢复、跨页重复、缺批、两类独立数值失败及工作空间边界。fmt、锁文件all-target Clippy及OpenSpec strict通过。首次编译的测试字段名/临时借用错误及Clippy大枚举失败保留，按原类型修正并将大载荷置于Box；未关闭检查、放宽断言或修改公式。新增验证接入原统一测试入口，阶段全量仍4.8，CI尚未配置。

11不同专用PG首轮504.90秒全部通过；最后Box存储结构与共享哈希空间定稿后，对直接受影响的4项再次验证457.72秒通过（不是15个不同场景）。包括2新增只读完整重复/训练身份/非统计单位拒绝、途中取消与缺页不推进；复用原132新闻跨页场景验证两个原页完整重复，以及删除第二页后不得返回部分结果；完整空实验拒绝虚构统计单位。原训练准备与数据库登记/恢复、不可变/外键/并发/升级共7项回归保持。全部SQL写入仅在sqlx专用数据库的损坏注入夹具内，正式来源和业务库未触及。

先以原已验收release c2620bff构建保存旧算法7批×6模型完整参照，再由新release从真实隔离副本的原1644样本13页逐页计算两轮，耗时21.049/19.905秒；全部42个统计正文与旧算法逐字节一致，两轮完整准备结果也逐字节一致。独立脚本重算准备根，核对原单位/每页根、全部1644个不重复身份、完整训练根和六模型状态。实际Train/Tune为空，原不支持模型及无训练状态保持，没有拟合或研究有效性声明。

11876旧产物、10106研究/迁移行（版本≤31）和15比较/任务行共21997行hash不变；旧登记和完整训练上下文也逐字节保持。证据`.local/m4-comparison/statistics-preparation-20261127/acceptance-proof.json`、旧参照`.local/m4-comparison/statistics-reference-real-20261127/`及真实重复`.local/m4-comparison/statistics-preparation-real-20261127/`。本项无新迁移和真实数据库写入，隔离schema31、生产M2/schema22保持。下一3.6b2统计批原子持久化，其后3.6c模型/Tune、预测汇总、worker和接口报告；统计验证、成交模拟及M5仍按原计划推进。


## 2026-11-27：3.6b2统计批原子持久化验收

本项完成，当前54/66、剩12项。0032追加不可变comparison_training与comparison_statistics_batch，首次完整Train和六模型完整统计正文保留原根、实际generation/owner与提交时间；同一短事务提交正文、receipt及checkpoint。输入/单位/训练及attempt用真实来源约束绑定；同owner并发或丢响应重试必须逐正文相同，只推进一次，旧owner、取消、过期均不能重写。计算及共同128MiB预编码/绑定空间检查在写锁前，提交后直接返回已提交进度，不再读库制造失败歧义。

按明确任务ID新增统计领取端口，复用原M1回收/代次/重试预算及构建核对；普通worker的领取范围保持，零统计或已进入模型单位均不能误领。只开放完整统计前缀，缺正文receipt、混入旧业务结果、跨单位或直接成功均拒绝；后续模型/预测迁移扩展其进度约束，当前不提供反序列化即可拟合的入口。源数据、原公式、金额/精度、标签资格及训练/调参隔离不变。

最终6新增PG和14项登记/研究持久化/历史恢复回归共20项（248.49秒），原M1调度6项（10.69秒）通过，共26个不同数据库场景；提取共享领取事务前原M1另6项10.83秒通过，不重复累计。覆盖并发/丢响应、全正文、SQL回滚、缺六模型/原页/单位/训练、缺批/跳过模型拒绝、旧owner接管、期限/取消、旧schema31升级和原不可变约束；零范围不领统计且不花attempt。数值失败PG明确为synthetic存储形状检查，实际计算由领域用例证明，不宣称真实来源有训练结果。52项定向单元126.47秒、7编译期约束0.12秒，以及fmt、锁文件all-target Clippy44.93秒和OpenSpec strict通过。统一脚本已覆盖新增测试，CI仍未配置，未声称运行全部测试。

初次编译/SQL语法、普通领取排除新任务及测试直接改不可变期限的失败均保留在clippy-1/pg-1至pg-5日志；前两项按报错修正，领取改用专用统计入口，期限通过临时库独立故障注入验证，未削弱产品约束。最终源码645文件，相对前项6文件变化、4文件新增，冻结归档SHA `2068396dc42e7610bc52be37b766fc215d15dbf1d92a2e56339e89351d62c4a0`，release构建 `8b139bcab2293070f93ccabee539ec30e44dc240c5338ad69b6be18087a0e201`。审阅确认没有改写旧迁移、没有新依赖、未提前接入普通worker。

真实验收先保存schema31的完整备份，随后仅将自有M4隔离副本升级32并重复迁移。新比较任务 `31512863-600b-48a7-9fbd-a68d3f7ed60f` 重新冻结原1644样本/13页/28单位，登记234.016秒；完整Train保存一次，7批×6模型全部提交且逐批重复。首批释放后重新读取原登记并准备完全相同Train，generation 1→2从checkpoint1接续，原首批/Train代次保持。统计及恢复合计32.727秒；最终保持7/28前缀，统计入口拒绝误领模型，取消后完整Train、7统计正文及7receipt保留。全部42份原统计与旧冻结构建逐字节一致，原13页数值/选择、实际来源/完整分母保持；真实仍无合格Train/Tune，NoTrainingData/Unsupported不升级为拟合或增益。

独立核对完整正文与根、原单位/页/样本顺序、两个实际代次、receipt、最后108样本的单页批、取消保留及原行hash：11876旧产物、10106研究/迁移行（版本≤31）、15旧比较行，共21997行不变。备份已保留，本项未单独宣称备份恢复；全比较备份恢复仍在4.7b验收。证据`.local/m4-comparison/statistics-persistence-20261127/acceptance-proof.json`与`.local/m4-comparison/statistics-persistence-real-20261127/`。生产M2/schema22未部署，下一3.6c模型/Tune持久化，其后预测汇总、worker及接口报告；统计验证、成交模拟及M5继续按原计划推进。

## 2026-11-27：3.6c1已提交训练与完整统计恢复验收

原3.6c按恢复、B0独立准备、线性模型/Tune准备和模型原子提交拆为四项，66→69，业务范围和七模型单位不变。本项验收后55/69、剩14项。从原冻结页完整准备Train，再逐固定统计批重算并与数据库实际保存的完整正文比较；原登记正文、输入页、首次训练发布、实际attempt/receipt和整个提交前缀共同核验。新恢复对象字段私有且不能反序列化取得执行资格，单批恢复不授予完整拟合资格；没有把旧hash或调用方JSON当成已提交证明。

发布核验使用短REPEATABLE READ/READ ONLY事务，正文在SQL中完整比较，仅返回有界元数据；准备、原正文、编码及绑定副本共享原128MiB，调用方仍持有的模型状态持续预留。原单位期限、SQL5秒/锁3秒和协作取消保留；未发布（含当前零样本）返回not_found，来源/正文/代次损坏明确拒绝。旧构建和取消后的已提交事实可以只读核验，不授予新构建写入或继续执行资格。零样本首模型发布Train的迁移/读取分支继续由3.6c4验收。

最终19个不同专用PG264.59秒通过，其中7新增场景涵盖单连接只读完整重复、取消保留、同根/重算根正文损坏、缺模型/页/receipt、原attempt/进度及登记错误、有效但改变的原提交时间、跨任务、预算及途中取消；其余12项回归覆盖原统计提交、准备、训练与完整零实验。原准备8项定向单元60.44秒通过，包含非零跨页六模型计算和独立数值失败；10项编译期约束0.13秒及fmt、锁文件all-target Clippy14.99秒、OpenSpec strict通过。新增测试由原统一入口收集，本项未运行全套测试，阶段统一检查仍4.8，CI尚未配置。

冻结648源码，7修改/3新增，归档SHA256 `0544c775975db69184f9693fecc0246bd7d66f4fa583aa4ec1ec4b96fcd72413`；release指纹`3c35e467881aa8b5f795bcdf3596a8c9252254ba92e65d77bb22a1fb21f6dfdc`。最终diff审阅确认没有修改领域数值公式、旧迁移、写入端和普通worker分发；现有准备入口只增加同预算预留路径，默认零预留行为保持。本项没有新迁移或真实数据库写入。

真实M4自有schema32隔离副本使用单连接只读恢复旧构建8b139bca的取消任务`31512863-600b-48a7-9fbd-a68d3f7ed60f`。两轮完整1644样本/13输入页、7统计批×6模型耗时29.393/29.301秒；原Train及首批generation1、后六批generation2和原owner/commit/receipt时间完整保持。全部正文与上次保存结果逐字节相同，两轮含发布元数据的完整恢复结果也逐字节一致；独立脚本核对完整正文、准备根、原页/单位、1644不重复身份、最后108样本及42份旧领域统计。真实Train/Tune仍为空，原NoTrainingData/Unsupported不提升为拟合或预测有效。

11876旧产物、10107研究/迁移行（含32）及47全部比较/任务行共22030行hash保持；任务仍cancelled、checkpoint7/28，未推进进度或改写所有权。证据`.local/m4-comparison/statistics-restoration-20261127/acceptance-proof.json`与`.local/m4-comparison/statistics-restoration-real-20261127/`。本项为已保存业务输入恢复，不声称做了备份恢复；完整比较备份恢复继续4.7b。生产M2/schema22与源库保持，下一3.6c2 B0独立准备，再逐项完成线性模型/Tune、模型原子提交、预测汇总和worker/入口报告。

## 2026-11-27：3.6c2 B0完整冻结输入准备验收

本项完成，当前56/69、剩13项。新增只读应用入口逐原128行页调用既有B0领域算法，绑定完整登记/原头部、B0模型单位、全部输入页根与训练池。原Common/Detector选择、标签/隔离/依赖及原种子保持；不读取Train缩放、矩阵或当前统计成功状态，两种控制继续同属一个B0单位。私有准备对象不可反序列化，完整零明确NoTrainingData；来源损坏/缺页/取消或容量超限不返回部分模型。准备完成不等于模型已经发布，原子模型持久化继续3.6c4。

新增只读构建器计量，原训练池、已见身份、当前页与原样本、批编码及模型/hash临时副本共享128MiB。读取前扣除调用方保留状态，原单位期限、SQL预算及逐页取消保持；数值算法、原模型序列化/hash、固定种子、原标签精度及两种控制公式没有改变。历史均值数值失败仍保留可用随机池；B0不受无关平方矩阵失败影响。没有新增迁移、依赖、writer或worker分发。

改前21项原B0领域测试7.44秒通过；最终相同产品代码的23项定向单元9.37秒通过（含2新增共享空间/完整257行与极小值、均值溢出保留随机），原固定随机独立参照、二元阈值/单类、未来标签隔离和失败原子性保持。11编译期约束0.27秒、fmt、锁文件all-target Clippy15.57秒及OpenSpec strict通过。首次Clippy因测试直接访问私有字段/不存在getter失败，改为原validated page接口与只读来源数据，没有放开产品字段；失败日志保留。

4项新增专用PG初轮62.19秒全部通过。最终加强原标签均值独立断言、标签字段摘要损坏验证后，连同7项原训练/统计、完整零与跨页回归共11不同PG在542.83秒通过。通过正常M0—M4登记流程把synthetic样本放入Train：Detector使用实际成熟标签，均值另按原精确值独立计算；Common缺共同特征时训练池仍为空。另验证单连接只读、未提交统计时独立准备、取消后重复、跨任务拒绝、标签/选择/依赖损坏、共同预留及途中取消。原132候选两页完整重复，删除第二页后B0与原统计均明确失败，完整零实验保留B0第0单位。所有故障注入限定sqlx专用数据库；统一脚本已收集新增测试，本项未运行全套检查，阶段4.8及CI缺口保留。

冻结651源码，5修改/3新增，归档SHA256 `3771e9d5427131b041a86e582c44a78bdcd691ab434643831efc7501c1446bc6`，release指纹`49cd5ee65f1ea0c50abc035d1dc9d2855f348ddaf34f6f52a67cb6e918771389`。真实自有M4副本保持schema32，单连接只读核验旧取消任务`31512863-600b-48a7-9fbd-a68d3f7ed60f`：先由已验收旧构建3c35e467从原页生成完整B0参照，新入口两轮1644样本/13页耗时8.197/8.269秒，全部模型正文与旧算法逐字节一致，两个完整准备对象也逐字节一致。独立脚本从原1644行复算B0逐行输入链、模型根、参数根、准备根与原单位/页根，不以摘要计数替代正文。真实Train仍为空，两种控制材料保留NoTrainingData，不称为真实拟合或预测有效。

11876旧产物、10107研究/迁移行和47全部比较/任务行共22030行hash保持，与上一验收完整hash一致；任务仍cancelled、checkpoint7/28，原所有权及提交记录未改。证据`.local/m4-comparison/b0-preparation-20261127/acceptance-proof.json`与`.local/m4-comparison/b0-preparation-real-20261127/`。无真实数据库写入或生产部署，生产保持M2/schema22。下一3.6c3完整统计聚合/逐行Tune，之后模型原子提交、预测汇总、worker与入口报告；统计验证、成交模拟及M5继续按原计划推进。

## 2026-11-27：3.6c3a完整已提交统计聚合与候选拟合验收

本项完成，当前57/70、剩13项。原3.6c3包含统计聚合/拟合与逐行Tune两个独立行为，实施前拆为a/b，总数69→70，业务范围及原七模型工作单元保持。新增只读应用入口按原B1—B6单位恢复完整Train，并逐原256行统计批核验完整六模型正文、实际attempt/receipt和原提交代次后聚合选定模型；只有全部原批核验完才调用既有固定三λ拟合。完整样本分母、原Common/Detector、Unsupported/NoTrain/单类/样本和组数不足均保留，输出为NotSelected。没有提前读取Tune选优、发布模型或推进任务。

缩放、单批统计、跨批聚合数值失败分别保留阶段及首失败位置。某批失败后继续核验全部后续批与完整分母；后续缺失、正文损坏或来源冲突仍整体报错，不把部分核验作为合法失败模型。固定三λ各自求解失败继续由既有领域状态表达。完整零实验可准备原空Train及六模型空候选，明确无统计发布凭据；非空未提交Train报NotFound，不降级为空。零样本首Train与原子模型receipt仍由3.6c4实现，当前对象不授予持久化权限。

原128MiB及单位期限保持：登记/Train/当前完整六模型统计、累积器、逐批发布坐标、求解/编码和调用方保留空间共同扣费；逐批释放正文，只保存原批根/状态与实际发布坐标。增加既有统计构建器的只读空间计量，原数值公式、舍入、矩阵、拟合算法与旧序列化/hash没有改变。私有候选准备对象不可反序列化；无迁移、writer或worker接入。

改前32原领域场景73.95秒通过。新增5项定向单元覆盖六模型257行跨批与手算分母、未来标签不改训练参数、768行跨批精确溢出后仍完整结束、缩放/统计失败后的缺批/错阶段拒绝，以及完整零和共同容量。最终94项相关单元352.29秒通过，含既有B1—B6、二元单类/各λ失败、原证明与精确算术回归；12编译期约束0.60秒、fmt、锁文件all-target Clippy及OpenSpec strict通过。首次编译的测试字段/错误类型引用与Clippy条件形式已按实际接口修正，早期日志保留。

3项新增实际PG加7项原已提交输入恢复及原完整零实验共11不同场景，最终176.35秒通过。六模型各完整聚合/候选正文与旧领域算法对照，单连接只读、取消后重复、原世代/完整分母、跨任务拒绝、非空未提交、选B1但损坏B6、缺统计、容量共同占用与途中中断均验证；所有故障注入仅限sqlx专用数据库。完整零仍保持无Train/receipt、generation0与原8单位。早期PG失败原因及修复见`.local/m4-comparison/linear-preparation-20261127/failure-notes.md`；未删除原断言所保护的业务要求。本项没有运行全套统一检查，阶段4.8继续承担集成检查，CI尚未配置。

冻结654源码，4修改/3新增，归档SHA256 `2fc256255a0a7b0532bf4ec79beb1a0cbb0f36336f329e1f70163aa68ab8eea7`，release指纹`333733a92304b2796b8880a7e71bd3a72663bb5e3ccd8fd7549c1bccb1fbb1d7`。旧已验收构建49cd5ee6先从真实已提交Train/7统计批恢复完整正文并独立调用原聚合/拟合算法作为参照；新入口在自有schema32副本上以一个只读连接逐六模型运行两轮，完整1644样本/7批/6模型耗时186.553/175.988秒，两轮各6份完整聚合和18个固定候选的正文分别逐字节对照，完整准备对象重复逐字节一致。独立脚本核验全部42项原统计、实际首Train与7项原提交/receipt、原代次1/2、1644唯一身份、完整矩阵和全部计数、聚合/候选/准备根及原单位。真实Train/Tune均为空，所有候选保持TrainingUnavailable/NotSelected，B3原Unsupported不提升，不宣称真实拟合或预测有效。

11876旧产物、10107研究/迁移行和47比较/任务行共22030完整行hash保持，与上一验收一致。任务仍cancelled、checkpoint7/28，原所有权及提交事实未改；无真实写入、迁移或生产部署。证据`.local/m4-comparison/linear-preparation-20261127/acceptance-proof.json`及`.local/m4-comparison/linear-preparation-real-20261127/`。下一3.6c3b逐行Tune，再按原计划完成持久模型、预测、worker及入口报告；统计验证、成交模拟与M5不因本项完成而标为交付。

## 2026-11-27：3.6c3b1 Tune领域逐页核验验收

本项完成，当前58/71、剩13项。原Tune接口一次持有完整256行，与后续实际128行分页读取的共享预算边界不同；实施前把b按领域流式核验b1及实际仓储准备b2拆开，总数70→71，七模型单位、批序和业务范围不变。新增临时批借用主构建器，逐页最多128行，只保存原输入链/身份、当前批分母/组数和三个候选损失；不保存行正文。缺页、乱序、重复、依赖损坏、超界、完整输入链与原统计不一致均不能推进主构建器。拒绝页保持临时前缀，丢弃未完成临时批保持主前缀；完整原批的正文根及全部Tune分母/组数核对通过后才一次接纳。Rust借用约束阻止临时批仍在使用时提前取得最终选择。

旧完整批accept接口仍保持原行为。逐行观察逻辑仅抽为共用函数：原Tune过滤、资格、实际预测、精确平方损失及各候选首失败/完整失败计数的语句顺序与改前逐项核对一致，最终finish选择正文逐字节未改。原输入链复用既有统计输入核验，不重算二次矩阵代替逐行预测，不改训练参数或同分规则。临时/主状态均提供持有空间计量，Decimal以只读精确字符串计量，不改依赖feature或值语义。应用方的注册预算扣费和取消/期限连接继续b2，当前领域接口通过丢弃临时批支持安全中断，但不冒充仓储准备已实现。

改前33原Tune/统计场景70.37秒通过；最终46定向单元133.29秒通过，包含原33、7新增逐页合同及6精确算术回归。六模型1/17/128行页与旧完整批保持相同损失/选择，B1另核验原精确手算总损失；257行跨页/跨批及1/17/127/128分块保持完整分母，非法页与缺尾页/整批输入链损坏均不提前接纳，完整重试保持旧结果。未来极值只改变审计根；Common/Detector资格、部分候选数值失败后完整8行分母、空范围和无训练状态保持。空间计量核验现存/临时材料及不足额度。13编译期约束1.25秒（含新增借用边界）、fmt、锁文件all-target Clippy及OpenSpec strict通过。早期内部Decimal直接派生Serialize编译失败，已改为只读文本计量；日志及原因见`.local/m4-comparison/tuning-stream-20261127/failure-notes.md`，没有放宽精确值约束。

本项无SQL、迁移或应用读取改动，未新增专用PG场景；现有仓储只读路径用于真实兼容对照，b2再验证实际单页读取、共同预算、缺页/取消与原发布绑定。统一脚本自动收集新增领域测试；未运行全套统一检查，阶段4.8及CI缺口保留。冻结655源码（3修改/1新增），归档SHA256 `9d8747aae7362cee4fa0979fd9d54cb14fb618d0ad885a1f840e23892712dbb2`，release指纹`f5f3aabd8ed8ceae2296fa51043361b0fb7ceeca8079755c698ea9cc439a2e49`。

在自有schema32副本，以单个只读连接核验旧cancelled任务checkpoint7/28的完整Train/7统计批/6模型/1644样本/13页。旧已验收构建333733a9先以原完整256行接口生成六模型选择参照；新构建用实际128行页调用流式接口，完整两轮40.654/40.798秒，12份最终选择与旧正文逐字节一致，两轮重复一致；原已提交Train、42项统计和六模型完整聚合/候选正文也均与上一验收逐字节一致。独立脚本复算完整选择根及决策根、核对每模型全部原候选/零分母/排除状态。真实Train/Tune仍为空，全部TrainingUnavailable/NotSelected，不称为已拟合或预测有效。该对照脚本同时持有原批最多两页供旧/新接口对照，实际生产只持有当前页的应用生命周期仍由b2验收。

11876旧产物、10107研究/迁移行、47比较/任务行共22030行hash不变，原任务进度/所有权保持；无真实数据库写入或生产部署。证据`.local/m4-comparison/tuning-stream-20261127/acceptance-proof.json`、`preserved-body.json`和`.local/m4-comparison/tuning-stream-real-20261127/`。下一3.6c3b2完成实际Tune准备，随后原子模型/预测/worker/入口报告及后续M4、M5仍按原计划实施。

## 2026-11-27：3.6c3b2 实际Tune准备验收

本项完成，当前59/71、剩12项。新增只读应用入口借用a的不可反序列化候选准备，核验同一原模型单位、完整注册分母和统计批数。非空范围重建原完整Train，再逐批恢复完整六模型统计，逐项比较候选准备所绑定的原发布代次、owner、提交和receipt时刻、完整正文根以及当前模型状态；仅hash未变而发布坐标变化仍拒绝。随后每次读取一页原128行输入，核对与该原统计相同的页根、顺序、完整行数，再交给b1逐行Tune。每个原批核验结束才接纳，最终保留全13页根与原候选根，不修改训练候选或系数，不使用矩阵二次型替代逐行损失。上游候选数值失败仍核验所有来源并保留原失败阶段；完整零样本没有发布凭据，不制造Train/统计receipt。

原候选、登记、Train、当前完整六模型统计、主/临时Tune状态、当前冻结页和原研究页、增长身份/组元数据及编码临时材料共用原128MiB。每次读取前预留仍持有对象，原单位期限与协作取消保持。跨页未持有的正文实际释放，不用重置预算扩大容量。本项未修改领域算术、来源SQL、迁移或worker；模型真正提交仍待c4。

51定向单元94.10秒通过，覆盖旧Tune/统计、候选完整聚合/失败阶段及精确算术；14编译期约束0.43秒通过，包含新准备对象禁止反序列化。5新增专用PG及3项原候选PG、1项实际零实验PG合计9个不同场景分批通过：单个只读连接六模型与旧完整批选择逐字节一致，取消后重复/事实保持；原Train和统计正文未变但提交坐标变化会拒绝旧候选；B1准备仍拒绝B6正文损坏，缺统计/输入页不变成空结果；中途及最终协作检查取消、其他登记及共同空间不足均拒绝且不写进度。实际零实验对全部六模型双准备保持零分母、三个未选择候选及没有伪造收据。跨页/跨批和非空数值选择由原领域合成场景及下述真实13页接线分别验证，实际PG/真实来源的无训练结果不冒充真实拟合。

首次PG预算场景错误沿用拟合阶段8MiB剩余额度，而Tune在6样本夹具中可合法完成，导致该测试失败；现改为4MiB并实测原Train单独通过、叠加Tune/统计共同空间明确拒绝。没有变更生产预算或放宽断言；原3通过/1失败日志及最终专项通过日志全部保留在`.local/m4-comparison/tuning-preparation-20261127/`。fmt、最终锁文件all-target Clippy及OpenSpec strict通过；统一脚本自动收集新PG模块，未宣称全套统一检查或CI已完成，阶段4.8继续负责。冻结657源码（5修改/2新增），归档SHA256 `1e3c1802a20074056835507885ba057e0649948e1ba13806c06a2a0c8af2cf39`，release指纹`a40186c5db9a6d94bceb7f36ee7f75998a6e63c43bbaedc4a33180e290b2f71d`。

自有schema32副本仍为旧cancelled任务checkpoint7/28，以一个只读连接恢复全部原1644样本/13页/7批×6模型。已验收旧构建f5f3aabd先以完整256行接口生成六模型参照；新应用逐模型先准备原候选，再分别执行两轮实际Tune。两轮六模型准备时间各累计218.483/218.626秒，另单列候选准备耗时（不是单单位时延，也不与上一领域一次共享全部统计的脚本时延混用）。12份完整准备重复一致，各选择与旧构建/上一领域结果逐字节一致；六份原候选正文、全部原发布坐标及页根保持。独立脚本重新计算准备根、选择根和决策根，核对全部样本和三组参数。真实Train/Tune为零，全部TrainingUnavailable/NotSelected，不宣称真实模型拟合、增益或预测有效。

11876旧产物、10107研究/迁移行、47比较/任务行共22030行hash保持，原任务进度/所有权不变，无真实写入或生产部署。完整证据见`.local/m4-comparison/tuning-preparation-20261127/acceptance-proof.json`与`.local/m4-comparison/tuning-preparation-real-20261127/`。下一3.6c4原子提交完整B0/线性模型及Tune，随后预测汇总/worker/入口报告、统计验证、成交模拟和M5按原计划实施。

## 2026-11-30：3.6c4a 模型冻结与数据库完整性验收

本项完成，当前60/72、剩12项。原3.6c4拆成模型合同/数据库完整性a和应用领取/原子提交b，业务范围及原七模型执行单位保持。新增私有且不可反序列化的PreparedComparisonModel，借用原B0或同一候选/Tune准备，保留完整正文、原登记/Train/单位、全部分母、三候选及失败状态；工厂不拟合、不生成发布事实。原登记、Train、准备与编码临时副本共同计入128MiB，并检查取消。

追加0033 comparison_model及完整进度约束，原统计前缀后仅开放连续B0—B6。真实外键绑定原意图、Train、attempt和延期receipt；模型来源/单位、全部输入页及统计发布坐标逐项核对，模型正文及首发布不可修改或删除。缺模型、receipt或Train、跳单位、旧owner、过期、取消以及直接进入预测/成功均拒绝。完整零样本首B0与空Train、receipt0及checkpoint1同事务提交；原训练读取器只为实际零输入增加首B0来源识别，非空仍绑定统计0。SQL验证存储引用/结构与不变量，数值计算仍由原Rust私有准备负责。本项PG写模型采用明确的存储合同测试事务，应用端口仍由3.6c4b实现。

6新增PG加1项扩展零实验通过（112.04秒），原统计持久化/恢复13项PG通过（317.09秒），合计20不同专用PG。覆盖七模型完整保存及重复读取、事务缺口回滚、全部候选/分母缺失、错原来源/参数、不可变、旧schema32统计前缀兼容升级两次及零样本发布后恢复。数值失败存储场景明确为synthetic注入的缩放失败，原恢复入口必须拒绝其为实际页计算；仅用于证明存储保留同一失败及拒绝假选择，不冒充真实溢出。32定向单元（185.53秒）与15编译期约束（0.16秒）、fmt、锁文件all-target Clippy、release构建及OpenSpec strict通过；统一入口自动收集新PG模块，完整统一检查仍待4.8，不宣称CI已运行。冻结660源码，5修改/3新增，归档SHA256 `bb631e468d12dff46424de23ac98d219f647c2fe1dd8b5e73139a672be2bdeb1`，release指纹`52d80fa85dd69be5cb4a1916012663000ee09e6cff226d061b199f3629dd70f6`。

真实自有副本于2026-11-27先保存schema32备份并完成0033升级和迁移工具重复；原流程在B0核验后中断，旧日志、备份及输出保留。2026-11-30核对原进程已不存在、该隔离容器已停止，恢复同一container ID后确认schema33、原cancelled checkpoint7/28和模型0行。首接续因容器动态回环端口变化连接失败，前后22030行保持，失败证据保留；读取实际端口后用独立私有连接配置恢复，产品代码/依赖/构建文件均未改变。接续在同一已升级库再次执行迁移工具两次（不重复运行0033 SQL），随后关闭写连接，仅用一个只读连接核验全部来源和模型。

真实1644样本、13页、7统计批的七模型完整准备与双冻结累计297.669秒；14份模型文件两轮逐字节一致，独立重算全部模型根。嵌入的B0/六模型候选/Tune准备与之前已验收完整正文逐字节保持，原Train和所有批发布身份保持；真实Train/Tune为空，各线性模型仍NotSelected，不授予训练或增益资格。模型表仍0行，原任务checkpoint7/28、取消状态保持。11876旧产物+10107研究/迁移行+47比较/任务行共22030原行hash全部不变，另增加一条0033迁移记录。schema32备份391274777字节，SHA256 `3fae5ad2876d22d58c36b4cc0e722fcba39139461a4be3c709a69ea54793a2bf`，已检查归档目录；本项未执行该备份恢复，不冒充4.7b完整恢复验收。

证据：`.local/m4-comparison/model-storage-20261127/acceptance-proof.json`、源码/文档diff与定向日志；真实接续在`.local/m4-comparison/model-storage-real-20261127/resume-port-20261130/`，原中断和端口失败目录均保留。下一3.6c4b模型领取/原子提交；预测汇总、完整worker、入口报告、统计验证、成交模拟及M5继续按原计划。生产M2/schema22未改动。

## 2026-11-30：3.6c4b 模型领取与原子提交验收

本项完成，当前61/72、剩11项。新增ComparisonModelRepository实际领取/提交端口，以内部ClaimScope区分普通任务、指定比较统计和指定比较模型；领取范围之外不消耗attempt，仍复用原数据库时钟、期限/重试预算、构建身份及代次。模型正文从原私有准备借用，写锁前计量完整请求/头部、Train、模型、编码及SQL参数副本，并显式扣除调用方仍持有的额外空间，保持原128MiB。短事务检查实际owner、未结束attempt、原登记完整正文/时间/数量以及Train；再次核对全部输入页目录和线性模型原训练/统计发布坐标。完整模型、receipt及checkpoint原子保存；零样本首B0连同空Train提交。同单位重复仅对当前有效owner与相同完整正文返回原进度，旧owner即使正文相同仍拒绝。提交后不查询网络来确定成功，没有新增迁移、外部调用、自动重试或worker分发。

7新增专用PG及原空来源回归合计8项通过（116.63秒）；6原统计持久化+4历史恢复场景通过（117.82秒）；6原M1任务场景通过（19.33秒），共24不同PG。覆盖完整七模型/并发同owner重复/响应丢失重试、领取竞争、收据失败全回滚、空Train首发布、过期与新owner接管、取消/期限/构建不符、原发布坐标变化在首次及重复提交均拒绝、同根不同正文拒绝及共享预算。原统计前缀/普通任务/历史父子任务、回收上限之外的到期与attempt预算保持。没有领域算术修改；15编译期约束0.48秒、fmt、锁文件all-target Clippy、release构建与OpenSpec strict通过。本项没有把旧全套测试数量当作当前全套验收，阶段4.8仍负责统一入口。

初次把新增零样本模型场景串入既有全功能空来源测试，出现默认栈溢出并中止该轮（已通过五项不能代表该轮通过）。新增合同移到独立专用PG，使用同一真实空来源构造路径，原测试恢复为前一验收版本的逐字节原文，全部既有断言保持。新增空模型合同future实测26720字节；两条独立空来源测试和其余新测试在原默认栈下共同通过。没有提高栈、降低断言或为测试改动产品运行时。初轮失败和最终8项日志保留。

冻结663源码，6修改/3新增，归档SHA256 `cdaada56efd293481447b3a38e1f6a8a766d8e44918d6a6f436621f970f1169e`；release指纹`7151d3c80df2d4aab1318da139c048895baaad9cdf297d8a0b342ab521c25bba`。真实验证使用自有schema33副本的新任务`e251793b-c0c7-41bd-8ad5-fea288515a0a`，不修改旧cancelled任务。完整读取原1644样本13页并保存新登记，耗时164.315秒；逐页原特征/选择/研究正文、完整七统计批及七模型领域结果与前次验收保持。新job/header/页封存及实际发布身份独立生成，不声称不同任务的审计根相同。

实际端口提交1份Train、7统计批、7模型和14收据。统计使用代次1，释放后由代次2提交B0，再释放并由代次3接续B1—B6，原Train及B0首发布身份保持。各模型完整准备累计319.774秒、提交端口累计0.918秒；每单位重复返回同一进度，旧owner重复明确拒绝。两连接池中沿原5秒心跳、30秒租约保持实际存活，三段心跳次数为[2, 1, 61]，未延长生产租约来绕过恢复。验证脚本调用真实端口及原心跳，不冒充3.8完整worker接线。七模型后仍为14/28前缀，模型/统计入口均不领取预测单位；取消保留所有完整模型/收据，重复登记返回同一任务。真实Train/Tune为空，仍未选择，不授予训练或预测有效性。

11876旧产物、10108研究/迁移行（含已应用0033）及47原比较/任务行共22031原行hash保持，原0033迁移记录也完整一致。新模型完整正文、全部原统计引用和三个发布代次已独立核对，模型根独立重算；证据见`.local/m4-comparison/model-persistence-20261130/acceptance-proof.json`和`.local/m4-comparison/model-persistence-real-20261130/`。下一3.7预测批与最终汇总，随后完整worker、入口报告、统计验证、成交模拟和M5。生产M2/schema22未部署。


## 2026-11-30：3.7a1 原模型实际发布核验

模型实际发布核验3.7a1已验收（9新增/23不同专用PG、16编译期约束及fmt/Clippy/strict通过；真实1644样本13页七模型原正文逐字节一致，准备累计284.565秒，两轮发布核验累计0.503/0.520秒，单连接只读、旧构建/取消后原代次及22078原行保持）。当前62/77、剩15项。原3.7按发布核验/完整模型恢复、预测准备/提交及汇总准备/封存拆为六项（72→77），原业务范围及776单位上限不变；3.7a2以后继续逐项验收。

同一原登记、完整Train及不可外部构造的模型准备进入单连接REPEATABLE READ只读快照。复用原Train/统计的完整编码、请求/头部/进度、实际首发布及attempt/receipt时钟检查；抽取原模型提交来源坐标SQL供读写共用，SQL含义和提交顺序保持。逐完整模型正文/字节、原全部页根、原Train/统计发布坐标与物理模型首提交核验；原代次/owner保留，缺失、同根异正文、错来源或未来时钟明确拒绝。共有128MiB包含借用原模型、登记/Train、完整编码/驱动副本和调用方预留，只返回固定发布元数据。

9项新增实际PG覆盖七模型完整原提交、两代模型来源、重复/取消后的单连接只读、同根等长正文损坏、字节数损坏、登记/Train/页根损坏、attempt owner与起止区间、receipt与仅未来时间、模型/Train/receipt/attempt缺失、线性模型来源提交时刻改变、跨登记/Train及共享预算拒绝；完整零输入的七模型必须逐项实际提交，不能生成虚假Train或统计receipt。原7项模型原子提交和7项统计恢复回归一同通过，共23个不同PG场景。原始零样本大测试及默认栈未修改。本项没有数值算法变化，不复用旧385/760数目作为新构建全量通过证明；阶段统一检查仍由4.8执行。

首轮日志保留6通过/2失败：测试将B0十六进制字符串种子误读为整数，以及只改输入摘要列被原数据库正文一致约束先行拒绝。修正为等长种子字符串变更及协调输入正文/列的故障注入，保留关键拒绝断言；最终23项全部通过，不削弱数据库规则或屏蔽测试。

真实只读验收使用schema33专用副本中旧构建`7151d3c80df2d4aab1318da139c048895baaad9cdf297d8a0b342ab521c25bba`的已取消任务`e251793b-c0c7-41bd-8ad5-fea288515a0a`。新构建`9bc6ee16abbd3f74d8467380f4bcfd7a2d4f42e27da86d7729ad8413842f44af`重新核验原完整Train及七模型准备，完整模型字节与前次已存文件完全一致；每模型两次返回的发布凭据完全一致，B0为原generation2，其余六模型为原generation3。物理模型/receipt/attempt完整行与原文件独立比较，11876旧产物、10108研究/迁移及94比较行共22078行前后hash一致。真实Train/Tune仍为空，各选择保持not_selected；此项不宣称完整七模型运行时恢复、有效预测或完整比较任务已完成。无迁移、无生产部署，原14/28比较前缀保持。

代码与验收证据：`.local/m4-comparison/model-publication-20261130/`中的`source-manifest.json`、`source.tar.gz`、`final-source.diff`、`pg-first.log`、`pg-final.log`、`doc.log`、`fmt.log`、`clippy.log`、`openspec.log`、`acceptance-proof.json`；真实来源/重复/全部原行证据：`.local/m4-comparison/model-publication-real-20261130/`。


## 2026-11-30：3.7a2 完整七模型恢复

完整七模型恢复3.7a2已验收（6新增/14不同专用PG、8定向单元、18编译期约束及fmt/Clippy/strict通过；真实1644样本13页完整恢复两轮63.096/62.668秒，七模型完整数值/选择/原发布及重复结果逐字节一致，22078原行保持）。当前63/77、剩14项，下一3.7b原128行预测批准备。恢复只提供完整原模型计算输入，不发布预测、不推进原任务14/28前缀，不替代公开视图或完整worker；无迁移、无生产部署。

恢复一次实际Train及首发布，独立准备/核验B0，再逐原统计批共用完整六模型统计正文与实际发布，各自调用原Aggregation和固定三λ求解。Tune阶段每批完整统计再核验一次，每个原128行页供六个原Tune构建器分别计算；只保留当前统计批和当前页，原资格、样本顺序、全部失败/排除及分母保留。所有原准备逐项通过a1实际模型发布核验后才返回私有、不可反序列化的完整七模型对象，后续预测可复用其数值。原调用方保留、Train/B0、六模型聚合与候选/Tune状态、当前批/页和编码/数值临时材料共用128MiB，统一受原单位期限和协作取消限制。

仅抽取已有候选/选择封装及聚合器给实际新消费者，原单模型端口和数值算法保持。结构调整前8项定向单元73.15秒/8项PG149.53秒，抽取后同8项单元73.05秒/同8项PG157.59秒通过；最终构建再次通过8项单元70.52秒和原8项PG154.69秒。单元包含非空完整矩阵/拟合、未来标签不改变训练、独立缩放/统计/聚合数值失败和完整零范围。初次基线命令将多个测试过滤器放在cargo参数区而报参数错误，未执行测试；已改为测试程序参数并保留失败日志，不能算通过。

6项新增PG125.03秒通过：完整七模型正文与原物理记录一致、两代原模型/取消后的单连接只读和重复；每页固定5次读取、统计完整核验每批2次、Train一次及七模型发布检查；合法但未完成模型前缀不能返回部分结果；末尾B6同根正文损坏、原统计其他模型损坏和跨登记拒绝；即时/中途取消、调用方预留及共同聚合预算失败保持原事实；完整零输入要求真实七模型，无假统计单位或receipt。共14个不同PG场景；未将前后重复运行累加为更多场景。18项编译期约束、fmt、锁文件all-target Clippy及OpenSpec strict通过，阶段全量检查仍由4.8完成。

新构建`bb981495e0af23d122eea198be642cfddc398cf27ac98f7c56a3845e060d9746`对原schema33已取消旧构建任务`e251793b-c0c7-41bd-8ad5-fea288515a0a`完成两轮恢复，分别63.096/62.668秒，每轮含实际Train、原13页/7统计批与七模型。实测65次输入页读取、14次完整统计发布核验、7次模型发布核验；完整恢复对象及七模型重新冻结正文逐字节一致，全部原Train/模型发布与前次已验收文件一致，B0保留generation2，其余六模型保留generation3。11876旧产物、10108研究/迁移和94比较完整行共22078行hash前后及与上一轮验收保持一致。真实Train/Tune仍为空、选择保持not_selected；不能将成功恢复视为已验证预测或统计增益。

代码、前后回归及证明：`.local/m4-comparison/model-restoration-20261130/`中的`extraction-proof.json`、`source-manifest.json`、`source.tar.gz`、`final-source.diff`、`unit-before.log`、`unit-before-corrected.log`、`pg-before.log`、`unit-extraction.log`、`pg-extraction.log`、`unit-final.log`、`pg-first.log`、`pg-final-regression.log`、`doc.log`、`fmt.log`、`clippy-first.log`、`openspec.log`、`acceptance-proof.json`；真实两轮完整对象/模型正文/原发布与全部行证明：`.local/m4-comparison/model-restoration-real-20261130/`。


## 2026-11-30：原128行预测批准备（3.7b）

原128行预测批准备3.7b已验收（5新增/57定向单元、5新增/15不同专用PG、19编译期约束及fmt/Clippy/strict通过；真实1644样本13页×七模型两轮23.168/23.077秒，全部原逐行输出与旧构建逐字节一致，22078原行保持）。当前64/77，剩13项；下一3.7c预测批原子提交，再接续完整汇总、worker和入口报告；统计验证、成交模拟及M5继续按原计划推进。

- 输入仅接受同一实际登记与完整恢复模型，借用七模型及首发布坐标。每单位只读当前原冻结页及原研究发布，不重复扫描训练/统计或重拟合。私有Serialize-only批绑定完整模型集合、原页/单位/政策/原序，逐样本保留七模型、B0双控制、原标签/隔离、全部输入排除和事件资格。
- 缩放/统计/聚合的完整模型准备失败现在有独立触发表达：原阶段、批号、错误和候选/Tune根保持，触发unknown、无默认分数；非数值失败拒绝。失败值类型移入领域并从原应用路径重导出，旧序列化与数值算法保持；原检测统计兼容此失败组件，其他模型计数不变。
- 完整模型、当前页、累计输出、数值/编码临时空间与调用方预留共用原128MiB；每样本七模型合计仍限1MiB，原300秒时限及逐模型停止检查保持。零样本没有预测单位，不造空页/收据；本项没有SQL、迁移、发布或checkpoint推进。

验证证据：`.local/m4-comparison/prediction-preparation-20261130/acceptance-proof.json`。

- 冻结671文件，9修改/2新增，源码包SHA256 `812b9dfa18f3d1d876c88930464db0744021f674c820fdf9e9b7558821666f58`，release构建 `90def743db5f1ab69d2a887b92f4260ba7fd2aba979979f2e53077512f085409`。新增5领域场景及原阈值/检测/延迟共46项、原候选准备/精确算术11项通过；19编译期约束、fmt、锁文件all-target Clippy及OpenSpec strict通过。不是旧760项或完整阶段4.8检查的替代。
- 新5专用PG和原10专用PG，共15个不同场景通过。包含Common/Detector全部原样本/八组件、原领域逐行对照、独立重复/规范根/实际模型发布、单连接只读、外来登记/错误单位、调用方停止、共享容量、取消后保持、模型恢复后的输入/原研究正文损坏拒绝及零样本无虚构页。
- 初次PG编译引用了不存在的Cancelled枚举，已改用原WorkTimeout停止合同；首次实际运行3通过/2失败分别为新Detector夹具复用比较intent_key，以及损坏注入未同步原数据库partition_eligible列而被CHECK先拦截。已使用独立意图、同步测试列与正文后验证读取拒绝，没有关闭CHECK或改变业务断言。真实辅助程序的切片二次引用编译错误也已修正，失败日志全部保留。

真实隔离只读验收：`.local/m4-comparison/prediction-preparation-real-20261130/summary.json`。上一个已验收构建先独立计算全部原逐行触发（旧二进制及依赖hash保留），新构建再运行13原页×七模型两轮，累计23.168/23.077秒；全部1644样本、11508模型行、13152检测组件与旧构建逐字节一致，完整新准备批重复也逐字节一致。每轮预测仅13次页读取，Train/统计/模型发布只在完整恢复时核验；单连接只读并保留旧构建/已取消原任务身份。

全部原11876旧产物、10108研究/迁移行、94比较行共22078行逐行hash保持，schema33及原14/28任务前缀不变。真实36已知/1608未知，Train/Tune为空、六线性模型未选择，所有实际触发仍unknown，不代表预测有效。生产M2/schema22未部署；下一3.7c才实现预测原子提交。


## 2026-11-30：预测批原子提交真实验收发现触发器容量问题（3.7c实施中）

当前仍64/77、剩13项，3.7c未验收。原子提交实现与11新增/9原PG、46定向单元、19编译期约束、fmt/Clippy均通过；首冻结构建`973762c85388ea8d32e884e1f2ec6014180aa69e4446be787a9b3537cb243a51`真实登记1644样本/13页、7统计批与7模型完整提交，模型与旧数值一致，但第一个128行预测批的INSERT在`guard_comparison_prediction`超出原5秒语句预算（57014）。全部预测写入回滚，仍14/28，0预测批；不能用小样本PG通过替代真实完成。

只读诊断确认冻结头部约4,267,233字节，循环896次读取同一轨道字段超时；一次提取后循环耗时11.746毫秒。128次重复复制2MB特征/0.77MB选择数组耗时1393.619毫秒，单次并行遍历为36.391毫秒。0035只预提取不变标量并按同序遍历原数组，保留原逐行/七模型/失败/阈值/来源核验，长度不匹配仍拒绝；原5秒/容量限制不增加。0034已应用，使用追加迁移保留原checksum，不能改写历史迁移。

证据：`.local/m4-comparison/prediction-persistence-20261130/guard-fix-progress.json`、`guard-diagnosis.json`及`.local/m4-comparison/prediction-persistence-real-20261130/validation.log`。原源码冻结与检查保存在`before-guard-fix`，不冒充补强后构建；隔离副本schema34和失败任务保留，升级前备份及原22078行保持证明齐全。完整128行/大头部回归和补强后的真实13页提交继续验收，生产M2/schema22未部署。


## 2026-11-30：预测批原子提交（3.7c）

预测批原子提交3.7c已验收（12新增/21不同专用PG、46定向单元、19编译期约束及fmt/Clippy/strict通过；真实1644样本13页×七模型完整提交、重复与换代接续，准备/提交/重试累计15.978/13.674/8.396秒，原逐行输出逐字节一致、22127基线行保持）。当前65/77，剩12项；下一3.7d完整预测账本的检测/延迟汇总，再接续最终封存、worker和入口报告；统计验证、成交模拟及M5继续按原计划推进。

- 追加0034预测批/七模型引用表，物理绑定原输入页、模型、attempt和receipt；完整批、七条模型引用、收据与checkpoint同事务提交。专用领取仅消费下一个预测单位，普通worker仍不领取比较；零输入保留七模型而没有虚构预测单位，Summary仍未开放。
- 提交接收实际登记、完整恢复模型与私有预测准备对象。持有写锁前复读当前原页，完整登记/模型/输入/输出及编码共享128MiB；短事务核对完整Train/七模型正文、首发布时钟、原页与研究来源。即使根未变，正文/发布改变也拒绝，包括重复分支。已结束、过期、取消或旧owner不能写入；提交后直接返回本事务确定的进度。
- SQL保留每原样本七模型/B0双控制、原隔离/标签/选择/排除和失败来源；阈值以原十进制比较，不复制领域拟合器。固定前缀缺批、缺模型引用、缺收据或非法推进都回滚，不以成功行数缩减原分母。

证据：`.local/m4-comparison/prediction-persistence-20261130/acceptance-proof.json`。冻结676文件，5修改/5新增；源码包SHA256 `0f154e371861d05ed0eca066d11c32b6b52929bd72f2207f315819f44d631fec`，release构建 `ba4d1cd309eab27ec21d57d233292fd0b9f468a931896ffcd4665903173c7d14`。12新增与9原回归共21个不同专用PG通过，46原触发/检测/延迟单元、19编译期约束、fmt、锁文件all-target Clippy及strict通过；不替代完整阶段4.8检查。

专用PG覆盖并发领取与重复提交、引用/收据失败整批回滚、过期换代/旧owner/结束/取消/截止时间、尝试预算跨阶段保持、错误构建/外来登记/容量、完整七引用与收据/进度约束、原行/阈值/模型发布/候选集合篡改、原输入/Train/模型同根正文及实际时钟在首次与重试时变化、持久预测同根正文损坏、零输入与28位十进制阈值边界。首次迁移解析错误由PL/pgSQL条件中的CASE括号修正；下一轮6个失败均发生于夹具已主动释放三阶段却仍使用默认三次尝试预算，现于登记前声明六次预算并独立验证三次耗尽仍拒绝。产品默认预算与原业务断言均保持；失败日志保留。真实首128行曾触发原5秒SQL上限，诊断锁定4.27MB头部重复解压与输入数组逐行复制；0035只将不变字段和同序数组提取一次，原核验与超时保持。新增完整128行/结构化压缩大头部回归在同一真实PG先恢复0034函数并确认57014，再使用0035通过所有约束，回滚测试填充后经实际端口提交完整首批及尾批；两次辅助动态SQL编译错误也已修正并保留日志。首次回归的随机填充不可压缩，旧函数未超时；独立探针确认结构化压缩内容的差异后，夹具增加实际压缩比例断言，保留原5秒上限和旧失败/新通过的同场景验证。

真实验收：`.local/m4-comparison/prediction-persistence-real-20261130/scan-fix/summary.json`。首次真实验收已升级33→34并保留失败现场；取消失败任务后重新备份隔离库，以最终冻结构建执行34→35升级和重复迁移，原迁移行与22127基线行保持。新登记完整1644样本/13输入页，7统计批、7模型原正文和旧数值一致；13页累计准备/首次提交/重复分别15.978/13.674/8.396秒，11508模型行/13152组件逐字节等于上一已验收构建。预测中途第6页后释放并换代，旧owner拒绝、新owner从第7页接续；最终13批、91模型引用、27收据，任务在Summary前取消后正文/引用/收据保持。原统计/模型分别保留实际1/2/3代，预测保留4/5代，原14/28任务不改写。

全部11876旧产物、10109研究/旧迁移行及142旧比较行共22127基线行逐行hash保持。相对最初22078行仅追加0034与失败任务48行；失败任务的job/第4次attempt由原取消端口终止，统计、模型和收据完整保留，不改写原产物。0034及0035均为本项追加迁移。真实36已知/1608未知、Train/Tune为空、模型未选择、实际触发unknown保持，不代表已验证预测。生产M2/schema22未部署；最终汇总、完整worker与入口报告按后续任务继续。

2026-11-30实施前拆分：3.7d按实际预测发布核验d1与完整汇总d2拆分，总数77→78，当前65/78、剩13项。原业务范围、执行单位与全部分母保持。


## 2026-11-30：实际预测发布核验（3.7d1）

实际预测发布核验3.7d1已验收（8新增/26不同专用PG分批通过、20编译期约束及fmt/Clippy/strict通过；真实1644样本13页两轮实际发布核验累计8.909/8.807秒，原正文/提交代次及22294行hash保持）。当前66/78，剩12项；下一3.7d2完整检测/延迟汇总，再接续最终封存、worker与入口报告；统计验证、成交模拟及M5继续按原计划推进。

3.7d先按实际发布核验d1与完整汇总d2拆分，77→78；原业务范围、固定七模型/八组件及执行单位不变。新增只读端口接受同一原登记、完整恢复模型及不可反序列化的私有预测准备，复用原提交路径的完整输入重建/共享编码预算，并复用原统计读取的登记和实际发布时钟核验。单连接只读一致快照比较完整请求/头部、Train/七模型正文和原发布、当前冻结输入、完整预测及规范字节，核对七条物理模型引用、attempt/receipt代次与实际时序；模型收据不能晚于预测，预测收据不能晚于读取时钟。缺失、同根异正文、错误引用/代次及未来发布均拒绝；不反序列化自由JSON取得资格，不写入进度或授予新owner。

原登记、模型、当前页、预测、编码及驱动参数共用原128MiB，沿原单位时限和5秒SQL/3秒锁限制。读取完成输入重建后才取得提交快照，单连接不会嵌套等待。只抽取已有登记核验的字符串参数入口、开放模块内部原编码/模型检查以供新消费者复用；原写入和模型/统计读取分别执行回归，领域数值算法及迁移均未改动。

证据：`.local/m4-comparison/prediction-publication-20261130/acceptance-proof.json`。冻结679文件，6修改/3新增；源码包SHA256 `91349793e763c943bf30a8488c88bd2cde8032823c4115ca742600fdd394e7fe`，release构建 `1825740a269f1e1118f499e90d46af98ec80731db056cbd2398ba2e9daeccc32`。8新增专用PG覆盖取消后单连接只读/原物理身份、未发布/外来登记/共同预算、完整正文与规范字节、原输入/Train/模型/登记变化、缺页/引用/模型/收据/attempt/统计、错误引用/owner/代次/时钟、顺序自洽但位于未来的发布、预测早于模型收据。另9模型发布、7统计恢复和2原预测写入回归共26个不同PG分批通过；20编译期约束、fmt、锁文件all-target Clippy和strict通过，不替代阶段统一检查。

失败证据保留：首次测试编译因一处旧夹具调用未包装新元组参数失败；首轮业务测试6通过/2失败，分别是结束时间清空而outcome未清空触发原CHECK，以及缺失记录恢复时误向生成列first_sample赋值。两个夹具分别修正配对结束状态和显式非生成列恢复，原数据约束及拒绝断言不变；两个失败场景各自复验通过，其他6项及18原回归保持有效。源码快照逐项证明产品代码未随夹具修正变化，最终Clippy再次通过；不把首轮失败记为全绿。

真实验收：`.local/m4-comparison/prediction-publication-real-20261130/summary.json`。在原已取消的27/28任务上以不同构建、最大1连接和default_transaction_read_only=on恢复完整七模型；模型完整正文与原构建逐字节一致。完整模型恢复45.757秒，13页准备累计16.083秒，两轮实际发布核验累计8.909/8.807秒；1644原样本、11508模型行、13152组件完整准备正文均等于上一已验收持久结果。逐页核对实际owner、原第4/5代、提交/收据时间和原构建；两次发布元数据逐字节一致。

全部11876旧产物、10110研究/迁移、204比较与104预测/模型引用共22294行hash前后保持；无新增迁移或数据库写入，schema35和27/28前缀不变。真实36已知/1608未知、Train/Tune空、未选择与unknown保持；生产M2/schema22未部署。完整检测/延迟汇总仍3.7d2，实际读取核验不代表最终比较已封存或预测已验证。


## 2026-11-30：完整检测/延迟汇总准备（3.7d2）

完整检测/延迟汇总准备3.7d2已验收（2新增/48定向单元、8新增/12不同专用PG、21编译期约束及fmt/Clippy/strict通过；真实1644样本13页两轮完整汇总120.982/121.551秒，检测/延迟与旧算法逐字节一致，22294原行hash保持）。当前67/78，剩11项；下一3.7e最终汇总原子封存与终态，再接续worker和入口报告；统计验证、成交模拟及M5继续按原计划推进。

新增私有、仅可序列化的完整汇总准备类型；整项先恢复一次实际Train及七模型，再按固定原页顺序执行三次有界读取：完整样本时间/发布清单、原检测聚合、原片段相对延迟。每次均重新准备当前完整原输入并通过3.7d1核对实际预测正文/七物理引用及发布时钟，后两次还须与第一次实际发布完全一致；不以hash清单替代正文，不接受独立JSON授予计算资格。只持有当前完整页及必要元数据/聚合器，完整原日、四段、范围外和八组件分母保留。零输入仍核验实际Train/七模型，保留原日/分段零计数且不制造预测页。没有独立事件起点时仅有相对检测延迟，不声称事件提前量。

完整恢复、三次扫描和最终构造共用原300秒时限及取消检查。原128MiB计入登记/七模型、元数据、当前页、输入/编码与聚合状态；检测器在复制完整样本元数据和分配逐日计数前扣除调用者保留量，延迟聚合计入自身所持材料及原子更新副本。自查补充最终metrics构造、规范JSON与编码同时存在的保留量，未提高预算；最终8项PG及真实全量使用补强后的冻结构建，之前源码/日志独立保留。原领域计算、排序和业务输出不变，无SQL/迁移、最终收据或任务终态写入。

证据：`.local/m4-comparison/summary-preparation-20261130/acceptance-proof.json`。冻结681文件，7修改/2新增；源码包SHA256 `2628f42a363343a6fa8e79d50d4f81c670ac0913a6b98abf2e03462b9db57f68`，release构建 `f405e47cfc95fe15398fad3189a3a0963a9abfb7fa06289cb89d62bb33a995a4`。原46项检测/延迟单元先通过，新增2项共享预算/所有权计量回归后48项通过；4项原实际检测绑定PG通过。新增8项PG覆盖单连接只读/取消后完整重复、零输入及实际模型缺失、未来收据、延迟阶段引用缺失、三次扫描混发布、未实际发布、共享容量/取消，以及完整128行首批加非空尾批，缺尾拒绝且补齐后全部分母一致。最终8项通过，加原4项共12不同PG；21编译期约束、fmt、锁文件all-target Clippy、strict通过，不能替代最终阶段统一检查。

真实旧算法参考在产品编辑前链接上一已验收构建 `1825740a269f1e1118f499e90d46af98ec80731db056cbd2398ba2e9daeccc32`，从原完整来源/七模型重建原检测及延迟账本；参考耗时118.237秒。辅助参考程序初次编译访问了私有构建字段，改用既有序列化头部并明确集合类型后编译通过；未开放产品私有字段，失败日志保留。最终新构建使用最大1连接及default_transaction_read_only=on读取同一已取消27/28任务，完整1644样本/13页/八组件/1644片段两轮汇总与旧参考逐字节一致，两轮完整准备正文也完全一致；13实际发布均保持原第4/5代身份和旧构建。检测正文208243字节、延迟正文17946097字节；原算法对照和两轮结果位于`.local/m4-comparison/summary-preparation-real-20261130/`。

旧参考及新准备两次运行前后，11876旧产物、10110研究/迁移、204比较、104预测/模型引用共22294行hash均保持；schema35、原27/28进度不变，生产M2/schema22未部署。真实36已知/1608未知、Train/Tune空、模型未选择、全部预测unknown及无事件起点保持。本项只完成汇总准备，最终不可变封存/终态继续3.7e，完整比较worker及入口报告尚待交付。

2026-11-30实施前拆分：3.7e按最终汇总数据库完整性e1与实际领取/原子提交e2拆分，78→79，当前67/79、剩12项；原Summary执行单位及业务范围不变，生产M2/schema22保持。


## 2026-11-30：最终汇总数据库完整性（3.7e1）

最终汇总数据库完整性3.7e1已验收（9新增/14不同专用PG分批通过、fmt/Clippy/strict通过；隔离副本升级schema36，真实1644样本13页双汇总170.798/171.271秒与原正文一致，完整结果及7模型/13预测引用的事务内存储与回滚通过，22294旧行hash保持）。当前68/79，剩11项；下一3.7e2最终汇总领取/原子提交，再接续worker和入口报告；统计验证、成交模拟及M5继续按原计划推进。

原3.7e按数据库完整性e1与实际领取/原子提交e2拆分，78→79，完整最终Summary单位及业务范围保持。追加0036建立不可变汇总、七模型引用与全部预测页引用，物理外键绑定原Train、模型、预测批、attempt及同单位receipt。只允许原最后单位的有效owner插入，完整来源发布、原登记、来源日、四段及范围外、八组件、片段分母与来源时钟必须一致；数据库核对结构及关联，不重写领域学习、指标和延迟算法。结果、全部引用、收据、进度、成功终态与成功attempt结束同事务成立；任一项缺失则整体回滚，成功后结果/引用不可变，完整零输入必须保留真实七模型且无预测引用。

已有Rust领域/应用代码及0001—0035迁移完全不改；原统计/模型/预测前缀的原约束保留，新增最终成功条件。普通worker及实际Summary领取/提交尚未开放。迁移加法升级，不回填旧任务或改写旧checksum；回退保留新事实并停止新写入，不删表降级。

证据：`.local/m4-comparison/summary-storage-20261130/acceptance-proof.json`。冻结683文件，1修改/2新增；源码包SHA256 `52ab07e483b9b777d5a60003d42f47a309c57cc16ddf4eabb2021f4816374a44`，release构建 `37c9080e689f282a6fc045f8da8e55411140ab4a7f93ccb516dd5ece523347e3`。9新增专用PG覆盖完整成功及不可变、零输入、缺失/变化发布、截断日期/四段/八组件/片段、错owner/过期/取消、错物理引用、缺实际统计/模型/预测/收据或未来时钟、缺结果/引用/receipt/终态/attempt的事务回滚，以及schema35完整预测前缀升级/重复迁移保持。另5项原统计、七模型、预测写入、零样本和汇总只读回归通过，共14不同PG；fmt、锁文件all-target Clippy、OpenSpec strict及引用/最终差异检查通过。领域算法未变，不把上一构建检查总数作为本项新增验证。

失败与修复：首次测试编译因动态SQL字符串不满足SQLx安全字符串约束失败，改为固定六条静态不可变测试语句。首轮存储运行发现SQL日期列day与循环局部变量同名，正常提交和多个反例被42702错误提前中断；定向复现后仅以source_days.day限定列，失败源码/日志保留。修复后8项通过/1项零输入夹具失败；现有主动释放返回queued，夹具误用retry_wait导致RowNotFound。只修正该独立夹具并增加原状态断言，零输入单项复验通过；源码快照证明产品SQL/Rust及其他8项场景没有变化，5项原回归保持适用，最终Clippy再次通过。不能把有失败的整轮日志记成9项全绿。

真实验收在原专用副本先备份schema35，使用最终编译产物执行正式迁移器两次，升级为schema36。随后最大1连接、只读两轮恢复原取消27/28任务，全部1644样本13页完整检测/延迟、实际发布身份、完整结果字节与3.7d2封存正文保持。存储容量试验仅在同一拥有明确归属的隔离副本事务内设置synthetic有效owner，用真实完整准备保存结果、7模型引用、13预测引用、最终收据及成功终态/attempt；显式SET CONSTRAINTS ALL IMMEDIATE验证全部延迟约束，核对完整正文后回滚整个事务。该试验不是生产领取或真实任务已完成的证据，原取消任务及attempt最终完全不变。

完整结果18165525字节，结果插入1386毫秒、模型引用107毫秒、预测引用193毫秒、完整约束检查30毫秒；保留原5秒语句/3秒锁上限。试验及重复读取见`.local/m4-comparison/summary-storage-real-20261130/`，迁移36单独记录；旧11876产物、10110研究/原迁移、204比较与104预测/模型引用共22294行hash前后保持。真实Train/Tune空、未选择/unknown及无事件起点保持；生产仍M2/schema22。实际原子提交、重试恢复和完整真实比较成功继续3.7e2。


## 2026-11-30：最终汇总领取与原子提交（3.7e2）

最终汇总领取/原子提交3.7e2已验收（12新增/18不同专用PG、21编译期约束及fmt/Clippy/strict通过；真实1644样本13页新任务完成28/28，汇总准备/提交170.917/53.438秒，两次成功重试及22295原行保持）。当前69/79，剩10项；下一3.8完整worker分发，再接续入口与中文报告；统计验证、成交模拟及M5继续按原计划推进。

指定任务只在最后Summary单位领取，复用原构建、attempt预算、租约、取消和期限机制。私有汇总对象保留完整模型运行时证明，serde跳过该字段以保持原正文和hash，容量计算显式包含它。提交在写锁前逐批核验实际Train/统计、七模型和全部原输入/预测正文，原统计从完整输入重建并核对各模型原发布引用；不重新拟合、择参或重复三轮汇总。短写事务再次核验实际登记、完整发布前缀和所有权，原结果、七模型/全部预测引用、receipt、checkpoint、成功终态及成功attempt结束同时落地。

成功后的丢响应重试只允许原实际提交owner/代次，并重新核对全部实际来源、完整结果正文/字节数、全部引用及时钟；不新增attempt、不再写入或推进。旧owner在接管前后及新owner成功后均拒绝，取消/释放/过期不能提交。返回值从本次事务中取得，提交后没有额外查询。普通worker仍等待3.8接入，不把内部端口当成完整自动执行或公开比较报告。

证据：`.local/m4-comparison/summary-persistence-20261130/acceptance-proof.json`。冻结686文件，6修改/3新增；源码包SHA256 `55abc93d962cf95fefa473530df87cfa22b8fa040e2d6221798f7284824a3718`，release构建 `bc56a3429ea2c35c7909fc3038eee029ca969a2b3d6d6fa8ebfe5261cb2280b1`。12新增PG覆盖完整并发提交、成功丢响应重试、五种写入失败整体回滚、旧owner接管、取消/释放、领取竞争、预算/异上下文、完整零输入七模型、首次/重试的完整来源变化、结果/引用/收据/未来时钟损坏、末尾再次检查租约、原尝试次数/构建/期限及3秒锁等待上限。另6项原统计、七模型、预测写入和汇总准备/空样本/预算回归通过，共18不同PG；21编译期约束、fmt、锁文件all-target Clippy、OpenSpec strict及引用/最终差异检查通过。迁移0001—0036全部保持，未将旧构建全量检查数用于本项声明。

失败与修复：首次编译暴露私有模块导入及publication字段误作方法，改用汇总自己的共同预算函数和原字段；新增attempt边界测试的i32/u32比较统一为无损i64比较。9项基础PG首次通过后，独立统计正文反例证明原提交仅核对模型保存的统计发布坐标，未识别同hash正文破坏；原失败日志保留，随后增加完整逐批统计正文恢复和原引用核对。该反例在首次提交和成功重试均通过，修复后10项及最终完整12项PG全部通过；没有放宽容量、语句/锁、单位时间或业务断言。

真实验收在同一归属已核验的隔离schema36副本先保存完整备份，再新建当前构建比较任务；原完整1644候选、13输入页、7统计批、七模型、13预测页与91模型引用全部实际发布。按原登记6次attempt预算先后接续统计、模型和预测，再以第6代实际Summary所有权完成28/28，完整1结果/7模型引用/13预测引用与28收据及成功attempt同时存在。汇总准备170.917秒、实际提交53.438秒，合计仍在原300秒单位预算内；两次成功重试分别52.868/52.626秒，完整任务/attempt/receipt/结果与引用逐行保持。结果18165525字节，全部检测/延迟与旧完整算法的完整正文逐字段一致，原输入数值、模型结果和逐行预测亦保持。

真实证据见`.local/m4-comparison/summary-persistence-real-20261130/`。旧11876产物、10111研究/含迁移36、204比较及104预测/引用共22295行hash保持，原取消27/28与两份14/28任务不恢复、不改写。真实Train/Tune空、未选择/unknown及无事件起点的限制保持；完整功能执行成功不证明模型已拟合或预测有效。生产仍M2/schema22，备份文件存在不代表本项完成恢复演练，完整比较备份恢复继续4.7b。

### 3.8 完整worker实施中记录（2026-11-30，历史）

普通M1领取及分发已接入固定比较计划，复用原统计、七模型、预测和汇总准备/提交；每次attempt恢复原登记，预测阶段复用实际七模型，进入汇总前释放。逐单位仍由原超时future拥有，准备阶段优雅停止可释放，已进入发布则完成有界单位。没有修改迁移或部署生产。

新增真实PG反例复现取消与受限读取失败竞态：读取先于下次心跳失败时，原通用worker返回ownership_lost，即使相同代次已被取消。现在工作和心跳两个退出路径统一核对同代次实际终态；新代次完成也不能被旧worker冒认为自身成功。接管前后及接管成功后的旧worker拒绝均已核验。原阶段禁止普通领取的临时断言随完整分发移除，专用领取的阶段边界和所有权断言保留。

证据目录`.local/m4-comparison/worker-20261130/`：改前12项PG通过181.57秒；改后`pg-third.log`为20通过/1失败291.18秒，该失败是测试在最终failed状态仍试图更改next_run_at，被不可变约束正确拒绝，修正后单项`pg-timeout-final.log`通过7.36秒，并在`pg-additional.log`的5项全部通过中再次覆盖54.74秒。合计25个不同PG场景通过，其中9项新增。覆盖完整/零样本、普通领取竞争、租约接管、实际future强制中断、超过初始租约的持续心跳、优雅停止、取消、超时耗尽、输入损坏和可重试提交失败。35项原训练/统计/拟合/触发及数值失败定向单元通过71.58秒；fmt、锁文件all-target Clippy及OpenSpec严格校验通过。

首轮9项PG的3处失败完整保留：取消竞态为上述产品修复；心跳用例原3.5秒锁等待超出既有3秒锁预算，改为真实SQL延迟并保持5秒语句上限，证明租约确实延长；1秒单位预算的超时用例改用真实空范围登记，使超时发生在所测worker读取阶段。第二次命令参数格式错误未执行测试，日志独立保留。Clippy首次指出大枚举，采用Box保存汇总正文；一次自查尝试提前释放模型准备，被原借用寿命约束拒绝，已恢复原借用实现并核对688个冻结文件hash一致，没有增加Clone或放宽预算。对应失败日志不视为通过证据。

当前仍69/79，3.8保持未勾选。真实1644样本的完整worker执行/进程中断接续、数值失败贯通和最终本项复核继续实施；现有35单元覆盖数值失败与样本不足的计算/触发区别，不冒充真实市场拟合或完整worker数值失败验收。尚未生成本项release真实验收构建；生产M2/schema22和原隔离schema36数据保持。全系统剩余量及低置信度工期见[估算](../remaining-work-estimate.md)。


### 3.8 完整worker验收（2026-11-30）

3.8现已完成，比较70/79、剩9项，下一4.1固定比较视图与模型读取。最终源码冻结689文件，12修改/3新增；归档SHA256为`8ebe08ac9fe7d2dabd21aeb88dc55ce6c15e264ed86de465437df2321a511cff`，release构建为`d742fb4ce2ae8a4d01a7f1016783d7ba45640078f4635357e7f53ecb7d266c4d`。本项实现及取消竞态修复沿上节，模型正文继续借用原完整准备，未复制或放宽容量。

数值贯通新增专用PG用原始合成行情0.01→4×10²⁶生成成熟Train收益，实际B0求和产生numerical_failure；不注入模型状态、不修改封存正文或时点资格。验证同一任务保存七模型、全部逐行预测和八个检测组件，均值失败完整保留到预测与最终汇总，独立随机控制仍可用，重复执行完整事实不变。初次float8源输出科学计数法被原精确十进制输入合同拒绝，造成无有效训练池；诊断日志保留。合成源OHLC列改用numeric输出普通十进制后，原接入校验未变，原样本资格核验及实际失败路径通过；不据此声称真实float8来源支持极端价格。该数值场景与完整空样本/真实样本不足分别验收。

最终`pg-numeric-final.log`三项全部通过49.05秒，结合上节证据共10新增/26不同PG；35定向单元及21编译期约束通过。最终fmt、锁文件all-target Clippy（24.18秒）、严格OpenSpec、引用及差异审阅通过。原中间编译/夹具失败均保留，不将失败套件的退出状态当通过；相关成功场景和修正后单项/组合均逐项列入`.local/m4-comparison/worker-20261130/acceptance-proof.json`。没有沿用760项旧全量检查数，统一完整检查仍按4.8执行。

真实任务`9a3f6bbc-3f8e-42e8-8429-5b665cc5dd2b`在归属核验的schema36副本新建，保留原3次attempt、30秒租约/5秒心跳、300秒单位及86400秒总期限。登记207.953秒，首统计单位真实提交后对本任务进程发送SIGKILL；等待数据库连接关闭及原租约自然到期，没有UPDATE租约/进度/期限。第二次attempt使用真实普通worker恢复817.929秒后完成28/28，首3行Train/统计/receipt原提交代次及完整正文保持。全部28个实际单位耗时均小于300秒，最慢最终汇总193.018秒；恢复阶段765次数据库观察的租约均有效，观察到的最大心跳间隔5.661秒。

完整产物为1 Train、7统计批、7模型、13预测页/91模型引用、28收据、1结果/7模型引用/13预测引用。原1644行输入数值、全部统计/模型结果、逐行预测和完整检测/延迟与旧算法一致；成功后再次运行worker不创建attempt或改变事实。完整来源仍使用FrozenEvidenceOnly，未重读外部行情/新闻。实际Train/Tune空、未拟合/未选择及unknown保持，此次成功不证明预测有效。

真实证据`.local/m4-comparison/worker-real-20261130/`保存完整备份、请求、登记/页、进程PID/日志、租约监测、全部单位实际时钟、产物对照及旧行hash。原11876产物、10111研究/迁移、268比较、208预测及21汇总行，共22484旧行保持；最终独立任务数据增加，生产M2/schema22未部署，原M3/schema27副本未动。编译未结束时的一次验收入口尝试由二进制摘要前置检查拒绝，没有启动数据库写入；完成编译后正式执行退出0，失败日志单独保留。备份文件存在不代替恢复演练，完整比较恢复仍在4.7b。

## 4.1a固定发布目录验收（2026-12-01；11-30开始）

4.1按固定发布目录a与完整模型/汇总正文b拆分，总数79→80，业务范围保持。a已验收，当前71/80；b继续核验实际完整正文及原来源，目录不授予模型执行、校准或研究有效资格，4.2仍负责逐样本完整分页。

新增`ComparisonViewRequest/ComparisonReadContext/ComparisonView`及只读仓储。首次按实际发布时钟选择完整单位前缀，固定上下文复读严格绑定原数量、头部/构建/规则和目录根。原研究视图、四段标签截止、完整候选分母和模型选择统计保留；已发布预测样本数独立于原总样本数，目录是否包含Summary不代替拟合状态。当前任务状态与owner不混入固定目录。

同一只读一致快照核验实际完整发布目录、Train发布坐标、单位/receipt/attempt身份及原时钟；登记之前、未来物理登记、缺记录、非法单位/代次/owner或时钟均拒绝，更早的显式前缀不能隐藏后来已存目录的损坏。单连接、取消后及旧构建只读保持，无新表/迁移。只转移有界元数据，释放不用的登记来源正文后再做视图校验，编码/hash临时空间共用原128MiB和300秒总时限，SQL/锁限额仍5/3秒。

验收证据位于`.local/m4-comparison/query-view-20261130/`：

- 最终冻结692个源码文件，相比3.8为3处模块注册修改和3个新文件；源码归档SHA256 `8982f7634d2739e6e7172bc3b76084537bafc00a4150d2211a3288dddb8a4e18`。发布构建`059e301384a4b82ec2d3cbc093cded2e4bf9635d8319ec64b5d9368a6f32e7b5`；完整manifest、归档、差异及构建依赖均保留。
- 最终6新增/12不同专用PG场景全部通过，176.28秒，含4项原研究查询及原比较登记/模型发布回归。验证每个单位的准确包含边界及前一微秒、显式0/部分/完整前缀、之后复读、零样本八单位、取消与单连接只读、混合上下文、未知字段/越界，以及多种真实删除/损坏后的完整目录拒绝。`pg-final.log`是最终构建覆盖依据；中间10项通过记录保留，不替代最终场景。
- 21项原编译期约束通过，0.19秒；fmt、锁文件all-target Clippy（29.78秒）和OpenSpec strict通过。测试已注册到原统一入口，未执行当前全套最终4.8检查，不沿用旧760项证明本次通过。
- 首轮PG在2项通过后栈溢出，不记为整轮通过；GDB明确位于首次查询之前的比较创建/来源准备。新测试的多阶段准备改为独立tokio测试任务，保留实际SQL、默认栈和全部断言，未改生产计算或扩大栈。原测试文件、`pg-first.log`和`stack-diagnostic.log`保留。

真实副本只读证据位于`.local/m4-comparison/query-view-real-20261130/`：

- 在原自有schema36副本，用当前新构建和**一个只读连接**读取7个旧构建任务，包含5个取消与2个成功任务，实际前缀为0/7/14/14/27/28/28。原1644样本、13输入页、28单位计划及全部原四段/标签截止保持。
- 107次视图调用累计237.607秒；每个任务首读与两轮固定复读逐字节一致，另检验原空前缀、未发布单位、登记之前和模型阶段前缀。完整worker任务的28个发布时刻及各自前一微秒全部符合原目录，没有提前暴露结果。该累计耗时包含多任务、多次复读，不是单次查询时延。
- 旧22669完整行hash逐项不变：旧产物11876、研究/迁移10111、比较328、预测312、最终结果42；与3.8验收后的完整旧行也一致。目录SQL实际28行`EXPLAIN ANALYZE`耗时1030.829毫秒，保留计划与buffers；未据此宣称所有上限规模均通过容量验证。
- 首次独立验证工具选中了Cargo构建工具使用的另一份Tokio依赖，连接池初始化时退出101；已核对进程终止，保留`attempt1`和首次driver日志。编译工具改为明确选择正式release依赖并与已验收锁文件依赖核对，再执行正式只读验收，最终exit0；应用代码未为此改动，原数据库hash保持。

本项不重算或发布模型，不提供完整模型/汇总正文读取；这些继续4.1b。真实Train/Tune为空、未选择状态保持。生产M2/schema22和原M3/schema27副本未部署或改动；完整CLI/HTTP/报告、统计验证、成交模拟及M5继续原计划。

## 4.1b完整模型与汇总正文读取验收（2026-12-01）

4.1b已验收，当前72/80、剩8项，下一4.2完整预测/排除分页。新增内部模型/汇总只读查询，固定上下文先核验实际发布目录；目标不在原前缀时返回未找到，数据库后来已有正文也不提前暴露。已提交的单模型可在其余模型未完成或任务取消后读取，原构建、Train、候选/系数、Tune、两种B0控制及实际首次发布完整保留。

汇总复用原完整模型/预测恢复与检测/延迟准备，再核验实际Train、全部统计、七模型、所有预测正文和发布。最终使用单连接只读一致快照核验结果规范字节数、完整JSON、attempt/receipt与7模型/全部预测物理引用；旧hash不能掩盖正文变化或孤立引用。原128MiB共享空间、300秒总时限及5秒SQL/3秒锁限额保持，无领取、attempt或进度写入，无新迁移。当前为内部只读结果；CLI/HTTP传输和报告仍由后续任务交付。

工程证据位于`.local/m4-comparison/body-queries-20261201/`：

- 最终冻结696个源码文件，6修改/4新增；源码归档SHA256 `734dc6966eb9be82a478f47feb3889490eb7b5ede3137312e0f8b1979e06f568`，release构建`27887cb9bb05dc6dec5c8218ceee99bf1115d63faba0699337b7af4231b49c55`。旧模型恢复仅开放兄弟模块所需的已有拥有类型及私有构造，原汇总写入仅调整共享核验助手可见性，算法与持久化行为保持；完整差异已审阅。
- 8项新增PG及原合成行情实际触发的数值失败场景的查询扩展共9项通过303.26秒，6项原模型恢复/汇总提交/固定目录回归通过172.74秒，共15个不同PG。覆盖完整七模型与汇总、零范围、部分模型/后来隐藏、取消后单连接只读、准确时间边界、损坏/混合上下文、缺发布、保留预算及无副作用。删除测试源表后仍可读取完整已冻结正文；模型或统计/预测/结果正文变化但hash不变、结果引用缺失或指向不存在单位均拒绝。
- 原合成行情产生的B0均值numerical_failure经查询完整保持，独立随机控制继续可用；没有直接注入模型状态或修改封存正文来制造成功。47项拟合/调参/流式统计回归通过61.26秒，24项编译期约束通过0.20秒；fmt、锁文件all-target Clippy和OpenSpec strict通过。当前统一全套4.8尚未运行，旧760项不作为本项依据。
- 首轮测试的Utc名称未限定、随后夹具使用纳秒时钟均留有失败日志；测试时钟改为PostgreSQL支持的微秒，应用边界未放宽。第三轮在3项通过后发生栈溢出，GDB帧18—26确认位于新增模型正文查询进入固定目录读取的实际调用链；公共查询超时边界改为拥有boxed异步步骤，原时限/取消、默认栈及断言保持。原失败单项通过33.67秒，最终9项再次覆盖。最初单元过滤选中0项不算通过，正确函数名过滤的47项日志另存。

真实只读证据位于`.local/m4-comparison/body-queries-real-20261201/`：

- 当前构建直接复用4.1a保存的旧构建固定视图，在自有schema36副本以一个只读连接查询，原1644样本、13输入页与28单位不变。七模型各读两轮，完整Train和数值正文与原数据库一致，七组完整结果逐字节重复相同。
- 14次模型读取单次20.230—83.323秒；两次完整汇总230.104/204.183秒，完整约18MB正文与原存储一致且两轮逐字节相同，原八检测组件及全部样本分母保持。各调用均在原300秒内；正文验收流程累计1508.652秒，包含多次查询，不能当成单请求耗时或所有上限规模的性能证明。
- 另读取原取消14/28任务的B0/B1完整正文，最终汇总仍未找到；对已有完整结果的任务固定到B0-only前缀，后来的B1与汇总均不暴露。原发布坐标及构建身份保持，不修改任何任务状态。
- 验收前后22669条完整行hash保持，并与4.1a及原worker验收后记录一致：旧产物11876、研究/迁移10111、比较328、预测312、结果42。原Train/Tune为零、未选择及研究资格不足状态保持；工程读取通过不代表真实拟合或预测有效。

生产M2/schema22与原M3/schema27副本未改动。后续分页、CLI/HTTP、中文报告及完整比较验收继续原计划，统计验证、成交模拟和M5范围不变。


2026-12-01进行中（4.2a尚未勾选）：内部完整预测页、四轴排除和流式收集已实现；5项新增/27项定向单元、25项编译期约束、3项小范围专用PG及fmt/锁文件Clippy/strict通过。真实1644样本13页双遍历85.361/63.318秒，完整预测/排除逐字节一致，22669旧行保持。最终跨132样本PG回归仍运行，待其结束再验收；当前72/81、剩9项不变，实际仓储读取继续4.2b。接续状态见`.local/m4-comparison/page-contract-20261201/continuation.json`，真实证据见`.local/m4-comparison/page-contract-real-20261201/proof.json`。


## 4.2a内部完整预测页与排除收集验收（2026-12-01）

4.2a已验收，当前73/81、剩8项；实际数据库页读取继续4.2b。完整页只接受原不可反序列化的预测准备，绑定固定目录、原128行计划/原研究页、七模型发布和全部七模型/八组件；没有新增JSON计算授权。标签未知、输入排除、模型输出失败和结果事件不可评价分别筛选，原触发行及完整原因保留。空过滤仍沿原页继续；扫描完成、原母集完整与最终Summary可见分开表达。

流式收集仅持有计数、最后样本ID及模型集合根，严格拒绝缺尾、错序/重复、不同上下文/过滤/模型、遗漏投影行及伪造结束。失败或中途取消不推进已接纳状态；当前页/排除投影、目录、编码及调用方保留空间共享原128MiB，不积累全部页。没有改动原计算、序列化或持久数据，也没有新增迁移。

工程证据位于`.local/m4-comparison/page-contract-20261201/`：

- 冻结699个源码文件，3修改/3新增；源码归档SHA256 `59325be5316b917df7cbb87dc3e37763039d2dee21480d8b9bd7fe696a5d0406`，release构建`a2f9a23b5b27147395dfc624e43b33557b311b4b615e936554afd89dba49426b`。原预测准备仅增加六个只读getter，另外两处为模块注册；新合同与完整diff已审阅。
- 4项新增专用PG分别通过：小范围3项63.27秒，最终132样本跨页787.12秒，均为默认栈debug构建。覆盖128+4完整分页、两页过滤均为空但继续、缺尾/错序/重复失败原子性、全预测已发布但Summary未见、原非空范围的零前缀、原零范围、共享预算和取消。断言实际原预测正文及旧产物保持，没有通过扩大栈或预算缩减场景。
- 5项新增单元和22项原触发回归共27项通过19.34秒；25项编译期约束通过0.34秒。合成原计算验证标签未知仍保留可用分数、无Tune的未选择、输入缺失、正常不触发，以及原精确算术溢出仅限制B0均值而保留独立随机控制。fmt、锁文件all-target Clippy、OpenSpec strict通过；已进入原统一测试入口，全套4.8仍待后续执行。
- 首轮PG的两个场景通过，但组合夹具再次创建stock_daily导致42P07，整轮不算通过；改为零范围独立SQLx数据库后，最终全部4项通过，原断言保持。最初单元过滤选中0项，不作为通过依据；正确过滤的27项日志另存。失败/诊断及最终日志均保留。

真实只读证据位于`.local/m4-comparison/page-contract-real-20261201/`：当前构建以一个只读连接复用原旧构建固定目录和完整模型，遍历全部1644样本13页；两轮85.361/63.318秒，原完整预测JSON与已存正文一致，预测、全部排除、B0输入轴及收集结果均逐字节重复一致。各轮完整11508模型行、13152检测组件及1644母集保持。该验证是内部合同完整遍历，不替代下一项实际预测发布/物理引用读取适配验收。

前后22669完整旧行hash保持，并与原worker/目录验收一致：旧产物11876、研究/迁移10111、比较328、预测312、结果42。原Train/Tune空、未选择及研究能力限制保持。生产M2/schema22与原M3/schema27副本未改动；CLI/HTTP、中文报告、统计验证、成交模拟及M5继续原计划。


## 4.2b实际预测页与排除读取验收（2026-12-01）

4.2b已验收，当前74/81、剩7项；下一4.3 CLI。新增内部实际分页入口及单次调用内的读取准备：原登记/目录共同拥有，完整七模型只恢复一次；每页重新核验实际原输入、预测完整正文、模型物理引用及原发布时刻，返回4.2a完整页或分轴排除。准备不能序列化为缓存或反序列化取得资格；旧构建、取消后已发布结果与固定部分前缀继续只读可查。

原目录查询只提取共用登记/实际发布步骤，SQL与原移动所有权路径保持；新增来源路径先计量，再只复制目录元数据，原较大来源正文仍仅由登记拥有。共同128MiB包括登记、模型、目录、编码、当前页/投影及调用方保留空间；每个读取准备从打开起共用300秒绝对截止，原SQL/锁预算继续生效，不累计全部页，也不重读外部行情/新闻。合法零/部分预测前缀不要求恢复尚未发布的模型，空扫描不提升完整比较或预测资格。没有新增迁移或修改执行/数值算法。

工程证据位于`.local/m4-comparison/page-queries-20261201/`：

- 冻结701个源码文件，8修改/2新增，归档SHA256 `2f47ffa8741448c5deedade988926e8ad98e53c54a1aeb276164f82b2c3319b3`，release构建`026fa6c7eb03a48c3710e50ce8222c40d1f10c2b8323222cbdf702cb05780a3d`。原正文查询仅开放现有发布校验助手；旧目录上下文构造与实际SQL读取提取后行为保持；测试共享助手仅调整兄弟模块可见性。完整diff和修正前测试源码归档保留。
- 7项新增专用PG加6项原目录回归和原实际B0数值失败场景扩展，共14个不同场景分批通过。原6项目录测试先运行127.66秒，再以同样场景在修改后通过。首轮14项中13通过、1失败，303.73秒；失败因测试想篡改registered_samples但CHECK先拒绝23514，诊断单项49.82秒重复确认。最终保留该数据库拒绝断言，再对原内部预测分数保持hash不变地制造损坏，单项57.12秒全部通过；未放宽数据库约束、默认栈或原时限，也未改生产代码来规避夹具失败。
- 新场景覆盖完整实际正文、删除测试来源表后仍只读可查、单连接重复、固定前缀隐藏未来页、混合上下文、零范围与部分含义、取消/容量失败及后续重读、正文/规范字节/模型引用/receipt时钟/缺预测损坏、模型/Train/冻结输入变化和完整统计恢复拒绝。原真实合成行情触发的B0均值numerical_failure也经分页查询逐页与实际原存储一致，独立随机控制及完整分母保持。
- 27项分页/触发定向单元通过18.45秒，27项编译期约束通过0.20秒；fmt、锁文件all-target Clippy、OpenSpec strict通过。测试进入原统一入口，全套最终4.8尚未执行，不以旧统一检查数证明当前构建。修正仅触及新测试中的一个场景，13个已通过场景及真实release使用的生产源码保持。

真实只读证据位于`.local/m4-comparison/page-queries-real-20261201/`：

- 当前构建和单只读连接读取原旧构建1644样本13页；两轮实际完整读取129.878/130.382秒，各包含一次完整目录/模型准备及全部13页的预测、全排除、B0输入排除查询。目录/模型准备48.148/48.971秒，仅在每轮开始执行一次。实际每次页读取均核验物理发布，原预测/排除与4.2a接受的完整字节以及两轮结果一致。
- 每轮11508模型行、13152组件和全部1644母集保持。对完整任务固定到首个预测页后，仅扫描128行、原1644分母与partial保持，后来的第2页返回not_found。原取消27/28任务末页108行经独立预测/排除入口读取，完整原预测正文保持。
- 全部真实查询验收累计435.250秒，含两轮完整遍历及额外前缀/取消单页调用，不是单请求耗时；各读取准备仍受原300秒限制。前后22669完整行hash保持，并与原worker/目录验收一致：旧产物11876、研究/迁移10111、比较328、预测312、结果42。

当前仍为内部读取功能，CLI、HTTP传输及完整中文报告按后续任务交付。真实Train/Tune空、未选择及研究能力限制保持，不宣称已训练或验证预测增益。生产M2/schema22及原M3/schema27副本未改动；统计验证、保守成交与M5继续原计划。


## 2026-12-01：CLI任务操作4.3a验收

实施时74/82、4.3a未勾选；本节最后记录最终验收。已实现离线规则/请求、登记、单次领取执行、状态与取消，并写入[比较操作](../m4-comparison-usage.md)。首轮7项PG为6通过/1失败：合法0.5000请求在原0035预测提交被字符串比较拒绝23514。新增0037仅对score_threshold/outcome_event的原值使用无舍入numeric/trim_scale规范投影，原请求/输入/hash及其他守卫保持；首版CASE缺括号造成42601的20项迁移失败已保留，语法修正后完整20项PG通过611.46秒（6新增、12原预测及2原研究CLI），34定向单元7.38秒、fmt、锁文件all-target Clippy、strict及release构建通过。

冻结704源码，构建ea28a07b0b27d2c32a8c8ff6a04fa40569861a292292e352a75f6bd43bf8f8e3。真实副本已备份并升级schema37，重复迁移和原22669行保持通过；原始0.5000请求完成1644样本/13页登记172.276秒，原请求/规范化请求重试相同。初验脚本误要求新旧页绑定身份完全相同，已定位并逐页核对只存在header_hash/content_hash两处新构建身份差异，全部原数值/选择/实验正文一致；使用原任务7a257b58-6fec-449e-a8f2-ace7e7579fb6继续，不改截止/尝试或重新登记。当时真实完整28单位及最终重复仍运行，未把局部通过当验收。

证据`.local/m4-comparison/cli-control-20261201/`，真实进程`.local/m4-comparison/cli-control-real-20261201/resume.py`，会话8425；以实时句柄/数据库为准。原run.py已终态1，仅验收脚本身份比较失败，保留日志，不重跑其迁移/登记。生产M2/schema22及原M3副本不变；原接续步骤已执行完毕，最终证据如下。

2026-12-01验收：CLI任务操作4.3a通过6新增/20不同专用PG（611.46秒）、34定向单元（7.38秒）及fmt/锁文件all-target Clippy/strict。真实1644样本13页完整登记172.276秒、原worker完成28/28耗时931.532秒，原始/规范化意图重试、旧取消任务读取及22669旧行保持；真实Train/Tune空且未选择。0037修复合法非规范精确阈值的23514，原payload/hash不改写；初始SQL语法和验收脚本身份比较失败均保留。当前75/82，剩7项，接续4.3b固定结果读取；隔离schema37，生产M2/schema22未部署。

最终真实任务`7a257b58-6fec-449e-a8f2-ace7e7579fb6`一次领取成功28/28；完成后状态与同意图--run重复一致（1.419秒），原deadline和attempt_count=1保持。全部原实验正文与13页原数值/选择相同，仅新构建绑定的header_hash/content_hash按新身份核验。迁移前424925393字节备份及101表数据目录可读；本项不冒充4.7b完整备份恢复。原11876产物、10111研究/原迁移、328比较、312预测与42汇总行全部保持，新184行与重试后行hash相同；0037为新增迁移，不计入上述22669原行。真实训练/调参/最终测试仍空，保留36已知/1608未知、六模型未选择及research_eligible=false。

冻结704文件，源码归档hash`efa4d3256c835e21fd507e75d6f0998ac4e6313f79b2f908cf7617a41c6b9574`、release二进制hash`71567d2ec9851e51d2db290bf561c3e8f3465c10367ad7f1f70e56f798794ad3`。证据`.local/m4-comparison/cli-control-20261201/acceptance-proof.json`，真实`cli-control-real-20261201/proof.json`；run.py旧失败终态1与resume.py最终终态0均保留，会话8425已结束，无需重启。下一4.3b传输边界已写入设计；执行证明和存储正文不为输出修改，HTTP/报告/完整4.8统一检查仍待实施。

## 2026-12-01：公开读取结构4.3b1验收

4.3b按公开响应结构b1与实际CLI接入b2拆分，范围保持；实施时75/83，以下记录最终76/83验收。具名响应借用完整目录、模型、汇总、预测和排除正文，公开引用使用不可逆publication_id代替owner_token/领取代次，独立response_hash与原source_content_hash分开。原执行证明仍不能反序列化，原内部Serialize和数据库格式未改；原持有对象、调用方保留空间、公开元数据和编码/hash工作空间共用128MiB。

冻结707源码，归档hash`c9243d39b83e0e88d409587a0eb8125676586c7dd3871437a4e27dfea184f80a`。6项新增PG首次通过200.61秒；Clippy提示较大枚举变体后，改为Box持有小型候选投影元数据，大矩阵仍借用。最终构建22项不同PG全部通过570.46秒（6新增、8原正文、7原页面、1实际极端价格失败场景），5项页面规则单元21.65秒、28项编译期约束0.20秒及fmt/锁文件all-target Clippy/strict通过。专用PG覆盖全部七模型/汇总与逐字段原值、四类排除轴及模型筛选、共享预算精确边界/溢出、检查点取消、错误上下文、完整零范围、取消后原前缀，以及B0数值失败时独立随机控制和大十进制原值。初始Sync回调编译错误、脚本未通过bash调用和Clippy失败均留档。

真实验证使用schema37隔离库内原任务7a257b58-6fec-449e-a8f2-ace7e7579fb6、单只读连接及当前release库。两轮1644样本、七模型、完整汇总和13页预测/全部排除/B0输入排除逐字段与原正文一致，公开输出逐字节重复一致，所有原owner_token/代次均未暴露；每轮11508模型行、13152组件，真实研究资格false保持。两轮累计689.252/927.831秒，属于全部独立模型/汇总/页面读取的总计，不是单次请求；每轮页面读取132.568/184.855秒，各读取仍遵守原300秒预算。旧构建取消27/28任务的B0保持可读，完整汇总返回not_found。

开始前及完成后22854完整行hash一致，并与上一验收基线一致：旧产物11876、研究/迁移10112、比较387、预测416、结果63。当前构建f47d99bbe1a40cd68f88940702b0da886dc6b288c58a94c0f0a8cdf23b5f77e1，707源码、release库和实际验证二进制均冻结；证据`.local/m4-comparison/read-contract-20261201/acceptance-proof.json`，真实`read-contract-real-20261201/proof.json`。原会话84297已终态0，无需重启；最终22项PG会话89466也终态0。4.3b1已勾选，当前76/83；下一4.3b2 CLI固定结果读取，HTTP/中文报告/原子导出及最终4.8统一检查继续按原任务。生产M2/schema22及原M3副本未改动。

## 2026-12-01：CLI固定读取4.3b2验收

已接入comparison-view/fixed-view/model/summary/prediction/exclusions六条命令，复用原实际只读端口和4.3b1完整公开响应，Model/Exclusion使用具名共用请求。请求在数据库连接前验证；默认/四轴筛选、null拒绝、完整零范围、历史固定前缀及取消后已发布结果保持。整次读取沿原300秒预算，SIGINT/SIGTERM可中断数据库等待而不取消原任务；PageReader、请求、当前页和输出共用预算。用法见[比较操作](../m4-comparison-usage.md)，最终真实验收见本节末段。

实测原普通文件读取器在File::open FIFO时等待写入者，1秒观察期限后由验证脚本终止；现增加打开前类型/大小检查，仍保留打开后检查及8MiB+1读取上限。实际release的comparison-view、comparison-request和research-request均立即以invalid_schema拒绝FIFO，原始失败/修复证据见fifo-before/after.json；没有新增依赖。

新增命令场景首次5通过/1失败，190.26秒：SIGTERM测试未识别锁等待连接。核对本地SQLx0.9.1实现确认to_url_lossy省略application_name；测试改为显式URL参数并验证反解析名称，原锁等待、中断、退出码及原事实保持断言未减弱。最终13项实际CLI场景全部通过311.53秒（5新增专用PG、1新增文件合同、5原比较CLI及2原研究CLI），28编译期约束0.23秒及fmt/锁文件all-target Clippy/strict通过。专用PG包含完整七模型/汇总/预测、四类排除轴、原始正文逐字段对照、损坏拒绝/修复、输出失败、空范围、取消与历史前缀，以及真实等待锁时SIGTERM退出且存储不变。

冻结710源码，归档hash`77d38e0d4aaca0911247cea4655fdb71cfb7e20ab3c525a88e7678890b597f79`，实际release二进制hash`93a305fb0de8952fe7f5d6e4d208803893aa9dd3efca903c78263719ab3faea9`。证据`.local/m4-comparison/cli-reads-20261201/`，真实`.local/m4-comparison/cli-reads-real-20261201/`，原会话64922已终态0，完成45条实际命令，最多两个并行只读命令；七模型、完整汇总、13页预测/排除及首尾重复/筛选、旧构建取消任务全部通过，所有完整公开输出逐字节对照4.3b1已验收结果。当前77/83，4.3b2已勾选；生产M2/schema22和原M3副本未变。

最终验证：全部1644样本、11508模型行、13152组件与完整页序/分母保持，读取前后22854完整行hash逐条一致。45条命令累计 2449.167 秒，最长单命令 213.794 秒（各读仍为原300秒预算）；此累计不是单次HTTP时限。当前构建 0ad68382db4232da288231ded326993560ea4c49d2ccce78536f4f790925f283，最终证据`.local/m4-comparison/cli-reads-20261201/acceptance-proof.json`。4.8统一全量检查尚未执行，下一4.4 HTTP。


## 2026-12-01：HTTP任务操作4.4a验收

HTTP按任务操作4.4a和固定正文读取4.4b分开验收，83→84，拆分时77/84、剩7项，功能范围不变。已实现规则、登记、状态和取消四个真实路由；复用原比较登记/取消和已有worker，具名响应仅表达工程进度，不暴露owner_token/代次。登记body为8MiB、HTTP总预算330秒包住原最多300秒准备；其他任务操作15秒、原结构化错误与x-request-id保持。固定目录/正文分页继续4.4b。

改动前3项原research HTTP与2项基础API专用PG通过；当前锁文件all-targets编译通过36.35秒、OpenSpec strict通过；实施时304、最终306相对链接无缺失。最终4新增及8项原HTTP/CLI共12项PG通过166.36秒，另2项基础API回归通过1.49/1.10秒，共14不同专用PG；fmt及锁文件all-target Clippy通过43.71秒。实际锁等待验证原短单位超时后零登记、同意图恢复，状态15秒HTTP超时和登记跨该时限继续；其余覆盖完整worker状态、同意图/精确阈值重试、已发布前缀取消保留、错误类型隔离与请求边界。当前712个冻结工程输入，完整源码差异与原710文件归档保存在`.local/m4-comparison/http-control-20261201/`；完整源档hash`4b0dbf7c3284670ba87084db2811652d30e458ea17bb16764e21e35281fe643a`；实际TCP使用冻结release库的原router和仅本机绑定的验证服务，不启动额外worker。4.4a已勾选，当前78/84，下一4.4b固定HTTP读取；生产M2/schema22及原M3副本未改动。

实际TCP验证16次请求全部通过：原完成/取消旧构建任务、外类型拒绝、非法ID/JSON/8MiB+1，以及真实1644样本13页新登记、相同/规范阈值重试、意图冲突和取消/终态重试。登记 209.386 秒，新任务 `2e214a04-9277-46a1-964d-36c1f1b29954` 完整28单位计划但未执行，取消后checkpoint=0、attempt=0；原payload保留0.5000。前后22854原完整行hash保持，仅本任务新增比较意图1、输入13、任务1，共15行。验证服务已正常终态0，后续基线为22869行；当前构建 `fa3df3560ed0c36a71c0263d12adad0347768ce6466c893931462b5164d165d5`。证据`.local/m4-comparison/http-control-20261201/acceptance-proof.json`和`http-control-real-20261201/proof.json`；最终4.8统一检查及部署仍待阶段验收。


## 2026-12-01：HTTP固定读取4.4b验收

已接入初始/固定目录、单模型、完整汇总及预测/排除页六个接口，复用原实际读取端口、具名请求及4.3b1公开投影。URI与context身份必须相同，POST body为8KiB；整次读取/编码300秒，HTTP含提取330秒，原任务与研究路由预算保持。输出按投影已计量字节数写入固定大小缓冲，原材料、PageReader、请求/当前页与编码共用128MiB，不全量堆积页或赋予JSON执行资格。

当前714个工程输入冻结，源码归档与前置712文件保存在`.local/m4-comparison/http-reads-20261201/`。初次编译遗漏ComparisonPageReader的仓储泛型，已明确为PgStore；失败日志及原源码保留。锁文件all-targets check通过26.65秒，fmt/Clippy（55.31秒）及strict通过；6新增及4原比较HTTP/3原研究HTTP共13项PG通过267.38秒，另2基础API通过1.39/1.29秒，共15不同专用PG。当前release库与实际TCP服务已冻结，真实45次全页读取已通过。完整证据见acceptance-proof.json与continuation.json；当前79/84，4.4b已勾选。生产M2/schema22及原M3副本不变。

真实验证使用schema37原完成任务和旧取消任务、只读连接及当前冻结release库，45次TCP请求涵盖七模型/完整汇总/13页预测与排除、首尾重复/B0筛选和取消后旧构建结果。全部完整响应与已验收CLI逐字节一致（HTTP无末尾换行），response_hash独立复算通过；1644样本、11508模型行、13152组件及各原页scanned_samples/next_input_page保持。累计 2590.896 秒、最长单次 221.283 秒；各次仍为原300秒读取预算，非累计延长。前后22869完整行hash一致，无新增任务/发布。当前构建 `0a907a2f550767812a5138f75bb7583791c5b0b6ec1b40f96e2bc56bba9dc52b`，源码归档hash `acbfcf69466032798666476ff3225ab38e330f85e022127e0851b7bcfb7b95ce`，服务与原会话71676均终态0。证据`.local/m4-comparison/http-reads-20261201/acceptance-proof.json`及`http-reads-real-20261201/proof.json`；下一4.5中文报告，4.8统一检查与生产部署仍待阶段验收。


## 2026-12-01：中文报告4.5实施前拆分

2026-12-01实施前拆分：中文报告4.5按独立输入/完整前缀核验a和中文渲染/离线CLI b拆开，84→85，当前79/85、剩6项。原报告功能范围不变；HTTP读取4.4b已验收，下一4.5a。统计验证、成交模拟及M5继续，生产M2/schema22保持。

调查与独立本地原型已确认81个展示结构/枚举、18个已有可解码值类型；37份完整真实公开正文逐字段往返及响应根保持，另10个文件/JSON/精确值边界通过。原型尚未接入正式源码，完整上下文/发布/分页核验及中文渲染仍待实施，不能按原型通过勾选任务。证据`.local/m4-comparison/report-20261201/{wire-probe-proof,input-probe-proof}.json`；初始提取器重复serde属性的编译失败和修正记录保留。已验收HTTP的714工程输入保持，生产未变。


## 2026-12-01：独立报告输入与完整前缀核验4.5a验收

2026-12-01验收：独立报告输入4.5a完成，基准比较80/85、剩5项。6新增单元、5新增/13不同专用PG（最终5项1544.83秒）、28编译期约束及fmt/锁文件all-target Clippy/strict通过；真实35文件/133957774字节、1644样本/13页两轮离线核验3.707/3.432秒一致，全部公开响应根和输入链独立复算，旧输入文件及724源码hash保持。零/部分/取消前缀、精确值、未知/失败/未选择及完整排除分母保留；本项不连接真实数据库。下一4.5b中文报告与离线CLI，再接续原子导出和阶段验收；统计验证、成交模拟及M5继续。生产M2/schema22未部署。

报告层使用81个私有具名展示结构/枚举及原安全值类型，拒绝重复JSON键、忽略未知字段、遗漏nullable字段、响应根不符。训练、模型、原目录索引、发布引用、预测原页及未筛选排除逐项绑定；完整汇总核对检测/延迟正文根、全样本输入链及原计划。固定零范围、尚未发布、部分/取消前缀保持原含义，缺页/混页/多尾页拒绝。逐模型/逐页释放，只保留紧凑引用，累计2GiB输入与128MiB共同工作预算保持。公开source_content_hash含内部发布坐标，未宣称按脱敏正文独立复算物理来源；原执行证明仍不可由JSON构造。

原布局构建的13不同专用PG全部通过1379.18秒；Clippy指出展示enum体积差异后，仅将B0/Tune展示值装箱，最终724源码的5项新增PG重新全部通过1544.83秒。6单元含实际原领域拟合、原求解失败和Tune错误保留、精确字符串/nullable/重复键/FIFO/文件与累计容量；28编译期约束保持。PG覆盖全部七模型/汇总/预测/排除、零/部分/取消、损坏重算外根仍拒绝、真实132候选跨128行页及既有响应/研究报告回归。检查范围为本次定向验收，最终4.8统一检查仍待执行。

真实核验使用已验收CLI导出的35个独立副本，完整1644样本、11508模型行、13152组件；两轮3.707/3.432秒完全一致。各原文件及副本逐字节/hash保持，公开响应根和整条输入链由独立脚本复算；本项完全离线，没有新的真实数据库行hash测量。真实Train/Tune为空和全部未选择保留，不能把合成拟合场景冒充真实研究效果。

早期测试的阈值字段/枚举和排除函数参数错误、二元夹具阈值冲突、未使用回调草案及Clippy体积失败均保留日志并修正；未关闭检查或削弱原断言。源码只增加报告读取模块和测试，两个旧文件仅注册模块，无SQL/领域规则/依赖变化。冻结源档hash `cd84ef2faec3d53d562fb601aad44b733326d148ae1db725f197ed265409e58c`，实际release构建 `84c1fa76a779a87982723ffdb001123d7d6bec60a081a0ee90b05a28fc6bbeba`。证据`.local/m4-comparison/report-20261201/acceptance-proof.json`及`report-real-20261201/proof.json`。中文渲染本地草稿未作为4.5b交付，接续正式实现、实际CLI与输出失败验收。


## 2026-12-01：中文完整比较报告与离线CLI 4.5b验收

2026-12-01验收：中文完整比较报告与离线CLI 4.5b完成，基准比较81/85、剩4项。2新增/8定向单元、3新增/5不同专用PG（127.01秒）、28编译期约束及fmt/锁文件all-target Clippy/strict通过；真实1644样本13页完整报告51998467字节，两轮6.688/6.642秒逐字节一致，53376计数表行和29628候选行与原JSON核对。零/部分/取消、原数值失败/未选择及输出失败保持，旧输入和732源码hash不变；本项不连接真实数据库。下一4.6有界TCP导出与原子发布，再完成阶段验收；统计验证、成交模拟及M5继续。生产M2/schema22未部署。

报告与原输入核验共享一次有界遍历，每次只借用已校验的当前模型或预测/排除页，完整输入链和最终汇总均核验后才写入成功结尾；写入或flush失败仍返回非零。默认1GiB输出预算独立于原128MiB工作空间/2GiB输入预算。实际命令comparison-check-view和comparison-render在数据库连接之前执行。外部文本流式转义，精确数值与null保留，不把未知、未发布、未选择、数值失败或不适用换成零。

中文报告列出原四段边界、全部逐日/逐片段/逐模型分母、两种独立B0控制、全部线性候选及原Tune选择、所有原样本及原始分数。延迟使用原微秒与登记并集参照，较早预测未知时明确为上界；全范围审计总计不作为样本外成绩。来源限制词表及11族名称从原研究报告机械抽取共享，原映射/转义回退保持，并经原两项报告PG回归；不改变研究算法、发布接口、SQL或依赖。

最终8定向单元2.06秒、5不同PG127.01秒通过；其中2新增单元验证流式转义/极小精确数值/短写预算及失败，3新增PG验证实际CLI完整/重复、零/部分/取消前缀、缺页、写入与flush失败及原产物保持；已有单元进一步核对实际领域拟合与数值失败在报告中的原值。28编译期约束、fmt及锁文件all-target Clippy47.31秒通过。本项为定向验收，4.8完整统一检查仍待执行。

真实新构建 32d60c6ea70500fbc63f08b7654733b2fbe4da36fe915331bba61613b38782a0 仅离线消费35个旧公开响应副本，未连接真实数据库。两轮报告逐字节一致；独立脚本从原JSON逐项重建53376行计数表并完整比较，全部1644样本/11508模型行/13152组件/13页及29628候选、Tune损失和评分行保留。移走最后一页和输出到/dev/full均非零，失败不覆盖既存成功报告；732源码及原输入/独立副本hash保持。真实Train/Tune为空、全部未选择，报告不展示校准概率或研究有效性。原子目录发布继续4.6。

首轮零样本测试用子串统计模型标题而误计三级检测标题，修正为按二级标题精确计数，保留七模型断言；共享词表抽取遗漏一个旧调用导致E0425，补齐调用后完整最终检查通过，失败日志保留。冻结源码档hash `76edc98d2aca9a2d8671bc9025c20fed3f4ea296adc218676fc4ad22b3d19b23`；完整证据`.local/m4-comparison/report-render-20261201/acceptance-proof.json`及`report-render-real-20261201/proof.json`。操作见[报告用法](../m4-comparison-usage.md#离线中文报告)。


## 2026-12-01：有界TCP导出与原子目录发布4.6验收

2026-12-01验收：有界TCP导出与原子目录发布4.6完成，基准比较82/85、剩3项。5新增/6不同专用PG（324.71秒）、8定向单元及fmt/锁文件all-target Clippy/strict通过；已验收真实1644样本/13页的公开响应经105次TCP回放，两轮7.993/7.993秒、40文件逐字节一致，尾响应失败旧目录保持。实际仓储路由由专用PG验证；全量回放未新读真实数据库，不替代4.7阶段集成。原请求/context冻结、缺损/超限/中断/并发/重试和旧报告保留已验收。下一4.7a真实全范围集成、4.7b备份恢复与4.8统一检查；统计验证、成交模拟及M5继续。生产M2/schema22未部署。

新增scripts/comparison-report.sh沿用原curl/jq/flock/timeout工具；首次请求规范化并冻结原context，重试使用固定POST view，不重新选择最新前缀。只遍历已核验view中的原模型/全部预测与未筛选排除页，可见完整前缀才读最终汇总。单响应128MiB、累计2GiB/1033次、单次340秒及总3600秒，离线报告沿1GiB预算；不引入数据库写入、自动重试或后台任务。

请求/context与已发布report/分开。全部产物先写同一输出根中的本次临时目录，核验/flush成功后一次同文件系统rename，使report.md和所有JSON一起可见。已发布目录不可变，重复按完整文件集合/字节比较；不同请求、损坏、网络/预算/并发冲突或进程中断拒绝且旧报告保留。SIGKILL可能留隐藏暂存，不会把其作为已发布；本项不宣称断电fsync保证，发布后终端消息失败也不回滚目录。

5项新增专用PG分别覆盖完整/重复/重算外根损坏，网络/实际超限/初次失败恢复，实际进程组TERM和目录锁，后来发布不扩大旧部分范围，以及零样本/未发布/取消/请求边界/本地修改保留；恢复目录与从未中断目录逐文件完全比较。原研究导出PG复验保持，共6不同PG 324.71秒；8原报告定向单元通过。源码仅新增脚本/测试、复用原测试服务器的可见性及注册统一入口，无Rust业务、SQL、迁移或依赖变化。脚本语法检查接入scripts/check.sh，当前项目仍无CI配置；4.8完整统一检查另行执行。

完整规模使用4.4b已验收的真实HTTP响应作不可变TCP回放，当前实际导出脚本发出105次请求；两轮40文件完全一致，报告51998467字节与4.5b已验收报告逐字节相同，最后一条排除响应503不改变任何旧文件。此次没有重读真实数据库，也不声称新的真实行hash测量；实际路由/仓储/脚本的联通由本项专用PG证明，整阶段真实运行与恢复仍为4.7。原35响应、当前734源文件及报告hash保持。证据`.local/m4-comparison/export-replay-real-accepted-20261201/proof.json`，回放明确保留mode标记。

首轮把重复、五种故障、并发和中断聚在单个测试，累计301.14秒超出300秒；按独立行为拆为三个测试，未上调单测试/命令时限或减少场景。随后精确超限断言揭示原测试空正文被HTTP框架自动改为Content-Length:0；独立实测保留原头和curl结果，改为真实134217729字节synthetic正文后，curl返回63且正文下载为0。前两轮失败日志保留，产品脚本未因测试失败放宽预算/核验。冻结源码档hash `1d0cb1aee307c71fdb8a1fca8ce2bdfd453b6506e3f07814a7862b9abf69d2d0`；最终证据`.local/m4-comparison/export-20261201/acceptance-proof.json`。操作见[导出用法](../m4-comparison-usage.md#tcp完整导出与原子发布)。

## 2026-12-01：4.7a真实阶段验收

2026-12-01验收：真实全范围比较4.7a完成，基准比较83/85、剩2项。当前构建实际1644样本/13页完成28/28单位，登记169.643秒、首次执行681.964秒；实际仓储HTTP两轮完整导出1804.636/1807.278秒，40文件与离线报告逐字节一致。101张表的2172334条旧完整行保持，新增185行，重复执行和全部只读操作后2172519条完整行一致。36已知/1608未知、Train/Tune/Test为空及未选择保持，不授予研究资格。下一4.7b备份恢复及4.8统一检查；统计验证、成交模拟及M5继续。生产M2/schema22未部署。

独立重算全部35公开响应根，核对13页1644样本、11508模型行、13152组件、53376计数表行和29628候选行；能力与原已验收范围相同。实际服务仅启动只读router，未启动自动worker；固定请求/context贯穿CLI和两轮TCP导出，未以旧响应回放代替本次实际数据库读取。原输入页数值逐页与旧已验收任务一致，仅header_hash/content_hash随新构建身份变化并各自核验。初始验收脚本遗漏正常意图预留记录的失败已保留，按0027触发器及唯一新增行证据接续原成功任务，未重新登记或计算。完整证据：`.local/m4-comparison/stage-real-20261201/stage-4.7a-acceptance.json`。


## 2026-12-01：4.8统一检查栈溢出与隔离诊断

原`RUST_TEST_THREADS=2 bash scripts/check.sh`运行5078.339秒后，`comparison_summary_persistence::comparison_summary_persistence_claim_race_budget_and_foreign_context`触发栈溢出/SIGABRT，Cargo返回101；747份原冻结输入未改变。原完整日志和失败汇总为`.local/m4-comparison/stage-20261201/unified.log`及`unified-summary.json`，不覆盖或重跑至绿来替代失败。

专用新PostgreSQL及默认栈下，原单测试经GDB两次定位：嵌套summary/prediction夹具在创建比较任务时，测试和夹具poll帧与实际来源读取帧叠加；完整栈和逐帧大小见`.local/m4-comparison/stage-stack-20261201/stack-diagnostic.log`、`stack-frames.log`。GDB停于SIGSEGV后正常退出不代表测试通过。

当前在原747份输入复制出的隔离工作区验证最小共享夹具调整，保留全部业务断言、测试名称和默认栈，不改生产代码。原真实4.7a证据保持，4.7b从原固定二进制恢复后实际导出仍在运行。后续必须先通过原失败测试及同组回归，再完成当前完整统一入口；如只改测试，须显式冻结新版验证输入并证明运行时构建输入与固定二进制保持，不能声称原747份清单已自动覆盖新测试。当前83/85，4.8未完成。

隔离修复定向结果：原失败测试已通过，实际测试40.08秒、连同重新编译187.509秒；仅修改`tests/common/comparison_summary_persistence.rs`的共享准备夹具，复制pool后以独立Tokio任务执行并完整等待，全部登记、领取、提交及断言保持。一次fmt检查要求该赋值折行，已在后续冻结前修正。新版747份验证输入、单文件差异及所有运行时构建输入保持证据在`.local/m4-comparison/stage-stack-20261201/source-summary.json`；同组12项PG及其后完整统一入口由原进程顺序执行，尚未宣称通过。主工作区测试文件仍保持旧版本，待原备份验收结束后再应用同一已验证差异。

2026-12-01修复回归接续：隔离副本同组12项PG全部通过，测试265.20秒、连同重新编译296.625秒；默认栈、原取消/接管/竞争/回滚/来源损坏及完整断言保持。新版归档`3c7f5a63718d6d9f2784a25fdea3f6b60bc5c5eb02e0b32deb0484abc724b3b0`仅有共享夹具差异，所有534份运行时构建输入及原固定二进制保持，完整输入集合也已核对。原进程继续执行新版完整统一入口，尚未通过4.8；原4.7b全量恢复导出继续。待原备份验收后应用同一测试差异，再以主工作区/隔离副本完整清单一致及新版完整检查证明最终通过，不覆盖原失败日志或原真实运行身份。证据`.local/m4-comparison/stage-stack-20261201/group-summary.json`和`revision-preflight.json`。

## 2026-12-01：4.7b真实阶段验收

2026-12-01验收：真实比较备份恢复4.7b完成，基准比较84/85、剩1项。原隔离库完整备份恢复至同一固定PostgreSQL镜像的新专用容器，101张表2172519条完整行和表结构一致；恢复后实际HTTP导出的40文件与原完整报告逐字节一致，原来源库完整行保持，仅清理本次恢复容器。真实Train/Tune/Test为空及未验证资格保持。下一4.8统一检查，随后统计验证、成交模拟及M5。生产M2/schema22未部署。

恢复使用实际custom-format备份，不先运行新迁移补齐结果；表结构只剔除pg_dump生成的随机restrict令牌后逐字节比较，序列定义/状态另行核对。恢复服务只读且未启动worker，复用本次原固定read_as_of/context，实际CLI视图与原字节相同；全部公开正文、报告计数和未知状态独立复核一致。读完后对源库和恢复库完整行再次对照，最后核对容器ID、验证标签和固定镜像后清理，未操作生产或原M3副本。完整证据：`.local/m4-comparison/stage-backup-20261201/task-acceptance.json`。

2026-12-01主工作区接续：4.7b原备份恢复完整通过后，已将隔离副本中同一共享夹具差异应用主工作区；747份新版输入逐项一致，534份运行时构建输入、固定二进制和原真实证据保持。应用前的原清单、应用后的新版清单及差异hash均核对，证据`.local/m4-comparison/stage-stack-20261201/main-fixture-applied.json`和`main-revision-proof.json`。完整统一检查仍由原隔离进程运行，4.8保持未完成，当前84/85。


## 2026-12-01：原栈溢出场景在完整回归中通过（4.8仍待结束）

原进程9676的当前完整统一测试已通过`comparison_summary_persistence_claim_race_budget_and_foreign_context`，与先前原失败场景相同，仍使用默认栈和2个测试线程。主工作区/隔离副本747份验证输入匹配、534份运行时构建输入及原实际执行二进制保持；本轮没有新运行时修改。证据`.local/m4-comparison/stage-20261201/original-regression-full-gate-proof.json`保存不可变日志前缀及原失败引用。随后同组12项也已在当前完整运行全部通过，测试名单与原定向组逐项一致，独立日志前缀见`.local/m4-comparison/stage-20261201/summary-group-full-gate-proof.json`。这些证据仅证明对应回归通过，全部测试仍进行，基准比较保持84/85，不能据此勾选4.8。


## 2026-12-01：当前完整回归的未来结果导出失败（待诊断）

2026-12-01当前完整回归新增失败：同一原进程在`outcome_interfaces_cli_http_cursors_and_atomic_complete_tcp_export`报告FAILED，具体断言待本轮结束后输出；已保存不可变日志前缀，原因尚未确定，未重跑或改代码。比较仍84/85，先诊断并修复该失败，再完成4.8；同组summary的12项通过不能替代整体通过。证据`.local/m4-comparison/stage-20261201/outcome-failure-observation.json`。完整进程继续输出其他测试，不终止后重跑；具体断言与原始退出码以本轮最终日志为准，当前不猜测超时或产品错误。


## 2026-12-01：时间文本差异的确定复现与最小修复

2026-12-01完整回归时间比较修复：原进程7197.520秒结束，447项集成检查446通过/1失败。最终断言确认`outcome_interfaces.rs:614`把同一时刻`.69563Z`与`.695630Z`按字符串比较；八个导出文件已完整产生。独立副本改为解析UTC时刻后逐微秒比较，原失败载荷复现通过，1微秒差异/缺失/非法时间仍拒绝，fmt通过；三项接口PG与随后完整检查从新冻结副本进行，尚未验收，不改变报告算法或数据时间。证据`.local/m4-comparison/stage-clock-20261201/`，比较仍84/85、生产未变。失败断言、源归档及完整日志均保留；测试总数和生产构建输入不因断言修复改变。


## 2026-12-01：精确时间断言接口回归完成，接续新完整检查

2026-12-01完整回归时间比较修复：上一原进程7197.520秒结束，447项集成检查446通过/1失败。最终断言确认`outcome_interfaces.rs:614`把同一时刻`.69563Z`与`.695630Z`按字符串比较；八个导出文件完整。现改为解析UTC时刻后精确比较，保存载荷确定复现及1微秒/缺失/非法时间拒绝通过；原3项接口PG全部通过（15.24秒，含重编译176.719秒），fmt通过，修复已应用主工作区。主/隔离747份输入一致，534份运行时输入、脚本及原固定二进制保持。新原进程55380继续完整检查，4.8尚未验收、比较84/85，生产未变。证据`.local/m4-comparison/stage-clock-20261201/main-revision-proof.json`。修复仅改测试断言，没有修改任何业务时间或产品规则；原失败载荷和两轮完整失败均保留，新完整检查通过之前不勾选4.8。

## 2026-12-01：4.8最终统一验收与M4-03/04索引

2026-12-01验收：基准比较85/85完成。冻结747份最终验证输入，仅共享夹具栈隔离和精确时间比较两处测试修复，534份运行时构建输入及固定二进制保持；统一锁文件入口1520项测试通过（含889领域/应用单元及447片段/研究/比较集成检查），耗时7574.45秒；真实1644样本/13页完成28单位、两轮实际HTTP全文件一致，独立备份恢复的101张表2172519条完整行及40报告文件一致，2172334条旧完整行保持。真实Train/Tune/Test为空、36已知/1608未知及未拟合/未选择保持，不授予预测增益或概率资格。下一统计验证0/71，随后保守成交、M4集成和M5；生产M2/schema22未部署。


| 规划编号 | 实现及已验收行为 | 真实范围的限制 |
|---|---|---|
| M4-03a / B0 | 训练历史发生率/均值、固定种子随机双控制；完整原训练及八组件分母 | 当前Train为空，无可用拟合；双控制和失败仍保留 |
| M4-03b / B1 | 真实价格/量额窗口四列，统一精确缩放/L2候选、仅Tune选择及原始分数 | 当前训练/调参为空；exploratory不授予研究资格 |
| M4-03c / B2 | B1加完整当日市场名单三列；固定七列和实际能力名称 | 降级为B1+market_proxy，历史行业/风格缺失 |
| M4-04a / B3 | 十一列及历史概念时点合同，synthetic完整拟合支持路径、实际来源限制 | 真实缺历史概念，明确unsupported；不回填当前板块 |
| M4-04b / B4 | B2加完整原新闻窗口九列，独立十六列拟合及拒绝/未知分母 | 实际降级市场代理及新闻范围，当前未选择 |
| M4-04c / B5 | B2加完整群体/成员残差八列，独立十五列拟合与原分母 | 原群体未独立验证、无完整行业/风格，当前未选择 |
| M4-04d / B6 | 固定47/48列，原动态关联/成员确认链/必需状态证明及统一学习器 | 当前独立状态能力不足，unsupported；不删状态列或冒名回退 |
| 完整交付 | Common/Detector、不可变输入、原子持久执行/恢复、完整CLI/HTTP/中文报告及原子导出 | 混合计数不称为样本外成绩，原始分数不称校准概率，研究变化不称成交收益 |

当前统一入口为`RUST_TEST_THREADS=2 bash scripts/check.sh`，包含脚本语法、报告摘要、fmt、锁文件all-target Clippy以及专用数据库全测试和编译期约束；无忽略或过滤。项目当前未配置CI，不将本地结果称为CI通过。747份最终验证输入包括原有13个示例，两处差异为已复现栈溢出的共享测试夹具隔离及同一UTC时刻的精确比较；时间尾零格式差异不得冒充实际时点差异；534份运行时构建输入与固定二进制保持，主工作区与隔离验证清单逐项相同。原真实执行/备份仍绑定原归档，两次修复的测试归档及输入等价证明单独留存；不重写原证据身份。新统计验证仅准备文档，未混入当前Rust检查。原实际数据不足与全部不支持状态保持，统计验证和成交模拟仍未交付。完整证据`.local/m4-comparison/stage-20261201/acceptance-proof.json`，最终统一日志`.local/m4-comparison/stage-clock-20261201/unified.log`；原统一栈溢出、第二轮时间字符串断言失败、初始意图预留校验失败及原计算接续证据继续保留。
