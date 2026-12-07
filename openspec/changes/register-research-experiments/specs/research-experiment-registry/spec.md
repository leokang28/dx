## ADDED Requirements

### Requirement: Register complete bounded experimental populations
系统 SHALL 在执行前冻结实验轨道、来源、条件人群、目标、窗口、规则和种子。共同样本 MUST 来自声明范围内完整新闻与行情候选并集，保留原始观察身份、未知、无映射、无响应及失败样本，不按B6状态或未来结果筛选。

#### Scenario: Unknown and failed candidates remain registered
- **WHEN** 某候选无股票映射或未来结果不足
- **THEN** 样本仍进入完整清单，标签保持无值并记录排除原因，不能当作负样本或删除

#### Scenario: Candidate capacity is exceeded
- **WHEN** 完整候选数量超过注册容量
- **THEN** 系统明确拒绝该范围，不抽取前N个或成功候选

#### Scenario: Source includes business-only observations
- **WHEN** M3当日快照包含BusinessTarget而声明人群为新闻与行情候选并集
- **THEN** 业务观察完整入册并计入原始覆盖及容量，明确标记范围外且不进入人群分母；注册总数、人群数、范围外数分别报告，不伪造新闻或行情路径

#### Scenario: Raw coverage differs despite equal counts
- **WHEN** 登记快照与独立冻结原始索引条数相同但观察身份、origin、theme或投影hash不一致
- **THEN** 系统拒绝登记，不以相同数量代替完整来源覆盖证明

### Requirement: Separate common and detector populations
系统 MUST 将固定共同样本比较与各检测器自身触发评价分开；检测器标记 SHALL 基于触发时证据，完整母集不随选择变化。仅B6条件人群不得宣称全体共同样本结果。

#### Scenario: Fitted detector is not registered yet
- **WHEN** 实验准备只有冻结新闻/行情发现路径，B0—B6拟合检测器尚未执行
- **THEN** 保留来源路径及规则，不把状态supported或后来收益转换为检测器选择；后续compare变更独立冻结和计算拟合检测器

#### Scenario: B6 selects only a subset
- **WHEN** B6只对母集部分候选触发
- **THEN** 共同轨道保留母集全部样本，检测器轨道独立记录选择数量和未选择样本

#### Scenario: Detector triggers outside the candidate union
- **WHEN** 有证券仅满足个股动量而没有新闻或群体候选，实验未提供并集外完整分母
- **THEN** 检测器报告只声明并集内条件覆盖，拒绝全证券覆盖率或漏报率主张

### Requirement: Derive baseline capabilities from evidence
系统 SHALL 保存B0—B6的supported/degraded/unsupported、实际特征名称和缺失证据。历史行业/风格缺失的B2 MUST 降级命名，缺历史概念成分的B3 MUST unsupported；请求不得自行提升来源能力。

#### Scenario: Only market proxy is available
- **WHEN** 来源只有市场代理且没有历史行业、风格和概念成分
- **THEN** B2记录实际market_proxy降级基准，B3记录unsupported，实验保留limited_scope且不宣称完整增量验证

#### Scenario: Extra features cannot restore a degraded base
- **WHEN** B2缺历史行业或风格而新闻、群体和状态证据齐全
- **THEN** B4/B5/B6仍继承B2限制并标degraded，记录实际特征组合，不以附加证据将完整基准提升为supported

#### Scenario: Feature families belong to different original days
- **WHEN** 新闻、群体、关联、成员或状态证据属于另一原始日，或群体/关联引用的原读取结果hash不同
- **THEN** 组合读取拒绝混用，即使各DTO自身hash自洽也不能形成矩阵；固定前缀的全部日仍必须逐日完整核验

#### Scenario: Complete matrix retains unknown denominators
- **WHEN** 群体发现可用但原统计控制不足，业务未接入，或成员和状态没有合格来源
- **THEN** 十一族矩阵完整保留各项Missing和限制，统计通过数、业务关联数及完整成员确认数保持未知；不以附加状态或非空来源hash补齐这些缺口

#### Scenario: Price points do not prove a complete lookback series
- **WHEN** 已核验M1特征只有选中日和前一交易日价格、当日成交额及部分历史统计
- **THEN** 能力证据保存完整证券清单与实际输入引用；后续基准按实际选中历史序列检查回看窗口，缺口保留insufficient_data，不以来源hash或单日收益充当完整动量/波动序列

