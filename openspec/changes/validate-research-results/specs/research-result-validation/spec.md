## ADDED Requirements

### Requirement: 原始分数诊断绑定完整实际发布输入
系统 MUST 在原共同读取、空间、访问和期限预算内，从同一只读快照的完整原评价页、扫描和物理发布关系准备单个SourceRawDiagnostics单位。系统 MUST 保留原组件自身五用途分母、完整原分数排序、连续误差及全部未知、不可用和数值失败，不额外引入任意配对组件。准备不授予持久发布、SourceComplete或独立Test资格。

#### Scenario: 原单位先于同组件校准
- **WHEN** 原来源全部评价页和扫描已发布，而后置Calibration尚未发布
- **THEN** 原始诊断仍可准备，结果绑定原协议、来源、统计计划、单位及全部实际页/扫描引用；不反向要求后置校准，不改变原单位顺序

#### Scenario: 跨页同分和晚发生的数值失败
- **WHEN** 同一用途的原观察跨页，包含同分、缺失预测或末行计算失败
- **THEN** 五用途完整分母保持，原合格逐行贡献统一累加、跨页同分统一排序，不平均页均值或页AP；各指标保留原全部失败及分母，失败指标不冒充成功，其余指标按原规则保留

#### Scenario: 不完整、错源、超限和取消
- **WHEN** 原页或发布扫描缺失、正文不符、来源身份不匹配、共同预算超限或准备被取消
- **THEN** 整次准备失败，不返回完整诊断或推进持久进度，读取连接释放；真实零范围独立保留五用途空计数和原完整扫描，不制造页面或可用概率

### Requirement: Immutable complete validation protocol
系统MUST在执行前冻结完整来源选择、目标/轨道、时间折、比较模板、场景、主指标/假设族、校准/发布条件、种子及所有版本，保持规范化业务身份和真实首次登记时间。

#### Scenario: Equivalent request and conflicting intent
- **WHEN** 原请求以不同合法十进制表示重试，或同intent改变任一业务字段
- **THEN** 等价请求返回同一协议，异请求明确冲突，原清单、时钟和全部产物不变

#### Scenario: Missing policy or unsupported variant
- **WHEN** 请求遗漏发布条件、包含未注册算法/版本、非法时间折或超预算
- **THEN** 登记前拒绝，不生成默认有效性条件，不把构建ID变化当模型算法变化

#### Scenario: Complete parent and child protocol identity
- **WHEN** 等价完整请求重试，或改变父/子意图、任一重试预算、种子、原来源、精确时间/门槛、场景清单或实际构建
- **THEN** 等价请求保留同一规范正文和内容身份，改变任一冻结选择则同intent冲突；完整元数据计入8MiB预算，父/子意图不得复用；内容hash不证明来源、首次登记或Test未曝光

### Requirement: Honest preregistration and final test use
系统MUST区分registered_run与retrospective_review，保留规范化观察范围的协议/子任务/最终Test曝光关系，不允许事后补登记或反复择参获得独立验证资格。

#### Scenario: Existing results and renamed protocol
- **WHEN** 同一真实来源/目标/Test观察范围已有结果，调用方换intent、阈值或名称重新登记
- **THEN** 原曝光仍可核验，该范围不能成为首次未使用Test；探索复核保留not_preregistered及原结果

#### Scenario: Frozen registered execution
- **WHEN** 新协议在预定子任务前登记并首次执行全部预注册主Test与敏感性清单
- **THEN** 子任务绑定原协议及预留身份，首次完整评价封存；后续只读复算不修改协议，也不成为第二次调参机会

#### Scenario: Unknown external or legacy exposure
- **WHEN** 历史曝光不可核验，或操作者可能在系统外已观察历史
- **THEN** 披露系统内证据的实际边界；未知历史不默认无曝光，不宣称系统证明了外部盲测


#### Scenario: Complete actual Test observation identity
- **WHEN** 从完整原依赖图构造主Test、最终保留Test及各场景的观察范围
- **THEN** 所有原Test行含未知/排除/重复留在物理分母；按原日线观察键排序去重，原metric/horizon决定目标域，intent/名称/阈值/响应表示/轨道及处理时刻不重置该域内观察身份；阈值复用原来源，真实空和未选分别保留

#### Scenario: Partial reused observation range
- **WHEN** 相同目标域的范围增删观察或改变窗口，导致整个范围根变化
- **THEN** 完整交集核验仍列出全部共有观察；不同目标域、任一真实空范围和已核验无交集分别标记，均不能仅据此授予未曝光资格；共享预算和取消失败不返回部分结论


#### Scenario: Previously used observations renamed as Test
- **WHEN** 当前Test观察在旧研究的Train/Tune/Calibration中已经用于拟合、选参或产生可见标签/结果
- **THEN** 曝光规则保留原用途和实际使用事实，不能因旧记录不是Test而授予首次未使用资格；历史不可核验时保留未知

#### Scenario: Original registration cutoff and sealed replay
- **WHEN** 相同完整协议继续原评价或复读封存，原子历史检查覆盖原范围预留时点
- **THEN** 复用原登记/预留/历史截止与全部原子意图；后来的自身结果不被改写成原先曝光，重复Start/Resume不创建第二次评估；改变协议或范围不能借原封存或旧截止，未完整封存不能作为完整只读结果

#### Scenario: Unknown evidence and complete failure reasons
- **WHEN** 历史不完整、子任务归属或预留证据缺失，或同范围既有曝光与缺口并存
- **THEN** 保留全部缺口及各实际用途/共有观察计数，已知曝光不被未知覆盖，空范围不授予首次资格；纯规则结果不充当物理曝光凭据或证明外部盲测

#### Scenario: Complete actual source catalog for saving
- **WHEN** 完整内部历史准备进入首次保存，包含研究、比较和既有验证预留以及零/部分发布来源
- **THEN** 同一原快照保留每个实际父任务的完整请求身份、构建、登记时刻与全部连续真实收据/代次/提交时刻，来源序号与原用途一致；不能用子构建或业务hash代替原字段，不能以空发布省略来源，累计预算/取消失败不返回部分目录；目录不授予首次或统计封存资格

#### Scenario: Complete canonical holdout encoding without premature persistence authority
- **WHEN** 实际完整来源历史准备保存，并含失败、未执行、未知/零交集和旧账本声明
- **THEN** 原scope、schema41兼容账本与版本化完整扫描诊断保留全部来源、用途、交集、原分母/状态、子关系和真实扫描锚点；来源局部坐标正确映射实际扁平目录，未知不变成已确认，编码/规范化/SQL缓冲共享原预算，取消/超限拒绝全部输出；编码不构成已提交扫描依据，不补造首次时刻或旧资格

### Requirement: Complete verified evaluation population
系统MUST逐原页核验真实研究/比较发布、模型和预测正文，保留全部原行及四段/范围外、资格、分母、未知和失败，不以内容hash替代完整来源。

#### Scenario: Missing or changed physical publication
- **WHEN** 任一原页/模型/依赖/收据缺失、实际正文变化但外根相同，或来源混用/不可见
- **THEN** 整个当前准备拒绝且进度不推进，旧事实不变，不返回样本不足掩盖损坏

#### Scenario: Unknown labels and absent predictions
- **WHEN** 原行标签未知、隔离排除、模型不支持或数值失败
- **THEN** 完整保留该行及独立原因，不填零/负例、不删模型、不通过减少分母宣布评价完整

#### Scenario: Complete immutable row without premature source authority
- **WHEN** 绑定原样本、cohort和七模型八组件，存在未知/范围外/零标签或数值失败的原预测
- **THEN** 原时钟、标签、依赖声明、分数及全部排除正文完整保留；错样本/分区/模型/政策或删组件拒绝，不能由JSON自报构造有效评价行，单行一致性仍不证明完整页、物理来源或发布资格

#### Scenario: Complete source binding including an empty population
- **WHEN** 实际完整原比较为非空或零范围，并与协议场景绑定
- **THEN** 必须核验原完整发布目录及七模型正文、目标/轨道/全部分区、实际构建和完整子请求或固定复核上下文；零范围不省略模型或Summary、不虚构空页，阈值场景沿原主来源，未选择替代模型仍不可用

#### Scenario: Complete original read shares budgets through nested restoration
- **WHEN** 回顾来源读取原研究、目录、七模型、全部预测和Summary，调用方已有持有数据或已消耗来源字节/访问
- **THEN** 每次嵌套正文复读累计原预算，完整物理正文仍核验；足够额度保留原完整结果，少一字节/访问、共享空间不足、数据库等待中取消或超时均不返回部分来源；空范围仍核验七模型和Summary，单连接只读不得创建协议或改旧事实

#### Scenario: Atomic continuous page scan
- **WHEN** 连续读取跨128行的原输入/预测页，出现缺页、重复/乱序、错根、预算不足或末尾取消
- **THEN** 当前页失败时原研究和预测计数均保持，完整结束才返回全部原四段/范围外分母、七模型八组件计数及有序页链；当前页及原来源/模型共用持有预算，物理正文复读仍是实际端口义务

### Requirement: Separate paired common and conditional detector results
系统MUST在原Common人群配对比较，在Detector原各自可评分范围报告诊断并将阈值触发条件指标分列，分开Train、Tune、Calibration和Test的用途。

#### Scenario: Different model availability
- **WHEN** 两模型在Common行中预测覆盖不一致，或Detector各自人群不同
- **THEN** 保留双边原分母和配对缺口；不同人群的成绩差不能成为共同样本增量证明

#### Scenario: In sample or calibration fitted score
- **WHEN** 指标来自Train、Tune或用于拟合校准器的Calibration
- **THEN** 显示其用途，不作为最终Test预测/校准成绩，不混入最终样本外汇总

#### Scenario: Non-triggered scores and undefined continuous events
- **WHEN** 有合法未触发预测、连续目标未定义二元事件，或同一行既缺标签又缺预测
- **THEN** 未触发分数仍可用于原响应指标，连续无事件不使原响应指标失效；原事件不适用与未知分别保留，标签和预测缺口各自完整计数，不缩小双方原分母

#### Scenario: Complete bounded cohort batch
- **WHEN** 统计最多128个原评价行，包含四段及范围外、不同模型可用性和原失败
- **THEN** 保留五组及双边完整计数、固定七模型身份/政策/轨道/原序，单边或双边缺分数单列；错来源、超限或取消拒绝当前批，局部批摘要不能证明全范围完成或研究资格

### Requirement: Exact continuous and ranking metrics
系统SHALL实现连续目标的平均绝对预测误差、均方误差和偏差，以及二元目标的同分数聚合PR曲线与非插值AP，保留精确值及全部分母。

#### Scenario: Tied scores and reordered pages
- **WHEN** 多个样本分数相同，合法分页边界或输入存储顺序改变
- **THEN** 固定原身份与同分阈值组给出相同结果，AP不使用梯形插值，重复计算一致

#### Scenario: Empty or single class evaluation
- **WHEN** 没有合格行、没有正例、只有单一类别或连续目标没有事件定义
- **THEN** 零分母、单类、无事件及实际可定义点估计分别披露，不给不适用指标填成功的零

#### Scenario: Continuous numerical failure and exact row rounding
- **WHEN** 精确减法、平方或累计超过支持范围，或逐行值位于Q12半单位边界
- **THEN** 先检查精确乘减再执行ties-even量化，累计原逐行值后除完整合格数；三种指标独立保留全部失败及原单位，不能删失败样本或先舍入差值再平方

#### Scenario: AP rounds only the complete mathematical value
- **WHEN** 递减分数的原标签为[1,0,1,1]，或精确率/召回展示小数已经量化
- **THEN** AP按原整数计数项计算29/36，最终Q12为0.805555555556；不返回逐项舍入的0.805555555555，不把显示曲线小数作为精确输入

#### Scenario: Event direction and numerical ranking ties
- **WHEN** 原Binary标签定义为lt/le，或Continuous使用lt/le事件，且原分数存在0.50/0.5
- **THEN** 前者仍按正例模型高分排序，后者按原响应低分排序；数值相等分数合为同一阈值组，原正文保持

#### Scenario: Uncertified AP rounding
- **WHEN** 精确有理数辅助分母超过固定64位界且24位包围区间跨最终Q12舍入边界
- **THEN** 保留全部曲线、计数和区间，AP明确numerical_failure，不猜测中点、删项或改变舍入政策

#### Scenario: Complete source ranking across original pages
- **WHEN** 一个用途的相同分数分布在多个已核验原评价页，且两边存在未知、缺预测或不支持的样本
- **THEN** 完整接收同一来源/模型的全部连续页并匹配实际完成扫描后，按用途合并同分计算AP，保留双边原分母和Common共同子集；Detector仅保留各自范围，不平均各页AP或删除合法未触发分数

#### Scenario: Ranking source failure preserves accepted prefix
- **WHEN** 页来源/模型/政策不符、重复或缺页，或共享字节预算超限、最后检查取消
- **THEN** 拒绝不完整结果且不推进失败页，成功前缀可重试；真实零范围仍需原完整扫描与模型证明，全部用途/排序/先前输出共用预算

### Requirement: Original discovery and delay audit
系统MUST把实际原发布的完整检测和延迟绑定到同一验证来源、七模型及完整预测范围，保留所有原计数、用途和未知原因，不重新定义已发布的统计含义。

#### Scenario: Complete original summary and zero population
- **WHEN** 原完整汇总包含每日/四阶段/区间外计数，或原登记范围为空
- **THEN** 原八组件及所有分母保持，零范围仍核验实际七模型和最终发布；总计仅作审计，不混合Train/Tune/Calibration/Test绩效

#### Scenario: Actual summary identity and cancellation
- **WHEN** 汇总视图的上下文、单位、根或发布时点与实际来源目录不符，或共享预算超限、最后取消
- **THEN** 拒绝完整审计输出，实际最终正文/收据核验凭据为私有运行时证明，不允许以Prepared正文和可构造context/index拼装已发布视图；原报告序列化保持，失败不改变原发布或返回部分结果

#### Scenario: Relative delay is not event lead time
- **WHEN** 原来源没有独立事件起点，或当前场景登记了另一个阈值
- **THEN** 原事件提前量保持未知及原原因，片段内相对微秒独立展示；此处保留原已发布检测，阈值重算另行验证，不能把包装的原统计作为新阈值结果

### Requirement: Original attribution evidence and independent response audit
系统MUST把逐日原关联与成员证据绑定实际比较登记的完整来源，逐候选诊断沿原评价页、关联规则和独立确认账本；完整日级证据不能按候选数重复累计。

#### Scenario: Actual day and both material identities
- **WHEN** 读取原关联和成员材料，包括零候选日
- **THEN** 同时匹配实际冻结日清单的原研究context、序号、候选根、时点/模式/来源性质、完整候选数及两种材料根；材料缺失、混日/混研究或变化必须失败，不能以相同ID、自洽摘要或空对象替代实际来源

#### Scenario: Complete original evidence and unknown semantics
- **WHEN** 原来源有缺能力、已观察空、前驱确认闭包或仅部分独立确认
- **THEN** 原完整正文、来源根、能力、限制和原计数保持，链接None与Some(0)分开；成员只按原selected_runs计数，已证实子集不成为完整分母，前驱成员不重复累计，空成员池不产生默认有效比例

#### Scenario: Attribution shared budget and cancellation
- **WHEN** 来源/模型、调用方、两种材料、输出和工作区超出联合预算，或最后检查被取消
- **THEN** 拒绝完整输出且原材料保持；借用原正文和不可变根，不复制完整行情/确认图或重新授予统计资格

#### Scenario: Candidate evidence with original independent response
- **WHEN** 对同一实际评价页中的候选分析关联完整性、成员确认和响应
- **THEN** 核对原样本/成员/时点/用途，复用单个原关联窗口索引和原唯一成员run；确认与响应各自的通过/失败/未知及原分母保持，未知不能作失败，交易关联或自举确认不能成为独立归因真值

