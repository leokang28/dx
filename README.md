# DX v2 — A股盘后题材与事件研究平台

Rust 1.97.1 (`edition = "2024"`, `unsafe_code = "forbid"`) / PostgreSQL 17 / 单镜像 Docker（内置零 Node.js Web 工作台）。

> 历史 v1 重构前基线已锁定在 Git tag `v1-pre-refactor-baseline`，v1 验收流水账已归档至 [docs/validation/v1-archive-log.md](docs/validation/v1-archive-log.md)。v2 架构与 40 表精简模型见 [docs/v2-architecture.md](docs/v2-architecture.md) 与 [design.md](design.md)。

## 核心架构与交付范围

1. **40 表精简 v2 数据库（7 个迁移 `migrations/0001`–`0007`）**：
   - `0001_core_jobs` (4 表)：`schema_identity` (`dx-v2`)、统一任务队列 `job` / `job_attempt` / `job_unit_receipt`。
   - `0002_inputs_and_facts` (6 表)：不可变直读清单 `direct_input_*` 与 M0 双时钟事实版本表 `fact_version` / `ingestion_batch` / `dataset_manifest`。
   - `0003_m1_discovery` (8 表)：盘后新闻事件发现（严格 PIT 去重与隔离）、行情残差与统计群体、每日候选报告。
   - `0004_m2_attribution_members` (5 表)：题材证据链、先验核心/响应成员验证（含零假设完整度约束）、多题材归因与六类角色。
   - `0005_m3_episodes_states_outcomes` (7 表)：跨日题材谱系追踪、盘后生命周期状态机、1/3/5/10 日连续结局观察（2020–2035 全历史已解锁）。
   - `0006_m5_workbench` (5 表)：每日盘后快照 `daily_snapshot`、结构化研究假设 `hypothesis` / `hypothesis_evaluation`、幂等盘后变化提醒 `post_close_change`、影子/回放一致性校验 `shadow_observation`。
   - `0007_m4_research` (5 表)：轻量化样本外统计检验 `research_experiment` / `research_sample` / `research_baseline_result` / `holdout_exposure` 与保守日线成交模拟 `execution_simulation`。
2. **数值与信任边界**：
   - 价格、现金、股数、佣金、印花税严格采用 `Decimal`；统计建模、L2 逻辑回归/岭回归、PAV 校准、SplitMix64 聚类自助法与 Holm-Bonferroni 检验采用确定性有限 `f64`（禁止 `NaN`/`Inf`）。
   - 写时计算并封存 `content_hash`，读时直接校验哈希反序列化，**读路径零全量模型重算**。
   - 探索性模式与未验证分数显式标注，不将工程通过或探索结果包装为已验证的交易规律。

## 常用 CLI 命令

```sh
# 显式执行 v2 数据库迁移（不随服务启动自动迁移）
cargo run --locked -- migrate

# 启动 HTTP 服务与内置 Web 工作台（默认 127.0.0.1:8080）
cargo run --locked -- serve --bind 127.0.0.1:8080

# M5 盘后快照发布、补跑与回放一致性校验
cargo run --locked -- pipeline-run-day --trade-date 2026-10-08 --mode exploratory
cargo run --locked -- pipeline-catch-up --from 2026-10-01 --to 2026-10-31 --mode exploratory
cargo run --locked -- pipeline-verify-replay --snapshot-id <SNAPSHOT_UUID>

# M5 结构化假设管理与评估
cargo run --locked -- hypothesis-create hypothesis.json
cargo run --locked -- hypothesis-list
cargo run --locked -- hypothesis-evaluate --snapshot-id <SNAPSHOT_UUID>

# M4 轻量化样本外检验（Purged + 后段 Embargo + 非重叠日历分块聚类 + PAV + Holm）
cargo run --locked -- research-run experiment.json
cargo run --locked -- research-show <EXPERIMENT_UUID>
cargo run --locked -- research-report <EXPERIMENT_UUID>

# M4-D 保守日线成交模拟（次日开盘不利滑点 + 涨跌停/一字板拒单 + 成交量上限 + T+1）
cargo run --locked -- simulate-run simulation.json
cargo run --locked -- simulate-show <SIMULATION_UUID>
```

## HTTP `/api/v2/*` 与内置 Web 工作台

启动 `dx serve` 后直接浏览器访问 `/` 即可使用内置研究工作台（原生 HTML/CSS/JS，零 Node.js 依赖），包含 6 个视图：市场总览、题材详情与时间轴、个股多题材归因、结构化假设、盘后变化与影子监控、样本外研究与成交模拟。

核心 API：
- `GET /api/v2/dates`、`GET /api/v2/market/snapshot`、`POST /api/v2/snapshots/publish`
- `GET /api/v2/themes`、`GET /api/v2/themes/{theme_id}/timeline`
- `GET /api/v2/securities/{symbol}/attribution`、`GET /api/v2/events/{event_id}`
- `GET/POST /api/v2/hypotheses`、`PATCH /api/v2/hypotheses/{id}`、`GET /api/v2/hypotheses/{id}/evaluations`、`POST /api/v2/hypotheses/evaluate`
- `GET /api/v2/changes`、`GET /api/v2/shadow`、`POST /api/v2/shadow/verify`
- `GET/POST /api/v2/experiments`、`GET /api/v2/experiments/{id}`、`GET /api/v2/experiments/{id}/report`
- `GET/POST /api/v2/simulations`、`GET /api/v2/simulations/{id}`

## 本地验证与统一门禁

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --lib
bash scripts/check.sh
```

`scripts/test-db.sh` 使用独立临时 PostgreSQL 17 容器与随机端口，绝不触碰已有生产数据库或卷。

## 隔离 Docker 部署（不干扰旧生产 `dx-postgres-1`）

v2 的 `compose.yaml` 使用独立项目名 `dx-v2`、独立数据库 `dx_v2`、独立卷 `postgres-v2-data` 及本机端口 `127.0.0.1:18080`（可通过 `DX_HTTP_PORT` 覆盖）：

```sh
bash scripts/configure-local.sh
docker compose --env-file .local/compose.env build app
docker compose --env-file .local/compose.env up -d postgres
docker compose --env-file .local/compose.env run --rm migrate
docker compose --env-file .local/compose.env up -d app
```