#### Scenario: Receipt metadata or market output changes
- **WHEN** 采集时间、分页hash、使用的输入主键、证券特征正文或原构建身份与封存来源不符
- **THEN** 行情能力读取明确失败；合法exploratory读取保留真实received_at和未核验公开时刻，不能回填到行情日或提升缺失的行业/风格/概念能力

#### Scenario: News projections are changed coherently
- **WHEN** 稿件标识和对应输入主键同时改变且两者仍一致，或候选正文被局部重算hash
- **THEN** 读取仍须核验实际输入页及M1总清单、M2观察的封存根，不因局部一致而接受改变的来源

#### Scenario: Empty news differs from failed news parsing
- **WHEN** 已声明新闻窗口扫描成功但没有稿件，或者扫描有稿件却全部被拒绝
- **THEN** 前者保留明确零观测，后者保持Missing及拒绝数量；部分拒绝、未分类、仅标题和无映射不得静默删去或填零

#### Scenario: News membership crosses pages
- **WHEN** 一个新闻候选的稿件集合跨128行读取页及1024条输入引用页
- **THEN** 系统完整校验成员、输入页及聚合hash，数量和身份与封存清单一致，不截断或改用不断增长的全局事件成员

#### Scenario: Group discovery and statistical control have different availability
- **WHEN** 群体计算完整且没有候选、群体计算完整但统计控制不足，或者群体计算不可用
- **THEN** 系统分别保留明确零群体、发现数已知但统计通过数未知、两者均未知；不将未检验或计算失败解释为无异常群体

#### Scenario: Group body or physical members differ from the sealed source
- **WHEN** 群体正文、物理成员、行统计状态或M2投影不一致，或只有群体行hash被局部重算
- **THEN** 系统拒绝该来源；所有群体与跨页成员必须与M1封存根及M2观察同时一致，通过注册统计检验也不成为独立成员验证

#### Scenario: A coherent association manifest contradicts its original evidence
- **WHEN** 新闻支持方向或交易关联被改动，且关联ID、行hash和整个M2清单均被一致重算
- **THEN** 读取仍以原新闻实体/事实和群体成员重新投影核验，拒绝不一致关联；三类关联不能互相提升或替代

#### Scenario: Business source is absent or its frozen membership changed
- **WHEN** 原M2没有业务数据集，或已选择数据集的成员/实际修订正文与封存根不一致
- **THEN** 前者保持业务Unavailable和未知关联数，后者明确失败；不能读取当前业务资料补齐历史，也不能把只有新闻或交易关联当成业务证据齐全

#### Scenario: Association rows disagree with historical visibility or stored query columns
- **WHEN** 关联不属于原观察/来源、在原截止不可见，或者物理查询列与关联正文的时间、类型、支持方向或实体/事实索引不一致
- **THEN** 拒绝来源，保留原始公开与实际接收时点；后来的查询时钟不能改变固定日关联集合

#### Scenario: A prior reference descends only from bootstrap confirmations
- **WHEN** 当前成员run把先验成员放入参考池，但其实际确认链只有早期bootstrap响应，缺少独立事实或合格独立响应来源
- **THEN** M4保留原role、参考池及统计结果，并明确独立验证能力不足；不得因为当前标记PriorValidated而提升资格，也不得删除不合格参考后冒充原检验

#### Scenario: Independent facts and complete failed responses have different proof
- **WHEN** 强事实确认已核验但响应窗口未成熟，或完整独立参考检验已执行却无人通过
- **THEN** 前者保留事实确认和未知响应，后者可明确记录零通过；缺先验、bootstrap、部分控制或窗口缺失保持未知，日级报告保留全部分母和未知数量

#### Scenario: An inherited confirmation crosses several member runs
- **WHEN** 同一确认经实际前驱链多次继承
- **THEN** 逐次精确核对确认正文和原来源，保留最初run/hash及当时资格；后继标签或当前新增确认不能改变冻结时参考池的资格