#### Scenario: Distinct attribution ratio denominators
- **WHEN** 原选定成员池包含已确认、未通过或未知成员，以及通过、失败或未知响应
- **THEN** 确认/响应未知率分别以完整原池为分母，已知响应通过率只以通过加失败为分母；保留原整数计数并一次精确Q12量化，无run、空池和无已评估响应分开说明，计数不守恒不能输出结果

#### Scenario: Actual page and reusable original day projection
- **WHEN** 将实际评价页绑定原逐日审计并重复投影候选
- **THEN** 核验同一来源、原sample/snapshot/成员/时点/用途，复用原窗口和借用索引；错页、跨日、不存在索引、重复材料、预算失败或取消明确报错，全部五类用途及原population保持，未来标签/缺预测不能改变证据内容或删除行

### Requirement: Original joint component agreement diagnostics
系统MUST在同一原样本上按原冻结触发政策比较不同组件，保留完整双边分母、缺预测及五类用途；联合一致性不是准确率或共同样本增益证明。

#### Scenario: Joint decisions and unknowns
- **WHEN** 两个组件触发、未触发或未知
- **THEN** 输出双方触发、双方未触发、仅一方触发或不可比较；任一未知均不可比较，保留两边原分数/原因/错误，不能把双未知当一致或由边际计数推算联合结果

#### Scenario: Prediction diagnosis independent of future labels
- **WHEN** 双方有已知原触发但标签未知、无二元事件或不具备绩效评价资格
- **THEN** 保留描述性联合状态及原资格；五类用途、Common/Detector和原population分别呈现，不因标签缺失删行，不将Detector交集冒充Common增量

#### Scenario: Actual complete page and original models
- **WHEN** 绑定原实际评价页及两个不同组件，包括B0两个控制
- **THEN** 核验同一来源，保留完整原序、政策/七模型身份、每行原样本和双边诊断，以及每种用途的完整五状态计数；同组件、错来源/模型/原序拒绝，局部页不冒充全范围完成

#### Scenario: Joint diagnostic workspace and cancellation
- **WHEN** 原来源/模型、完整页、调用方、分母、输出和编码超预算或最后取消
- **THEN** 拒绝整个新页且原数据不变，不在各行重新授予完整预算或返回部分成功

### Requirement: Exact probability scoring and explicit infinite loss
系统MUST只对指定校准器的概率计算Brier、自然对数Log Loss和可靠性表，受检Decimal运算不得转f64或隐藏裁剪。

#### Scenario: Boundary probability contradicts outcome
- **WHEN** 概率0对应正例或概率1对应负例
- **THEN** 保留该行并输出明确无穷损失及失败资格，不使用隐藏epsilon、不删除该样本

#### Scenario: Arithmetic overflow or uncertified logarithm
- **WHEN** 精确运算溢出或有界对数计算不能达到注册误差界
- **THEN** 保存numerical_failure和完整输入分母，不能替换为零、样本不足或近似成功值

#### Scenario: Wide logarithm interval and ambiguous final rounding
- **WHEN** p=10^-28产生超过96位Decimal容量的Q28对数端点，或p=0.8838598328751135492973542691在256项后仍跨Q12舍入边界
- **THEN** 前者由受检i128定点端点和有界宽运算保留区间，只把最终Q12值转换为Decimal；后者明确numerical_failure，不选区间中点或缩精度伪装确定结果

#### Scenario: One frozen probability across all metrics
- **WHEN** 原校准块的正例数/样本数不能精确表示为12位小数
- **THEN** 映射时仅一次ties-even量化并保存原整数比值和政策版本；Brier、Log Loss、ECE分箱及重采样均使用同一已发布概率，不能各自选用不同精度

#### Scenario: Probability scoring complete denominators and separate failures
- **WHEN** 提供行混有未知事件、缺概率、无穷损失或某项精确运算失败
- **THEN** 分别保留全部行、已知/未知、有/无概率和完整合格分母；两类损失各自累计有限/无穷/失败，不输出成功子集均值，数值失败优先并保留无穷事实

#### Scenario: Numeric scoring cannot authorize calibrated input
- **WHEN** 纯数值函数接受某个[0,1]十进制，或原模型分数恰在此范围
- **THEN** 可计算性不授予实际校准资格，实际评价必须绑定原完整行及指定冻结校准器的统一概率，不能直接拿原分数评分

#### Scenario: Probability scoring cancellation or invalid input
- **WHEN** 输入非法、原序重复/乱序、达到累计容量或在最终返回前取消
- **THEN** 原累计及最后原序保持，可在同一原序重试；无事件范围不被当成未知负例

#### Scenario: Actual probability source and complete denominators
- **WHEN** 原完整评价页经同源的两个实际校准器评分
- **THEN** 全部原行/模型/用途、原cohort/事件排除、预测缺失与校准状态保留；数值输入分母等于每侧原合格事件数，集合内无校准概率仍记缺失，集合外已知标签不改成未知，裸分数不能当概率

#### Scenario: Common probability pairing and Detector separation
- **WHEN** 两侧校准概率的可用范围不同
- **THEN** Common仅在同一原共同事件且双方有概率的交集计算两侧损失，另外保留共同事件中的全部四种概率缺口计数；两侧配对分母相同，Detector不生成Common指标

#### Scenario: Components absent from declared contrasts
- **WHEN** 实际完整来源包含八组件，而默认或声明的对照没有覆盖其中某些组件
- **THEN** 每个组件仍以自己的冻结校准和原完整评价页得到五用途概率指标及独立Test十箱，保留全部缺口和数值失败；不依赖任意第二组件，不因未进入对照而遗漏，不由组件准备授予SourceComplete或概率发布资格

#### Scenario: Atomic probability pages and complete scan
- **WHEN** 页缺失/重复/乱序、混来源/模型/政策、预算超限或最后取消，或读取零范围
- **THEN** 拒绝且原前缀不推进；只有同源完整扫描及原七模型/八组件/页链核验后输出全范围指标，零范围仍校验原模型，不平均页均值或删去无穷/失败行

### Requirement: Calibration only deterministic PAV
系统MUST只用合格Calibration行拟合固定原模型的加权PAV校准器，保存分数同值分组、块边界、整数正例/样本数及完整原来源。

#### Scenario: Test data changes
- **WHEN** 只改变最终Test标签、分数分布或后续可见数据
- **THEN** 原Train/Tune模型选择、校准块及既有映射不变，不在Test上重新拟合或翻转分数方向

#### Scenario: Continuous event direction and step boundary
- **WHEN** 原连续事件使用lt/le，或新分数恰在块边界/超出Calibration范围
- **THEN** 使用预注册方向和阶梯边界，保留外推标记；没有原事件时校准不适用

#### Scenario: Exact frozen numeric map
- **WHEN** 已计算原PAV块并映射精确分数
- **THEN** 在冻结方向后坐标上使用最后一个不大于输入的块左端点，保留相等比率的原边界；只对块的原整数正例/总数一次Q12 ties-even量化，输出原计数和块范围，不用展示小数改变块选择

#### Scenario: Extrapolation and unavailable mapping
- **WHEN** 分数位于合并块内部、恰好边界或超出原训练分数范围，或原拟合为空/单类/无事件
- **THEN** 合并块内部不新增边界，外推依据完整原分数范围且不因负坐标颠倒上下含义；不足/不适用不输出默认概率，非法分数拒绝，原拟合及冻结映射不变

#### Scenario: Numeric mapping scope and capacity
- **WHEN** 构造或查询数值映射，或调用方其他材料使联合空间超限，或取消
- **THEN** 原拟合、全部块索引/概率、摘要和当前输出共享原容量，失败不暴露部分结果；数值映射不授予实际校准、目标/模型或概率发布资格，这些须由实际原来源接线核验

#### Scenario: Actual calibration model and page binding
- **WHEN** 用完整原Calibration结果构造实际映射器并映射原评价页
- **THEN** 来源根、原模型、轨道、目标/政策、完整扫描一致且组件固定，错误来源或模型不能混用；只接受实际原页，全部原序和分数保留，裸数值或JSON不能取得实际权威

#### Scenario: Missing prediction and calibration remain independent
- **WHEN** 原分数缺失或校准不可用，或原分数存在但标签未知/未触发
- **THEN** 原决策错误/未知原因和校准状态同时保留，不补默认概率；有分数仍数学映射而不改变原评价资格，各用途保持且Test不重新拟合

#### Scenario: Actual mapping shared budget and cancellation
- **WHEN** 原来源/校准、当前页和其他已持有材料共同达到容量边界，或逐行映射取消
- **THEN** 原PAV只计一次但不遗漏任何其他持有材料，失败不暴露部分页、重试保持原根；原页映射不冒充完整评价或支持/发布资格

#### Scenario: Insufficient or one class calibration
- **WHEN** Calibration为空、单类或未达到注册样本/组数/类别门槛
- **THEN** 返回独立不足原因且无默认有效校准器，原模型/完整评价账本保持

#### Scenario: Explicit support thresholds and complete shortfalls
- **WHEN** 对单一原Calibration的样本、combined组和正负类别数判断支持资格
- **THEN** 使用不低于工程下限的显式声明，相等通过，较高声明不能退回默认值；按固定顺序保留全部不足实际值/下限及原拟合状态，不用其他阶段或跨折样本补位，不适用事件不生成默认拟合

#### Scenario: Actual dependency counts and support authority
- **WHEN** 从实际完整Calibration结果生成数量支持结论
- **THEN** 逐组原依赖身份及样本/正例整数和与原拟合/用途计数一致，完整性错误拒绝；结果绑定原来源/模型/组件/校准及显式门槛，预算或取消不返回部分结果，数量足够仍不代表允许发布概率

#### Scenario: Exact block ordering and equal ratios
- **WHEN** 相邻块均值相近或比值相等，且分数边界不同
- **THEN** 按整数交叉乘积比较，仅严格下降才合并；相等比率保留各自分数边界，展示舍入不得改变块结构

#### Scenario: Weighted cascaded pooling and original ties
- **WHEN** 同分组权重不同、后续组导致多次回退合并或不同精确分数显示为同一小数
- **THEN** 保留精确分数组和原整数计数，以严格整数比率决定级联合并，不平均组均值或先舍入分数；相同比率的不同边界保留

#### Scenario: Numeric PAV capacity and source authority
- **WHEN** 数值输入重复原身份、超过单实验/联合空间上限或中途取消
- **THEN** 拒绝整个新拟合且原输入保持；数值最优解不授予实际Calibration来源/完整分页或发布资格，单类不生成可映射块

#### Scenario: Complete original Calibration population
- **WHEN** 收集实际原来源的全部评价页并拟合一个原组件
- **THEN** 核验七模型/政策、原序和完整扫描链，保留五类用途和缺预测/未知/排除分母；只用合格Calibration行，包括合法非触发行，跨页同分统一拟合，保留原combined组及每组正例/总数

#### Scenario: Source failure and Test isolation
- **WHEN** 缺页、混来源/模型、取消或共享容量不足，或仅Test原分数/标签发生变化
- **THEN** 前四类情况拒绝且不推进当前页；仅Test变化不改变Calibration拟合输入、数值组和块，完整来源审计仍保留变化；零范围也验证实际模型，拟合不授予支持门槛或概率发布资格

#### Scenario: Complete calibration storage and original page references
- **WHEN** 原来源显式启用完整Calibration存储合同并保存已准备的组件正文
- **THEN** 正文保留原完整扫描、模型、政策、全部用途计数、同分组、PAV块和支持不足；每条页引用通过实际外键核验原单位、根、代次与首次时刻，正文、全部页引用和匹配收据同笔提交

#### Scenario: Calibration storage cannot reclassify partial or old facts
- **WHEN** 缺正文/收据/原页引用、同根正文关系或计数错配、末尾owner失效，或试图把旧结构收据只用新启用标记追认为完整校准
- **THEN** 拒绝整笔写入且原行/时刻保持；合法单类、不足、零范围和不适用仍可完整保存，数据库结构核验不授予概率发布资格

#### Scenario: Owned original calibration publication and retry
- **WHEN** 当前父任务owner提交原计划的一个完整Calibration单位，或在丢响应、并发重复和接管后重试该单位
- **THEN** 重核原完整输入页/扫描与实际引用、原编码和累计预算；正文、全部页引用与匹配收据同笔提交，重复返回首次正文、代次和时刻；接管后可以连续提交下一组件，旧owner、关闭attempt、混用正文和旧结构收据后补均拒绝，失败不留下部分产物或修改原模型

### Requirement: Independent calibration assessment

系统MUST在校准器冻结后用独立Test评价校准，保留十个固定箱、每箱分母及ECE的不确定性和限制。

#### Scenario: Empty bins and unsupported source
- **WHEN** Test部分箱为空、来源研究资格不足或必需范围没有可评价概率
- **THEN** 空箱保留且比例未知，来源不足不因拟合成功提升；Calibration拟合成绩不能补位

#### Scenario: Exact event reliability and rounding
- **WHEN** 使用原校准器冻结的Q12事件概率计算固定十箱和ECE
- **THEN** 精确0进入首箱、1进入末箱，其他边界左闭右开；箱内只累计原合格且有概率事件，ECE由精确概率总和与正例整数计算后一次Q12量化，不能先舍入箱均值/正例率或改为分类正确率

#### Scenario: Full Test support and original scan
- **WHEN** 原完整概率扫描含Test未知事件、已知排除、无概率或其他四类用途
- **THEN** 分别保留全Test与各箱支持和原缺口，缺概率不进入任何箱；非Test仅留排除计数，合格N与原Test概率评分一致；同页原子暂存及完整扫描绑定保持，失败不推进，点ECE不授予支持或发布资格

### Requirement: Conservative complete dependency groups
系统MUST核验原谱系、证券、实际信息区间和时间块，使用完整combined组及跨折真实依赖，不用行数冒充独立样本量。

#### Scenario: Complete original dependency body binding
- **WHEN** 验证读取完整原研究登记和实际比较评价来源
- **THEN** 同时核验实际原上下文、完整Source/Prepared正文与全部计数/批清单，保留原日历、谱系别名、证券/时间块、实际信息区间和全部依赖组；同根改正文或另一原登记必须拒绝，零样本不丢来源资格要求

#### Scenario: Original evaluation pages and bounded dependency reuse
- **WHEN** 实际评价页与已绑定原完整依赖一起用于统计
- **THEN** 核验相同来源、完整原页范围/顺序和逐行根/分区/隔离/依赖；共用预算并支持取消，失败不返回部分证明，逐页不重算完整原分组或筛掉未知/排除连接点，单页通过不冒称完整评价或跨折独立性

#### Scenario: Merged split episodes and shared observations
- **WHEN** 多行属于关联片段、同证券/时间块或多个折重复同一Test观察
- **THEN** 保留依赖并在主汇总去重/绑定，不能拆组增加独立数，敏感性重叠单列

#### Scenario: Complete compact dependency projection
- **WHEN** 已核验的完整原依赖进入跨折准备
- **THEN** 投影全部原行、隔离事实、原combined成员、规范祖先与物理别名、证券及原块实际日期，未知/排除连接点保持，零范围保留来源和日历；容量或取消失败不返回部分证明

#### Scenario: Daily observation identity survives physical reruns
- **WHEN** 同一目标下同日、同原语义来源及同冻结成员集合因运行或盘后读取时刻不同产生不同物理样本
- **THEN** 使用相同日线观察身份并保留物理变体；改变成员分母、日期或语义来源改变该身份，标签/预测/是否合格不改变身份，不据不同身份宣称统计独立

#### Scenario: Complete declared dependency inventory
- **WHEN** 多来源投影按完整协议进入跨折准备
- **THEN** 每份投影绑定同一完整manifest的实际来源；固定顺序保留全部主折、敏感性、阈值主来源复用和未选择模型，缺失/重复/错协议拒绝，零样本仍需来源，接入顺序不改变身份

#### Scenario: Joint inventory admission and atomic intake
- **WHEN** 收集来源达到累计样本/空间边界或发生取消
- **THEN** 物理来源与含复用的声明场景样本分别计数且不重置协议预算，接入前核验原阈值邻域；失败不推进已接受槽位或返回部分完整清单

