## ADDED Requirements

### Requirement: Return eligibility and raw prices

系统 MUST 保留不复权原价；收益和残差路径只有在 ReturnPolicy 及所需因子证据通过时启用。

#### Scenario: Unverified corporate action
- **WHEN** 复权因子存在但定义尚未验证
- **THEN** 不能把原价跳变冒充可比收益；收益路径受限，成交路径可独立执行

#### Scenario: Interrupted daily series
- **WHEN** 相邻交易日缺行情
- **THEN** 保留缺口，不能把多日涨跌当作一天或推断停牌

### Requirement: Past only activity baseline

系统 SHALL 按冻结交易日历使用打分日前完整参考窗计算成交异常，保留分母、样本量与阈值。

#### Scenario: Current shock
- **WHEN** 当日成交额显著增大
- **THEN** 当日值不进入自身历史中位数，输出可重算的比率和证据

#### Scenario: Zero or insufficient baseline
- **WHEN** 历史不足、基数为零或低于注册门槛
- **THEN** 分别输出 insufficient_history/zero_baseline/low_baseline，不产生无穷大评分

### Requirement: Registered factor residuals

系统 MUST 在 t 前训练冻结因子/系数/稳健尺度，明确能力层级及数值契约。

#### Scenario: Current observation
- **WHEN** 计算当日异常残差
- **THEN** 仅用历史拟合参数和当前可见因子，不使用未来或当日数据重新拟合

#### Scenario: Missing factor or singular design
- **WHEN** 行业/风格证据缺失或设计矩阵秩不足
- **THEN** 标明 factor_level 或 singular_design，不宣称完整控制

### Requirement: Bounded auditable candidate graph

系统 SHALL 先保留全部个股候选，再按已注册候选空间建立有界图；未知群体不强制命名。

#### Scenario: Market wide common move
- **WHEN** 全市场或共同风格同步上涨
- **THEN** 保留共同因子对照和限制，不仅凭同步宣称新题材

#### Scenario: Graph exceeds budget
- **WHEN** 合格候选超过冻结容量
- **THEN** 明确 graph_capacity_exceeded，保留股票候选，不静默取 Top N 后宣称全覆盖

### Requirement: Full pipeline null comparison

系统 MUST 固定时间块零假设、随机种子、重采样数量与筛选过程，记录比较空间及最大统计量尾部对照。

#### Scenario: Selection repeated in null
- **WHEN** 执行多重筛选的零假设对照
- **THEN** 重做注册的筛选步骤，不能只检验最终挑中的边；尾部值为 (b+1)/(B+1) 而非零

#### Scenario: Null assumption or computation unavailable
- **WHEN** 不能生成所需筛选输入或有效重采样不足
- **THEN** 输出 null_unavailable，群体仍为未验证候选，不升格或报告上涨概率


