## ADDED Requirements

### Requirement: Immutable comparison identity
系统MUST绑定完整已封存原实验、固定读取上下文、原轨道/目标/四段、比较规则和构建，保持全部原样本及隔离条件。

#### Scenario: Complete insufficient experiment
- **WHEN** 原实验完整封存但训练段为空
- **THEN** 允许登记并封存完整insufficient_data账本，保留所有候选，不生成已拟合模型。

#### Scenario: Partial or conflicting source
- **WHEN** 输入部分前缀、不可见结果、不同目标/构建或同intent不同业务hash
- **THEN** 拒绝且保留原意图、任务和产物。

### Requirement: Point in time feature bodies
系统MUST从实际封存正文核验特征及原来源根，冻结数值、单位、原分母和缺失原因；不得将来源hash当作正文或用未来日补回看。

#### Scenario: Missing member or session
- **WHEN** 任一原成员缺必需交易日、价格因子或成交值
- **THEN** 该特征明确缺失且原成员不删除、不重归一、不填零。

#### Scenario: Later feature or source mutation
- **WHEN** 较晚日报含更完整序列、成员确认或状态，或原正文与封存根不符
- **THEN** 较晚信息不回流原触发特征，原来源损坏拒绝，旧实验不变。

### Requirement: Independent baseline definitions
系统SHALL分别保存B0—B6实际特征名、能力状态、模型和限制，继承原矩阵及逐样本资格。

#### Scenario: Missing historical factors or concepts
- **WHEN** 实际仅有市场代理且没有历史行业/风格/概念
- **THEN** B2及其扩展使用实际降级名称，B3 unsupported；不使用当前概念或调用方能力声明补位。

#### Scenario: Unknown versus observed absence
- **WHEN** 新闻/群体完整扫描无匹配，或来源不完整、成员独立性不成立、状态未知
- **THEN** 已知无观测按注册编码处理，未知保持缺失，bootstrap和零样本不授予B6资格。

#### Scenario: Fixed inventory and optional members
- **WHEN** 部分来源或部分日期缺失，或整个范围没有当前独立成员能力
- **THEN** 保留固定模型和必需字段，仅允许全范围缺成员时省略该可选列；B3概念不混入B6，状态14列不得省略，部分成员日期仍维持固定列。

#### Scenario: Unregistered historical factor fields
- **WHEN** 原矩阵声称具备历史行业或风格能力，但当前组合版本没有注册其数值字段
- **THEN** 明确拒绝组合并要求新字段版本，不沿用完整因子名称却只计算市场代理，不改写原能力矩阵。

### Requirement: Frozen common and detector cohorts
系统MUST保留完整母集、每模型可用行、共同交集和排除原因；Common共同拟合/评价，Detector使用各自可用范围并限制结论。

#### Scenario: Model cohort differs
- **WHEN** 某可支持模型缺少部分样本特征
- **THEN** Common按预注册模型集合形成同一交集，不能悄悄移除模型；Detector分别报告自己的分母且不宣称共同样本增量。

#### Scenario: Unknown future response
- **WHEN** 特征和模型可用但本行标签未知或未成熟
- **THEN** 仍保存预测与触发，未知标签不进入训练/调参/已知正负计分，不从完整账本删除。

#### Scenario: Empty common intersection
- **WHEN** 固定的可支持模型集合在某行或整个范围没有共同特征可用样本
- **THEN** 保留全部模型、原行和各自缺列，不删除某模型换取非空交集；Detector另按自身列选择，不能冒充Common。

#### Scenario: Isolation and prediction inputs
- **WHEN** 原population和四段内的行具备本轨道预测输入，但标签未知、被purge或处于embargo
- **THEN** 保留预测输入资格并与实际模型可用性分开，标签使用资格仍沿原隔离；Train输入标记in_sample，范围外行保留明确排除。

#### Scenario: Complete selection ledger binding
- **WHEN** 逐页生成原完整实验的选择账本，或输入缺行、错序、局部重算hash的标签/隔离/依赖修改
- **THEN** 核对每个原出版页和完整特征行，拒绝不一致且不推进失败页；仅全页/全量分母相等才封存，零样本及七模型也完整保留，四段外不伪造未知标签。

#### Scenario: Shared freeze budget
- **WHEN** 特征正文与选择账本的组合编码超过原封存预算
- **THEN** 在接纳页前拒绝，元数据增长、UTF-8和完整行均计入预算，不通过另建账本扩大容量。

#### Scenario: Actual complete range and interleaved original pages
- **WHEN** 原实验的全局样本顺序跨日期交错，包含零候选原日、未知标签或全部排除样本
- **THEN** 从全部原日实际正文构造固定字段，按原128样本发布页顺序绑定完整账本与七模型选择，保留全部日来源根，不以逐日拼接或成功行过滤替代原顺序和分母。

#### Scenario: Cumulative range workspace and source reads
- **WHEN** 读取后续原日或再次扫描原发布页生成选择账本
- **THEN** 继续扣除同一来源预算，并在读取下一页正文前检查当前持有材料和解码空间；不得按日期、来源族或账本重新取得容量，任一损坏/超限/超时都不发布部分范围。

#### Scenario: Reused immutable news window
- **WHEN** 同一原日的多个候选共享完整新闻窗口的校验和事实解释
- **THEN** 所有新闻（包括与当前候选无关的新闻）仍经过原校验，原观察成员/事件绑定逐候选验证，全部九列、审计hash和未知/拒绝分母与独立旧读取一致；准备对象只借用固定上下文和正文，其保留与临时空间占用原共享预算，取消不得返回部分准备结果。

### Requirement: Training only fitting and deterministic selection
系统MUST以固定共同学习器、训练数据变换及预注册参数网格拟合，调参段仅选择，校准和最终测试不参与任何拟合或择参。

#### Scenario: Future labels changed
- **WHEN** 仅改变校准/最终测试标签或后续特征分布
- **THEN** 已冻结训练变换、模型参数、调参选择与历史预测保持相同。

#### Scenario: Constant and tiny training range
- **WHEN** 合格训练列恒定、范围小于模型小数精度或后续值超出原范围
- **THEN** 恒定列固定为0并保留外推，极小非零范围继续使用精确分母；其他段不改写中心/范围，受检溢出明确为numerical_failure。

#### Scenario: Bounded atomic scaling prefix
- **WHEN** 缩放输入按不同合法批大小读取，或某批含重复/乱序/超限行
- **THEN** 同一完整原顺序得到相同参数与训练根，失败批不推进且缺行不能完成；未知及隔离排除行不进入训练变换。

#### Scenario: Empty, single class or numerical failure
- **WHEN** 训练/调参不足、二元单类或受检求解失败
- **THEN** 分别保存insufficient_data、single_class、not_selected或numerical_failure，不返回默认有效系数或校准概率。

#### Scenario: Complete bounded sufficient statistics
- **WHEN** 原样本跨越256行统计单位，或某批缺行、乱序、重复身份或来源上下文不同
- **THEN** 只在固定完整批序上合并Train/Tune矩阵与原combined组并集，失败批不推进，缺批不能完成；校准/测试及未知不进入矩阵。

#### Scenario: Exact responses in statistics
- **WHEN** 统计连续或二元响应、极小精确标签及乘法舍入边界
- **THEN** 连续sum_y保持原精度，二元使用原目标验证后的0/1，派生乘积按注册精度而求和受检；溢出是numerical_failure，不替换零或样本不足。

#### Scenario: Deterministic regularized numerical solve
- **WHEN** 对固定Train统计求解注册惩罚，包括共线、常量列和主元同值
- **THEN** 使用mean-square中心化方程、不惩罚截距，按原行号打破主元同值并保存方程/参数；重复一致，不能换学习器或输出默认系数。

#### Scenario: Original equation residual gate
- **WHEN** 消元/回代得到候选系数，或遇到奇异、溢出及超容差残差
- **THEN** 以原方程重新核验注册无穷范数边界，失败返回numerical_failure；数值通过不等于满足样本/类别/调参或研究门槛。

### Requirement: Honest historical and random controls
系统SHALL同时保存训练历史发生率/均值与固定种子随机对照，身份和算法版本可重复。

#### Scenario: Reorder or future outcomes
- **WHEN** 批次顺序、执行进程或未来结果改变但固定种子/训练和sample_id相同
- **THEN** 每样本随机对照与历史基准不变，不以全体样本发生率代替训练统计。

#### Scenario: Empty single class and independent control failure
- **WHEN** B0空训练、二元单类或历史均值数值失败
- **THEN** 空训练保留两种缺失控制，单类保留实际发生率和独立随机分数；均值失败保留明确numerical_failure，仍保留可用随机控制，不依赖无关平方矩阵。

#### Scenario: Original eligibility and unknown prediction label
- **WHEN** 查询样本标签未知、处于Train或不符合原输入资格
- **THEN** 依原输入资格输出/排除两分数，原Train标记in_sample；分数只读取原固定训练池、种子和sample_id，本行标签值或未来分区不进入随机算法。

### Requirement: Complete frozen B0 preparation
系统MUST从完整实际冻结页独立准备B0两种控制并绑定原模型单位，不依赖线性矩阵或其计算成功。

#### Scenario: Actual original training pool and tracks
- **WHEN** 原输入横跨多个128行页或Common与Detector训练资格不同
- **THEN** 完整核验全部原标签、选择、隔离及依赖，只把原合格Train加入固定池；未来段不改变训练参数，未知与被排除行仍占原完整分母。

