## ADDED Requirements

### Requirement: Freeze the complete candidate outcome plan
系统 MUST 从显式封存候选片段及原时点冻结完整映射证券、整数初始权重单位、锚点/基准/日历/规则版本及来源hash；不得按未来表现或当前成员列表改变集合，无映射候选仍须保留。

#### Scenario: Frozen membership remains stable
- **WHEN** 后来出现新股票或原成员没有未来价格
- **THEN** 原计划成员与分母不变，新成员只影响独立动态观察，缺失成员保留并限制受影响指标

#### Scenario: Unmapped news remains observable
- **WHEN** 当时新闻候选没有股票映射
- **THEN** 仍保存候选与四个窗口，股票收益为not_applicable而不是删除或零收益

### Requirement: Select a time-safe daily anchor
系统 SHALL 使用触发时已经完成且可用、其后没有交易的最近收盘，或固定触发后的首个交易所收盘并标anchor_pending；保存trigger_as_of、label_start_at、锚点延迟与资格，新闻公开时间不能替换候选触发时间。

#### Scenario: After-close candidate uses the completed close
- **WHEN** 合法收盘在触发前已可用，且收盘到触发间没有交易
- **THEN** 以该收盘冻结份额，窗口不含触发前已发生的其他价格变化，并明确这不是可成交价格

#### Scenario: Stale close must not include prior gains
- **WHEN** 最近可用收盘之后至触发前已经发生交易
- **THEN** 计划触发之后首个收盘，先输出anchor_pending；后续元数据追加，旧候选和触发时冻结集合不变

### Requirement: Plan exchange-session maturity without relabeling censored samples
系统 MUST 固定1/3/5/10交易所交易日窗口，停牌不停钟；区分anchor_pending、pending、incomplete、not_applicable和observed零值。日历不足不得按自然日或工作日猜测，区间末尾未成熟样本须标right_censored。

#### Scenario: Holiday and security halt do not change the clock
- **WHEN** 窗口含交易所节假日及个别证券停牌
- **THEN** 节假日不计交易日，停牌仍计交易所交易日，终点由冻结日历确定

#### Scenario: Window ends without required evidence
- **WHEN** 评估时点已过终点但缺必需价格或证据
- **THEN** 受影响指标为incomplete并列出缺失，不能继续假称未到期或默认零

#### Scenario: Replay stops before maturity
- **WHEN** 回放边界早于一个固定窗口终点或日历不能确定终点
- **THEN** 该窗口保留pending及right_censored/日历原因，不纳入失败或收益分母

### Requirement: Calculate fixed-share close-path outcomes exactly
系统 MUST 按固定初始份额及明确公司行动政策计算共同收盘组合；收益、同区间基准超额与逐日残差分开。close_mfe、close_mae、close_max_drawdown包含d=0且不得拼接个股日内极值，金额/比例不得用浮点转换丢失意义。

#### Scenario: Fixed shares differ from daily equal reweighting
- **WHEN** 多成员先涨后跌导致不同证券价值占比改变
- **THEN** 结果沿用初始份额而不是每日重置等权，风险统计来自同一个共同收盘路径

#### Scenario: Missing benchmark affects only excess return
- **WHEN** 组合总回报依据完整但基准缺失
- **THEN** 组合收益及可计算路径指标保留，超额收益incomplete且不代入零基准

#### Scenario: Intermediate prices are missing
- **WHEN** 分析坐标端点完整但中间收盘缺失
- **THEN** 端点坐标变化可单独保留，路径MFE/MAE/回撤incomplete，不插值或拼接高低点

### Requirement: Preserve corporate-action and special-security qualification
系统 SHALL 独立核验公司行动覆盖、停牌估值及退市回收证据。缺依据只限制依赖指标，不能删除成员、回填价格或默认回收；现有raw_close×adj_factor只能进入明确not_total_return的analysis_price结果，不得填充总回报或tradable_return。

#### Scenario: Synthetic complete actions are applied in order
- **WHEN** 标记synthetic的完整事实包含拆股、现金分红及有证据的停牌估值
- **THEN** 按注册股份/现金顺序计算，不自动再投资分红，并保留事实与政策hash

