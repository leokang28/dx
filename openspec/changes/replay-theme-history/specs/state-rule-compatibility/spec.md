## ADDED Requirements

### Requirement: Registered compatible inactive boundary

系统 SHALL 保留m3-state-v1原参数/hash/计算合同，并注册m3-state-v2；新版本仅将Inactive连续条件设为4日，与片段v1的3日可续、4日过期边界兼容。历史区间入口 MUST 显式使用兼容版本，不能跳过重现候选或改写旧版本。

#### Scenario: Reappearance after three absent sessions
- **WHEN** 同一片段连续缺席3个交易日且冻结池广度低，下一日重现
- **THEN** 片段按原规则续接，v2状态不会因提前Inactive而拒绝；原v1反例仍可证明版本差异

#### Scenario: Four absent sessions
- **WHEN** 候选连续缺席4日且其余Inactive条件完整满足
- **THEN** v2可进入Inactive，片段也按既有规则过期；之后重现获得新片段身份

### Requirement: Version-bound state consumers

状态分页、未来状态观察及其他消费者 SHALL 按封存版本或规则hash选择注册规则。未知版本、参数篡改与跨版本前驱 MUST 拒绝；新增版本不能改写旧数据或令旧版本查询失效。

#### Scenario: Old and new states coexist
- **WHEN** 同一数据库存在v1和v2封存状态
- **THEN** 两者按各自规则读取和验证，v1内容hash不变，未来结果保留实际状态规则身份

#### Scenario: Unregistered mutation
- **WHEN** 输入声称v2但更改了其他阈值或Inactive日数
- **THEN** 拒绝执行，不能以注册版本名掩盖参数变化