#### Scenario: Independent control and complete empty input
- **WHEN** 线性计算不可用、历史均值数值失败或完整原实验为零样本
- **THEN** B0保持自身规则，两种控制和原种子/单位不删减；均值失败不删除可用随机池，零样本明确NoTrainingData，不制造统计依赖或发布凭据。

#### Scenario: Missing page or preparation budget
- **WHEN** 任一原页/标签/选择/依赖损坏或缺失，途中取消或共享保留空间不足
- **THEN** 整体准备失败，原事实及进度不变；调用方保留状态与当前页、构建器及编码共用原预算，不反序列化JSON取得准备或发布资格。

### Requirement: Conditional detection coverage and delay
系统MUST保存固定阈值触发与已知阳性/阴性/未知分母，区分并集条件覆盖、可预测覆盖、日误报负担及有依据的延迟。

#### Scenario: Unknown and unobserved population
- **WHEN** 触发样本标签未知或只有新闻/行情候选并集
- **THEN** 未知不作负例，并集外漏报/全证券覆盖不报告为已知。

#### Scenario: No event onset evidence
- **WHEN** 结果标签未提供可核验的实际事件开始时间
- **THEN** 事件提前量标记不可用；可报告相对原片段最早登记候选的延迟并明确参照，不称为行情启动提前量。

### Requirement: Atomic bounded recoverable comparison
系统MUST使用有界冻结材料和显式固定工作计划，复用现有任务所有权，将完整单元、receipt及checkpoint原子提交。

#### Scenario: Fixed complete execution plan
- **WHEN** 完整已核验特征范围包含零样本、跨128/256行边界或最大65536样本
- **THEN** 按原全局顺序冻结页和单元身份，统计最多256批、每批至多两页，七模型、预测最多512批及最终汇总总计最多776单位；零样本仍有七模型与汇总，未知/失败行和不支持模型不删除。

#### Scenario: Independent B0 and immutable input binding
- **WHEN** 固定计划生成统计与模型单位，或调用方换用不同请求、构建、范围/页和非法已提交前缀
- **THEN** B0统计依赖显式not_applicable，两个控制同一模型单位且不依赖平方矩阵；所有单位绑定完整原输入，混用或越界拒绝，不通过改变计划跳过失败单元；计划及临时页引用使用原共享冻结预算，取消不返回部分计划。

#### Scenario: Expired owner, cancellation or interruption
- **WHEN** 提交前租约失效、被取消、超过期限或执行中断
- **THEN** 失效owner不能发布，已提交前缀不可变，新owner接续第一未提交单元且重复结果一致。

#### Scenario: Frozen numeric bodies and bounded page restoration
- **WHEN** 完整实际特征范围冻结为头部和原128行页，或后续恢复任一页
- **THEN** 保存全部原数值、标签、隔离、依赖和选择；与数据库绑定的头部根及实际原发布页双重校验，局部重算行/选择/页hash不能绕过原固定页根，恢复不重新生成最新特征或将JSON当新来源资格。

#### Scenario: Incomplete or interrupted frozen collection
- **WHEN** 冻结页缺失、重复、混入其他头部、超预算或校验被取消
- **THEN** 拒绝且完整收集进度不前移，缺页不能宣称完成；头部/当前冻结页/原页/临时材料共用原预算，完整零样本仍保留原来源和七模型。

#### Scenario: Capacity and complete seal
- **WHEN** 实际材料或工作单元超限、缺样本/模型/receipt
- **THEN** 明确拒绝容量或完整性错误，不抽样成功者、不提高原M1容量、不发布假完整汇总。

#### Scenario: Atomic first registration and lost response retry
- **WHEN** 两个请求以相同intent并发登记完整冻结输入，或成功提交后响应丢失而重试
- **THEN** 唯一约束使其收敛到原任务、实际登记时钟和冻结页；异请求/构建/原根冲突，缺页提交全部回滚，来源核验与编码不在写事务中执行。

#### Scenario: Relational frozen inputs and bounded restore
- **WHEN** 登记或恢复头部及任一固定页
- **THEN** 实际原结果及原批由物理外键绑定，头部/页不可变；完整目录与实际原样本根均核验，缺失/损坏或解码前共同容量不足拒绝，恢复不重读上游生成新数值。

#### Scenario: Registered page budget across storage and application
- **WHEN** 固定输入页超过请求的8MiB大小但仍满足单批、全冻结与共同工作区的已注册预算
- **THEN** 数据库不误用请求上限拒绝该页；单批规范编码最多128MiB、JSONB文本保护最多256MiB，实际原页/每行/完整总量与不可变约束继续独立执行，升级不改写旧内容。

### Requirement: Complete inspectable interfaces and report
系统SHALL提供CLI、HTTP及中文完整报告，分开显示工程终态、模型拟合、实际能力和研究有效性；固定分页必须覆盖全部原样本和模型。

#### Scenario: Repeated export and corrupt page
- **WHEN** 同一固定上下文重复导出或遇到缺页/混页/损坏/网络中断
- **THEN** 完整重复逐字节一致，错误拒绝且已有完整报告保持。

#### Scenario: Uncalibrated response score
- **WHEN** 比较模型产生原始响应分数但尚未通过独立校准和样本外门槛
- **THEN** 报告明确未验证，不展示为已校准概率、有效预测或可成交收益。

### Requirement: Independent bounded comparison report input
系统SHALL以独立具名展示结构读取完整公开响应并核验固定前缀，不反序列化原执行证明，不增加模型构造或发布资格。

#### Scenario: Exact fields and response integrity
- **WHEN** 解码目录、模型、汇总或逐页响应，或输入重复JSON键、遗漏nullable字段、未知字段或损坏正文
- **THEN** 保持所有精确字符串和状态分支，完整原JSON与具名往返均核对response_hash；不一致或字段缺失拒绝，原始分数不转成浮点概率

#### Scenario: Complete frozen prefix across every file
- **WHEN** 读取零范围、部分/取消前缀或完整比较，或遇到缺页、重复、混上下文和意外尾页
- **THEN** 只读取固定view中的可见模型/预测/汇总，并核对所有原序页、发布引用、七模型/八组件和排除投影；未发布与失败分开，缺失或跨前缀数据拒绝

#### Scenario: Bounded input and authority separation
- **WHEN** 读取模型或预测页，或遇到FIFO、目录、超限/增长文件及工作预算不足
- **THEN** 在打开前及打开后检查普通文件并有界读取，目录输入最多2GiB、共享工作预算128MiB，不积累全部正文；离线hash一致不授予来源或执行资格，不把公开投影按内部存储根复算

### Requirement: Complete Chinese baseline comparison interpretation
系统SHALL通过离线CLI生成完整中文比较报告，分开描述工程完成、拟合与选择、实际能力和研究资格，并保留全部原始模型、分母、失败和未知。

#### Scenario: All models and separate evaluation scopes
- **WHEN** 输出B0两种控制和B1至B6，包括实际降级/不支持、拟合成功或数值失败
- **THEN** 使用实际名称并保留全部候选/原选择、逐日四段及逐样本原始分数，Common与Detector分母分别解释；混合总计不作为样本外成绩，未校准不展示概率

#### Scenario: Unknown outcome and relative detection delay
- **WHEN** 标签或预测未知，连续目标未注册事件阈值，或首次已观测触发之前有未知预测
- **THEN** 不补零或负例，无事件时二元指标不适用，延迟以登记片段参照并明确上界；没有事件起点不宣称行情启动提前量

#### Scenario: Repeated rendering and output failure
- **WHEN** 完整固定输入重复渲染，或中途遇到缺页、输出预算/写入/flush失败
- **THEN** 完整输出逐字节一致且外部文本安全转义，只有全部输入核验和输出成功才完成；失败返回非零，TCP原子发布由独立导出流程处理

### Requirement: Frozen bounded comparison TCP export
系统SHALL提供实际TCP导出，将首次核验的固定上下文持久保留，完整核验全部文件后原子发布同一报告目录。

#### Scenario: Frozen partial prefix and identical repeated export
- **WHEN** 首次下载固定view后中断，或源任务后来继续发布，再用原请求重复导出
- **THEN** 已冻结context保持并通过固定view重读，只包含原可见模型/页/汇总；全部原样本、原始分数及排除投影保留，完整重复逐字节一致

#### Scenario: Bounded transfer and directory publication
- **WHEN** 经TCP读取完整零/部分/取消/正常结果，或遇到网络失败、损坏、容量/时限耗尽和进程终止
- **THEN** 单响应128MiB、累计2GiB、最多1033次请求和3600秒总时限有界；核验及输出成功前仅有暂存，成功以同文件系统目录rename发布全部文件，失败不覆盖已有报告

#### Scenario: Concurrent export and conflicting local identity
- **WHEN** 同一目录同时导出，使用不同请求，或已发布文件与重复下载不一致
- **THEN** 明确拒绝，固定请求/context与已有完整报告保持，不通过新前缀或覆盖原产物掩盖冲突

### Requirement: Durable comparison CLI control
系统MUST提供离线规则/请求校验和使用同一持久worker的比较登记、执行、状态与取消命令，成功输出不授予研究有效性。

