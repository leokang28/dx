## Why

M0 已能读取新闻，但不能区分转载、事件事实和直接涉及的公司；M1 需要可追溯的新闻候选。

## What Changes

- 阶段：M1，依赖 enable-direct-source-reading 的新闻输入和引用契约。
- 实现 规范化与去重、规则事件抽取、直接公司映射、差异保护与事件身份关系。
- 总体实现设计与验收依据为 [M1 设计](../../../docs/m1-design.md)，审计见 [审计记录](../../../docs/validation/m1-design-audit.md)。
- 来源按用户确认的稳定终稿、不复权、完整日 K 契约直接只读访问；本项目保存派生结果和必要输入引用，不强制镜像整个来源。
- 非目标：M2 角色/动态归因、M3 状态/未来收益、M4 预测有效性、M5 界面、分钟数据、Redis、实盘执行。来源不支持的能力明确标记，不能伪造。

## Capabilities

### New Capabilities
- `news-event-discovery`：规范化与去重、规则事件抽取、直接公司映射、差异保护与事件身份关系。

### Modified Capabilities
无。新增独立能力，M0 已封存清单和接口保持兼容。

## Impact

涉及 Rust 领域/应用/来源适配及必要的 PostgreSQL 追加迁移、CLI/本机 API 和真实数据库测试。源库严格只读；凭证不进入文档、输出或镜像。按小任务实施，方案与规格齐备不表示代码完成。