#### Scenario: Fixed main representatives and separate sensitivity denominators
- **WHEN** 完整主折或敏感性包含重复Test观察
- **THEN** 主汇总按协议/原序选择首代表并保留全部变体，未知首代表不因后来已知/可预测而替换；来源单独Test诊断和敏感性分列，最大组占比保留整数分子分母，空为未定义，未选场景不是零样本成功

#### Scenario: Actual metric eligibility binds complete pages
- **WHEN** 计算实际指标合格范围的组数和集中度
- **THEN** 使用同来源完整评价/概率页及原指标资格，仅固定代表进入主合格分母，不筛数值失败；自报坐标不授予资格，缺页/错页/取消不推进，主和敏感性不叠加

#### Scenario: Metric cohorts require original complete population
- **WHEN** 某来源的逐页指标资格准备完成，或该实际来源为零样本
- **THEN** 必须核对实际完整概率汇总中的原扫描、全部页行和组件数、原页链、固定比较组件及校准映射根、五类用途原资格计数；缺失、混用或取消不推进来源完成，全协议缺任一来源不返回完整子集证明

#### Scenario: Probability availability and numeric failure remain distinct
- **WHEN** 原响应、事件、概率资格或轨道的适用性不同
- **THEN** 保留各自双边及Common范围，Detector不生成Common资格；Binary的原响应计数不冒充连续指标适用性，缺概率不进入概率分母，而无穷损失或算术失败不得移除已合格概率样本

#### Scenario: One large group or uncertain independence
- **WHEN** 依赖连成大组、单组主导或独立性没有证据
- **THEN** 报告组数、集中度与限制，门槛不足不生成显著性成功，达到工程门槛不自动证明独立性

### Requirement: Bounded paired cluster resampling
系统SHALL以固定种子执行完整1024次按组重采样，同一配对使用相同组权重，保存每32次批次及完整失败分母。

#### Scenario: Actual complete group frame
- **WHEN** 指定主汇总或单场景Test指标进入按组抽取
- **THEN** 使用同根实际跨折图和完整指标合格结果，保留全局combined身份及原合格代表数；阈值引用原来源、敏感性独立，Detector的Common和未选模型分别明确不适用/不可用，实际零组不能变为成功统计

#### Scenario: Unbiased deterministic integer draws
- **WHEN** 固定种子和replicate从G个组中有放回抽取G次
- **THEN** 规范组顺序、全部u64种子位和replicate身份决定组权重；拒绝u64完整域末尾不足余数块的随机字后再取模，每次拒绝仍计入共同访问预算，完整重数向量含零权重且总和为G，配对共用该向量

#### Scenario: Complete weighted original scalar statistics
- **WHEN** 原有限、无穷或数值失败贡献进入整组加权统计
- **THEN** 每组合格代表完整匹配原框架，配对共用原行及权重，零权重排除完整组而非零保留原失败；有效计数不靠展开重复行或增加原样本上限，有限完整均值按原行分母计算，空/不适用/失败保持明确

#### Scenario: All-one weights preserve original arithmetic order
- **WHEN** 原点估计或全部组权重为1，且正负bias存在抵消或原前缀溢出
- **THEN** 保留原全体行顺序的完整计算结果与失败，不因分组而把原失败变为成功或相反；其他权重保留所选完整组的原数值失败

#### Scenario: Paired improvement retains original sums
- **WHEN** 共同样本两边的加权原损失均为完整有限统计
- **THEN** 先计算baseline原和减candidate原和，再按共同原行分母一次舍入；不得相减已舍入的组/边际均值，非有限差值或数值失败保留原两边结果并标记该差值不可定义

#### Scenario: Complete weighted tied-score AP
- **WHEN** 固定整组权重进入原完整排序
- **THEN** 使用原方向和全部原分数精度，同分整体累计加权TP/FP，并按完整加权正例分母计算非插值AP；不展开重复行或平均组AP，零权重整组排除，空/无正例/不适用及数值失败各自保留

#### Scenario: Weighted AP wider integer denominator
- **WHEN** 加权计数或AP项分母超过原未加权上界
- **THEN** 在N×G与其平方的受检整数界内计算，24位区间用长除法避免缩放溢出；原未加权界不变，辅助精确分数失效时仍保留完整区间，最终舍入不能认证则明确失败而不删replicate

#### Scenario: Complete weighted reliability bins
- **WHEN** 同一完整组权重用于原Q12概率及已知事件
- **THEN** 保留原十箱及p=1的最后箱归属，先合并所有组的同箱计数/概率和/正例再计算绝对偏差及ECE；不平均组ECE，不使用已舍入均值，零权重整组退出且空/不适用不变成零误差

#### Scenario: Weighted probability units exceed u64
- **WHEN** 完整加权概率单位和超过原未加权u64范围
- **THEN** 在N×G×10^12界内受检u128计算并输出精确字符串，最后一次舍入，原行数与全部加权计数保持；稀疏组箱最多原N项，容量或取消不产生部分结果

#### Scenario: Fixed complete statistic batches
- **WHEN** 已准备指标与其完整合格框架进入数学重采样批
- **THEN** 批号0—31映射固定连续32次，原可加配对共享同一draw，各诊断绑定各自指标分母；只保留当前权重和32个完整紧凑结果，所有数值失败/无穷/空/不适用均留册，错误或取消不能返回部分成功批

#### Scenario: Batch identity and cumulative resource use
- **WHEN** 同一批重试或在不同已用预算下复算
- **THEN** 范围/框架、原输入、统计种类、种子与全部replicate决定相同批根；先前结果和父级材料计入共同字节与访问预算，错框架、非法批号或回退至输入之前的计量拒绝，真实持久前缀仍须独立核验

#### Scenario: Restart and batch boundary
- **WHEN** 合法批次重放、进程恢复或页边界改变
- **THEN** 每个replicate身份/组权重及统计量一致，组内行不拆开，失败批不推进

#### Scenario: Undefined replicate or budget exhaustion
- **WHEN** 任一replicate无定义、数值失败或共享工作/访问预算耗尽
- **THEN** 失败replicate保留，区间/检验明确不完整；容量错误拒绝当前单位，不减少次数或丢弃失败继续宣称完整区间

### Requirement: Registered uncertainty and paired improvement tests
系统SHALL按注册nearest-rank百分位区间及居中cluster bootstrap单侧检验计算主配对可加损失改善，报告近似性和原最小改善。

#### Scenario: No or negative improvement
- **WHEN** 候选不优于简单基准、改善低于预注册幅度或区间跨越门槛
- **THEN** 保留负面效果与原p/区间，不反转检验方向、修改门槛或择取成功片段

#### Scenario: Monte Carlo boundary and unsupported hypothesis
- **WHEN** 重采样没有出现超越，或主检验不是当前支持的可加损失
- **THEN** p使用加一校正而非0；不支持的检验明确不可用，不能由点估计授予显著性

#### Scenario: Exact nearest rank at a rounding boundary
- **WHEN** 置信水平为0.9980468749999998且完整1024次重采样均可定义
- **THEN** 由精确尾概率计算下侧一基下标2，不先将尾概率量化成12位而错误选择下标1

#### Scenario: Complete interval batch population
- **WHEN** 数学区间消费32个原重采样批
- **THEN** 原框架/输入/种类/种子和连续replicate必须一致，1024个原值及失败全部保留；缺批、重复、错序、混来源或取消不能返回完整区间或推进失败批

#### Scenario: Finite complete distribution and original support
- **WHEN** 区间候选存在无穷、无定义、数值失败、不可用原点或少组
- **THEN** 分别保留完整失败计数、原点/原统计根及原样本/组数；非有限重采样为incomplete_resampling，原点不可用或低于64样本/20组时不输出区间，合法零/负数/常量保持，满足数值条件仍不授予来源或发布资格

#### Scenario: Centered exceedance equality and original counts
- **WHEN** 完整重采样统计恰满足D* - D_hat等于D_hat - minimum_improvement
- **THEN** 等值计入超越，保存完整超越次数c、1024次分母和未约分p比值(c+1)/1025；展示小数不用于后续判定

#### Scenario: Exact registered threshold and centered magnitude
- **WHEN** 最小改善在28位精度边界上改变，或直接计算两倍原点会超出Decimal表示范围
- **THEN** 用原整数和小数部分的受检整数比较保留精确符号与等值；不因12位展示相同而增加超越，不因可避免的中间溢出丢弃合法比较

#### Scenario: Paired test consumes original complete mathematical proof
- **WHEN** 主检验请求与原配对损失不一致、只提供单边/AP/ECE/bias，或原完整区间存在失败/少样本/少组
- **THEN** 错误损失和非配对输入明确拒绝；合法但不满足计算条件的完整结果保留全部原点/失败/支持原因及raw_p=null，不从可修改的公开区间或JSON获得执行资格，不以成功子集计算p

### Requirement: Full fixed family multiplicity control
系统MUST在整个预注册假设族内执行Holm校正，保留全部主假设、未知原p及实际校正顺序；同族共用精确alpha，整数比值决定排序、校正与阈值判断。

#### Scenario: Missing baseline or uncomputable test
- **WHEN** 必需对照不支持或某个假设无法计算
- **THEN** 假设不删除，原p保持null及原因，保守工作p=1单列，族大小不缩减

#### Scenario: Tied p values and reordered hypotheses
- **WHEN** 原p相同或请求中合法条目顺序不同
- **THEN** 按稳定假设ID确定顺序，校正p和结论一致，不把Holm校正p命名为FDR q值

#### Scenario: Rounded p equals the declared threshold
- **WHEN** 精确原p为1/1025而alpha为0.000975609756，或精确校正p为64/1025而alpha为0.062439024390
- **THEN** 精确比值均大于对应阈值，不能因12位展示相等授予显著性；原分子/分母及展示值分别保留

#### Scenario: Family alpha override or insufficient resolution
- **WHEN** 同族试图逐假设覆盖alpha，或固定64项假设、1024次重采样与族alpha=0.05
- **THEN** 前者登记时拒绝；后者保留协议和全部诊断，披露最小校正p为64/1025及insufficient_monte_carlo_resolution，不授予依赖该族的发布资格，也不把计算分辨率不足解释成没有增益

#### Scenario: Complete declared family and original paired evidence
- **WHEN** 校正消费原配对结果及明确不可用的数学证据
- **THEN** 原损失/最小改善/置信水平与完整计划一致，每个假设恰有一项同根证据；缺项、重复、额外项、修改族或alpha后复用旧证据均拒绝，明确不可用项保留原原因及工作p=1

#### Scenario: Compact evidence and independent family accounting
- **WHEN** 多个完整族包含相同p、少组或缺失对照，或执行期间取消/预算耗尽
- **THEN** 每族独立保留原大小/全部名次/计数与精确校正，不能跨族合并错误率声明；紧凑证据绑定原检验根且不能反序列化造p，失败不返回部分族或重置累计预算

### Requirement: Explicit scoped probability release gates
系统MUST分别保存工程、评价、校准、增量验证和概率发布状态；只有协议、来源/时点、拟合、独立Test、完整对照、校准及稳定性门槛均满足时才授予明确范围的发布资格。

#### Scenario: Independent engineering and statistical conclusions
- **WHEN** 工程完整产出全部诊断，但多个原数量、拟合、来源或场景门槛分别不足、未知、失败或未选
- **THEN** 工程完成独立保留，四项统计结论分别列出全部必需阻断与缺失门槛；原范围、全部错误与额外负面结果不能被其他成功项覆盖，无必需证据不得以空集合判成功

#### Scenario: No event and original rule conditions
- **WHEN** 连续目标没有事件，或者把数量、校准、ECE、原完整区间/全族Holm结果用于不同登记条件
- **THEN** 前者校准/概率为不适用且连续评价独立保留，后者拒绝混用；规则条件满足仍要求实际来源与持久曝光证明，不自授发布资格

#### Scenario: Complete actual calibration inventory
- **WHEN** 原完整来源矩阵包含成功、失败、阈值复用和未选场景
- **THEN** 每个成功来源要求八个实际冻结校准映射且核对原模型、目标/事件政策及完整页链；零来源保持八个原空或不适用结果，失败来源保留原失败而不制造零样本校准，全部额外场景保持

#### Scenario: Calibration inventory cannot substitute Test qualification
- **WHEN** 校准清单缺项、重复、混入外来来源/目录或执行时取消/预算耗尽，或清单完整但尚无独立Test统计
- **THEN** 前者拒绝整个新清单，合法清单按原来源和固定组件顺序保留全部原拟合/支持不足；后者不得从单来源物理小计授予主Test或发布资格

#### Scenario: Bounded capture of actual calibrations
- **WHEN** 完整八组件拟合及映射的合计正文无法同时保留在联合空间预算内
- **THEN** 允许逐组件从实际映射核验并捕获拥有原身份、五类计数、组/块数、完整支持状态和正文根的只读紧凑证明后释放原拟合；清单仍要求全部八组件和原支持阈值，累计访问/空间预算及取消保持，不以外部摘要、JSON或小样本证明代替原正文和后续持久验收

#### Scenario: Conclusions consume compact calibration evidence
- **WHEN** 完整校准清单已保存原拟合核验后的紧凑数学证明并释放各大拟合，结论规则消费该证明
- **THEN** 不要求重新同时驻留全部PAV，继续核对原事件/目标与支持阈值并保留全部不足；结果与原拟合门槛路径的规则状态和原因一致，数学证明不可反序列化或修改，不能授予实际来源或发布资格

#### Scenario: Required hypotheses retain their complete source obligations
- **WHEN** 必需假设引用未列入必需场景ID的范围，或同一来源被主范围和阈值范围复用
- **THEN** 从原完整协议派生对应范围、来源和实际有向组件的要求并合并物理来源义务；仅被额外假设引用的场景不凭空增加其他模型要求，未选范围保留缺口，全部额外诊断及原族/范围/对照坐标保持

#### Scenario: Model probability and dependency obligations remain distinct
- **WHEN** 必需对照使用连续原始损失或概率损失，或额外来源不属于必需发布范围
- **THEN** 前者分别要求实际模型或其冻结校准，主范围/显式必需场景有事件时要求B6概率校准，无事件不制造概率要求；后者仍是完整依赖图的必需来源，失败不能过滤，原完整来源能力限制不豁免，义务清单本身不授予满足或发布资格

#### Scenario: Failed required contexts survive successful same-kind gates
- **WHEN** 完整实际来源中有失败/取消，或必需替代范围未选择，而其他来源已有成功模型或校准
- **THEN** 保留失败来源/未选范围的每个原组件及不可用门槛、全部原原因与派生必需性，同类成功不能覆盖必需失败；阈值只复用实际物理来源

#### Scenario: Complete context projection retains all original limitations
- **WHEN** 实际完整上下文投影为结论门槛
- **THEN** 全部来源能力、原模型、场景、分层桶、滚动和三类敏感性覆盖保持，必需分层缺失明确列出，额外负面诊断不删；未绑定固定代表数值或实际曝光时不制造相应通过门槛，取消或容量失败不输出部分集合

#### Scenario: Diagnostic probability without validation
- **WHEN** 校准器可计算内部概率但Test不足、来源exploratory、预注册未知或对照失败
- **THEN** 概率只作为未验证诊断，CLI/API/报告不能称为已验证风险概率，所有失败原因可查

#### Scenario: Qualified scope and changed model
- **WHEN** 原范围完整通过，随后请求不同目标、窗口、规则、模型/校准器或能力范围
- **THEN** 原资格不自动继承；缺完整必需基准不能宣称完整M4增量验证

#### Scenario: Explicit release declaration and impossible support
- **WHEN** 发布条件遗漏、越过比例/容量边界、缺少必需B6对照或主场景，或概率主损失没有匹配原冻结事件
- **THEN** 拒绝声明；最低组数或正负数之和高于最低行数但仍在容量内可接受，实际支持与资格仍由独立验证判断