#### Scenario: Registration, repeat and original command compatibility
- **WHEN** CLI登记或重复同一比较意图，或执行原research命令
- **THEN** 同意图保持原任务与冻结输入，原命令行为保持；离线校验遵循8MiB普通文件及未知字段拒绝，不把形状校验当来源证明。

#### Scenario: Incomplete execution and resumed prefix
- **WHEN** --run遇到超时/重试等待、已有owner、取消或失败，之后按原意图接续
- **THEN** 输出实际持久进度且未成功终态返回非零；不重置原前缀、重试预算或期限，工程succeeded不代表模型已拟合。

#### Scenario: Wrong task type and delivery failure
- **WHEN** 状态/取消使用其他任务类型，或已提交后stdout写出失败
- **THEN** 错类型拒绝且原任务不变；输出失败不撤回已提交事实，调用方可用原意图/ID核对后续状态。

#### Scenario: Equivalent exact threshold survives complete execution
- **WHEN** 原请求使用合法非规范精确阈值字符串（如0.5000或-0.0000），预测策略使用其规范值，并升级已有比较数据库
- **THEN** 数值等价的原score_threshold/outcome_event可以提交，原请求与已提交行保持；不同精确值、比较符、字段形状和null/零混用仍拒绝，迁移不重写原记录或重置失败任务。

### Requirement: Durable comparison HTTP task control
系统SHALL通过具名HTTP请求与响应提供比较规则、登记、状态和取消，使用同一不可变意图与原持久执行机制。

#### Scenario: Equivalent intent and actual progress
- **WHEN** HTTP提交或重试同一原意图，包括数值等价的精确阈值
- **THEN** 返回同一任务和实际工程进度，不重置已提交前缀/预算/终态，不输出所有权凭据，不将工程成功当成模型或研究有效

#### Scenario: Wrong task type and cancellation
- **WHEN** 请求其他类型任务的状态/取消，或重复取消已有比较任务
- **THEN** 错类型404且原任务不变；比较取消保留原发布，重复取消或提交原意图保持终态

#### Scenario: Invalid body and bounded operation
- **WHEN** 请求未知/缺失字段、错误类型、非JSON媒体、超过8MiB，或登记/状态读取超过原预算
- **THEN** 使用统一结构化错误与请求ID，分别保持400/413/503语义；登记330秒HTTP预算包住原最多300秒准备，其他操作保持15秒，超时后由原意图核对且不重复业务效果

### Requirement: Fixed comparison CLI reads
系统SHALL提供初始/固定目录、完整单模型、汇总、预测页和筛选排除页的具名CLI请求，复用公开响应合同与原实际只读发布核验。

#### Scenario: Complete fixed read without source credentials
- **WHEN** 合法固定上下文选择已发布的原结果，包括旧构建或已取消任务
- **THEN** CLI保留全部原数值、限制和页面分母，不输出所有权凭据，不领取任务或修改进度

#### Scenario: Invalid input before database access
- **WHEN** 输入包含未知字段、无效模型/排除轴/页码、显式null筛选器、超限文件或FIFO
- **THEN** CLI在连接数据库前拒绝输入，保留有界普通文件读取，不等待FIFO写入者

#### Scenario: Missing, damaged or interrupted fixed read
- **WHEN** 选中发布缺失/损坏，或调用方中断正在执行的读取
- **THEN** CLI返回非零退出码，不以空成功替代失败，原发布与任务状态保持不变

#### Scenario: Output delivery failure
- **WHEN** 完整公开响应写入或flush失败
- **THEN** 命令返回非零退出码，不撤销、重启或改变已保存的比较事实

### Requirement: Fixed comparison HTTP reads
系统SHALL通过具名HTTP请求提供初始/固定目录、单模型、完整汇总及预测/排除原页，复用原完整公开响应和实际只读来源核验。

#### Scenario: Full fixed response and unchanged source
- **WHEN** 请求同一完整context下已发布的模型/汇总或原输入页，包括取消后和旧构建
- **THEN** 返回与原CLI一致的全部公开数值/失败/分母及独立响应根，保留固定时点和前缀，不公开owner_token/代次、不修改任务或原发布

#### Scenario: Invalid identity, body or unavailable page
- **WHEN** URI与context身份不符、输入未知/缺失/null/错误类型、超过8KiB、页不存在或原正文损坏
- **THEN** 返回统一结构化错误和请求ID，不把缺失/损坏返回为空成功，固定前缀不能读后来发布

#### Scenario: Shared read and encoding budget
- **WHEN** 实际读取及编码结果通过HTTP输出
- **THEN** 请求、原保留材料、当前页和单个固定大小输出缓冲共用128MiB，整体读取300秒、HTTP外层330秒；不因传输拆开而重置预算或积累全部页

### Requirement: Fixed comparison publication inventory
系统MUST按实际登记及发布时钟冻结比较目录，保存完整原范围和不可变查询前缀，目录不授予模型执行或研究有效资格。

#### Scenario: Public read projection keeps full facts without ownership credentials
- **WHEN** CLI或HTTP输出实际核验后的模型、汇总、预测或排除结果
- **THEN** 具名传输结构保留完整数值、分母、失败/选择及固定来源上下文，递归不包含owner_token；原存储正文根与变换后的响应根明确区分，内部封存格式及执行证明不因传输而改变。

#### Scenario: Exact historical prefix and later completion
- **WHEN** 请求登记之前、某单位发布边界、显式部分前缀或完成后的原固定上下文
- **THEN** 登记之前拒绝，边界仅包含当时完整提交的单位，后续完成不改变原固定前缀及目录根；原研究四段和标签截止始终保持。

#### Scenario: Empty, cancelled and old build
- **WHEN** 原范围为零、任务取消或读取其他构建的原比较
- **THEN** 零样本保留七模型与汇总八单位，取消后保留已提交目录，旧构建只读保持原身份；样本分母、能力缺口和未完成状态不被目录完整性替代。

#### Scenario: Damaged physical publication inventory
- **WHEN** 当前完整发布前缀出现缺记录/receipt、错代次/owner、非法时钟或混合上下文
- **THEN** 即使请求更早的部分前缀也拒绝，单连接只读核验不修改实际进度或任何原产物。

### Requirement: Complete bodies within a fixed comparison view
系统MUST在实际固定发布目录内读取完整模型和汇总正文，核验完整原输入及物理发布，保留原失败/不足和全部分母。

#### Scenario: Published partial model and hidden future body
- **WHEN** 目录只含部分已提交模型，或后来的数据库已有目录之外的模型/汇总
- **THEN** 可以读取该前缀内单个完整模型；目录之外返回未找到，旧构建和取消后原发布保持，不重新选择后来标签。

#### Scenario: Same-root corruption and physical result references
- **WHEN** 模型/汇总正文或实际Train/统计/预测来源改变而hash列未变，或最终结果物理引用缺失/错配
- **THEN** 整个正文读取拒绝，不能以目录根或JSON状态代替完整原来源核验。

#### Scenario: Complete zero, insufficient and numerical failure
- **WHEN** 原范围为空、训练/调参不足或原计算出现数值失败
- **THEN** 原训练、两种B0控制、六模型候选/选择及完整汇总分母逐项保持，数值失败不降级成样本不足；只读操作不产生任务或写入副作用。

### Requirement: Complete prediction pages and exclusion traversal
系统MUST按固定可见发布前缀读取原完整预测页，并在同一上下文/筛选下流式核验全部样本和排除投影。

#### Scenario: Full original page and partial prefix
- **WHEN** 完整或部分预测页已发布，或原范围为零
- **THEN** 页绑定原128行计划、完整七模型/八组件、原研究页及模型集合根；前缀扫描完成与整个比较完成分开，零页不制造模型、预测或最终资格。

#### Scenario: Empty exclusion page and independent axes
- **WHEN** 按模型及预测输入/标签使用/预测输出/结果事件轴过滤后某页为空
- **THEN** 仍保留原扫描数与下一原页并继续；任一轴的原因完整保留，标签未知不删除可用预测，不能漏行/漏原因后自称完整投影。

#### Scenario: Mixed page, missing tail or cancelled collector
- **WHEN** 出现错序/重复/混合上下文或模型根、缺尾页、伪造结束、超出共同容量或途中取消
- **THEN** 拒绝且不推进已接纳位置，收集不缓存全量页；实际仓储逐完整正文及物理发布核验，JSON解码不授予执行资格。

### Requirement: Qualified B1 candidate prediction path
系统MUST将原四项B1特征、固定训练变换和完整统计连接到三个固定λ候选；保存训练资格、各候选失败与逐行原始分数，不提前选定模型。

#### Scenario: Training gate and immutable statistics
- **WHEN** 统计上下文不符，或训练少于32行/3组、二元单类、原能力unsupported
- **THEN** 上下文错误拒绝，其余保留全部适用训练原因且不求解；统计只能由完整构建器生成，调用方不能改写矩阵自签hash取得拟合资格。

#### Scenario: Full price path and unknown response
- **WHEN** 从完整21日原成员行情生成四列并通过训练门槛，对未知标签或Train行预测
- **THEN** 三个固定λ分别保存参数及响应分数、原始名称/限制和外推；未知标签不阻断预测，Train保留in_sample，候选保持not_selected。

#### Scenario: Prediction arithmetic failure
- **WHEN** 合格输入缩放/乘积/求和超出精确表示范围，或二元响应分数超出[0,1]
- **THEN** 数值错误明确保留且不输出默认分数；可表示的原始二元分数不裁剪，不展示为概率；训练不足与拟合/预测失败分别留册。

