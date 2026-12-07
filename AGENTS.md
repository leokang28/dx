# DX 工程指令（v2 精简架构）

> 历史 v1 验收流水账已归档至 [v1-archive-log.md](docs/validation/v1-archive-log.md)；v1 重构前基线已锁定在 Git tag `v1-pre-refactor-baseline`。

## 1. 不可妥协的研究与工程边界

1. **只做盘后日线 + 终稿新闻**：严格时点安全（`as_of` / `outcome_available_at`），禁止未来函数和盘后信息回填到盘中时间。
2. **保留失败样本与未知状态**：不允许用 `0` 填充缺失特征，不隐式过滤无响应或失败候选；所有未校准分数、探索性结果必须显式标注，禁止包装为已验证的交易规律。
3. **保护旧生产与源库**：
   - 严禁写入上游源数据库（仅只读访问）。
   - 严禁破坏运行中的旧生产实例（`dx-postgres-1` / schema 22）及 `.local/` 历史备份；v2 使用独立数据库（`dx_v2` / `compose.yaml` 独立卷 `postgres-v2-data`）与 `schema_identity.schema_family = 'dx-v2'`。
4. **数值类型分层**：
   - 价格、成交额、股数、现金、费用等账务字段严格使用 `Decimal`。
   - 统计建模、L2 逻辑回归/岭回归、PAV 校准、重采样与验证指标使用确定性有限 `f64`（禁止 `NaN`/`Inf`）。
5. **信任边界与存储**：
   - 写时校验并计算 `content_hash`，读时直接反序列化已封存产物并核对哈希，**禁止读路径重算全量模型或整表回传 PG 校验**。
   - 规则兼容性按显式 `rule_version` 管理，禁止把源码 `build_fingerprint` 锁死在业务数据链或查询条件中。
   - 使用精简 40 表 v2 模型（`migrations/0001`–`0007`）；追加不变性由数据库角色权限与单一封存保护触发器保证，不再堆叠百余个 PL/pgSQL 触发器。

## 2. 质量与验证门禁

- Rust：`edition = "2024"`、`rust-version = "1.97"`、`unsafe_code = "forbid"`，保持 `Cargo.lock` 锁定（`--locked`）。
- 每次交付前必须通过：`cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、快速单元测试（`cargo test --locked --lib`）以及真实 PostgreSQL 集成测试（`bash scripts/test-db.sh`）。
- 严禁向 Git 提交 `.env`、凭证或 `.local/` 下的本地导出文件。
- 详细架构与表设计见 [v2-architecture.md](docs/v2-architecture.md) 与 [design.md](design.md)。