#### Scenario: Required historical strata and diagnostic-only context
- **WHEN** 必需层没有历史来源，或仅Detector/探索复核/缺少完整敏感性类型的协议声明合法
- **THEN** 完整保留未知层、诊断和实际不足原因，不用当前分类补齐，也不把合法声明当作完整M4或概率发布资格

#### Scenario: Original population coverage and metric-specific support
- **WHEN** 数量、未知标签比例、缺预测比例和单组集中度门槛消费完整Test范围
- **THEN** 覆盖比例使用筛选之前的原固定人口，指标支持使用其原资格下的固定代表和完整combined组；人口外行、未知与缺预测原计数仍保留，不用已知或成功子集作覆盖分母，不将敏感性样本叠加到主独立分母

#### Scenario: Exact inclusive ratio boundary
- **WHEN** 原整数比例与最多28位的登记上限比较，或上限为合法的0/1端点
- **THEN** 使用精确比值判定且相等可通过，1/3不能因Q12显示为0.333333333333而通过上限0.3333333333333333333333333333；不经过浮点数或放宽原检验alpha的开区间合同

#### Scenario: Unrounded reliability gate
- **WHEN** Test可靠性保留原十箱绝对偏差总和与合格N，且ECE显示值已按Q12舍入
- **THEN** 门槛比较原总偏差/N，不比较显示值；总偏差0.100000000001、N为3时可通过上限0.0333333333336666666666666667，不能因显示为0.033333333334而拒绝；原概率量化、十箱及未知/排除计数不改变

#### Scenario: All shortfalls and undefined denominators
- **WHEN** 同一范围同时存在数量不足、类别不足、过高未知/缺预测比例或过高集中度，或者分母为空及事件不适用
- **THEN** 保留全部各自失败和精确原值，未知与缺预测可重叠而不合并；零分母为未定义，无事件的类别/校准为不适用，均不能赋零后宣称通过；非法或相互矛盾的原计数应拒绝而非伪装成不足

#### Scenario: Original preparation conclusion and complete capability evidence
- **WHEN** 发布门槛准备绑定实际原评价来源与同一协议的原参数/schema证据
- **THEN** 保留原完整研究结论、登记/发布时钟、全部计数/依赖、逐日能力及所有限制；原准备model_fitted/research_eligible标志与后续模型事实分开，不据能力摘要或任务成功授予资格

#### Scenario: Mismatched or missing original release source
- **WHEN** 实际原结果缺失、另一协议或原来源/schema混用，或共享空间/累计访问超限及取消
- **THEN** 拒绝输出且原材料不变；不能接受可反序列化视图作为来源凭据，也不能将失败变为成功零范围；原敏感性证据身份保持

#### Scenario: Complete actual sources and original model decisions
- **WHEN** 发布准备汇合实际成功与失败来源、全部候选拟合和原Tune结果
- **THEN** 保留每个原来源及七基准八组件；成功来源缺证据、重复、额外或错协议应拒绝，实际失败的模型清单为缺失而非零样本成功；仅有拟合候选不代表已经选择，原选中惩罚值必须对应原成功候选和实际评分结果

#### Scenario: Unselected failures and independent B0 controls
- **WHEN** 未选候选拟合或Tune评分失败，或者B0历史均值失败、训练单类或无训练
- **THEN** 全部原错误保持；未选候选失败不抹掉实际已选模型，历史控制失败不抹掉非空训练池的随机控制，单类可计算性不授予类别支持；可计算状态与来源/统计/发布资格分开

#### Scenario: Complete actual scoped gap inventory
- **WHEN** 同一目录的完整来源/模型、原分层和完整滚动证据汇合
- **THEN** 核对原来源/依赖/行数和同一全图，保留主Test及每场景的全部对照、三类敏感性及所有原原因；required只标记而不筛除，Detector/探索复核/缺类型或无实际变化保持限制，参数变化不授予模型或统计资格

#### Scenario: Historical gaps, empty strata and unavailable complete graph
- **WHEN** 原桶已分类为空、历史正文不支持、某来源失败或替代模型未选
- **THEN** 分别保留空桶、unsupported、完整代表/组数缺失及未选范围，失败不能证明历史不支持或补零，原未知桶/成员缺口/全部物理计数保持；原分类数量不冒充指标合格支持
- **AND** 其他来源失败时，成功范围的分类/历史支持事实与全协议代表/组数缺失独立保留，矩阵接受该合法组合并单列计数不可用，不改写为局部失败或已观察空桶

#### Scenario: Full rolling diagnostics without inferred use
- **WHEN** 原拟合声明含未知/排除行，或与最终保留Test相交
- **THEN** 保留完整原观察/时钟/原因；未知和排除不直接证明实际使用，最终Test的声明交集即使未知/排除也保留限制，失败的全图不能被成功子图替代

#### Scenario: Original paired interval and complete Holm gate evidence
- **WHEN** 数学门槛消费所有原假设的区间证明和完整Holm结果
- **THEN** 核验完整计划、原观察/配对根及精确参数，保留必需与额外假设及全部原p/工作p/校正p；缺项、重复、额外、错计划或同ID换检验拒绝，明确不可用项不能被成功检验替代

#### Scenario: Additional required hypothesis with another supported loss
- **WHEN** 四组主损失对照已齐备，协议另登记与原目标/事件相容的其他损失作为必需假设
- **THEN** 保留该项原损失、最小改善及全部失败；按该项自己的原配对合同核验，不要求其等于主损失，也不把不可计算的额外项从完整清单删除

#### Scenario: Strict improvement boundary and independent shortfalls
- **WHEN** 原点或区间下界等于、低于或仅以第28位超过登记最小改善，或者支持/重采样/多重检验不满足条件
- **THEN** 直接比较原精确十进制，仅严格超过才满足改善门槛；各项失败、分辨率不足与完整分母分别保留，不以工作p、显示值或其他成功项覆盖，数学条件满足不授予实际来源或发布资格

### Requirement: Frozen chronological rolling evaluation
系统SHALL按协议的时间顺序执行全部原research/comparison折，沿实际标签终点、可用时钟、purging/embargo和依赖规则复用已有实现。

#### Scenario: Earlier test becomes later training
- **WHEN** 后一折训练包含前一折的Test观察
- **THEN** 只在后一训练截止已真实可见且隔离合格时允许，不能回流改变早先折或最终保留Test

#### Scenario: Failed or incomplete fold
- **WHEN** 一个预注册折不足、失败、取消或缺原子结果
- **THEN** 完整清单保留该折及原因，不能删除后封存成功的全折评价

#### Scenario: Invalid manifest or holdout intrusion
- **WHEN** 主Test重叠/乱序、最终保留折不是末折、场景重复/悬空/模式混用，或任一敏感性拟合区间及读取截止侵入最终Test
- **THEN** 清单校验拒绝，不排序掩盖非法输入；合法重叠敏感性Test只保留在其诊断范围，主折分母不重复计入

#### Scenario: Actual complete original label clocks before rolling reuse
- **WHEN** 绑定一个实际来源的全部原标签用于后续跨折核验
- **THEN** 同时匹配实际原登记/完整来源及依赖投影，保留全部原样本与未知/排除、原标签及选择根、所选版本/修正下界和全部原时钟/原因；空来源保持完整目标/时段，投影不授予跨折资格、不选择后版本，错误或取消不返回部分结果

#### Scenario: Complete rolling sources and cumulative budget
- **WHEN** 汇总完整实际图的原标签时钟，某一来源缺失、重复、混用或重置起始访问计数
- **THEN** 拒绝完成或当前接收，原已收前缀保持；只有全部实际来源及原全图同根才生成跨折审计，阈值复用和未选分别保持，共享空间及取消不可按来源重新授予

#### Scenario: Compact full observation reuse and final holdout intersection
- **WHEN** 同一原观察在多个早期Test和后Train中有未知、排除或重复物理行
- **THEN** 保存全部原成员和紧凑按源Test计数，以后Train自己的冻结标签时钟/原隔离判定复用；不回写早期标签或构造平方级两两组合；最终main Test与任何拟合用途交集单列，敏感性Test不增加主独立分母

### Requirement: Complete registered sensitivity scenarios
系统SHALL支持固定阈值邻域、训练窗口和已注册模型版本场景，保存全部参数、真实产物及逐场景失败，不以最终Test选择最好配置。

#### Scenario: Threshold versus retraining change
- **WHEN** 仅改变触发阈值或改变训练窗口
- **THEN** 阈值场景沿原分数核算检测，窗口场景绑定实际独立拟合，不能把阈值重算冒充模型重训

#### Scenario: Exact original-score threshold page
- **WHEN** 一个已声明阈值场景消费同协议主来源的实际完整评价页
- **THEN** 保留全部原行及七模型八组件、原分数/模型/标签/事件/失败，只按同方向新阈值精确比较得到派生触发状态；未选模型的候选分数不能替代原实际组件，页投影不宣称完整统计

#### Scenario: Complete derived detection with unchanged original counts
- **WHEN** 新阈值检测核心消费完整声明的七模型原冻结行及全部128行批次
- **THEN** 复用原覆盖/误报/排除计数规则，保留每日及五用途、完整未知/失败和独立事件；派生计划和输入链绑定原政策、新阈值、原行根及新状态，零样本也保持身份区别；数值完成不能授予实际来源资格

#### Scenario: Derived detection atomic batch and original compatibility
- **WHEN** 新阈值批次错序/混模型/混政策、不完整、超共同空间/累计访问或在最后取消
- **THEN** 保持原行和已接受前缀，完整集合才能结束；原检测入口的序列化、身份、计数和相对延迟链保持兼容

#### Scenario: Threshold delay validates each original first-pass batch
- **WHEN** 延迟核心第二遍读取完整阈值检测使用过的原七模型行
- **THEN** 先核验第一遍私有批末链根再推进，错序/重复/变模型/变政策不能污染可继续前缀；完成时还须匹配全部行数和最终摘要，片段与snapshot的实际来源绑定另由完整页核验

#### Scenario: Changed first trigger preserves original episode reference
- **WHEN** 新阈值改变首次触发，原片段还有更早未知预测或非人口行
- **THEN** 参考点仍为原人口观察的最早时刻，早期未知继续限制解释，非人口行不移动参考；分别保留各用途与模型的精确相对微秒，不制造事件提前量，旧延迟及检测序列化保持

#### Scenario: Threshold identity and shared work boundary
- **WHEN** 阈值场景混用协议/主来源/原页、重置累计访问或超出共同空间，或在页末取消
- **THEN** 拒绝派生来源或该页，原正文及既有前缀保持；身份同时绑定原来源/页/行与新政策，未知错误正文不得截断或改成零预测

#### Scenario: Missing alternative version or adverse scenario
- **WHEN** 没有第二个可核验算法版本，或某敏感性场景效果恶化
- **THEN** 分别报告不可用或负面结果，不把仅构建ID不同冒充算法差异，不隐藏最差场景

#### Scenario: Complete components and original source selection
- **WHEN** 场景清单减少B0双控制或任一B1—B6组件，重复占用实际子intent/原比较job，或新运行请求与声明目标/轨道/时间范围不一致
- **THEN** 拒绝；阈值场景复用主场景来源，未选择模型替代来源的场景保留待核验占位，不能由调用方声明supported或已验证来源


#### Scenario: Changed training window retains actual model outcomes
- **WHEN** 完整场景审计核验实际独立来源的训练窗口或模型规则差异
- **THEN** 参数差异和原模型可用性分别记录；Train起止须改变而其余完整时段可同时变化，同根实际恢复模型中的B0训练/控制状态、原线性训练资格/全部候选拟合、Tune选择及全部失败保持，不因发布摘要或参数变化授予已拟合/已选择/可发布资格

#### Scenario: Failed sources cannot borrow a partial rolling audit
- **WHEN** 完整原清单含主或敏感性来源失败、未选替代来源，或收到另一协议的滚动证据
- **THEN** 保留全部原场景、原失败/未选和可核验局部参数；失败不能变成零样本或借用成功子集的完整图/审计，异协议证据拒绝，完整发布资格仍需独立核验


### Requirement: Point in time subgroup evaluation
系统SHALL按预注册边界对原时点市场、流动性及有来源的历史制度分层，保留未知桶和各层样本/组数/缺口。

#### Scenario: Missing historical classification
- **WHEN** 历史涨跌幅制度、行业或风格没有实际来源
- **THEN** 该层明确unsupported或unknown，不能按当前分类/名称补回历史，不阻断其他独立可评价层

#### Scenario: Exact original day classification
- **WHEN** 原完整协议、实际Price/Market材料及原发布日收据一致
- **THEN** 使用原B2五日市场收益和全部冻结成员当日元成交额；低层小于下界、中层包含下界不含上界、高层包含上界；比较完整精确总额与边界乘原成员数，不先舍入均值，保留零值、逐成员缺口和数值失败

#### Scenario: Missing member or unbacked classification declaration
- **WHEN** 任一原成员成交额缺失、没有成员，或历史能力仅有声明而无原时点分类正文
- **THEN** 保留完整成员分母及缺口，不按已知子集求均值或填零；历史维度明确unsupported/unknown，不从当前名称或分类回填，其他独立维度继续分类

#### Scenario: Day evidence does not prove a complete population
- **WHEN** 日材料错源、协议改变、累计容量超界、取消，或尚未扫描完整评价集合
- **THEN** 错源/容量/取消拒绝且不返回部分日结果；合法单日分类仍不能授予完整页/来源/独立组或最终发布资格，后续必须核验全部原页及分母

#### Scenario: Complete original day and page population
- **WHEN** 收集一个来源的原日分类及跨页实际评价行
- **THEN** 包括零候选日的全部原日、全部原样本各出现一次，绑定协议/来源/原收据、候选/成员身份及原依赖；五用途/完整分母和原combined组保持，完整扫描证明匹配后才结束；遗漏、乱序、重复、容量失败和末次取消均不推进局部状态

#### Scenario: Compact population is not complete protocol authority
- **WHEN** 单来源紧凑分类账本已完成而协议全图/失败来源或原日正文尚未核验
- **THEN** 不授予协议范围、独立组、指标资格或完整报告；原日根仅作为原正文引用，全部未知/缺口计数保留，不能用根代替恢复正文

#### Scenario: Full protocol strata preserve original graph and fixed representatives
- **WHEN** 全部实际来源的完整分类账本与原协议结果、完整跨源图一致
- **THEN** 每个来源保留五用途原始分母，各主折/场景Test保留原始行数及固定首代表分母、原全图组索引和整数集中度；未知或非Test连接点不从原图移除，后来的已知或不同层重复行不替换原代表；阈值场景复用原分类且不增加主折计数，所有空层和未知层留册

#### Scenario: Failed classification source versus verified empty or unselected scope
- **WHEN** 某来源实际失败，或替代来源未选，或完整原账本证明真实零样本
- **THEN** 失败保留原任务/原因及已发布小计，完整行数未知且桶分类状态为来源不完整；未选场景不制造零样本汇总，真实空范围保留已核验的零计数。任一所需来源失败使全部范围原组数和固定代表数未知，不能使用成功子图；其他完整来源的原分类仍可展示，完整类别清单不授予指标或发布资格

### Requirement: Bounded immutable protocol persistence
系统MUST以真实外键、不可变清单及唯一业务身份持久协议、原输入和子意图，限定累计行数/字节/单位与原所有权。

#### Scenario: Atomic complete protocol registration schema
- **WHEN** 新验证父任务连同完整协议、场景、固定阶段及预留子意图在同一事务写入
- **THEN** 真实外键和唯一约束绑定原位置、来源、主场景及完整声明，事务末拒绝缺场景/阶段/子预留、错误复用/未选映射或协调/统计预算不一致；原登记事实不可更新或删除

#### Scenario: Additive validation schema preserves prior products
- **WHEN** 已有M0—M4数据从0037升级并重复运行迁移
- **THEN** 原完整行保持，新增验证父类型不进入旧普通领取白名单；retrospective仅引用存在的比较登记且无子预留，实际来源资格和新父子执行仍由其后续任务验收