### Requirement: B2 shared learner with actual factor identity
系统MUST以完整B1四列和三项市场代理特征复用同一候选学习器，继承原实际能力名称及全部限制。

#### Scenario: Degraded market-only factors
- **WHEN** 市场代理来源可用但历史行业/风格缺失，且训练门槛通过
- **THEN** 使用固定七列生成三个候选，保留B1+market_proxy、degraded及限制，不将拟合成功提升为完整因子模型或研究有效性。

#### Scenario: Required family missing or baseline swapped
- **WHEN** 缺任一B2必需族，或传入B1的缩放/统计
- **THEN** 缺族保留七列及三个不可拟合候选，不回退B1；模型上下文替换明确拒绝，未经注册的历史行业/风格Available也不能遗漏字段后继续执行。

#### Scenario: Complete input path and feature independence
- **WHEN** 从合成完整日线与逐日市场名单计算七列，并改变不依赖的其他模型字段或未来分区
- **THEN** 复用原拟合/预测及未知/in_sample规则，Detector参数不受不依赖字段或未来段影响；Common仍受固定共同交集约束，候选保持not_selected。

### Requirement: B3 historical concept qualification and unsupported retention
系统MUST以原B2七列和四项历史概念字段复用相同学习器，保留原来源资格、完整原成员分母和未知/完整零区别。

#### Scenario: Synthetic full historical combination
- **WHEN** 合成完整历史快照覆盖触发时点及全部原成员，且训练门槛通过
- **THEN** 十一列进入相同三个λ候选和预测，原行业/风格限制、in_sample及not_selected保持，不将synthetic结果称为真实历史能力。

#### Scenario: Current, expired or incomplete snapshot
- **WHEN** 提供Current、未来生效、已失效快照或缺任一原成员清单
- **THEN** 概念特征保留Missing和完整原分母，不能删成员重归一；完整无概念清单才可编码0，未来来源即使重算hash也不能进入预测。

#### Scenario: Current source missing historical concepts
- **WHEN** 实际封存来源读取报告没有历史概念成分能力，或调用方只补数值概念单元
- **THEN** B3保留unsupported、十一列及三个不可拟合候选，不回退B2或提升当前分类；Common排除unsupported模型的不可定义交集但仍保留其结果。

### Requirement: B4 independent news extension
系统MUST以原B2七列及完整新闻窗口派生的九列复用候选学习器，保留原新闻分母、来源限制和实际市场代理名称。

#### Scenario: Full news-to-fit path
- **WHEN** 合成原文经原M1识别/映射及M2投影产生完整窗口特征，且训练门槛通过
- **THEN** 十六列使用正确非连续映射进入三个候选，未知方向仍保留分母，Train/未知结果预测及not_selected保持，不将原文方向解释为已验证价格影响。

#### Scenario: News-specific parameter dependence
- **WHEN** Detector轨道只改变合法新闻数值或只改变非新闻扩展字段
- **THEN** 新闻变化不进入B1/B2/B3训练参数，B4确实消费全部新闻字段且不消费B3概念/群体/状态；Common发生缺列时仍执行原共同交集。

#### Scenario: Empty, incomplete and unsupported news
- **WHEN** 完整扫描无相关事件、窗口/扫描不完整，或原News能力缺失
- **THEN** 分别保留已知零/不适用编码、Missing和unsupported；完整母集及B2必需字段不删除，不能填零或降为B2后继续称为B4。


### Requirement: B5 independent group extension
系统MUST以原B2七列与八项原群体字段复用候选学习器，保持完整匹配分母、原统计状态和来源限制。

#### Scenario: Complete groups to candidate fitting
- **WHEN** 原全部匹配群体、完整成员残差与M2投影生成特征并通过训练门槛
- **THEN** 固定十五列进入三个候选，原重叠/未检验/未通过限制、实际名称和not_selected保持，群体数量不变成独立样本数。

#### Scenario: Complete absence and unavailable strength
- **WHEN** 完整清单无匹配、原发现未知、任一匹配群体的完整成员强度不可用，或必需来源缺失
- **THEN** 分别保留已知零/不适用、Missing、完整强度Missing及unsupported，不删除群体/成员、填零或冒名回退B2。

#### Scenario: Independent group parameter dependence
- **WHEN** Detector轨道改变合法群体数值、新闻数值或未来分区
- **THEN** 群体变化影响B5但不进入B1—B4，新闻和未来分区不进入B5训练；Common缺列继续影响固定交集，未知本行标签仍可预测。


### Requirement: B6 fixed full dynamic model
系统MUST复用原学习器，以固定47/48列联合新闻、群体、动态关联、可选独立成员与必需状态，保持原能力交集和完整人群。

#### Scenario: Every required family remains required
- **WHEN** 原B2必需族、News、AbnormalGroups、DynamicLinks或States任一整体缺失
- **THEN** 即使数值字段齐全，B6仍unsupported，保留全部列、样本和不可拟合候选，不降级冒名。

#### Scenario: Whole-range optional members
- **WHEN** 当前独立成员族全范围缺失或部分可用
- **THEN** 分别固定47或48列，部分范围的缺值行不能自行删列；十四状态列和自身历史独立确认链均保留。

#### Scenario: High-dimensional independent fitting
- **WHEN** 固定训练人群全部列合法，或只改变某一扩展族、概念或未来分区
- **THEN** 47/48列使用相同三个λ及受检求解，参数只依赖训练中的本模型字段；Common固定交集、未知预测及not_selected保持。

### Requirement: B6 original proof to fitting
系统MUST从原动态关联、独立成员和状态证明生成特征后验证B6路径，不能由调用方数值或资格旗标替代来源证明。

#### Scenario: Independent source proof and complete denominators
- **WHEN** 原完整正文、成员确认链和状态资格通过复核
- **THEN** 原候选成员/成员验证池/状态冻结池各自完整分母及限制进入特征/拟合审计，不把重叠证据作为新增独立样本。

#### Scenario: Partial state qualification or missing original ancestry
- **WHEN** 只有连续指标资格、bootstrap或缺原历史独立链，或当前实际来源缺States
- **THEN** 保留缺字段或unsupported，不填状态0、不伪造完整状态标签、不提升实际来源或研究有效性。
### Requirement: Tune-only frozen candidate selection
系统MUST只在原完整Tune合格行上比较固定三个训练候选，复用实际响应分数与已注册精确平方损失，不重拟合、不使用校准或最终测试选择。

#### Scenario: Complete batch identity and actual score loss
- **WHEN** 按原固定批提交完整冻结样本及原统计批
- **THEN** 核对原完整上下文、顺序、输入正文根与批指纹后仅计算合格Tune行；缺行、缺批、替换或乱序拒绝且不推进，逐行实际舍入损失不能由近似矩阵损失代替。

#### Scenario: Exact tie and insufficient tuning data
- **WHEN** 所有可比较候选共用原Tune分母且达到8行/2组，或Tune不足/没有完整可评分候选
- **THEN** 以精确累计损失排序且仅精确同分选更强λ，展示均值舍入不制造同分；不足或全部失败保持not_selected，失败行不从分母移除。

#### Scenario: Future partition independence and frozen training
- **WHEN** 校准/最终测试数值或标签改变，或Tune改变导致选中另一λ
- **THEN** 前者不改变数值损失与选择，后者不改变原训练系数；完整审计根仍绑定实际原输入，二元分数不裁剪为概率。

### Requirement: Exact fixed per-sample triggers
系统MUST使用请求预注册精确阈值与实际冻结模型分数生成逐样本触发，保存与结果事件及评价资格分离的完整原记录。

#### Scenario: Exact score direction and selected model
- **WHEN** B1—B6有绑定原模型的Tune选择，或B0两个原控制产生可用分数
- **THEN** 使用gt/ge/lt/le与原精确阈值比较，不裁剪二元分数、不舍入阈值、不择优B0组件；原模型未选择、输入排除或数值失败保持unknown和原因。

#### Scenario: Unknown result and missing predictor
- **WHEN** 行可预测但原标签未知，或原标签已知而本模型无预测
- **THEN** 前者保存触发且结果unknown，后者保留原已知事件及完整母集评价资格；不将未知作负例或按预测成功者缩小真实阳性分母。

#### Scenario: Original event definition and isolation
- **WHEN** 原目标为二元、连续无事件定义，或原已知标签被隔离排除
- **THEN** 分别沿原二元事件且拒绝覆盖、保留连续值并标记事件not_applicable、保留已知事件但评价资格为false；原Train/in_sample和所有时点证据保持。

### Requirement: Complete daily detection counts
系统MUST固定八个检测组件、完整声明样本/来源日期与模型身份，按原128行批保存逐日四段计数及条件覆盖，不删未知或失败样本。

#### Scenario: Unknown prediction and conditional denominators
- **WHEN** 原评价合格阳性缺少本模型预测，或有预测却未触发
- **THEN** 前者保持完整阳性分母与未知预测计数并把观测覆盖标记下界，后者才属于明确未触发；另报可预测子集覆盖，不将unknown当false。

#### Scenario: No event, no model and empty denominator
- **WHEN** 连续无事件定义、模型不可用/unsupported或已知阳性分母为0
- **THEN** 各自保留not_applicable、模型不可用/unsupported或no_positive_denominator及完整计数，无假0比率；已知阴性触发才计误报，未知结果另列。