#### Scenario: A member references a report outside the selected history days
- **WHEN** 成员实际冻结日报或前驱日报未被M3日选择，或者没有该日报对应的M2题材run
- **THEN** 系统按原显式UUID与hash核验该日报和完整行情根，不替换成当前日报或制造额外M3日；缺失证券保持明确缺失，池外行情行损坏也不能绕过完整根核验

#### Scenario: Member facts belong to an earlier evidence run
- **WHEN** 当前及实际前驱成员引用较早M2来源，或多个题材共同引用同一来源
- **THEN** 按原UUID与冻结根核验完整新闻和业务来源，在同一只读事务及累计预算内合并需求并保留实际正文；不替换当前日报、不制造M3来源，不因较晚业务修订而改变原结果

#### Scenario: Selected fact bodies change despite locally coherent hashes
- **WHEN** 原新闻候选或业务修订缺失，或正文及局部hash被同时改动
- **THEN** 事实读取通过原M1/M0完整根和M2投影拒绝矛盾来源；未映射新闻仍保留，交易关联不替代新闻或业务强事实

#### Scenario: Frozen member inventory includes only explicitly selected runs
- **WHEN** M3固定日未选择成员run，或选择了包含候选/未知/先验成员的run
- **THEN** 前者保留空选择且不宣称验证后零成员；后者读取全部冻结池和成员正文，不按role或passed过滤，也不以完整清单代替独立验证能力

#### Scenario: Archived member rules retain the original computational identity
- **WHEN** 复核成员的原构建或数值环境不同于当前进程
- **THEN** 复用原规则核对发现/先验池、参考排名、固定窗口、事实资格和确认指纹；原相关系数及置换结果保留并核对输入绑定、完整控制和精确尾部秩，不在当前环境重跑旧统计或改写确认身份；新任务执行仍拒绝数值环境不匹配

#### Scenario: Locally rehashed membership contradicts original derivation
- **WHEN** 冻结池、成交额排名、窗口、实际新闻事实或确认被改动，并重新计算成员清单hash
- **THEN** 系统仍依据实际来源派生规则而拒绝；缺失窗口、取消/部分控制和bootstrap标签不能因此成为完整独立验证

#### Scenario: Member source or predecessor differs from the frozen output
- **WHEN** 成员正文/物理池/观察或关联引用与完整MemberOutputManifest不符，或实际前驱缺失、hash变化、origin/mode不符或并非早于冻结时点
- **THEN** 系统拒绝来源；前驱按原UUID完整核验，不能用最新或内容相似的其他run替换

#### Scenario: State windows retain their complete sealed denominator
- **WHEN** 固定日引用状态窗口，含空池、未知指标或暂定状态
- **THEN** 完整读取原请求、冻结输入、全部物理快照与实际跨窗口前驱，核对原规则/构建/时点和较早日已封存的窗口选择；保留原分母，不筛选supported或隐式选择最新run

#### Scenario: State source inventory does not grant independent capability
- **WHEN** 完整状态清单存在但输入投影和独立成员来源尚未核验
- **THEN** 清单不给出状态能力或预测有效性；原independent_evidence和supported不能替代独立确认链，动态发现不得改变冻结价格池

#### Scenario: State window starts without a current episode observation
- **WHEN** 状态窗口首日没有该片段的实际快照，而最近观察位于选中历史范围之前
- **THEN** 仅沿首日明确前驱分支核验最近观察的实际run和完整片段根；缺失或损坏拒绝，不能从其他分支或全库最新记录替代

#### Scenario: Partial episode coverage leaves absence unknown
- **WHEN** 当日无该片段观察且对应新闻、市场或业务覆盖不足
- **THEN** 状态候选保持未知并保留空发现名单；完整覆盖时才可明确无候选，当日发现名单也不得补入原冻结价格池

#### Scenario: Independent member confirmation expires before state freeze
- **WHEN** 原成员run在评估时具有独立Core确认，但该确认到状态冻结时已失效，只剩有效的bootstrap响应
- **THEN** 原冻结池和分母完整保留，M4独立资格保持未证明；不能直接沿用较早成员run的独立标记，也不能以当日新增确认回填冻结前资格

