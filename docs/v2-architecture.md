# DX v2 架构重构、数据库重设计与交付蓝图

> 生效日期：2026-12-07  
> 基线回退点：Git tag `v1-pre-refactor-baseline`（保留原 48 份迁移、129 表与 32.4 万行代码；运行中的旧生产库 `dx-postgres-1` schema 22 与 `.local/` 备份保持不动）。

## 1. 重构目标与核心原则

保留 [design.md](../design.md) 的全部第一性研究原则（盘后日线边界、严格时点安全 `as_of` / `outcome_available_at`、发现池/验证池与留一法、保留失败/无响应样本、显式 `unknown` / `insufficient_data`、样本外消融与负面结果诚实披露），彻底消除 v1 工程实现中的结构性膨胀与已知缺陷：

1. **数据库从 129 表（预计 180 表）精简至 40 表**（7 份可读迁移 `0001`–`0007`），移除全部只写不读表、`*_intent` 空壳表、10 表 M3 历史调度器与 44 表 M4 验证套娃表。
2. **明确信任边界**：写时校验并封存 `content_hash`，读时反序列化并校验哈希，彻底消除 `O(P²)` 读即重算放大和默认线程栈溢出。
3. **数值分层**：价格/金额/股数/资金/费用使用 `Decimal`；统计建模与样本外验证使用确定性有限 `f64`（回归 [design.md](../design.md) §14 原始设计）。
4. **交付顺序纠偏**：修复 M0–M3 全部已知 Bug 并解锁 2020–2026 历史区间 → 先交付 M5 盘后自动流水线与内置轻量 Web 工作台 → 再交付轻量 M4（B0–B6、L2 逻辑/岭回归、非重叠分组、精确时间戳 Embargo、PAV 校准、快速 SplitMix64 簇自助法、Holm-Bonferroni 校正、增量曝光账本）与简化 M4-D 保守日线成交模拟器。

## 2. 精简 40 表数据库模型（`schema_family = 'dx-v2'`）

| 迁移文件 | 表数量 | 表清单 | 职责与精简说明 |
|---|---:|---|---|
| `0001_core_jobs.sql` | 4 | `schema_identity`, `job`, `job_attempt`, `job_unit_receipt` | v2 身份护栏；统一任务队列/租约/重试/取消（合并原 `replay_job`、`m1_job`、11 张 `*_intent` 与 10 表历史调度器） |
| `0002_inputs_and_facts.sql` | 6 | `direct_input_manifest`, `direct_input_unit`, `direct_input_member`, `fact_version`, `ingestion_batch`, `dataset_manifest` | 合并直读槽/单元/页与成员/拒绝；合并本地事实版本库并删除 6 张只写不读类型表及 3 张废弃原始采集表 |
| `0003_m1_discovery.sql` | 8 | `news_discovery_run`, `article_evidence`, `news_event`, `market_discovery_run`, `daily_security_feature`, `candidate_group`, `candidate_edge`, `candidate_report` | `news_event` 内建 `(mode, sealed, first_known_at, as_of)` 时点索引；合并 `report_news_context`、`candidate_member` 等冗余表 |
| `0004_m2_attribution_members.sql` | 5 | `theme_evidence_run`, `theme_observation`, `theme_link`, `theme_member_run`, `theme_member_result` | 双向归因证据与样本外验证池；多题材解释与六类角色维持零新增表纯只读投影 |
| `0005_m3_episodes_states_outcomes.sql` | 7 | `episode_run`, `episode_snapshot`, `episode_relation`, `theme_state_run`, `theme_state_snapshot`, `outcome_run`, `outcome_window` | 解除 `build_fingerprint` 链锁死与 `mode='exploratory'` 触发器硬锁 |
| `0006_m5_workbench.sql` | 5 | `daily_snapshot`, `hypothesis`, `hypothesis_evaluation`, `post_close_change`, `shadow_observation` | 盘后统一业务快照、结构化可证伪假设引擎、幂等盘后变化提示、盘后影子与回放一致性账本 |
| `0007_m4_research.sql` | 5 | `research_experiment`, `research_sample`, `research_baseline_result`, `holdout_exposure`, `execution_simulation` | 轻量 M4 实验/样本/模型与评估校准/增量曝光账本 + 简化 M4-D 保守成交模拟 |
| **合计** | **40** | — | 较 v1 129 表减少 69%（较完整 v1 预期 180 表减少 78%）；仅保留 1 个通用 `dx_forbid_sealed_update` 触发器函数，配合 `dx_app` 最小权限禁止 `DELETE` |

## 3. 已知 Bug 修复清单（随重构一次性根治）