#### Scenario: Complete fixed batch and source days
- **WHEN** 接收缺模型/错序/错身份/超限批或在未读全声明样本时完成
- **THEN** 拒绝且保留已接纳前缀；完整零样本和空来源日仍保留8组件及四段零计数，原实际全母集绑定须另经真实来源页验收。



### Requirement: Original experiment detection binding
系统SHALL将检测计数绑定完整原实验、原来源日、实际封存样本页和完整特征账本；完整结果须保存所有触发页根及原样本/标签/隔离/片段身份。

#### Scenario: Foreign same-size model
- **WHEN** 模型声明样本数相同但训练变换或任一完整统计批使用其他原输入
- **THEN** 拒绝其模型证明，不能仅凭数量或调用方提供的预测分数授予同源资格；B0原种子/完整输入和B1—B6原统计/Tune选择均须绑定。

#### Scenario: Locally rehashed publication page
- **WHEN** 原页被删行、换片段/标签/隔离、重排或重算局部hash后提交
- **THEN** 与封存原页和完整特征绑定核验失败，已接纳页进度及计数不变；缺末页不能得到完整结果。

#### Scenario: Complete empty source
- **WHEN** 原实验已完整封存且实际样本为零
- **THEN** 完整来源日及八检测组件保留，模型缺训练与空分母仍分别保留，不产生真实拟合或预测有效性声明。


### Requirement: Stage-specific relative detection delay
系统SHALL对完整原候选并集逐原片段、原分段和八检测组件报告首次观测触发的相对延迟，保持全部未知和范围外分母，不将相对延迟称为行情提前量。

#### Scenario: Earlier unknown prediction
- **WHEN** 某分段的首次已知触发之前存在更早的范围内未知预测
- **THEN** 保留首次已知触发及精确延迟，但标记其仅为首次触发延迟的观测上界；同刻未知不改变首次时间，缺失预测不等于未触发。

#### Scenario: Training trigger before test
- **WHEN** 同一原片段在Train发生触发而Test仅有明确未触发或未知
- **THEN** Test保留自身状态，不能使用Train首次触发冒充测试段检测；共同参照仍明确为该片段最早的原并集候选，不合并片段身份。

#### Scenario: Exact zero and missing detection
- **WHEN** 触发与参照同刻、没有范围内样本、没有模型、没有已知触发或没有事件起点证据
- **THEN** 已知零微秒、范围外、模型不可用、unknown/not_triggered和事件提前量不可用分别保留，拒绝把结果窗口结束时刻当作事件起点。

#### Scenario: Complete immutable pages only
- **WHEN** 延迟汇总缺原页、混入其他账本的页或触发行有序根不符
- **THEN** 不输出完整结果；被拒页不修改已接纳进度，原范围和原片段身份由封存页核验。


### Requirement: Original selected price windows
系统SHALL从完整原实验和已封存原行情正文构造B1输入，按原触发日历与选定来源日限制回看，并保留全部原候选成员和精确值。

#### Scenario: Later price cannot fill an earlier window
- **WHEN** 原实验包含较晚日报或某日报带有前交易日价格证据
- **THEN** 早期候选仅使用自身触发前、明确选定的日报current价格及成交额，未选定历史日仍缺失。

#### Scenario: Complete source root instead of local consistency
- **WHEN** 逐证券行情正文被删除，或正文与行hash一起被改写
- **THEN** 原完整行情库存和封存根校验拒绝，即使该证券不在当前候选成员中；原库存没有成员时则保留明确缺失。

#### Scenario: Full original registration and publication
- **WHEN** 原实验不完整、发布样本缺失或样本正文被局部重算hash后替换
- **THEN** 拒绝构造实际行情材料；完整零候选日仍核验原报告且不制造数值或样本。

#### Scenario: Bounded read-only source material
- **WHEN** 使用单连接只读数据库执行实际行情读取或遇到累计/保留预算上限
- **THEN** 正常读取无嵌套连接获取，超限明确失败且所有原登记/产物保持；B1计算复用原四字段和完整成员分母。

### Requirement: Original complete daily market roster
系统SHALL通过原物理输入页和完整M1特征正文构造B2逐日市场输入，保持当日完整名单、原失败收益和覆盖分母。

#### Scenario: Rejected row and absent current row
- **WHEN** 当日原输入有校验失败记录，或多日证券全集中某证券当日没有原输入
- **THEN** 前者保留在当日分母并核对原拒绝证据，后者不计入当日名单；不能用有效收益人数或多日证券总数代替当日分母。

#### Scenario: Coherently changed local projection
- **WHEN** 输入主键/拒绝证据或证券特征正文被删除，或与局部hash一起篡改
- **THEN** 物理分页、完整原根及来源引用核验拒绝，不能仅靠局部一致授予市场特征。

#### Scenario: Selected complete history and bounded evidence
- **WHEN** 在单连接只读快照读取原选定窗口，或市场范围/有效收益/回看条件不足
- **THEN** 仅触发前原日参与计算，全部输入共享原累计与保留预算；满足条件时复用三字段公式，不满足时保留实际分母及Missing，不重归一或补造未来数据。


### Requirement: Original complete news window material
系统SHALL从完整原实验与当前选定日报的封存新闻材料构造B4九字段，保存完整原观察、扫描、稿件和去重组成员，并核验原News证据hash。

#### Scenario: Metadata changed without candidate root change
- **WHEN** 稿件摘录、采集时间或非锚点稿件改变但候选正文局部hash保持一致
- **THEN** 物理输入和完整原新闻证据核验拒绝，不能仅凭当前重算摘要授予原输入资格。

#### Scenario: Complete duplicate group and original observation
- **WHEN** 同一稿件组包含跨页转载，或原候选无映射、范围外、标签未知
- **THEN** 读取全部成员，原篇数和去重事件/组数分开，按原观察映射计算且保留全部候选及完整分母。

#### Scenario: Empty scan and rejected source rows
- **WHEN** 原扫描完整为空、存在拒绝行或没有相关事件
- **THEN** 分别保留原完整空扫描、拒绝缺口及已知无相关事件状态，不将未知或损坏补成0。

#### Scenario: Immutable original source and bounded reads
- **WHEN** 后来日报存在、原外部源不再可读，或请求只提供部分实验
- **THEN** 只使用原选定日报的封存材料，完整冻结输入可重复且单连接只读，部分实验拒绝；全部来源和保留正文共享既定预算。


### Requirement: Original complete group feature material
系统SHALL从完整原实验和原日报读取全群体正文、物理成员清单、原M2投影及成员残差，核验原行情与群体证据hash后计算B5八字段。

#### Scenario: Multiple groups and original statistical states
- **WHEN** 原候选匹配多个群体，或原群体未通过、未执行统计对照、完整为空或图不可用
- **THEN** 保留全部匹配群体和成员并集分母、原统计状态及空/未知差别，不升级显著性或独立成员资格。

#### Scenario: Member body cannot be replaced by a locally consistent value
- **WHEN** 群体/成员正文被局部重算hash后改写，物理成员缺失，或原实验发布不完整
- **THEN** 完整原根与原登记证据绑定拒绝；原正文确实缺当日残差时保持Missing且不缩小聚合分母。

#### Scenario: Bounded original member reread
- **WHEN** 完整原行情和群体已在同一快照核验，随后读取成员残差或外部原表已不存在
- **THEN** 只分页读取原成员并集的封存正文、核验每行原hash，全部复读计入共享预算，单连接只读可重复；后来日不补原日。

### Requirement: Original complete dynamic association material
系统SHALL读取原完整实验、三类关联正文、全部观察和原运行，核对原行情/新闻/群体/关联证据hash及实际M0业务历史选择后计算九字段。

#### Scenario: Typed sources and historical business facts
- **WHEN** 原关联包含新闻、交易及业务来源，或存在后来业务版本
- **THEN** 保留原证券/来源对、有效与获知时点及真实采集时间，只使用原封存选择，原极性/质量不升级。

#### Scenario: Known zero and unavailable association sources
- **WHEN** 原完整业务选择无关联、来源不可用或业务证据不完整
- **THEN** 分别输出已知零、Missing及原不完整原因，保留全部原候选和成员分母。

#### Scenario: Bounded immutable original link window
- **WHEN** 原物理正文、时间列、观察或发布批损坏，或外部原表已不存在
- **THEN** 损坏拒绝且不降级为空，完整封存输入在单连接只读快照可重复；原M2根和窗口正文根分别绑定，复读共享原预算。

### Requirement: Original complete member feature material
系统SHALL复用原实际成员、行情、新闻/业务来源及前驱闭包核验比较证明，对照原实验独立能力hash并按完整范围固定成员字段。

#### Scenario: Actual ancestry and original build
- **WHEN** 原选择含旧构建或实际前驱，或前驱具有bootstrap标签
- **THEN** 只用原身份和完整实际材料复核，比较证明逐项等于原独立确认结果；bootstrap或后来确认不能提升原资格。

#### Scenario: Whole original pool and exact candidate selection
- **WHEN** 未选择、原空池、部分未知、完全已判定或当前候选与成员运行origin不同
- **THEN** 各自保持原状态，只有精确匹配的显式选择进入该候选；字段存在性沿原全范围，完整原验证池不因未知成员而缩小。