#### Scenario: Coherent state hashes contradict the original registered calculation
- **WHEN** 原状态记录的精确指标、分母、转换或持续天数被修改，快照和结果hash也被一致重算
- **THEN** 系统仍以原注册规则、原输入和实际跨窗口前驱完整复算并拒绝不一致；未知或空池不能被改写为零值，取消复核不得返回部分成功

#### Scenario: State receipts include sources outside selected history days
- **WHEN** 状态用到所选历史范围外的原片段或成员事实来源
- **THEN** 完整来源接收边界保留这些实际采集时刻，不能只使用当前行情或成员接收时间，更不能回填到状态日期

#### Scenario: Partial continuous evidence does not qualify an insufficient state label
- **WHEN** 原冻结池有独立确认及可核验连续指标，但成员量不足原规则最低要求
- **THEN** 保留该部分连续指标来源和完整原分母，状态标签仍不合格；不得因原指标有值就升级不足状态

#### Scenario: A confirmation expires while the original state window grows
- **WHEN** 成员在窗口冻结时独立有效，但其唯一独立确认在窗口中途过期
- **THEN** 原窗口和池不改写，完整窗口的独立固定池资格失效，不能仅以冻结时通过证明后续状态来源合格

#### Scenario: Qualified original state coexists with an unknown dynamic count
- **WHEN** 原冻结池和当日成员独立确认充分且原规则支持状态，但新闻发现覆盖不完整
- **THEN** 可以保留已核验状态标签，新增确认数仍按原指标保持未知；任何标签来源资格均不表示预测有效

#### Scenario: Temporary daily verification material exceeds cumulative retained size but fits live memory
- **WHEN** 多日完整来源复核累计处理的临时材料超过128MiB，但完整索引加单日实际存活材料始终未超限
- **THEN** 允许在释放上一日临时材料后复用剩余空间，完整索引仍持续累计且来源传输仍共用2GiB总预算；不得因按日重置索引预算而接收超限完整结果

### Requirement: Freeze four chronological partitions
系统 SHALL 独立冻结训练、调参、校准和最终测试的左闭右开触发区间及各自标签读取截止。区间 MUST 按时间递进且不重叠，前段读取截止不得越过下一段起点，最终测试不得作为校准数据。

#### Scenario: Trigger lies exactly on a boundary
- **WHEN** 触发时点等于调参区间起点和训练区间终点
- **THEN** 样本仅属于调参段；训练读取不得借用该样本或后来标签

#### Scenario: Calibration overlaps final test
- **WHEN** 请求将校准范围与最终测试重叠
- **THEN** 系统在创建可执行实验前拒绝配置

### Requirement: Select only visible mature frozen label versions
系统 MUST 从明确冻结的版本集合按稳定规则选取同一触发与原计划的可见版本；标签值、实际窗口结束、证据可用和累计更正知识下限 SHALL 均遵守该段读取截止。未知不作为负样本，晚查询不改变已封存选择。

#### Scenario: Completion arrives after training cutoff
- **WHEN** 初版pending而completion在训练截止后才可见
- **THEN** 训练样本保留未成熟原因，无标签值，之后补齐不得改写该实验

#### Scenario: Correction inherited a later knowledge floor
- **WHEN** completion继承更正的knowledge_floor且该下限晚于历史读取时点
- **THEN** 该版本不得进入过去训练，即使其行情日期和原窗口结束更早

#### Scenario: Availability equals cutoff
- **WHEN** 所有必需证据、版本可见和窗口结束恰好不晚于冻结截止
- **THEN** 系统按精确时点允许时间资格，研究资格仍独立判定

#### Scenario: Explicit successor requires its actual predecessor closure
- **WHEN** 请求显式追加一个已封存结果版本，中间前驱不在历史日引用中
- **THEN** 系统读取并核验该前驱的实际请求、冻结输入和结果正文；缺失、hash、计划或累计知识边界不一致均拒绝，不只信任后继自报的前驱hash

#### Scenario: Additional version belongs to an unselected trigger
- **WHEN** 追加ID的原计划不属于任何已选择历史触发
- **THEN** 系统明确拒绝；不得扩展候选分母或让无关计划参与标签选择

#### Scenario: Frozen prefix is read after a later publication
- **WHEN** 后来发布completion或correction，但请求仍使用原前缀及原追加ID集合
- **THEN** 结果来源索引与标签不变；空成员池的不适用与非空池的未成熟分别保留，均不生成负标签