#### Scenario: Actual new-run source preparation before registration
- **WHEN** registered_run在写事务前核验完整原来源
- **THEN** 同一只读快照逐个核验所有独立来源与完整能力，阈值复用、未选及全部缺口保持；跨源共享来源字节与工作空间，物理/逻辑候选准入分别计量，不将准备当已登记协议或子任务结果

#### Scenario: Interrupted or exhausted new-run source read
- **WHEN** 原来源缺失或损坏，累计源字节不足、部署构建不符、实际SQL等待中取消或单位期限耗尽
- **THEN** 拒绝整个准备、释放读取连接且无部分写入，原任务/产物不变；请求与既有来源语义不因调用方预占额度改变



#### Scenario: Complete retrospective protocol preparation
- **WHEN** 协议选择多个实际既有比较，含训练窗口、阈值别名、未选与同算法替代场景
- **THEN** 全部来源按实际完整原发布绑定原目标/轨道/四段及能力缺口，保留原参数/schema/注册规则；阈值共用物理来源，未选不造零，同算法替代仍明确模型版本敏感性不可用，不据准备授予登记或统计资格

#### Scenario: Shared retrospective read budget and deadline
- **WHEN** 后续来源部分、不可见或损坏，原范围不符，或共同来源字节/访问/持有空间耗尽、准备取消或父期限到达
- **THEN** 拒绝整个准备且不写入任务，沿全部来源承接累计额度和同一父期限；真实空范围仍保持原七模型/最终发布和空页，原全部任务/产物不变

#### Scenario: Atomic complete actual preparation storage
- **WHEN** 迁移后新建validation父登记，包含实际完整准备与全部来源锚点
- **THEN** 原协议/父计划/场景/预留、完整准备正文及所有来源锚点同事务提交；缺正文/缺源、错模式/来源或锚点、超共同容量整体拒绝，正文/实际时钟及锚点不可变

#### Scenario: Preserve old declaration-only registrations
- **WHEN** schema38既有声明登记升级到完整准备存储合同
- **THEN** 原完整行及迁移身份保持、不补造来源事实或历史时钟；旧无准备登记仍明确不完整，迁移后的新登记不能再缺少完整准备。功能回退使用理解新schema且停用新入口的兼容构建，保留追加数据；旧schema38二进制不能直接服务schema39

#### Scenario: Complete stored preparation document verification
- **WHEN** 重读两模式完整准备正文，含零样本、阈值复用和未选场景
- **THEN** 核对原版本/完整规范根、原构建的请求/父计划、全部来源锚点及嵌套原根，保留全部原正文；同根损坏、缺项、错原上下文或共同预算/取消失败拒绝，不从JSON构造实际来源或物理登记资格

#### Scenario: Concurrent registration and lost response
- **WHEN** 相同协议并发登记或事务成功后响应丢失
- **THEN** 返回原首次登记及完整预留，不产生重复子任务；异请求或缺清单提交整体回滚

#### Scenario: Source change or capacity overflow
- **WHEN** 原来源/能力变更，或跨场景累计容量超过规则
- **THEN** 拒绝而不发布部分协议/冻结范围，不按场景重置预算，不修改旧实验和比较行

#### Scenario: Child counts become known after registration
- **WHEN** registered_run在登记后取得原子任务的实际完整产物，或某子任务明确失败
- **THEN** 原固定父阶段数不变；统计计划据完整实际结果冻结，协调和统计细步骤共享原1024单位/总期限/字节/访问预算，失败不当作零样本成功；不以修改M1 total_units或重置预算扩容

#### Scenario: Registration-time parent stages preserve every declared scenario
- **WHEN** 完整协议包含独立来源、阈值复用和未选择模型场景
- **THEN** 父阶段固定为独立来源选择数+1个统计阶段，完整场景/引用/缺口保持，不能为复用或未选模型虚构子任务；计划绑定原协议/构建和稳定动作身份，不接受自报实际行数或完成标记

#### Scenario: Coordination and statistical capacity remain one allowance
- **WHEN** 父计划冻结registered_run或retrospective_review的协调路径
- **THEN** 协议登记预留计1单位，独立来源分别预留最多4或1协调单位，统计细步骤只能占用1024减去完整协调上界后的额度；等待不新增单位、未走动作不补为完成，零统计单位/越界/取消拒绝，父阶段数不能代替协调成本

#### Scenario: Complete original planning input before statistical scheduling
- **WHEN** 统计计划从已核验的原完整发布提取输入，包括非空和零样本来源
- **THEN** 必须绑定完整规范manifest和实际来源，保留所有原页/预测发布、七模型、最终Summary、原完整计数及全部日级证据引用；零范围不制造空页，模型不可用不能删项，阈值复用不成为独立来源；该只读投影不能由JSON自报构造，也不授予页正文已冻结或子失败资格

#### Scenario: Planning projection shares original resource budget
- **WHEN** 来源/规范化/输出/哈希及调用方共同空间超限、累计访问超限或最终取消
- **THEN** 拒绝整个新投影且原来源不变；计数器与父级预留不改变输入身份，不能以重新计量绕过原限制

#### Scenario: Actual terminal child is not an empty successful source
- **WHEN** registered_run来源的实际研究或比较子任务失败/取消，尚无完整预测
- **THEN** 读取并核验原完整登记正文、请求/构建/任务身份及实际终态，保留全部原进度/代次/原因和登记时刻；无样本/预测完整性声明，取消与失败分开，queued/running/waiting/retry_wait/succeeded不能填入失败槽位

#### Scenario: Failed child input corruption and bounded physical reads
- **WHEN** 原登记/研究来源损坏、声明不匹配、数据库读取超时、任务字段变化或取消
- **THEN** 拒绝准备而不制造失败场景；实际正文读取前按完整来源/manifest/调用方联合空间预检，释放预检连接后复用原完整读端口，单连接只读可完成且无写入；登记时钟不回填为失败时钟，父预留及持久发布资格仍独立核验

#### Scenario: Complete outcome inventory binds the whole parent protocol
- **WHEN** 原固定父计划收集多个实际完整发布或子失败，输入顺序不同且场景含阈值复用和未选模型
- **THEN** 完整协议根、每项manifest和实际场景身份一致，所有独立来源恰好一次，按原顺序输出全部原结果及场景引用；遗漏、重复、额外项、错父协议或别名填独立槽拒绝，取消不消费原输入，不能通过JSON自报完成

#### Scenario: Failed scope leaves totals unknown without resetting shared limits
- **WHEN** 来源包含成功零范围、非零范围、失败或未选替代模型
- **THEN** 分别累计独立来源和包含阈值复用的逻辑范围，保留已发布样本小计、失败范围数和未选场景；任一失败的完整样本总数为null，全部成功的真实零才是0。已知部分仍受单来源/累计限制，父计划、输入准备、请求/哈希及其他活跃材料共享空间和访问预算；清单不是独立统计总体、实际所有权或完整统计计划

#### Scenario: Complete statistical product catalog before execution units
- **WHEN** 完整协议与真实来源结果清单生成统计产物目录
- **THEN** 全部八组件、五用途、每来源校准/原证据、完整依赖图、主/全部场景Test、固定及额外对照、四分层维度、逐原假设/完整族/发布汇总均保留；阈值复用原输入但不合并场景抽样身份，条目数量不等于已通过1024执行单位容量

#### Scenario: Catalog preserves failure and applicability without inventing computed support
- **WHEN** 来源失败、成功零行、模型版本未选、二元目标、无事件或Detector轨道出现
- **THEN** 完整失败来源和未选模型分别表达，成功零行不删产物，声明不适用与待实际计算分开；全部原依赖未齐不得以成功子图授予完整Test分组/区间，每个原假设和失败族成员仍留册；校准、实际分层类别及数值状态不能由紧凑引用推断

#### Scenario: Catalog identity and resource bounds bind original outcomes
- **WHEN** 目录请求替换父协议、倒退累计访问，或共同空间/取消边界被触发
- **THEN** 拒绝完整输出并保留原输入；稳定目录根绑定规范完整请求、实际原结果与每项产物，预算计数变化不改变身份；不可从JSON或可变getter伪造目录资格

#### Scenario: Bounded combination preserves each original mathematical batch
- **WHEN** 一个数学组合包含不同原范围/指标或不同固定批号
- **THEN** 至多64个原32次批且原行乘32的累计工作量不超过8388608，每页至多4批/128个replicate；原种子/身份/失败及完整正文保持，重复原批拒绝，不以合并名称删改原32次和完整1024次要求

#### Scenario: Encoded original batches share workspace and cannot partially commit
- **WHEN** 组合逐批计算并释放单批工作区，或空间/累计访问/取消耗尽
- **THEN** 当前原输入/组、调用方活跃量、已编码完整页及哈希工作区共同有界；失败不返回可提交前缀，稳定身份不随执行计数改变，组合准备不证明实际发布、全套统计完成或所有权

#### Scenario: Original interval evidence survives released mathematical workspace
- **WHEN** 完整数学组合逐批释放工作区，随后计算原区间或配对检验
- **THEN** 在原批存活时复用原精确投影生成私有凭据，保留每个适用选择的全部32条观察、原批/条目身份和全部失败状态；完整原编码正文及其稳定身份保持。区间按原批序消费凭据，跨组合接续仍需全部32批/1024次，完整区间与配对检验和原逐批路径一致，不能从JSON或裸数值构造凭据

#### Scenario: Projected original batch remains bounded and atomic
- **WHEN** 投影/消费错根、错种子、错选择、乱序或重复，或共同空间/累计访问耗尽、最后取消
- **THEN** 拒绝整个新投影或当前批且原区间前缀不推进；额外凭据在原批、编码与其他持有量共存时计量，不能只计算编码大小而漏掉运行时投影，也不授予持久发布或来源资格

#### Scenario: Expanded combination preserves the original version
- **WHEN** 完整敏感性协议使用显式v2数学组合
- **THEN** 新组合最多256个原32次批，旧v1入口仍最多64批且旧编码身份保持；原批/精确投影不变，v2封装使用独立版本身份，每页仍至多128次观察，失败及空批不得删减

#### Scenario: Expanded combination retains joint capacity and cancellation
- **WHEN** v2组合达到批数、原行计算量、共享空间或累计访问边界，或末次取消
- **THEN** 批数和8388608原行计算量同时检查，原输入/其他持有量/完整编码/精确投影和摘要临时空间共同受128MiB约束；越界或取消不返回部分组合，沿原登记期限，组合容量测量不能冒充完整协议1024单位验收

#### Scenario: Complete actual statistics unit schedule
- **WHEN** 完整原目录与同源分层清单生成固定统计计划
- **THEN** 全来源原日/页、八组件五用途及Calibration、全部实际范围/桶/对照、输入/完整重采样/区间、全部场景和检验族/发布汇总均有固定映射，协调和统计总单位至多1024；少一单位不能通过实际持久完整性，next_unit只是位置而非提交证明

#### Scenario: Ordered original series and conservative row bounds
- **WHEN** 计划分组统计输入、原数学批和区间输出
- **THEN** 原代表行数仅为资格计算前上界；输入组最多32序列和262144行，数值行及原抽样组分别按128条预留页面，零行/零组不制造空页；v2组合最多八序列/256批且行计算量至多8388608，逐序列仍完整32批/1024次，区间组最多32序列且每选择1024条观察、每页128条；输入先提交、数学批随后、区间最后，不能在组内重置字节/访问/时限

#### Scenario: Failed graph does not become a successful subset plan
- **WHEN** 敏感性来源失败但主来源成功，或全部失败、真实空范围、未选模型、声明不适用出现
- **THEN** 成功来源原诊断保持，缺完整图的所有独立Test均不可计算，失败计数未知；空序列保留全部原数学批，未选维度不制造已观察类别；每条原义务及全部族保留，完整计划在错目录/范围、容量/累计访问或最后取消时拒绝且原输入不变

### Requirement: Threshold statistics bind the complete actual source
系统MUST从同一主来源的完整原依赖、原七模型、全部实际评价页及完成扫描建立新阈值检测与相对延迟。

#### Scenario: Complete original detection and second delay pass
- **WHEN** 阈值场景完成检测并再次读取原全部页
- **THEN** 原样本时钟/片段/snapshot直接来自核验过的原证据，两遍完整页链及原分母一致；保留八组件、五用途、每日/片段和全部未知/失败，实际零来源无假空页，相对时间不冒充事件提前量

#### Scenario: Foreign or incomplete evidence and recoverable errors
- **WHEN** 错来源/错依赖、重复/遗漏原页、过期访问前缀、共同容量耗尽或末次取消发生
- **THEN** 拒绝当前接收或完成且原前缀不变；应用超时/存储错误保留原类型和重试语义，随后同一有效页可继续，派生结果不能从JSON构造来源资格，原模型/原产物保持

### Requirement: All declared threshold contrasts share the original complete population
系统MUST使用实际目录中阈值场景的全部固定及额外有向对照，对每个原行计算新触发分歧，同时保留原双边分母和原完整来源证明。

#### Scenario: Exact scenario contrasts and unchanged outcome eligibility
- **WHEN** 某阈值场景同时包含固定四组、额外对照或重复声明，其他场景另有对照
- **THEN** 使用该精确场景的去重完整目录，保留方向、五用途及五联合状态；未知预测不可比较，未知标签/隔离/未定义事件不筛掉诊断，原响应/概率及Common/Detector资格不随新阈值改变

#### Scenario: Atomic first pass with bounded complete proof
- **WHEN** 实际原页、阈值判断与全部对照共同进入第一遍，或最后核验/取消/共同预算失败
- **THEN** 分歧与检测同批推进或均不推进；完成必须具有全部原页/计数及同根目录来源，真实零范围保留全部对照与五用途零分母，无额外第三遍或新拟合，不从JSON授予完整来源资格

### Requirement: Atomic recoverable validation publications

系统MUST把完整评价页、校准器、统计批、检验族/汇总及实际来源引用与receipt/checkpoint原子提交，支持固定前缀恢复。

#### Scenario: Failure after body write or expired owner
- **WHEN** 收据/进度写入失败、租约失效、被取消或旧owner恢复
- **THEN** 整个提交回滚或拒绝，已提交原前缀不变，失效owner不能发布

#### Scenario: Recovered complete prefix and successful retry
- **WHEN** 新owner接续或同一已成功请求重试
- **THEN** 只继续首个未提交单位，原正文/代次/首次发布时间保持，成功重试无新增业务副作用

### Requirement: Owned chronological child orchestration
系统MUST将registered_run的research/comparison子任务绑定原协议和预留场景，复用现有任务预算与等待/取消语义。

#### Scenario: Parent crash between child registration and acknowledgement
- **WHEN** 子任务已登记但父任务确认前中断
- **THEN** 重启发现同一原子意图并接续，不新建替代子任务，旧父owner不能推进

#### Scenario: Waiting child and cancellation
- **WHEN** 子任务仍在正常计算、父任务取消或期限到达
- **THEN** 等待不占长写事务、不重复消耗失败重试预算；取消只作用于该协议拥有的子任务，既有只读引用任务及已发布产物保持

### Requirement: Complete fixed interfaces and Chinese report
系统SHALL提供协议操作与固定结果CLI/HTTP，完整展示所有折/场景/模型/校准/假设/样本排除和失败，支持有界原子TCP导出。

#### Scenario: Partial or cancelled prefix
- **WHEN** 固定读取部分前缀或取消后的既有产物，随后任务继续发布
- **THEN** 原上下文只见原已发布单位，未发布与失败分开；公开响应无owner凭据，分页不能漏掉失败/未知

#### Scenario: Repeated export and interrupted transfer
- **WHEN** 同一固定上下文重复导出，或最后一页缺失/网络中断/本地写入失败
- **THEN** 成功的完整文件逐字节一致，失败不替换已有报告，不输出校准或增量验证的假成功

### Requirement: Separate engineering and real research acceptance
系统MUST使用明确synthetic夹具验证完整支持路径、专用PostgreSQL验证事务/恢复，并以真实支持范围验收实际能力限制及旧产物保留。