#### Scenario: Actual receipts and corrupt storage
- **WHEN** 行情接收晚于新闻anchor、实际前驱数据缺失、局部重算正文hash或原发布损坏
- **THEN** 引用包含实际全报告/事实/前驱的最晚采集时间，损坏拒绝；原封存数据在单连接只读快照可重复且共享既定预算。


### Requirement: Complete original state feature material
系统SHALL读取原完整状态、行情、片段、实际成员来源与物理祖先，并以原算法及receipt集合复核原实验States证据hash。

#### Scenario: Original window and member ancestry
- **WHEN** 原状态依赖窗口开始前的成员确认或跨窗口前驱
- **THEN** 保留全部实际来源及独立确认结果，不用当日成员清单代替；原窗口、冻结分母及旧构建保持。

#### Scenario: Original receipt roots and full source retention
- **WHEN** 比较需要完整材料，而旧读取只返回状态成员摘要
- **THEN** 比较保留实际已核验正文、原状态报告全receipt及成员报告全receipt，原States摘要集合和hash不变，所有材料受共享预算及取消约束。

#### Scenario: Corrupt publication or state material
- **WHEN** 物理窗口、片段、成员来源、receipt或原发布页缺失或被局部重算hash
- **THEN** 读取拒绝而不降级为空；完整封存材料在单连接只读快照重复一致，所有原候选包括范围外行保留。

#### Scenario: Actual state proofs and fixed fields
- **WHEN** 完整物理材料通过核验并生成比较字段
- **THEN** 成员与状态证明须复现原资格结果，只使用原显式选择的同片段末帧；十四列保持固定，连续指标资格不授予标签资格，完整零、自举、过期和空冻结池分别保留。

#### Scenario: Per-state dependency clocks and copy budget
- **WHEN** 状态依赖历史成员或窗口前的发现锚点
- **THEN** 引用涵盖实际选定依赖及物理前驱的完整采集时间，不挪用无关后来运行的时间；所有临时子集在复制前检查共享预算，取消不返回部分证明。


### Requirement: Immutable group-window reuse
系统MUST在复用同一群体窗口时保留原完整校验与逐候选绑定，不改变全量范围预算。

#### Scenario: Reused complete group body
- **WHEN** 同一原日多个候选共享群体、残差及M2投影
- **THEN** 全部原群体及成员仍经过校验，无关成员损坏也拒绝；候选原观察与完整成员分别核对，八字段、统计状态、缺失原因及完整审计hash与旧单条路径一致。

#### Scenario: Scoped budget and cancellation
- **WHEN** 准备对象及候选计算接近原共享容量或收到取消
- **THEN** 计入保留和临时空间并有界退出，不返回部分准备对象，不因复用跨时点或扩大原容量/时间上限。


### Requirement: Immutable link-window reuse
系统MUST在同一实际关联窗口复用完整校验时独立保留每个原候选的身份和完整分母。

#### Scenario: Shared global validation and original candidate binding
- **WHEN** 多个候选共享原观察、链接及输出根
- **THEN** 全部三类来源和无关行仍通过原核验；每个候选继续匹配实际原观察ID、完整成员及名称提示数，九字段与审计hash和旧读取一致，不允许用全局计数代替原观察绑定。

#### Scenario: Missing targets and bounded preparation
- **WHEN** 候选无目标成员、某类来源缺失、准备空间不足或收到取消
- **THEN** 原缺失原因优先级、完整零与未知保持；准备及临时材料扣除原预算，失败不发布部分结果，不放宽原完整日/范围时限。

### Requirement: Shared complete price and market source scan
系统MUST在共享价格与市场读取时完整核验同一原报告的所有行情正文、实际来源名单和receipt，并保留原独立投影及共同预算。

#### Scenario: Different original lookback windows
- **WHEN** B1使用21日价格窗口、B2使用20日市场窗口，或原窗口不足
- **THEN** 两者保持各自原选择，共用日期一次完整扫描，B1独有日期仍完整读取；完整材料根、精确字段、全市场接受/拒绝分母和缺失原因与原单独端口一致。

#### Scenario: Unselected rows and shared retained space
- **WHEN** 目标外证券、名单或receipt损坏，或价格投影与待消费市场材料合计超过保留预算
- **THEN** 即使已选证券局部正确仍拒绝；暂存和投影空间计入同一128MiB，全部实际传输计入同一2GiB，不重置跨日预算或返回部分范围。

### Requirement: Complete state material ownership during proof verification
系统MUST在逐状态证明构造复用已持有原材料时保持完整来源、独立校验与原共同预算。

#### Scenario: Temporary source ownership and complete restoration
- **WHEN** 原报告、片段、成员及成员证明暂时移交当前状态校验
- **THEN** 移交前核对全部原ID和容器空间，不复制已计量正文；每次校验后完整归还，所有状态/成员资格、原材料根、十四字段与旧构建一致。

#### Scenario: Missing inputs or insufficient remaining space
- **WHEN** 移交所需ID缺失、容器或证明空间不足、来源损坏或收到取消
- **THEN** 拒绝且不返回部分材料或证明，不丢弃失败行或扩大原128MiB/时间限制。

### Requirement: Owned immutable state episode reuse
系统MUST在共享状态片段校验时持有完整不可变正文，保持逐状态原身份、时点及计算核验。

#### Scenario: Repeated state windows
- **WHEN** 多个状态使用同一已核验片段正文
- **THEN** 全部快照包括非当前目标仍完整校验；仅同一所有者的只读窗口可复用，逐run未来边界、前驱、投影及原结果继续核验，十四字段及完整证明hash与原路径一致。

#### Scenario: Foreign material or interrupted window
- **WHEN** 换入外部同ID正文、材料损坏、缺ID、容量不足、取消或窗口回调失败
- **THEN** 不授予复用资格，不返回部分证明；窗口正文无复制且完整归还，空容器与临时窗口仍占原预算。

### Requirement: Verified state projection lifetime
系统MUST在调整实际来源处理顺序或释放已核验状态正文时保留完整来源证明、最终字段顺序与共同预算。

#### Scenario: Early complete state verification and later numeric projection
- **WHEN** 在其他族数值装配前完整核验状态并消费为私有紧凑投影
- **THEN** 原完整StateDay根、实际显式选择、候选及十四字段保持；单独读取格式不变，最终七族列顺序保持，不使用原摘要代替未核验正文。

#### Scenario: Shared allowance after releasing original bodies
- **WHEN** 紧凑状态投影与其他族原文、候选值或市场暂存材料同时存活
- **THEN** 全部计入同一剩余额度，只有实际销毁的正文才释放占用；来源累计和时间上限保持，转换/读取/投影失败不返回部分范围。

### Requirement: Complete frozen training preparation
系统MUST从实际比较登记的全部有序冻结页准备六个线性基准的训练缩放，完整核验结束后才授予后续统计计算上下文。

#### Scenario: Train spans multiple original pages
- **WHEN** 合格训练行分布在不同128行原页，或后续段含更极端特征/不同标签
- **THEN** 各模型按原轨道完整Train行确定缩放，未来段不进入参数；完整原头部/页根及分母绑定，不能用局部页或成功行子集代替。

#### Scenario: Independent scale failure and empty training
- **WHEN** 某模型缩放数值失败、能力Unsupported或无合格训练行
- **THEN** 分别保留原错误、Unsupported与NoTrainingData，数值失败不抹去其他模型；B0独立于本缩放及矩阵。

#### Scenario: Missing page or shared workspace exhausted
- **WHEN** 原页缺失、错序/错源/损坏、取消或原准备共同预算耗尽
- **THEN** 整个准备拒绝而不返回部分授权；后续页解码前扣除已持有准备空间，不增加任务单位、进度或模型记录。

### Requirement: Streamed complete original statistics unit
系统MUST逐原128行页计算固定统计单位的完整六模型结果，保留原256行顺序、输入摘要与受检矩阵，仅完整单位完成后返回授权准备。

#### Scenario: Two-page statistics batch
- **WHEN** 固定统计单位包含两个相邻原页或不足256行的最后一批
- **THEN** 只持有当前完整页与有界矩阵，所有Train/Tune矩阵、原标签/依赖及批根与旧完整输入算法一致；缺页或多页/错序拒绝。

#### Scenario: Numerical failure before later input damage
- **WHEN** 某模型先发生数值失败，后续原页仍有缺失或损坏
- **THEN** 继续核验全部原输入，损坏使整个单位失败；完整输入中的模型数值失败独立保存，不能替换为无数据或提前返回成功。

#### Scenario: Cancelled or over-budget statistics preparation
- **WHEN** 原训练上下文、矩阵、当前页及临时副本超出共同容量或收到取消
- **THEN** 不返回部分单位或写进度，不扩大原128MiB、256行和单位时限，原工作计划及B0独立性保持。

### Requirement: Atomic complete statistics publication
系统MUST将实际完整训练上下文、六模型统计正文、原固定单位receipt和checkpoint原子持久化；写锁前完成计算与共同预算内编码，保留来源关系和不可变提交代次。

#### Scenario: Lost acknowledgement and concurrent duplicate
- **WHEN** 同一有效owner同时提交相同完整单位，或首次提交成功后响应丢失
- **THEN** 只保存一次训练/统计和receipt、只推进一次checkpoint；重试核对实际完整正文后返回原进度，不产生额外工作单位。