### Requirement: Purge actual information intervals and register embargo
系统 SHALL 使用真实标签终点执行窗口隔离，保存purging和embargo原因；embargo MUST 使用显式交易日数及冻结日历。名义窗口长度不得替代延迟锚点后的实际终点。

#### Scenario: Delayed anchor crosses the next partition
- **WHEN** 训练样本名义H1看似在训练段内但实际标签终点触及下一段起点
- **THEN** 样本留在账本且从训练中排除，记录实际终点越界原因

#### Scenario: Embargo has no verified calendar
- **WHEN** 配置要求交易日隔离但来源日历不能枚举边界附近交易日
- **THEN** 系统明确缺能力，不按自然日或空隔离代替

### Requirement: Retain lineage security and time dependence
系统 SHALL 保存同片段、合并拆分、证券重叠和时间块依赖证据，用于隔离及后续统计。依赖分组 MUST 不回流历史特征，关联样本不得作为独立成功案例计数。

#### Scenario: Split descendants share an episode family
- **WHEN** 原片段拆分后的两个子片段在不同日期触发
- **THEN** 样本保留共同谱系组及实际信息区间；跨段重叠排除留痕，不人为增加独立组数

#### Scenario: Equal canonical ancestor appears in multiple sealed runs
- **WHEN** 两个分支显式引用内容相同、规范化snapshot_id相同但run_id不同的父快照
- **THEN** 系统保留两个实际物理来源，只登记一个规范化祖先节点，不增加独立样本或谱系组；不得隐式改用另一个等价行

#### Scenario: Physical ancestor or edge disappears
- **WHEN** 冻结父边指定的物理快照缺失、父边证据变化或上下文不符，即使其他run仍保存相同snapshot_id
- **THEN** 系统拒绝该来源，不通过latest、忽略缺父或重新选择等价副本修复既有来源身份

### Requirement: Commit immutable recoverable experiment batches
系统 SHALL 有界冻结来源并逐批原子提交样本、资格、排除和checkpoint。相同意图重试 MUST 返回原输入；旧owner、冲突输入、缺批和不完整数量不得封存。取消和失败不得删除旧来源与已提交记录。

#### Scenario: Candidate source body differs from sealed inventory
- **WHEN** 固定前缀的原始观察、片段快照或整日计划缺失、正文变化，或只修复了局部行哈希
- **THEN** 系统拒绝登记；逐条正文哈希、完整原始覆盖和封存总清单必须同时一致，不只比较数量

#### Scenario: Source body exceeds the registered transfer budget
- **WHEN** 单份正文或累计来源传输超过注册预算
- **THEN** 系统在传输正文前检查并拒绝超限，不采样截断；全实验装配不得按日重置累计预算

#### Scenario: Crash after committed batch
- **WHEN** 一批已提交而进程在下批开始前退出
- **THEN** 新owner从未提交位置继续，不重复或覆盖原样本；旧owner提交被拒绝

#### Scenario: No samples are trainable
- **WHEN** 完整样本入册成功但成熟或隔离条件导致训练样本为零
- **THEN** 系统封存insufficient_data实验及完整排除账本，不伪造成功模型，也不把它当作来源读取失败

### Requirement: Read and export complete qualified experimental records
系统 SHALL 提供CLI/HTTP及完整报告，读取绑定实验、时点、内容hash、规则、目标和分页位置，验证完整数量与资格字段。事后历史模拟 MUST 保留真实登记时间，不冒充前瞻预注册。

#### Scenario: Export mixes pages or omits exclusions
- **WHEN** 导出遇到其他实验页、数量缺失或缺少排除/资格字段
- **THEN** 系统拒绝发布新报告并保留旧完整报告

#### Scenario: Historical exploratory experiment finishes
- **WHEN** 三日真实来源装配成功但四阶段样本和严格研究能力不足
- **THEN** 报告分别显示工程完成、有限能力和不足样本；不能宣称预测增益或完整M4研究有效性


### Requirement: Bind complete source indexes before batching
系统 SHALL 在同一只读快照和累计预算内绑定固定历史全部日、原始候选、实际物理谱系、原结果版本/标签和十一族能力；完整索引与后续样本隔离/批次分项验收。

