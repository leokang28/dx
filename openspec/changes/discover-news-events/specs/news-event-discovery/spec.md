## ADDED Requirements

### Requirement: Loss aware normalization and deduplication

系统 SHALL 保留原文，使用版本化空白规范化进行业务精确去重，所有文章来源均可追溯。

#### Scenario: Repeated article
- **WHEN** 同一正文在多来源重复出现
- **THEN** 只计一次独立事实候选但保留全部来源成员

#### Scenario: Numeric or negation difference
- **WHEN** 相似文章的数字、报告期或否定不同
- **THEN** 保留为不同事实，不因高文本相似度吞并

### Requirement: Rule events with evidence

系统 MUST 按冻结规则抽取事件类型、实体候选、数字/单位/限定词及原文证据位置；未识别文章仍保留。

#### Scenario: Extracted fact
- **WHEN** 规则命中合同、业绩、政策、产品或澄清句子
- **THEN** 每个字段有正文版本及 UTF-8 片段引用，未知字段明确为空/原因

#### Scenario: Missing body or rule hit
- **WHEN** 新闻只有标题或规则没有命中
- **THEN** 输出 title_only/unclassified，不编造正文或删除记录

### Requirement: Time aware direct entities

系统 MUST 区分显式代码、有时点证据的名称字典和当前字典提示，歧义不得任意挑一只股票。

#### Scenario: Historical current name
- **WHEN** 历史文章仅与今天的名称或行业匹配
- **THEN** 只给 exploratory 提示并注明字典时间，不能作为可信历史关联

#### Scenario: No mapping or no response
- **WHEN** 文章无法映射证券或映射证券没有价格响应
- **THEN** 候选仍保存并计入日报分母

### Requirement: Stable event identity

系统 SHALL 固定首触发事件身份，使用追加关系表达归组、合并和拆分，保留旧快照。

#### Scenario: Late earlier article
- **WHEN** 后来读取到公开时间更早的相关文章
- **THEN** 追加证据或关系，不改变已封存 event_id 和旧候选

#### Scenario: Merge or split
- **WHEN** 后来证据要求事件合并或拆分
- **THEN** 记录关系、生效/获知时点和证据，旧 ID 仍可访问