#### Scenario: Expired owner and recovered prefix
- **WHEN** 租约到期后新owner接管，或任务取消/过期，旧owner继续提交
- **THEN** 旧owner即使正文相同也被拒绝；新owner从首个未提交单位接续，原训练/已提交统计及其代次保持不变。

#### Scenario: Missing body or failed receipt
- **WHEN** 训练、任一模型、原页绑定或统计批缺失，receipt插入失败，或仅推进checkpoint/宣称成功
- **THEN** 数据库拒绝部分事务，正文、receipt和进度同时保持原值；缺统计批不能进入模型或封存，未实现的后续单位不能以空凭据越过。

#### Scenario: Numerical failure and empty registration
- **WHEN** 某模型数值失败、无训练或Unsupported，或整个原实验为零样本
- **THEN** 非空单位仍保存全部六状态和完整原分母；零样本没有虚构统计单位，原七模型与汇总计划保留。

#### Scenario: Statistics-specific claim preserves fixed stage
- **WHEN** 内部统计端口按明确ID领取比较任务
- **THEN** 仅允许当前单位为统计的有效任务，复用原预算、租约和构建约束，零样本和后续模型单位不能误领；完整普通worker按原固定计划另行分发。

### Requirement: Physically verified statistics restoration
系统MUST从原冻结输入重建并逐完整正文核验实际已提交训练与统计，只有物理来源/attempt/receipt及已提交进度都一致才返回恢复对象。

#### Scenario: Complete body after recovery or cancellation
- **WHEN** 重启、换代或取消后恢复原统计，或新构建只读核验旧构建已提交记录
- **THEN** 原完整Train与每批六模型状态、原页/样本/根和首次提交代次保持，不改写数据；单批恢复不授予完整模型或新构建写入资格。

#### Scenario: Rehashed or same-root corruption
- **WHEN** 统计/Train正文被改写，无论摘要是否重算，或原登记/页、attempt/receipt缺失、错代或进度不完整
- **THEN** 恢复明确拒绝，不能只比较hash而接受不同矩阵、丢失模型、伪造已提交或跳过缺失单位。

#### Scenario: Shared restore allowance and unpublished empty input
- **WHEN** 调用方保留状态导致共同预算耗尽、收到取消，或尚无Train/统计发布（包括零样本）
- **THEN** 不返回部分恢复；保留原128MiB和时间预算，零样本维持未发布且不虚构统计单位或receipt。

### Requirement: Complete committed linear candidate preparation
系统MUST逐原模型核验完整已提交统计后聚合并拟合固定三惩罚候选；候选准备不选择Tune、不发布模型或缩减分母。

#### Scenario: Complete original six-model candidates
- **WHEN** 对B1—B6原单位准备候选或新构建只读核验旧取消任务
- **THEN** 保持原Train、实际每批完整正文和原发布代次，全部原批结束才返回聚合与三个未选择候选；原Unsupported、无训练、组数不足及单类继续区分。

#### Scenario: Numerical failure before later damaged batch
- **WHEN** 缩放、单批统计或聚合发生数值失败，随后还有正常、失败或损坏/缺失批
- **THEN** 分阶段记录首个数值失败与全部原批状态并继续核验完整分母；后续来源损坏或缺失仍导致整个准备失败，不把部分核验冒充合法失败模型。

#### Scenario: Complete zero and shared candidate budget
- **WHEN** 完整原实验零样本、调用方保留空间耗尽或途中取消
- **THEN** 零样本准备原空Train/空候选但不虚构统计receipt；容量或取消不返回部分结果，原128MiB及单位期限保持，所有原事实/进度不变。


### Requirement: Bounded rowwise tuning batch verification
系统MUST支持每次至多128行的Tune输入核验，只在完整原256行统计批通过后接纳该批；保留原完整批接口和精确选择结果。

#### Scenario: Streamed input is identical to original complete batches
- **WHEN** 原完整输入按不同有界页边界读取，包括非Tune、未知、排除或数值失败行
- **THEN** 原逐行输入链、完整分母、精确累计损失、全部候选错误和最终选择与完整批算法一致；不改训练系数、不用矩阵二次型替代逐行损失。

#### Scenario: Rejected page or abandoned partial batch
- **WHEN** 页为空/过大/错序、原身份/依赖损坏、整批正文根不符、缺尾页或中途丢弃临时批
- **THEN** 不推进主构建器批前缀，拒绝页不改变临时前缀；缺批不能完成选择，完整重试仍得到原结果。

#### Scenario: Shared retained state accounting
- **WHEN** 应用方读取下一页或结束原批
- **THEN** 可计量主状态及临时输入链/损失/组数的全部持有材料，与原模型/统计/当前页共用注册预算，不为流式接口引入额外独立额度。


### Requirement: Actual complete tuning preparation
系统MUST将完整候选准备绑定到原物理训练/统计发布及全部冻结页，逐行完成Tune选择；只读准备不授予发布资格。

#### Scenario: Actual original publication and single-page tuning
- **WHEN** 准备B1—B6原模型的Tune，包括旧构建或已取消任务
- **THEN** 核验与候选准备相同的原Train/统计完整正文及实际发布坐标，逐128行页核对全部原批，完整选择与原逐行算法一致；原候选和全部事实不变。

#### Scenario: Changed publication or missing input after candidate preparation
- **WHEN** 候选准备后原发布坐标改变，正文损坏或原页/批缺失，即使候选已有数值失败
- **THEN** 拒绝整个Tune准备，不接受只保持hash的替换或返回部分结果；合法原数值失败与零样本仍独立保留。

#### Scenario: Shared workspace and cancelled preparation
- **WHEN** 调用方保留空间与候选、登记、Train、当前统计/页及Tune临时材料共同超限或途中取消
- **THEN** 保持原128MiB及单位期限，读取前预留仍持有空间，不返回部分选择或写入进度；完整零输入没有伪造Train/统计receipt。


### Requirement: Immutable complete model storage
系统MUST冻结原七模型的完整正文并以真实来源外键、不可变发布及连续进度约束保存；模型准备不等于应用提交完成。

#### Scenario: Complete B0 and linear model bodies
- **WHEN** 从同一原登记/Train和已验收B0或候选/Tune准备冻结模型
- **THEN** 保留原完整单位/分母、全部候选/失败和原页/统计发布身份；错模型/错登记/错Train/取消/共同预算不足拒绝，不授予反序列化执行资格。

#### Scenario: Atomic model prefix and empty first training
- **WHEN** 在专用数据库事务保存模型正文、receipt及checkpoint，包括零样本首B0和空Train
- **THEN** 只有同序号、实际当前owner和完整原来源的连续七模型可推进；缺正文/receipt/Train或跳单位、直接成功均拒绝，首发布与正文不可修改或删除。

#### Scenario: Legacy statistics and zero training restoration
- **WHEN** 旧比较统计前缀升级至模型存储schema，或读取已发布空Train
- **THEN** 旧登记/页/Train/统计/receipt保持，非空Train仍绑定统计0，零样本Train绑定实际首B0单位0；尚未发布的空Train仍是未发布，不虚构凭据。

### Requirement: Fenced atomic model publication
系统MUST通过受限模型领取与短事务端口提交完整模型，复用原M1所有权和预算，保持同单位重试与故障恢复一致。

#### Scenario: Concurrent complete model and lost response retry
- **WHEN** 当前有效owner并发或在响应丢失后重复提交同一原模型单位
- **THEN** 完整模型、receipt和checkpoint只提交一次，原Train/首发布保持；零输入首B0同时提交空Train，任何收据失败不留下部分正文或进度。

#### Scenario: Stale publication, stale owner or exceeded workspace
- **WHEN** 原登记/Train/模型正文或来源发布坐标改变，调用方额外状态与编码共用空间超限，或owner失效、取消、期限到达
- **THEN** 拒绝整个提交且不推进，即使重复正文也不能绕过来源和当前所有权；原普通任务及统计领取范围保持，模型入口不消耗预测/汇总单位。

### Requirement: Physically verified original model publication
系统MUST以同一原登记、完整训练与不可外部构造的模型准备核验实际已提交模型，不以JSON或摘要替代完整正文与物理来源。

#### Scenario: Complete model origin after cancellation or takeover
- **WHEN** 在单连接只读快照核验已提交B0或线性模型，包括旧构建及已取消任务
- **THEN** 返回原真实代次/owner/提交及receipt时钟，完整正文、原Train和来源发布坐标保持，不更新进度或重新发布。

#### Scenario: Missing body, changed source or invalid publication clock
- **WHEN** 模型/Train/receipt/attempt缺失或损坏，完整正文或原发布坐标不符，提交不在原attempt有效区间或晚于读取时钟
- **THEN** 拒绝核验；完整零样本仍要求真实首B0/Train，未提交准备不能生成凭据，共同空间不足或超时不返回部分发布证明。


### Requirement: Complete bounded committed model restoration
系统MUST恢复实际已提交的完整七模型供预测复用，共用Train、统计与Tune的原始读取，保持原数值和来源资格，不从外部JSON或部分模型构造可执行输入。

#### Scenario: Shared original inputs preserve every model
- **WHEN** 恢复完整七模型，包括旧构建、取消任务、完整零输入、Unsupported或数值失败
- **THEN** 保留原B0双控制、六模型固定候选及选择、全部原统计/页分母、失败阶段和实际首次发布；同批统计一次核验并分别驱动六模型，同页Tune依原顺序分别计算，仅持当前批/页。