### M0–M2
1. **新闻金额区间量级覆盖（P0）**：`news_numbers.rs` 仅在待继承侧 `magnitude == "1"` 时继承另一侧量级，且拒绝小数位中出现逗号（`"1.2,3亿元"`）。
2. **新闻事件去重 PIT 泄漏与未封存污染（P0）**：`news_event` 查询严格限定 `sealed = true AND mode = $mode AND as_of <= $as_of AND first_known_at <= $as_of`。
3. **多题材解释中交易关联 1 分档不可达（P0）**：`theme_market.rs` 对满足统计阈值的 `TradingLink` 输出 `Support::Supports` 并使用盘后归属语义，使 `explanation_score.rs` 的 1 分交易佐证档真实生效。
4. **任务领取与重试进度时钟误杀（P1）**：统一 `job` 领取 SQL 检查 `attempt_count < max_attempts` 与超时条件，并在每次新领取/重试时重置活动 `last_progress_at`。
5. **多页新闻质量恒判 `Partial` 与半成品日报（P1）**：`quality.rs` 聚合所有分页批的起始遍历标记、计数和隔离数，修复早退路径排序。
6. **角色查询随构建升级报 409（P1）**：`role_inputs.rs` / `roles.rs` 改用 `validate_recorded()` / `align_window_recorded()`。
7. **其他 M0–M2 修正（P2）**：逗号切分丢主语/否定词、候选建议上限/重映射后未重排、`"explicit"` 被降级为 `"verified"`、`HistoricalPublic` 延迟策略缺失、`strict_live` 逆序时间戳标记、`Exact::parse("-0")` 与科学计数法解析、`413 payload_too_large` / `409 version_mismatch` 状态码映射、取消信号透传至 `market_graph` / `--run`、`role_resilience` 过期冲击误丢已完成冲击。

### M3
8. **状态机三大逻辑缺陷（P1）**：跨窗口 Day 0 携带前窗冲击/价格上下文消除恒出 `InsufficientData`；修复 `Recovering` 陷阱允许健康走强与跨窗脱离；修复 `core` 为空时 `Diverging.exit` 不可达；全局默认使用 `m3-state-v2`；`member_run_id = None` 时 `independent_evidence` 为 `None`（未知）。
9. **`activity_hhi` 溢出与分母修正（P1）**：先除以总额得占比再平方；无映射成员候选 `core_measure_denominator = 0`；未满锚定返回 `AnchorPending`。
10. **连接池自锁与日期硬墙（P1）**：`outcome_inputs.rs` 在开启 `REPEATABLE READ` 事务前完成祖先解析；解除 `calendar_source.rs` / `outcome_inputs.rs` 的 `2026-07-06..2026-12-31` 硬锁，改为按交易所历史规则版本支持 `2020–2026+`；移除 `build_fingerprint` 与 `mode='exploratory'` 链锁。

## 4. M5 与轻量 M4 / M4-D 交付设计

- **M5（先交付）**：
  - 自动化盘后流水线（`pipeline run-day` / `pipeline catch-up` / `pipeline verify-replay`）：按交易日历驱动直读采集 → M1 → M2 → M3 → 统一发布 `daily_snapshot`（含市场广度/成交额/涨跌停结构摘要、题材榜与多题材解释/角色缓存）。
  - 结构化假设引擎：支持 `AND/OR` 复合条件、三值缺失语义（`supported / weakened / invalidated / unresolved / expired`）、独立价格风险边界与自动盘后重评。
  - 幂等盘后变化提示（`post_close_change`）与影子一致性日志（`shadow_observation`）。
  - REST API（`/api/v2/*`）+ Rust 单镜像内置零 Node 依赖静态 Web 工作台（市场总览 / 题材详情 / 个股详情 / 结构化假设 / 盘后变化与影子监控 / 轻量 M4 实验页）。
- **轻量 M4（后交付）**：
  - 精确时间戳隔离（Purging + 仅在验证/测试起始边界加 Embargo，永不裁剪 `Train` 起始）。
  - 非重叠时间块 / Episode 簇分组（彻底解决并查集全局坍缩）。
  - 确定性 `f64` 学习器：B0–B6（二分类 L2 逻辑回归 + 连续目标 L2 岭回归 + 仅用训练集拟合的稳健 Median/MAD 缩放 + 仅 Tune 选 `λ`）。
  - 独立 Calibration 集 PAV 等渗校准 + 10 箱可靠性/ECE + 快速 `SplitMix64` 簇自助法（1,024 次重采样毫秒级）+ Holm-Bonferroni 校正 + 增量 `holdout_exposure` 账本 + 秒级 Markdown/JSON 报告导出。
- **简化 M4-D**：保守日线长仓成交模拟器（`Decimal` 现金/股数/费用，次日开盘不利滑点 + 成交量占比上限 + 涨跌停/一字板拒单 + T+1，历史规则缺失时显式标记 `unknown` 不伪造可成交性）。
