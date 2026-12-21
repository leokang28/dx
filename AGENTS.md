# DX 工程指令（v2 精简架构 · Schema 3.0.0）

> 历史 v1 验收流水账已归档至 [v1-archive-log.md](docs/validation/v1-archive-log.md)；v1 重构前基线已锁定在 Git tag `v1-pre-refactor-baseline`。

## 1. 不可妥协的研究与工程边界

1. **严格盘后时点安全（禁止未来函数）**：
   - 仅使用盘后已完成日线、收盘后有界 `stock_minute` 微结构（严格在收盘后提取，不回填盘中决策时间）以及截至 `as_of` 的终稿新闻。
   - 调度与生成路径严格执行交易日门禁（`evaluate_trading_session_gate`）：周末、法定休市日及当日日线尚未落盘的盘中时段，**严禁写入 `is_trading_day = false` 的占位复盘**；列表与默认查询接口严格过滤 `WHERE is_trading_day = true`。
2. **保留失败样本与未知状态**：
   - 不允许用 `0` 填充缺失特征，不隐式过滤炸板、大面、后排掉队或无响应候选；所有未校准分数（如 5 维板块热度分）与探索性线索（如暗线萌芽）必须显式标注，禁止包装为已验证的交易规律。
   - 不从上线前无固定模式的历史个人流水中拟合策略参数；交割单体检仅作跨模式通用的行为与风控纪律审计。
3. **保护旧生产、源库与用户隐私**：
   - 严禁写入上游源数据库（`ifind_db` 全程 `SET default_transaction_read_only = on`）。
   - 严禁破坏运行中的旧生产实例（`dx-postgres-1` / schema 22）及 `.local/` 历史备份；v2 使用独立数据库 `dx_v2` 与 `schema_identity (schema_family = 'dx-v2', schema_version = '3.0.0')`。
   - 交割单体检接口（`POST /api/v2/charter/audit-ledger`）必须保持纯内存无状态计算，严禁将个人交割单流水落盘或写入 PostgreSQL。
4. **数值类型分层**：
   - 交割单资金、价格、股数、佣金、印花税等账务字段严格使用 `rust_decimal::Decimal`（`src/domain/ledger_audit.rs`）。
   - 截面热度分位、情绪统计、轮动与信号后验指标使用确定性有限 `f64`（禁止 `NaN`/`Inf`）。
5. **信任边界与 4 表精简存储**：
   - 写时校验并封存 `content_hash`，读时直接反序列化已封存产物并核对哈希，**禁止读路径重算全量模型**；跨日轮动与多日后验优先读取行内 `rotation_summary` / `sentiment_summary`，避免 TOAST 解压放大。
   - 规则兼容性按显式版本字段（`brief_version` / `rule_version`）管理，禁止把源码 `build_fingerprint` 锁死在业务数据链或查询条件中。
   - 坚持 **4 表精简模型**（`migrations/0001_lean_schema.sql` + `0002_sentiment_summary.sql` + `0003_perf_indexes.sql`：`schema_identity`、`cls_concept_board`、`news_enrichment`、`daily_brief`）；`daily_brief` 只追加不变性由单一 `daily_brief_append_only` 触发器保证。

## 2. 质量与部署门禁

- Rust：`edition = "2024"`、`rust-version = "1.97"`、`unsafe_code = "forbid"`，保持 `Cargo.lock` 锁定（`--locked`）。
- 每次交付前必须通过统一门禁 `bash scripts/check.sh`，包含：
  - `node --check src/web/app.js` 与 Python 脚本语法校验；
  - `cargo fmt --check`；
  - `cargo clippy --locked --all-targets -- -D warnings`；
  - `cargo test --locked --lib`；
  - `bash scripts/test-db.sh`（独立临时 PostgreSQL 17 集成测试）。
- 容器热更新统一使用：`docker compose --env-file .local/compose.env up -d --build`（严禁向 Git 提交 `.env`、`.local/` 凭证或本地导出文件）。
- 详细现行架构与执行逻辑见 [docs/v2-architecture.md](docs/v2-architecture.md) 与 [docs/trading-charter-v1.md](docs/trading-charter-v1.md)。