#### Scenario: Missing model, damaged source or exhausted recovery
- **WHEN** 任何模型未发布或来源正文/发布坐标变化，收到取消、到达原总时限或共享128MiB空间不足
- **THEN** 拒绝整个恢复且不产生部分执行资格，不跳过失败模型、不扩大上限、不改写原模型或任务进度。


### Requirement: Complete bounded prediction preparation
系统MUST在实际完整七模型恢复后逐原128行页准备预测，复用固定模型、原阈值及原样本分母，并绑定全部原发布来源。

#### Scenario: Whole preparation numerical failure
- **WHEN** 原模型在缩放、统计批或聚合阶段数值失败，或原行特征缺失、标签未知、隔离排除
- **THEN** 仍保留七模型与B0双控制；失败模型保存原阶段/批号/错误和模型来源根，触发为unknown且没有默认分数，原标签、事件资格与输入排除独立保留。

#### Scenario: Single original page and complete model reuse
- **WHEN** 准备一个固定预测单位，或重复、恢复后读取已取消任务的原输入
- **THEN** 只读取当前实际冻结页及原研究发布，复用同一完整恢复对象，不逐页重新拟合或扫描全部来源；原序、页根、七模型发布和逐行结果保持，准备本身不发布预测或推进任务。

#### Scenario: Prediction rejection and zero input
- **WHEN** 原页损坏、上下文混用、单位不匹配、取消、超时或共同空间不足，或原实验零样本没有预测单位
- **THEN** 拒绝且不返回部分批；完整模型/当前页/结果/编码和调用方空间共享原预算，零样本不生成虚假预测页或收据。


### Requirement: Atomic complete prediction publication
系统MUST将一个完整原预测页、七模型物理引用、同单位receipt及checkpoint原子提交，保持全部原样本和失败状态。

#### Scenario: Duplicate and competing prediction writers
- **WHEN** 当前owner并发重复提交同一完整预测批，或提交成功后未收到响应而重试
- **THEN** 只保留一份正文、七模型引用和收据，返回原有效进度；重复仍核验当前所有权和完整原正文，不产生重复副作用。

#### Scenario: Missing reference or publication failure
- **WHEN** 批正文、任一模型引用、收据或进度写入缺失或失败，或原输入/模型正文及实际发布变化
- **THEN** 整体拒绝并回滚，不保留部分预测、不推进checkpoint；原统计/模型前缀及旧产物不变。

#### Scenario: Lost ownership and next fixed unit
- **WHEN** owner过期、取消、已结束或被新代次接管，或试图越过原预测页/直接成功
- **THEN** 旧owner与非法前缀均拒绝；新owner只接续第一未提交固定页，完整七模型引用和原分母不删减，零样本不制造预测页。


### Requirement: Physical prediction publication verification
系统MUST在汇总使用预测前核验其完整原正文、原页、完整七模型及实际提交身份，不从JSON或根摘要取得发布资格。

#### Scenario: Original committed page across recovery and cancellation
- **WHEN** 实际原预测页已提交，随后任务换代、取消或由新构建只读核验
- **THEN** 返回原提交代次、owner与时钟，逐完整正文核对原页、Train、七模型及七条物理引用；重复读取不改变任何原事实。

#### Scenario: Missing or corrupted publication
- **WHEN** 缺预测、模型引用、原页、收据或attempt，或同根正文/规范字节/实际时钟与准备不符
- **THEN** 拒绝整个读取，不将来源摘要或未发布准备当成真实预测，未来发布及非法完整前缀同样拒绝。

#### Scenario: Bounded read-only evidence
- **WHEN** 在只有一个连接的只读池读取已发布页，或调用方空间耗尽
- **THEN** 同一读取事务核验完整来源及提交记录，共享原128MiB和SQL/单位时限；无嵌套连接、无写入、无部分结果，容量不足明确拒绝。


### Requirement: Complete persisted prediction summary preparation
系统MUST在同一原登记及完整七模型上核验全部实际预测发布，再按原规则生成完整检测统计和分段相对延迟。

#### Scenario: Full fixed population across three bounded scans
- **WHEN** 原预测页全部发布且不同页来自实际不同代次
- **THEN** 首遍冻结样本/原发布清单，再分别按同一有序清单计算检测和延迟，保持原来源日、四段及范围外、八组件与全部未知/失败分母，原领域结果逐字节一致。

#### Scenario: Missing or changed page during summary
- **WHEN** 缺原页或提交记录、混入其他原页/上下文，或重复扫描时原发布身份/正文变化、未来来源及取消/预算不足
- **THEN** 拒绝整个准备，不返回部分汇总或推进进度，不依赖成功行数缩减完整分母。

#### Scenario: Zero population with actual models
- **WHEN** 原实验没有任何样本
- **THEN** 仍核验实际Train和完整七模型，保留所有来源日、四段零计数及八组件；延迟为空并保留缺事件起点原因，无虚假预测页，缺模型不能得到汇总。

### Requirement: Atomic complete comparison summary storage
系统MUST将完整原汇总、实际来源引用、最终收据、进度和成功终态作为一个不可变事实提交，并保留完整零输入成功。

#### Scenario: Complete result and terminal state share one transaction
- **WHEN** 原统计、七模型与全部预测页已实际发布，当前有效owner提交最后Summary单位
- **THEN** 结果通过物理引用绑定完整原来源，并与最终receipt、checkpoint和成功attempt同事务生效；单独结果、单独终态、缺引用或未结束attempt均不能提交。

#### Scenario: Changed publication or incomplete population
- **WHEN** 汇总引用缺失/混入其他模型或预测页、发布代次或时钟不符、原日/四段/八组件分母被截断，或原完整执行前缀缺失
- **THEN** 拒绝整个写入，已有事实与进度保持；来源实际正文核验仍由运行时私有准备和提交端口完成，数据库不替代原学习及检测算法。

#### Scenario: Zero input and immutable success
- **WHEN** 原零样本计划具备真实Train及七模型且不存在预测页
- **THEN** 允许保存完整零分母结果和成功终态，不制造预测引用；已成功结果及引用不能更新/删除，旧前缀经追加迁移保持，尚未完成的前缀不能冒充成功。

### Requirement: Fenced final summary submission and successful retry
系统MUST从原最后单位领取最终汇总执行权，并只接受同一原登记及私有完整准备提交成功；成功后的重复请求不能再次产生业务效果。

#### Scenario: Complete private proof and current sources
- **WHEN** 当前有效owner提交完整汇总
- **THEN** 明确计入仍持有的运行时模型证明，复核完整Train、七模型及每个实际输入/预测发布，核对全部原发布清单后一次提交结果、引用、收据、进度及成功attempt；不重复拟合或反序列化外部JSON获得资格。

#### Scenario: Lost acknowledgement or concurrent duplicate
- **WHEN** 最终事务已提交，但同一原owner/代次未收到响应并再次提交相同完整准备
- **THEN** 重新核验全部来源及完整原结果、引用、时钟后返回同一成功任务，不新增attempt、结果或收据；错误owner、代次、准备或变化来源仍拒绝。

#### Scenario: Cancellation takeover or rollback
- **WHEN** 领取前尚未具备完整预测前缀，或执行中取消、租约过期/被接管、构建不符或任一最终写入失败
- **THEN** 不允许错误单位领取或最终推进，失败事务完整回滚，旧输入/产物及已提交前缀保持，重启按原计划与预算恢复。

#### Scenario: Changed statistical body with unchanged root
- **WHEN** 最终准备完成后，实际统计批正文被破坏而原hash及发布坐标保持不变，包括成功后的丢响应重试
- **THEN** 提交按原输入逐批重建并核对实际完整统计正文，拒绝整个提交且保留原全部事实；不由hash相同授予完成资格。

### Requirement: Complete durable comparison worker
系统MUST复用普通M1 worker按不可变比较计划执行全部单位，保留原所有权、预算、停止及错误语义。

#### Scenario: Complete original plan and zero population
- **WHEN** 普通worker领取当前构建的比较任务，包括完整零输入或样本/能力不足
- **THEN** 每个原统计、七模型、预测页和汇总均经实际准备与对应原子提交完成，不省略失败或未知；零输入保留七模型和汇总，结果及成功任务均持久化。

#### Scenario: Heartbeat and graceful shutdown
- **WHEN** 登记或准备读取阻塞、数值准备耗时或收到优雅停止
- **THEN** 原心跳持续有效；停止时释放未提交准备及attempt，或完成已进入的有界原子提交；不发布部分结果、不重置deadline/attempt预算、不留下可继续写入的分离任务。

#### Scenario: Crash takeover and replayed prefix
- **WHEN** worker在部分提交后被强制中断或原租约过期，新worker接管
- **THEN** 从首个未提交原单位恢复，已提交原正文/receipt/代次保持，旧worker不得发布；重复执行成功任务不创建新attempt或重复结果。

#### Scenario: Timeout cancellation and source integrity
- **WHEN** 发生单位超时、无进度/总期限到达、取消、数值失败或原正文损坏
- **THEN** 完整步骤受原单位总时限，原错误/重试规则保持；数值失败及样本不足是不同业务状态，来源损坏不能降级为样本不足或成功。