#### Scenario: Several selected days share ancestors
- **WHEN** 多个触发日引用同一规范祖先快照或其物理别名
- **THEN** 正文只保留一次，全部实际物理位置与父边仍在清单；相同身份内容冲突、缺祖先或额外来源均拒绝，全局容量不能按日重置

#### Scenario: Full source index mixes individually valid days
- **WHEN** 候选、标签坐标、原日报或能力证据分别有合法自身hash但不属于同一冻结日或原计划
- **THEN** 组合读取拒绝，不能靠重算组合hash接受混合结果；所有原始观察、范围外及未知候选仍保留

#### Scenario: Training lookback extends beyond the required research calendar
- **WHEN** 完整来源日历包含额外回看日期或选中标签需要更晚的实际终点
- **THEN** 保留原日历证据，仅从实际来源裁取触发、实际标签终点及embargo所需连续日期；缺日、冲突或超过原400自然日上限明确拒绝，不能推算补齐


### Requirement: Seal only complete experimental bodies
系统 SHALL 将每批完整样本、批指纹、M1 receipt和checkpoint原子提交，最终汇总必须在核验所有实际批正文后与任务成功原子封存；持久行的查询字段 MUST 与正文及原冻结定位相同。

#### Scenario: Receipt fails after sample insertion
- **WHEN** 样本和批次已在事务内写入但receipt或checkpoint失败
- **THEN** 整批回滚，不留下部分样本或前移进度；有效owner重试可提交同一冻结批

#### Scenario: Stored sample body changes while recorded hashes stay equal
- **WHEN** 管理员损坏已存正文而保留原hash列和完整行数
- **THEN** 批读取及最终封存仍通过实际正文复算拒绝，不能仅比较hash列或总数

#### Scenario: Every declared candidate set is empty
- **WHEN** 真实封存来源完整但登记样本为零
- **THEN** 使用零样本批和一个最终汇总单元封存insufficient_data，保留四段零值及原来源，不制造占位样本

### Requirement: Execute research batches through durable ownership
系统 SHALL 通过现有M1 worker执行固定实验单元，全程保持心跳，复用登记的重试、单元、进展与总期限；同一attempt仅完整读取一次冻结准备，恢复时重新验证原输入并从持久checkpoint继续。当前构建不匹配、输入损坏或实际批不完整 MUST 拒绝完成。

#### Scenario: Research preparation waits while ownership remains live
- **WHEN** 冻结准备读取或计算尚未完成
- **THEN** 心跳仍继续；优雅退出释放attempt并保留进度，取消或期限到达不能再提交新单元

#### Scenario: Bounded unit expires without publication
- **WHEN** 当前单元超过注册期限且尚未成功提交
- **THEN** worker按原预算记录可重试超时，不重置输入、已提交批或总期限；后续接手从原持久进度继续

#### Scenario: Corrupt frozen input is encountered by worker
- **WHEN** 实际冻结输入或来源清单无法通过完整核验
- **THEN** worker记录确定性失败并保留原记录，不输出insufficient_data来掩盖来源错误

### Requirement: Freeze experimental query availability separately from training time
系统 SHALL 以实际registered_at、完整批receipt和结果封存时刻限定read_as_of可见性，在固定视图中保留原目标、四段label_read_as_of、规则/构建和全部期望/提交数量。视图 MUST 绑定完整前缀根，不包含会随执行变化的任务状态；查询更晚不得升级冻结标签。

#### Scenario: Query before actual historical experiment registration
- **WHEN** read_as_of早于实验真实登记时刻，即使其来源行情日期更早
- **THEN** 系统拒绝读取该后来建立的实验；不把事后历史模拟当作前瞻登记

#### Scenario: Completed execution is read through a previously frozen partial prefix
- **WHEN** 任务后来新增批次或汇总，而调用方继续携带旧固定上下文
- **THEN** 系统仍返回原批数及原汇总可见性，所有原配置、数量和前缀hash完全一致

#### Scenario: Empty sample set is completely sealed
- **WHEN** 实际来源验证后样本数为零且末汇总已提交
- **THEN** 查询返回零批、零样本和完整insufficient_data结果，区别于尚未提交任何批或未封存汇总