#### Scenario: Actual empty train and test
- **WHEN** 当前真实1644候选的Train/Tune/Test为空且来源能力不足
- **THEN** 保留完整1644候选、36已知/1608未知和真实不足结论，不改分区、不制造拟合/显著性/概率发布

#### Scenario: Full backup restore
- **WHEN** 完整验证数据库备份至新独立容器并恢复
- **THEN** 全部原及新完整行、固定全部报告文件一致，旧M0—M4产物保持，只有本次临时恢复容器被清理


### Requirement: Explicit bounded threshold passes
系统MUST为每个实际阈值场景冻结两遍原完整页、各遍完成和最终汇总依赖；新版执行语义使用独立版本及身份，不能重解释旧计划收据。

#### Scenario: Exact threshold pages and complete contrast products
- **WHEN** 场景复用有多页的实际主来源且声明额外有向对照
- **THEN** 第一遍每原页只登记一个检测/全部分歧单位，映射该场景完整对照和ScopeResult；第二遍使用完全相同页坐标并引用第一遍完成单位，最终范围汇总引用第二遍完成单位，物理原诊断产品保持

#### Scenario: Empty and failed threshold source obligations
- **WHEN** 阈值来源是实际零样本、终态失败，或另一个来源失败
- **THEN** 实际零样本无假页但有两遍完成义务；本来源失败有明确失败单位且不产生成功零统计；其他来源失败不删除本来源成功诊断，全部全局资格限制保持

#### Scenario: Complete threshold work exceeds shared capacity
- **WHEN** 两遍原页及全部原数学单位和协调上界超过1024，或构造超共同空间/累计访问或被取消
- **THEN** 整体拒绝且输入保持，不删除场景/对照/页面或缩减重采样；固定单位及完成引用可重复核对，实际持久前缀与恢复仍要求原子收据和所有权证明


### Requirement: Actual sensitivity parameter evidence
系统MUST从同一完整协议的实际原来源、规划发布和标签时钟建立只读参数证据，保留原完整请求、模型schema、七模型发布和原依赖时钟身份；该证据不单独授予场景或发布资格。

#### Scenario: Exact actual configuration and compatible rule registry
- **WHEN** 完整来源或真实零来源提供实际模型、原规划及原标签时钟
- **THEN** 原研究/比较参数、精确值、四段/隔离/种子/版本和全部七模型目录完整保留，原schema版本须符合当前真实注册规则，零范围不省略模型；不把仅可解码的旧规则当作兼容执行版本

#### Scenario: Parameter evidence rejects borrowed authority
- **WHEN** 规划或标签来自不同完整协议/来源，原模型或时钟不一致，或累计访问回退、超共同空间或末次取消
- **THEN** 拒绝整个投影，原来源/模型/标签正文保持；没有JSON、自报参数或凭空model hash的来源资格入口


### Requirement: 完整物理登记的有界只读恢复
系统 MUST 在同一只读快照核对完整原准备正文、全部协议/场景/阶段/子预留/来源锚点及原任务身份与实际数据库时钟。系统 MUST 在取大正文和构造JSON树前分别准入共同空间，并延续调用方累计来源字节、引用访问、期限和取消。读取成功不授予实际Test未曝光或子任务执行权。

#### Scenario: 原完整登记与子预留时刻保持
- **WHEN** 单连接读取registered_run或retrospective_review的完整原登记，包括零样本或已取消的父任务
- **THEN** 保留原构建/全文/全部关系、登记及准备时刻、每个子预留实际时刻和原终态/原因；不重置任务或重采集来源

#### Scenario: 损坏、缺准备及读取中断拒绝
- **WHEN** 同摘要下物理正文或独立关系列已改变、旧登记没有准备，或共享预算不足、SQL等待中取消/超时
- **THEN** 整体读取明确失败，不返回部分或补造的登记，也不回填原时钟


### Requirement: 完整协议的原子实际登记
系统 MUST 从两模式的实际完整来源准备创建协议，在一个短事务原子写入全部父任务、意图、场景、固定阶段、子预留、完整准备正文及来源锚点。系统 MUST 用真实唯一约束协调并发，且在同一整体期限、取消和累计预算内执行。

#### Scenario: 真实同请求竞争与异请求冲突
- **WHEN** 两个实际创建事务同时登记相同完整意图，或相同意图包含不同请求
- **THEN** 相同请求恢复同一完整原登记；不同请求仅保留一个完整登记，另一请求冲突，不残留部分父任务或子预留

#### Scenario: 整笔回滚和子预留保护
- **WHEN** 最后来源锚点写入或提交时约束失败、其他父任务占用子意图，或写入等待时取消
- **THEN** 未提交事务的父任务和全部新事实一起回滚，原事实保持；不能吞错并返回部分登记

#### Scenario: 提交后响应丢失与原终态重试
- **WHEN** 登记已提交而调用方未收到结果，或在原失败/取消终态后重复相同完整请求
- **THEN** 重试核验全部物理正文并恢复原状态/原因、时钟、子预留和完整事实，不重新采集、重置任务或新增资格；提交后的读取失败不能被声称为未提交


### Requirement: 执行前绑定实际登记的完整Test观察范围
系统 MUST 在声明的研究/比较子任务执行前，从实际原登记绑定的完整原来源准备Test观察范围，不得以调用方自报坐标或已完成比较作为新运行的前置。范围准备 MUST 保持全部原行、五类用途、原源根/构建、目标域、全部场景和完整预算；准备本身不授予曝光或首次评估资格。

#### Scenario: 新运行与原完整评价图具有相同观察范围
- **WHEN** 新运行声明的子任务尚未创建，或只读复核已有完整比较
- **THEN** 由实际原候选和原trigger_at得到与完整评价图相同的Test观察键、范围根及物理分母；未知/排除行保留，阈值借用主来源，未选不制造空来源

#### Scenario: 原构建、冻结原文与损坏边界
- **WHEN** 读取兼容旧构建的原登记，或其原来源/冻结研究正文被同根改写
- **THEN** 按原构建复现完整源根；实际消费正文损坏时整体拒绝；既有复核使用其完整冻结原文，不以较早M3上游的当前正文替换原输入

#### Scenario: 零范围、累积容量和中断
- **WHEN** 完整原来源无Test或确实零样本，或者原调用累计量倒退、共享容量不足、SQL等待中取消/超时
- **THEN** 空范围保留实际完整来源和五类计数；其余情况不返回部分范围，单连接只读不创建子任务、曝光或首次评估记录


### Requirement: 完整原观察范围的不可变存储
系统 MUST 将实际登记的完整范围正文、来源锚点和每来源规范观察原子保存，保持原物理分母、五类用途及主/最终/全部范围。范围保存时间 MUST 是数据库真实保存时刻，且不得充当曝光预留或首次评估证明。

#### Scenario: 缺项或与原准备不一致
- **WHEN** 缺封存/来源/观察，实际来源外键或原样本总数不匹配，或者键重复/越界/乱序、主或全部并集不完整
- **THEN** 整笔范围写入拒绝且不留部分明细；完整原登记和产物保持，不能按成功子集封存

#### Scenario: 完整空范围与封存后追加
- **WHEN** 实际范围确实为空，或完整范围已经封存后再次写入/改写/删除
- **THEN** 空范围保留真实完整来源及原分母；封存后拒绝追加和改删，数据库保存时刻不采用调用方历史值

#### Scenario: 追加升级不制造历史
- **WHEN** 从含旧声明登记及完整准备的旧schema升级并重复迁移
- **THEN** 全部旧完整行和原迁移身份保持，不补造范围、历史检查或首次资格；缺历史仍需后续实际核验


### Requirement: 完整历史核验与唯一首次评估的持久化合同
系统 MUST 原子保存完整原范围绑定的历史来源、实际收据、全部用途/未知原因、逐用途完整观察交集及声明子意图关系，并以原协议唯一首次身份封存。存储事实 MUST 与实际历史扫描及执行授权分开，不得以账本存在授予未曝光资格。

#### Scenario: 实际来源时刻与完整交集
- **WHEN** 保存真实来源和完整收据目录，存在Train/Tune/Calibration/Test/范围外用途、未知时钟或旧范围预留
- **THEN** 保留全部原事实及未知原因，交集逐观察绑定真实范围；错实际来源/收据、1微秒时差、错误归属、缺交集或不完整清单拒绝且整笔回滚

#### Scenario: 空历史不掩盖缺口或未来事实
- **WHEN** 原观察或使用记录为空，或者来源目录中保存的登记/发布时刻晚于当前首次截止
- **THEN** 空记录仍保留原来源及全部历史缺口，不能解释为已证实未曝光；未来事实拒绝，不能以零使用或未知时钟掩盖

#### Scenario: 原意图时钟与唯一首次截止
- **WHEN** 完整历史封存，调用方提供历史时刻或重复相同协议的首次写入
- **THEN** 保持原子意图真实预留时刻，新范围/检查/首次评估使用同一数据库时刻；重复或改删不能重置原截止，也不授予子执行所有权

#### Scenario: 旧快照追加与旧范围升级
- **WHEN** 旧repeatable-read事务尝试在另一个事务封存后追加来源，或含schema40完整非空观察的数据库升级并重复迁移
- **THEN** 追加不能提交，原完整历史保持；全部旧完整行、原迁移及观察保持，不能为旧范围补造历史检查或首次身份

### Requirement: 历史快照与旧发布的提交一致性
系统 MUST 将历史扫描绑定同一只读快照的事务性版本，并在最终短事务中核验该原版本、保持屏障直到完整首次身份提交。旧研究/比较登记、研究/比较/验证发布收据和既有范围预留 MUST 与版本变化同事务提交或回滚。版本一致 MUST NOT 被当作完整语义扫描或未曝光证明。

#### Scenario: 扫描期间尚未提交的旧写入
- **WHEN** 旧登记或发布在扫描快照中不可见，随后在最终核验前提交
- **THEN** 最终核验等待必要的原事务并拒绝旧版本，要求完整重扫；不能用事务内时间戳、空扫描结果或更新token继续首次评估

#### Scenario: 最终提交屏障与新写入竞争
- **WHEN** 最终事务已核验并持有原版本锁，旧入口继续登记或发布
- **THEN** 相关新写入不能越过最终事务提交；锁超时、回滚或完整性失败不留下部分事实或单独版本推进，普通只读快照不因此持写锁

#### Scenario: 幂等、空语句与升级基线
- **WHEN** 原请求重试、相关语句没有新增行、发生心跳/M0—M3收据或含非空旧历史的数据库升级
- **THEN** 不把这些操作制造为新增M4使用，旧完整历史及首次时钟保持；初始版本零不是无历史证明，版本不得重置或回绕


### Requirement: 全部旧研究冻结输入的同快照扫描
系统 MUST 在同一只读RR快照读取原历史版本和全部旧研究的完整冻结输入及物理来源，保留所有状态、原物理行、五类用途和完整原标签。系统 MUST 区分已知数值含0/false、未知和无标签，按实际规范观察计算完整交集，不以此片段授予完整历史或首次资格。

#### Scenario: 跨目录页与部分重叠
- **WHEN** 旧研究超过一个64来源目录页，含失败/取消、零样本、不同整范围根和重复规范观察
- **THEN** 全部来源及原行/标签保持；完整物理分母与规范唯一交集分别保留，不能按成功或整范围相等筛选

#### Scenario: 扫描期间旧研究登记
- **WHEN** 原版本已在RR快照读取，独立旧登记随后提交
- **THEN** 原扫描正文与版本均保持原快照，新旧事实不混合；最终屏障拒绝旧版本，后续完整重扫方可使用新事实

#### Scenario: 原预算继承与读取失败
- **WHEN** 累计来源或访问低于实际范围的已有消耗，共享预算不足，正文同根损坏，或SQL锁等待中取消/超时
- **THEN** 整体拒绝且不返回部分输入片段；取消/超时释放读取事务，原事实不变，不能归零预算或把失败当作空历史


### Requirement: 完整比较原文使用单一数据库快照
系统 MUST 在同一个只读RR事务中恢复完整比较的原请求、原研究、全部输入页及训练、统计、七模型、预测和汇总正文，复用原完整校验并继承同一累计预算、期限和取消。

#### Scenario: 读取期间后续原页发生变化
- **WHEN** 完整读取已建立快照，独立事务随后改变尚未读取的输入页正文
- **THEN** 本次读取保持原完整结果，不混入后来正文；新读取仍按原规则拒绝损坏，恢复原正文后结果一致

#### Scenario: 单连接与失败边界保持
- **WHEN** 只读池仅有一个连接，原范围为空、共享预算不足、SQL阻塞时取消或超时
- **THEN** 不额外获取连接或另开快照；零范围保留原七模型和汇总，拒绝不能返回部分原文，取消或超时释放读取事务


### Requirement: 全部旧比较的实际模型证据保持原状态
系统 MUST 在同一只读RR和累计预算中读取全部旧比较的原完整研究/输入页及实际已发布模型，分别保留原行标签资格、未发布模型、实际拟合/选参状态、原分母及全部原失败诊断。系统 MUST NOT 按任务成功或最终汇总过滤，亦不得以模型存在或资格行授予拟合成功或完整历史资格。

#### Scenario: 跨页、部分发布与取消
- **WHEN** 比较目录超过64条，含尚未发布、仅B0发布后取消、失败及完整模型
- **THEN** 全部来源/原页和七模型槽位保持；实际已发布正文与原收据对应，未发布不伪造空模型，原Train/Tune资格与原模型分母核对

#### Scenario: 原模型失败与完整诊断
- **WHEN** 原模型未拟合、未选参或存在数值失败，或者不同候选具有不同状态
- **THEN** 保留精确罚项、原参数身份、原完整分母、排除与错误；未知/失败不转成0，不把资格或发布当成成功使用证明

#### Scenario: 原时点、共同预算与损坏拒绝
- **WHEN** 扫描期间独立新增比较，原物理发布时钟不可见，原同根模型/未发布来源正文损坏，或共享预算不足及SQL阻塞取消/超时
- **THEN** 原扫描保持同一快照及原版本，未来物理发布不能隐藏为未发布；损坏/容量/中断整体拒绝，释放连接，不返回部分模型历史


### Requirement: 旧研究全部实际发布与原输入同快照核验
系统 MUST 在原研究输入的同一个只读RR及单一扫描锚点内核验全部物理发布收据、所有已提交批完整正文和最终原结果，逐源保留完整原分母、状态、代次、提交/封存时钟及正文根。系统 MUST NOT 将未发布原行、取消前缀或未来时钟截取为虚假的零样本/无历史。

#### Scenario: 非空取消前缀与真实零样本
- **WHEN** 非空研究实际提交批后取消，或研究为真实零样本及未发布状态
- **THEN** 全部原输入保持，已提交批及原时钟/代次保留，未发布最终结果不被制造；完整最终结果保持原能力及未拟合/不足声明

#### Scenario: 同根正文损坏
- **WHEN** 实际已提交样本或最终结果正文被改变而原摘要未变
- **THEN** 逐批原正文和最终原结果核验整体拒绝，不以目录、数量或根相同返回部分历史

#### Scenario: 物理时钟位于扫描与后续读取之间
- **WHEN** 实际收据提交或最终封存时钟晚于唯一扫描锚点，且在后续读取时已经过去
- **THEN** 仍整体拒绝该未来物理事实，不刷新截止、不截取为未发布；取消/容量/损坏同样不得返回部分片段


### Requirement: 比较全部实际发布与原模型历史同快照核验
系统 MUST 在原比较历史扫描的同一只读RR、同一时点和共同预算内，核验实际训练、全部已提交统计批/预测页和最终Summary的完整原正文与发布凭据，保留未发布、失败/未知、原分母及完整物理范围。系统 MUST NOT 按是否发布模型或最终结果过滤旧历史。

#### Scenario: 非空统计发布后取消且没有模型
- **WHEN** 真实比较仅提交首统计批及共享训练后取消，七模型均尚未发布
- **THEN** 实际训练/统计及原全部样本范围仍被核验和保留；模型、预测、Summary保持未发布，不把该来源当作无历史

