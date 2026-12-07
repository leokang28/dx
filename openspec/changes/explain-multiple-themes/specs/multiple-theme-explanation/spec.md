## ADDED Requirements

### Requirement: Bind explanations to sealed explicit contexts
系统 MUST 从显式选定的封存日报、关联及成员运行投影单只股票，核验时间、原评估报告、版本及来源范围。

#### Scenario: Future or mismatched confirmation
- **WHEN** 选定未来、未封存、其他评估报告的成员结果或未声明的来源
- **THEN** 拒绝请求，不用确认结果回填旧解释

#### Scenario: Reordered inputs and ambiguous versions
- **WHEN** 请求仅重排输入ID或为同一来源选择两个不同版本
- **THEN** 重排得到相同hash；歧义版本拒绝，不自动选最新

### Requirement: Score typed evidence without probability claims
系统 SHALL 注册业务、新闻、交易三通道证据层级，保留引用/时间/冲突，通道取最高层级而非按提及次数累加。

#### Scenario: Repeated hints and conflicting statements
- **WHEN** 同篇重复提及、当前名称提示或同通道存在有效反证
- **THEN** 不因条数提高分数，不把提示变核心，反证阻止该通道正分并保留两方证据

#### Scenario: News after market close
- **WHEN** 新闻在收盘后、分析截止前公开
- **THEN** 保留该线索但不计入当日日线解释分，不能解释此前走势

#### Scenario: Facts and response remain separate
- **WHEN** 独立事实有资格但无交易响应，或无新闻却有行情异常
- **THEN** 分别显示事实与响应/缺失，不补造另一类证据，不把分数当概率

### Requirement: Preserve overlapping and unknown explanations
系统 MUST 保留多来源、并列和unknown，按剔除本股票的发现名单计算重叠，不强制唯一归因。

#### Scenario: Ten themes and overlapping peers
- **WHEN** 一只股票存在十个来源且两个受支持来源高度重叠
- **THEN** 全部显示并保留并列，输出unresolved_overlap，不重复分配资金或注意力

#### Scenario: Self overlap or missing support
- **WHEN** 两来源仅共有本股票，或所有线索均不足独立确认
- **THEN** 不把自身当共同同伴，返回重叠样本不足或unknown及具体原因

### Requirement: Bounded repeatable read only delivery
系统 SHALL 提供有界CLI/API及可读报告，保存可追溯hash；不修改任务、旧报告或来源数据。

#### Scenario: Repeat and source changes
- **WHEN** 原来源表变化但封存投影未变，按相同显式输入重查
- **THEN** 结果与hash一致，不读当前源值替代旧证据，业务行数不增加

#### Scenario: Capacity and malformed input
- **WHEN** 输入非法、超出来源/行/字节预算或查询超时
- **THEN** 返回明确错误，不静默截断或以空成功替代失败