#### Scenario: Delisting recovery is unknown or explicitly zero
- **WHEN** 一个冻结成员退市且未知回收价值，或另一个样本有明确零回收证据
- **THEN** 前者受影响结果incomplete，后者计入真实全损；两者都保留成员和原权重

#### Scenario: Current source has only adjustment factors
- **WHEN** 真实适配器只有原价和adj_factor，没有公司行动账本
- **THEN** 可以输出独立分析坐标变化及资格限制，总回报仍incomplete，不宣称完整收益

### Requirement: Keep continuous observations separate from operational labels
系统 MUST 分列冻结池活动/持续、残差/流动性、动态发现/确认、核心资格及未来状态/修复观察；操作性一日游/启动失败标签只能按预注册阈值和完整前置证据派生，连续结果始终保留。

#### Scenario: New discovery cannot improve the original portfolio
- **WHEN** 窗口中出现后来发现或后来确认成员
- **THEN** 只增加动态视图，不改旧组合、核心或冻结池活跃分母

#### Scenario: Evidence for a derived label is incomplete
- **WHEN** 推导标签所需的某一窗口、核心或修复证据不足
- **THEN** 标签为unknown，保留原因和已有连续指标，不把缺失当作启动失败

### Requirement: Append outcome versions and enforce historical visibility
系统 MUST 保持计划和窗口结果不可变。补齐/修订追加版本并绑定前驱、修订原因及可见时间；outcome_available_at不早于窗口结束和全部必需证据可用时间。查询必须显式run_id与as_of，训练只能读在该时钟已经成熟且版本可见的指标，不默认最新。

#### Scenario: A late observation matures a later version
- **WHEN** 终点后缺失资料在更晚时刻才可用
- **THEN** 旧incomplete结果不变，新版本的成熟可用时间不早于晚到证据；更早查询不能看到该值

#### Scenario: A correction is not backdated into training
- **WHEN** 后来版本修正了已经存在的标签
- **THEN** 过去训练时钟仍只可读取当时可见的旧版本，新更正不能因经济日期较早而回填

#### Scenario: Exploratory availability does not overwrite reception evidence
- **WHEN** 稳定日线以已声明但未核验的收盘锚点用于exploratory，而实际批次接收更晚
- **THEN** 沿用既有模式可用时间政策，并同时保留真实接收时间和exploratory_not_research_eligible；不能将接收时间改成行情日期或授予严格历史资格

#### Scenario: Future outcomes cannot become present state inputs
- **WHEN** 标签结果包含候选之后的数据
- **THEN** 状态、片段与候选入口没有读取该结果的依赖路径，原特征及hash保持不变

### Requirement: Execute bounded durable outcome jobs
系统 SHALL 在注册时冻结输入，以有界窗口/成员/来源批次执行，复用任务租约、取消与重试；结果封存、检查点与回执同事务，超限明确失败，未完整封存的结果不可作为标签读取。

#### Scenario: Retry and expired ownership
- **WHEN** 计算后宕机或租约被新worker接管
- **THEN** 重试复用原输入和幂等暂存，旧worker不能发布，完整结果只与一次成功检查点共同提交

#### Scenario: One required output is absent
- **WHEN** 四个注册窗口中的一个结果未暂存，或源hash/身份不同
- **THEN** 封存和检查点一起失败，不能发布部分成功为完整运行

### Requirement: Expose complete context-bound outcome reports
系统 SHALL 提供CLI规则/请求/执行/历史读取、HTTP任务/取消/窗口分页和完整报告；每份输出保留模式、规则/来源、锚点、成熟/缺失资格、连续指标及限制。游标绑定版本和时点，不完整导出不能发布摘要。

#### Scenario: Export and repeat are consistent
- **WHEN** 通过真实TCP导出全部窗口并以同请求重复
- **THEN** 输出内容一致，已有完整报告保持不变，synthetic与真实来源限制清楚可见

#### Scenario: Wrong clock or omitted evidence is rejected
- **WHEN** 客户端跨运行/时点复用游标，或导出缺窗口/资格依据
- **THEN** 返回结构化错误或拒绝发布摘要，不默认读取较新标签补齐