#### Scenario: 全部原正文与失败分母
- **WHEN** 训练/统计含完整错误或未知支持，预测页包含失败/未知行，或实际Summary已发布
- **THEN** 保留原状态/完整失败、eligible与numeric分母及未知与0正类区别、完整预测页范围、原完整Summary及依赖收据；实际完整正文不符时整体拒绝

#### Scenario: 后续读取时已经过去的未来发布
- **WHEN** 实际比较发布及收据位于原扫描锚点之后，后续读取时这些时刻已经过去
- **THEN** 原checkpoint与原锚点可见目录不能被混用，扫描整体拒绝，不能刷新截止或隐藏为未发布；共享预算/取消同样不得返回部分发布历史


### Requirement: 旧研究与比较来源共享物理快照和读取锚点
系统 MUST 在同一个只读RR事务内，以一次实际history revision和数据库截止时点核验研究与比较来源，继承原父根及共同预算。系统 MUST NOT 拼接两个独立公共读取的结果授予统一来源证明，也不得以来源证明代替完整用途和旧预留历史。

#### Scenario: 两段来源读取之间提交新历史和损坏正文
- **WHEN** 研究段完成、比较段等待真实数据库锁时，另一个事务提交新研究登记及改变同根比较正文
- **THEN** 原两段共享原版本/时点和原可见正文，不混入后来提交；新的扫描发现损坏，旧版本不能通过最终写入屏障

#### Scenario: 第二段共享预算或中断
- **WHEN** 前序计量加两段读取恰好达到原总预算、再少一单位，或比较段SQL阻塞期间取消/超时
- **THEN** 恰好上限的完整读取可返回；超限/取消/超时整体拒绝并释放单连接，不能返回已经完成的研究前缀或重新授予第二段预算


### Requirement: 实际研究用途保留原范围和标签三态
系统 MUST 从已核验的实际完整研究历史推导可见标签与已发布研究结果用途，绑定原时钟/收据和完整观察范围，并按原五类用途保留全部物理分母及规范交集。系统 MUST 保留未知/无标签，不得用发布成功代替标签已知或模型拟合成功，也不得以研究部分授予完整历史资格。

#### Scenario: 已知零值和未知标签共存
- **WHEN** 原冻结输入含0、false、未知及无标签行
- **THEN** 0和false计入可见标签，未知及无标签独立保留；原已发布批仍覆盖其实际完整范围，不按已知子集截断

#### Scenario: 原用途被不同当前Test范围复核
- **WHEN** 同一原登记或发布用途与不同当前Test子集相交，含多个物理别名
- **THEN** 原用途身份保持，逐规范观察完整计算交集，物理行数和去重数分别保留；共同访问/驻留预算及取消不能按来源段重置，失败不返回部分交集


### Requirement: 实际比较用途保留执行状态及未知失败前缀
系统 MUST 从物理核验的完整旧比较推导实际冻结标签、缩放/统计、候选拟合/选参及发布用途，绑定原模型、原范围、实际收据和完整规范交集。系统 MUST 区分未执行、实际失败尝试和未知使用前缀，保留原错误及所有分母，不得由未发布或未选择推断没有历史使用。

#### Scenario: 原已拟合和已评分观察进入另一协议的Test
- **WHEN** 原比较按既定门槛完成真实候选拟合及Tune评分，新协议Test重用其全部或部分观察
- **THEN** 按原Train/Tune范围与实际收据找到完整交集，不因新旧范围根不同或最终候选未选择而遗漏

#### Scenario: 原统计批中途失败且没有精确使用前缀
- **WHEN** 原统计正文记录计算阶段数值失败但不能证明具体已使用行
- **THEN** 保留原完整潜在合格范围、未知使用行数及原错误，不表示为零或全部已使用；已确定的前置失败与完整扫描后失败继续分别记录

#### Scenario: 训练不足但原Tune标签已被读取
- **WHEN** 原候选未拟合且Tune输入实际已读取
- **THEN** 记录原Tune可见标签使用，候选拟合和评分保持未执行，原完整资格/排除及标签三态不丢失


### Requirement: 历史锚点核验完整原父登记
系统 MUST 在固定历史revision和read_at的同一个只读事务内恢复完整父登记，核验原正文、全部关系、scope根及原登记/准备/子意图时钟。系统 MUST NOT 以两个根相同替代完整核验，也不得额外开启事务或重置累计预算及期限。

#### Scenario: 父摘要未变但实际正文或关系损坏
- **WHEN** 原scope已准备，父准备正文或实际场景关系发生同根损坏
- **THEN** 历史读取整体拒绝，不返回原研究或比较前缀；原准备时钟晚于唯一扫描锚点同样拒绝

#### Scenario: 锚点建立后父正文才被并发改变
- **WHEN** 原revision已建立，完整父读取等待SQL锁，另一事务随后提交同根损坏
- **THEN** 本次完整父与后续来源保持原快照，新的读取拒绝损坏；单只读连接、共享累计上限和SQL阻塞取消/超时保持


### Requirement: 协议全部观察来源共享原物理快照
系统 MUST 在同一只读事务内恢复协议所有声明来源的完整观察范围；新运行与既有比较 MUST 保留原完整来源、构建/上下文、五类行及观察身份。系统 MUST 继承同一累计字节/访问、驻留及期限，不为后续来源另开快照或重置预算。

#### Scenario: 首来源读取期间后续来源发生真实提交
- **WHEN** 首来源已建立RR并等待原SQL关系锁，另一事务提交同根正文修改
- **THEN** 本次全部来源与完整范围仍保持原快照，下一读取拒绝损坏；单只读连接不发生嵌套获取

#### Scenario: 多来源累计预算达到或超过完整上限
- **WHEN** 两个实际来源及投影合计恰好达到原来源/访问上限，或任一再多一单位
- **THEN** 恰好上限保留完整范围，超限整体拒绝；嵌套读取前缀不重复记账、不倒退且不归零，取消/超时释放连接


### Requirement: 旧预留完整观察与实际物理明细一致
系统 MUST 在统一历史的同一只读快照中枚举全部旧预留，恢复实际原登记与所有原来源的完整观察，核验scope正文和全部物理source/observation。系统 MUST 保留全部状态、异目标、空范围及完整交集，核验原时钟并继承共同累计预算，不将旧范围证据当作完整使用历史。

#### Scenario: 原范围正文或物理明细发生同根损坏
- **WHEN** 旧预留的原scope根保持，但正文、来源计数或任一实际观察明细不符，或范围时钟晚于原预留
- **THEN** 统一扫描拒绝整体结果，不跳过该旧预留或转换为空历史；原完整行不被修改

#### Scenario: 旧范围读取期间另一事务提交修改
- **WHEN** 实际物理范围查询等待关系锁，另一事务提交修改后释放锁
- **THEN** 本次全部旧范围/研究/比较仍共享原快照与锚点，下一读取核验新状态；取消/超时释放单只读连接，累计字节或访问超一单位拒绝完整结果


### Requirement: 原使用账本按完整物理关系和原收据前缀恢复
系统 MUST 在同一历史快照中恢复旧预留的完整原使用账本，核验原正文/根、来源身份、所有用途/交集和子意图物理关系，保留原截止与全部未知原因。系统 MUST 核验保存收据是当前实际收据的完整原前缀，不得以今天的全部发布目录刷新旧事实，或以旧声明替代实际使用证明。

#### Scenario: 旧账本保存后真实任务继续发布
- **WHEN** 旧账本保存了原任务的非空收据前缀，该任务随后由真实worker接续并发布后续单位
- **THEN** 当前发布目录保留新结果，旧完整账本、收据代次/时刻及首次截止保持；合法追加不被判为旧账本缺项

#### Scenario: 原正文和物理来源一致但缺少更早收据
- **WHEN** 账本及来源正文被一致修改并重算根，所声称的收据序列遗漏一个更早实际单位
- **THEN** 恢复拒绝该不完整前缀；任一用途/交集/子意图物理行不符、同根损坏或未知原因丢失也拒绝，失败不返回前序范围

#### Scenario: 账本明细读取期间另一事务提交损坏
- **WHEN** exposure_use实际关系查询阻塞，另一事务提交同根正文修改后释放锁
- **THEN** 本次全部原账本与研究/比较保持原RR快照，下一扫描拒绝损坏；解码树/后续驻留及实际读取继续受原共同预算和取消约束


### Requirement: 三类实际用途只从同一完整来源历史组合
系统 MUST 从一个实际来源历史复用完整研究/比较用途及每个旧预留的原交集，核验原协议、观察清单、快照版本和时点一致。系统 MUST 联合约束全部来源/用途数量、原驻留与编码空间、累计访问和取消，保留原未执行/失败/可能用途及全部分母，不得以组合完成授予完整历史或首次评估权。

#### Scenario: 非空用途、旧声明和不交预留共存
- **WHEN** 原来源含实际研究/比较用途及保存了完整原账本的旧预留
- **THEN** 所有原用途与预留保持，原预留身份/时钟及完整交集逐项绑定；旧声明与不完整原因经原来源保留，不被复制为当前已确认用途

#### Scenario: 组合累计访问恰好上限或任一段取消
- **WHEN** 多段实际准备累计访问恰好达到上限、再多一单位、共享空间不足或中途取消
- **THEN** 恰好上限保留全部原输出，其余情况整体失败；来源字节和前序访问不重置，不返回部分组合或新建期限


### Requirement: 历史未留痕执行和读取保留完整潜在范围
系统 MUST 从同一已验证原历史保留每个旧研究/比较五用途的完整物理分母、三类标签计数和实际规范交集，并保留旧账本每条原声明及不完整原因；系统 MUST 将未认证历史标明为未知，不能用零attempt、无收据或后来成功证明此前未使用，不能虚构使用时刻或归属。

#### Scenario: 零attempt研究后来实际完整发布
- **WHEN** 同一个旧研究先无attempt和发布、后来真实worker完成发布
- **THEN** 原五用途缺口和完整交集保持，已确认发布独立增加，不把早先未留痕历史改为不存在

#### Scenario: 只有M3原数据而没有旧M4使用
- **WHEN** 实际新协议有非空Test范围，完整内部扫描没有旧研究、比较或评估预留
- **THEN** 内部用途和缺口集合为空，系统外查看不受证明的边界单列，不能伪造内部未知用途或据此全局拒绝

#### Scenario: 缺口不交或联合预算超限
- **WHEN** 原缺口属于不同目标/不交观察，或完整准备累计数量/访问/空间超限或取消
- **THEN** 不交范围保留真实零交集并由后续逐观察解释；超限或取消整体失败，不能省略原范围、重置预算或返回部分缺口


### Requirement: 原有子任务预留声明与实际登记关系按完整原材料核验
系统 MUST 在同一完整来源历史保留各旧协议原selection及实际子预留、研究/比较各自完整原请求，并核对原kind/intent、完整配置、构建、实际来源与比较引用的原研究身份。系统 MUST 保留全部缺登记/首发布/时钟/配置不匹配，不能用意图相同或旧owner声明授予执行归属。

#### Scenario: 原研究实际发布而比较尚无首结果
- **WHEN** 当前原声明中的研究已按完整配置实际发布，比较已引用该研究登记但尚未发布
- **THEN** 两者实际身份/原请求分别匹配，首结果仅对研究存在，全部原预留与范围状态保留；关系匹配仍不产生执行owner或自身Test豁免

#### Scenario: 同一意图的配置或原研究改变
- **WHEN** 实际登记与原有子任务预留意图相同但训练窗口、完整比较模板、构建、来源或引用研究存在差异
- **THEN** 保留实际登记及全部不匹配原因，不以意图或单个摘要替代完整绑定，不清除原历史缺口

#### Scenario: 当前父混用或共同预算失败
- **WHEN** 当前父声明与历史的原协议/完整范围/时点不符，或全部关系累计空间/访问超限或取消
- **THEN** 整体拒绝，不省略旧父、返回部分关系或重置预算；同微秒匹配也不冒充已授权执行


### Requirement: 完整内部历史结果保留原语义并共享查询预算
系统 MUST 将同一实际快照的全部来源、研究/比较用途、旧预留、历史缺口和原子任务关系形成一个不可由外部JSON构造的完整结果，绑定完整当前观察范围、revision和read_at。系统 MUST 保留所有原分母/原因与规范交集，未知用途、查询覆盖和系统外证明范围分别表达，不能据此直接授予首次评估或执行权限。

#### Scenario: 实际非空拟合、未执行、未知与旧预留共同汇合
- **WHEN** 完整历史包含实际Train拟合/Tune选择、前置失败、潜在使用、旧评估预留和未认证声明
- **THEN** 所有来源及用途留册，Confirmed/NotExecuted/Possible/Unknown分开；可能使用不获得确定使用时刻，未执行保留原分母与零实际范围，旧预留保持其原范围身份/时钟，子关系不授予owner

#### Scenario: 无旧M4使用与零交集未知
- **WHEN** 实际非空Test只有M3来源而没有旧M4用途，或旧历史的未知范围与当前观察不交
- **THEN** 完整扫描不制造内部用途或全局未知；真实空集合及零交集记录分别保持，外部访问未被证明的边界独立保留

#### Scenario: 读取后计算继续原期限与累计上限
- **WHEN** SQL读取完成后仍需准备完整用途、缺口与最终自有记录，或在其间发生取消、空间/访问超限
- **THEN** 继承原查询期限及全部前序预算，原正文与临时视图/新记录共同计量，失败不返回部分完整结果；后续Start/Resume不能用新扫描刷新旧截止

### Requirement: 实际扫描依据与首次记录同事务且不可补造
系统 MUST 将版本化完整扫描依据绑定原范围/账本、实际生产者和原revision/read_at，并与声明该依据的首次记录在同一事务保存。系统 MUST 以真实约束拒绝缺项、改写、晚追加及旧快照竞争；旧记录缺依据保持未知，不回填认证，完整证据计入原共同存储上限。

#### Scenario: 完整依据和首时刻共同提交
- **WHEN** 实际完整编码在原父任务行锁和原版本屏障内写入
- **THEN** 全部来源/用途/交集/子关系与原范围、原账本对应，扫描记录时间不早于read_at且不晚于唯一数据库首时刻，任一缺项整笔拒绝；状态诊断保留扫描时原值

#### Scenario: 保存事务不能追加未扫描历史
- **WHEN** 取得原版本锁后，同一保存事务又推进其他历史事实
- **THEN** 提交时除本次start的一次版本推进外不得存在额外变化，否则整笔拒绝并保留原行及版本；不把后续事务的正常推进当作旧依据失效

#### Scenario: 旧记录及旧快照不能晚追加认证
- **WHEN** 旧记录原来没有扫描依据，或旧RR事务看不到另一事务已经提交的首次记录
- **THEN** 不允许后来补入扫描证明或改写原首时刻；新声明缺少完整依据也不能单独提交

#### Scenario: 非空旧历史升级保持
- **WHEN** 存在旧完整范围、旧账本和实际发布前缀后升级并重复迁移
- **THEN** 全部原列、原关系、原时钟及迁移身份保持，新依据为空且旧标记为NULL；旧声明继续可读，不获得认证资格

### Requirement: 原扫描正文完整重核且不重新授予来源权利
系统 MUST 在恢复前完整重核scan版本、原生产者/构建、全部根与原时钟，并绑定已核验的原完整账本、当前原子声明和全部被引用旧账本正文/首次时刻。系统 MUST 保留所有来源状态、用途诊断、未知/零值和子关系，不把正文验证结果作为物理首次记录或统计发布资格。

#### Scenario: 原构建和原诊断保持
- **WHEN** 当前构建读取原构建保存的完整scan，原来源已在后来合法改变状态或继续发布
- **THEN** 原构建身份、原目录/诊断及首截止保持；按完整原记录验证，不能换成当前状态或今日版本

