## ADDED Requirements

### Requirement: Preserve distinct evidence link types
系统 SHALL 分开记录业务、新闻、交易关联及其来源、支持/反证状态和质量，不把提及或共现转换成确定因果。

#### Scenario: News mention and market cooccurrence
- **WHEN** 当前名称命中的新闻与股票同日报告异常共现
- **THEN** 保存新闻提示与候选交易证据，不能生成已验证业务关联或已确认成员

#### Scenario: Missing business source
- **WHEN** 没有合格M0业务关系数据集
- **THEN** 业务关联能力明确缺失，新闻/群体来源仍可输出

### Requirement: Bind themes to immutable origins
系统 MUST 以已封存事件、群体或业务目标确定题材来源身份，保留未命名群体与未分类文章的不同性质。

#### Scenario: Group without narrative
- **WHEN** 一个行情群体没有可核验新闻或业务命名依据
- **THEN** 名称为空，成员是发现候选，保留原群体统计状态和来源引用

#### Scenario: Foreign source or unsealed input
- **WHEN** 请求引用其他报告的候选、未来来源或未封存运行
- **THEN** 拒绝上下文冲突，不发布部分关联结果

### Requirement: Enforce time and append-only versions
系统 SHALL 分开保存有效期、公开可得时刻、真实观察时刻及记录时间，并按声明模式和固定输入读取；版本变化不得改写旧结果。

#### Scenario: Future relation or later evidence
- **WHEN** 关系未来生效、证据公开时刻晚于as_of或不属于冻结数据集
- **THEN** 不出现在该时点的关联中，旧运行不会吸收后来追加证据

#### Scenario: Exploratory mapping
- **WHEN** 派生自探索性日报且历史名称或行情公开时刻未核验
- **THEN** 保留真实观察时刻与限制，不授予strict_live或historical_public资格

### Requirement: Publish bounded reproducible results
系统 MUST 对相同意图冲突、重试、封存和分页执行完整性校验；展示可从股票追到原始证据的结果。

#### Scenario: Retry and conflict
- **WHEN** 同一意图重复提交相同请求，或提交不同请求
- **THEN** 前者复用原运行，后者明确冲突；独立意图相同固定输入业务hash一致

#### Scenario: Bounded history pages
- **WHEN** 按原上下文分页读取关系
- **THEN** 无重复/遗漏、游标绑定运行及集合；超预算或未封存不得伪装为完整空结果