### Requirement: Verify complete sample and exclusion pages against one fixed view
系统 SHALL 按固定批边界返回实际样本正文与排除投影，保留原样本身份、全部标签/隔离/依赖原因及扫描数量。完整读取 MUST 校验固定上下文、批计划和每行hash，检查全局顺序、缺批/重复批、完整原分母与四段数量；失败页不得推进收集进度。

#### Scenario: Exclusion projection omits an excluded sample
- **WHEN** 投影少一条排除，或者只保留聚合数量而没有完整原原因
- **THEN** 与实际完整样本页对照时拒绝，不以投影自算hash证明完整性

#### Scenario: A filtered exclusion page contains no entries
- **WHEN** 当前批所有样本均具有分段资格，但固定视图仍有下一批
- **THEN** 排除页仍给出原扫描数量和下一批，不能因空投影提前结束完整遍历

#### Scenario: Missing or reordered sample page is collected
- **WHEN** 完整收集跳过一批、重复已接收批、混入其他固定上下文或正文只局部重算hash
- **THEN** 拒绝该页或最终完成检查，保持之前已验证进度不变

### Requirement: Expose durable research preparation through the CLI
系统 SHALL 提供离线规则/参数校验、实验登记/执行、状态/取消及固定视图/结果/样本/排除读取命令，复用有界JSON输入和已有worker。命令 MUST 区分登记与完成，未完成的--run返回非零退出码；重试保留原输入和已提交进度。

#### Scenario: CLI execution leaves a retryable partial task
- **WHEN** 当前执行单元超时而原预算仍可重试
- **THEN** 命令输出retry_wait及持久进度并返回非零退出码；后续同一请求从原checkpoint继续，不重置期限

#### Scenario: Research cancellation receives another task kind
- **WHEN** research-cancel指定历史回放或其他类型任务ID
- **THEN** 命令拒绝，其他任务及其产物保持不变


### Requirement: Serve bounded research tasks and fixed pages over HTTP
系统 SHALL 提供规则、登记、状态/取消、显式视图以及固定上下文结果/样本/排除HTTP接口，复用原持久端口；登记202只表示已冻结输入，执行由现有worker推进。新接口 MUST 校验URL与上下文身份、未知字段和请求大小，返回结构化错误及请求关联ID，保持旧接口兼容。

#### Scenario: Full registration exceeds the ordinary request deadline
- **WHEN** 原120秒来源预算内的完整实验核验需要超过15秒
- **THEN** 研究登记使用独立330秒HTTP期限且保留原来源/准备预算；超时后同一意图重试确认原状态，不产生重复实验

#### Scenario: Research route receives a mismatched or oversized context
- **WHEN** URL实验ID与固定上下文不符，或正文超过8192字节
- **THEN** 分别返回结构化409或413，不读取另一实验或发布部分页；登记正文单独受8MiB上限约束

#### Scenario: Cancelled experiment retains a published partial prefix
- **WHEN** 已提交前缀后通过HTTP取消实验
- **THEN** 固定样本页与原上下文仍可读取，未完成汇总返回404，原输入/进度和其他类型任务保持

### Requirement: Validate and render complete experimental ledgers offline
系统 SHALL 在离线中文报告中复用固定视图、逐样本hash及完整分页收集合同，逐页核对样本与排除投影；原十进制字符串、未知与零、训练截止及完整分母 MUST 保持。报告区分完整封存和固定部分前缀，能力supported及prepared不得被描述为模型已拟合或预测有效。

#### Scenario: A downloaded ledger drops or corrupts a sample
- **WHEN** 本地导出缺批、改正文或删掉排除条目，即使计数或局部hash仍自洽
- **THEN** 离线报告返回失败；TCP发布层不得把暂存正文替换原完整报告

#### Scenario: Partial and empty views are rendered
- **WHEN** 固定前缀只有部分提交，或来源完整但零样本已最终封存
- **THEN** 前者只声明原已提交范围并显示完整期望分母，后者明确零样本及insufficient_data，不混淆为未知或失败

#### Scenario: Exact values and unsafe presentation characters appear
- **WHEN** 样本携带精确十进制标签或来源字段含表格/HTML字符
- **THEN** 报告保留原数值字符串，转义展示字符，完整原正文仍在JSON账本中