#### Scenario: 完整原正文与引用不一致
- **WHEN** 同根正文被改写、字段缺失或未知、用途坐标/分母/子关系不全，或旧账本引用缺少原正文
- **THEN** 整体拒绝；未知不改为零、旧缺口不删除，不返回已验证前缀

#### Scenario: 解码与原输入共用预算
- **WHEN** 原账本/子声明/全部旧账本和当前解码/哈希/索引超过累计空间或访问上限，或首中末任一检查取消
- **THEN** 保留原累计预算及期限并拒绝整项，不通过拆分重置容量或授予物理来源权利


#### Scenario: 无子任务也必须绑定原父身份与时点
- **WHEN** 既有比较模式没有当前子预留，或完整原子声明与原账本来自同一job但protocol/inventory根不同
- **THEN** 显式核验父登记不晚于原扫描时刻（晚1微秒也拒绝）及全部原根一致，不能因无关系行漏检，也不接受各自有效但彼此不一致的正文

### Requirement: 原首次完整记录的单快照恢复
系统 MUST 在同一只读REPEATABLE READ连接恢复原登记、完整范围、账本、扫描依据和全部被引用旧账本，核验完整物理关系和原收据前缀。系统 MUST 继承共同空间、来源字节、访问、期限及取消；原保存诊断、生产者和首次时刻不可由后续登记、状态或发布刷新。

#### Scenario: 原完整记录与旧缺依据分别恢复
- **WHEN** 读取完整scan首次记录或原scan_hash为空的旧记录
- **THEN** 前者保留全部原正文和引用，后者明确缺原扫描依据；声明hash却缺行、同根正文损坏或原物理关系不符须拒绝，不能降级为旧未知或授予最终统计资格

#### Scenario: 后续实际子登记和发布不进入原截止
- **WHEN** 原记录保存后出现新的实际子任务或已有来源追加发布收据
- **THEN** 恢复仍保持原catalog、原完整前缀、缺登记/缺首结果诊断及全部原时刻；不比较今日revision，也不按事务内created_at/committed_at重新推断历史可见全集

#### Scenario: 一次恢复不能混入并发提交的后半正文
- **WHEN** 实际读取在原头部快照后阻塞，另一事务提交同根正文损坏再解除阻塞
- **THEN** 原读保持同一快照，新读拒绝损坏；单连接只读模式仍可完成，锁等待中的取消/超时与累计预算超限整体失败

#### Scenario: 原已登记子任务不能只凭目录摘要通过
- **WHEN** 原scan关系引用的实际子任务请求或输入正文发生同根损坏
- **THEN** 复用完整原登记读取拒绝；原时点未登记的子任务不从今日新行补入，完整原诊断不被重算或升级


### Requirement: 原首次条件直接绑定实际原记录
系统 MUST 在Start、Resume和ReadOnly入口返回绑定原完整first的首用条件，保留全部用途、原scope/ledger/scan身份、实际首次时刻和原扫描锚点。系统 MUST 将首用条件与后续统计进度/封存分开，不得虚构完成数或根据今天的历史重新授予资格。

#### Scenario: 旧缺依据和真实扫描分别判定
- **WHEN** 恢复原无scan的旧账本或具有完整原扫描的首次记录
- **THEN** 旧声明保留原坐标、完整交集与未知，不能认证其声称的使用/所有权；完整扫描保留原已知曝光、未知、零交集及全部原因，空范围仍明确为空，外部盲测不被宣称成立

#### Scenario: 原子范围绑定与原子任务声明冲突
- **WHEN** 首次提交绑定原子意图，或者原扫描发现实际子登记不符原构建、请求、来源或原研究
- **THEN** 范围绑定使用数据库first时刻并保留更早intent时刻及原扫描诊断；声明冲突产生明确负面原因，不虚构缺失研究、不丢掉整个负面结果，也不授予子执行权限

#### Scenario: 重试和后续发布保持原判定
- **WHEN** 同父重复Start、Resume、只读，或者原记录之后任务终止、子登记或已有来源发布
- **THEN** 继续消费同一原first及原截止，全部原判定正文/诊断/时刻保持；累计预算前缀只影响本次运行开销，不改变语义正文，取消或超限不返回部分判定


### Requirement: 核验历史扫描引用并保留原始未知声明
系统 MUST 将完整物理核验的旧扫描作为原历史引用保存，避免将其转述用途重复生成新的未知使用。系统 MUST 保留所有原账本/scan正文、实际研究/比较使用、真实预留，以及无原scan依据的每条旧用途和原因。引用不授予未曝光、统计封存或执行所有权。

#### Scenario: 混合旧声明与完整扫描连续评估
- **WHEN** 同一历史目录含无scan旧声明和多代已核验scan，并连续创建新的首次评估
- **THEN** 原始未知声明、所有实际来源和预留完整保留，新增长只来自新增实际来源/预留；历史转述以完整原引用留册，原first/根/诊断不修改

#### Scenario: 引用正文与物理依据不一致
- **WHEN** v2引用缺项、重复、改父/根/时钟、将已有scan声明为空，或原scan缺失/同根损坏
- **THEN** 整体拒绝，不能按旧未知回退、部分去重或仅凭版本/哈希授予资格

#### Scenario: 原始未知被省略或重新解释
- **WHEN** v2省略无scan旧用途/原因、改写其原阶段或原因，或再次包装已核验扫描的转述
- **THEN** 正文重核拒绝；真实预留和所有原始未知不能因去重而消失

#### Scenario: 新旧格式和固定原目录恢复
- **WHEN** 恢复旧v1或新v2记录，且已有后续来源或发布
- **THEN** v1保留原语义，v2按冻结完整目录扁平核验原引用及全部旧正文，不递归复制祖先；原首时刻、共同预算/期限和只读单快照保持


### Requirement: 完整实际统计计划的保存正文
系统 MUST 从实际已核验的完整来源结果、产物目录、分层清单和原统计计划生成版本化有界保存编码，保留全部原请求/父阶段、成功及失败来源、场景/范围、单位及完成映射和共同预算。正文核验 MUST 对照完整实际编码，不能从JSON取得物理来源、执行计划或owner资格。

#### Scenario: 完整计划与保存正文一致
- **WHEN** 原结果含成功空范围、非空页、失败来源或阈值复用/未选场景
- **THEN** 编码保留全部原正文和未知/零区别，保存正文的JSONB键顺序不改变身份；原单位/版本/根与协调加统计1024上限保持

#### Scenario: 混用、损坏或预算中断
- **WHEN** 原计划与目录/分层来自不同准备，保存正文被同根改写/删项，访问倒退或共同空间不足，或者在结束前取消
- **THEN** 拒绝整个准备或核验，不发布部分正文、不改变原输入，也不通过增加容量或丢弃来源/单位接受结果

### Requirement: 完整统计计划和连续细步骤存储
系统 MUST 原子保存完整原统计计划、全部实际来源和原细步骤，绑定固定父协议及原研究/比较关系。系统 MUST 保留失败与零范围区别、所有场景/单位和协调加统计1024上限，禁止改写、漏项和登记后补入计划外单位。

#### Scenario: 缺来源或缺原单位
- **WHEN** 写事务保存了计划但遗漏任一原来源或细步骤，或者物理行与完整保存正文不一致
- **THEN** 提交失败且不留下部分计划；旧来源正文、父阶段与原时刻保持

#### Scenario: 并发追加或预算倒退
- **WHEN** 两个事务竞争同一计划/细步骤，或者收据跳过原前缀、混用owner或回退/超过共同累计预算
- **THEN** 数据库串行核验真实父owner及连续前缀，拒绝不合法追加，已提交原记录不被覆盖；细步骤收据不单独推进父Statistics阶段或授予产物发布资格

#### Scenario: 旧数据追加升级
- **WHEN** 含有schema45完整与部分冻结评价事实的数据库升级并重跑迁移
- **THEN** 全部旧行、原时间戳和表身份保持，迁移账本仅追加新版本，新计划和收据不由旧声明补造


### Requirement: 完整统计记录恢复保持原物理来源和收据
系统 MUST 在同一只读快照内核验完整保存计划、原父登记、全部来源/细步骤和连续收据，重读全部原成功或失败来源并绑定实际完整正文。原保存时刻、代次、父阶段和累计预算 MUST 保持，读取成本 MUST 单独计量，恢复不能授予当前写权限或类型化产物发布资格。

#### Scenario: 原完整记录和后续父状态
- **WHEN** 恢复实际完整编码对应的已保存计划，父任务已有后续接管或终态
- **THEN** 保留原保存正文/时刻、全部来源与原连续收据，按原attempt核验历史身份，不重置首次时刻或累计执行预算

#### Scenario: 同根损坏、缺关系或实际读取中断
- **WHEN** 保存正文被同根改写、物理来源或单位/收据关系损坏，或者SQL锁等待时取消/超时、共同预算不足
- **THEN** 拒绝整个恢复且释放连接；不返回部分证明、不改写原行或父进度，也不通过开启新的快照或期限绕过失败

#### Scenario: 完整多来源与读取期间新增收据
- **WHEN** 完整计划包含多个实际来源或跨页原输入，恢复读取开始后另一个事务提交下一条结构收据
- **THEN** 全部来源、页和原模型参与核验，原快照只返回开始时可见的连续前缀；新快照可读取后来收据，原正文/时刻和固定父阶段保持，结构收据不单独证明类型化产物发布

### Requirement: 实际统计计划登记继承当前所有权和执行预算
系统 MUST 在当前原父任务的有效租约和活动attempt下原子登记完整计划、全部来源及细步骤；新登记和重复请求均 MUST 核验当前所有权，合并最后已保存执行累计量并遵守原期限。历史保存记录 MUST 不被重写，也不能因重复登记推进父阶段。

#### Scenario: 完整写入、竞争及末步失败
- **WHEN** 当前owner提交实际完整编码，两个请求竞争同一计划，或最后一项插入/提交发生故障
- **THEN** 成功竞争者保存同一完整原记录，重复者返回原身份和保存时刻；故障整笔回滚，不留下部分来源/单位或推进父进度

#### Scenario: 原记录重试与当前尝试失效
- **WHEN** 保存后丢失响应、父任务被接管、当前attempt已关闭，或者父任务取消
- **THEN** 合法新owner重试保留原正文、代次、时刻及预算；旧owner、关闭attempt及取消后的写入被拒绝，终态只读恢复仍保留原历史记录

#### Scenario: 提交后恢复超时
- **WHEN** 完整计划已提交，但完整响应恢复在最初期限内未完成或被取消
- **THEN** 返回失败不声称数据库已回滚；已存完整记录保持，后续按原身份确认，不能重置预算、首次时刻或已冻结重试策略

### Requirement: 评价页提交准备绑定完整原计划
系统 MUST 从实际原输入、冻结页/完整扫描、完整统计计划及对应编码构造不可变提交准备，核验原父/来源/全部页坐标和原细步骤，继承共同预算，保留全部正文、版本和根。准备 MUST NOT 被解释为当前owner、物理收据或整个来源统计完成。

#### Scenario: 实际页与其他父计划混用
- **WHEN** 页及原输入彼此匹配，但提供了另一实际父协议的统计计划，或原页跨度/来源不匹配
- **THEN** 拒绝提交准备，不用相同页号、相同证券或相似计划替代原父/来源绑定，也不返回部分准备对象

#### Scenario: 完整跨页与真实零范围
- **WHEN** 完整来源跨多个原页，或已核验来源真实没有样本和评价页
- **THEN** 非空页分别绑定其原细步骤和完整正文，零范围保留完整扫描且不制造页/单位/收据；扫描完成不表示SourceComplete，最后取消或共同容量不足时不返回可提交对象

### Requirement: 评价发布关系与原页收据双向完整
系统 MUST 以追加、不可变的来源锚点、页关系及完整扫描记录绑定原统计计划和原冻结正文。进入发布协议的来源，其每个EvaluationPage收据和对应原页关系 MUST 在提交时互相完整，保留原单位顺序、根、代次和owner。旧准备事实或结构收据 MUST NOT 因升级自动取得发布资格。

#### Scenario: 缺项、错配和并发发布
- **WHEN** 发布事务缺少页关系或收据、混用原单位/结果/owner、跳过原页，或另一事务同时追加同一发布关系
- **THEN** 数据库锁定原父任务并核验当前owner及活动attempt，提交前再次检查；缺项或失效尝试整笔回滚，竞争不能覆盖既有发布或推进父阶段

#### Scenario: 旧事实引用与完整扫描
- **WHEN** 当前有效原owner为已有准备事实和原收据补齐发布关系，或封存真实零/非零范围的输入扫描
- **THEN** 旧正文和首次时刻保持，新增关系使用真实新时刻；既有页收据同样要求完整关系，扫描要求全部原日级/页级前缀及页关系，零范围不制造页收据，扫描不能代替后续诊断、校准或SourceComplete

#### Scenario: 无细步骤的累计成本保持
- **WHEN** 来源锚点或扫描保存了新的累计来源字节、访问量或空间峰值，后续写入收据或其他发布记录
- **THEN** 后续记录继承所有已保存累计量的共同下界与原上限，不能只按最后一条结构收据重置预算；恢复端须显式读取并合并这些事实

#### Scenario: 原子写入重试核验实际来源与历史收据
- **WHEN** 当前owner重试已存页，正文与根相同但物理比较来源错配，或试图引用前代owner的未发布结构页收据
- **THEN** 拒绝且不留下新锚点／页关系或推进收据；同一有效原owner的合法引用保留原正文及首次时刻，已发布的重复仍需当前租约核验

### Requirement: 完整评价发布恢复区分准备与实际发布
系统 MUST 在完整原统计计划、全部实际来源、原评价准备和发布关系的同一个只读快照中恢复指定来源，保留同一读取时点、共同预算和原期限。系统 MUST 逐页重核全部已保存正文及存在的完整扫描，绑定实际原页收据、历史代次和原发布时间；目录或旧准备事实不能独自成为类型化发布证明，恢复不授予当前owner或SourceComplete。

#### Scenario: 完整准备只有部分发布
- **WHEN** 原全部准备页和完整准备扫描已经保存，但只有连续前缀页有发布关系，或真实零范围尚无扫描发布
- **THEN** 恢复仍核验全部已保存正文，分别返回已发布页和未发布准备页；最终状态保持部分发布，不能因原准备完成而宣布完整发布

#### Scenario: 同根损坏和并发后续提交
- **WHEN** 原页或扫描正文在原根不变时被损坏，或恢复开始后另事务追加扫描发布/改动正文
- **THEN** 同根损坏被完整正文重核拒绝，原只读快照不混入晚提交事实，后续快照独立核验当前实际记录；失败不返回完整发布，不改写原时刻

#### Scenario: 恢复会话与共同边界
- **WHEN** 发布目录和保存目录来自不同读取会话，或完整恢复遇到预算耗尽、取消和SQL锁等待超时
- **THEN** 拒绝混用或中断本次恢复，释放连接；已有连续接受计数只在完整当前页及最后取消检查通过后推进，零范围不制造页收据


### Requirement: Actual original Summary evidence preparation
系统 MUST 在实际完整统计计划、父协议、所选来源和完整原Summary的同一只读快照中准备原检测/延迟证据，绑定原SourceComplete单位身份，保留全部原正文、原政策、发布记录、计数和未知原因。该证据本身 MUST NOT 授予SourceComplete或代替该来源其他原日/页/诊断/校准前置事实。

#### Scenario: Original zero or nonempty Summary is retained
- **WHEN** 所选成功来源具有完整原Summary，包括真实零范围或非空完整检测/延迟
- **THEN** 核验实际七模型与完整原发布后保存全部原政策证据，重复准备正文与根相同，实际读取累计到原预算；不重新拟合，不平均页结果，不以原阈值统计冒充阈值场景重算

#### Scenario: Incomplete source binding or interrupted preparation
- **WHEN** 来源实际失败、最终单位缺失/重复/错位、协议或来源不符，或共享空间/累计访问/原期限不足及末次取消
- **THEN** 拒绝返回准备且关闭原读取会话，不改原记录、收据或任务进度；成功的原Summary证据不能单独推进来源完成
