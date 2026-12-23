# DX v2（Schema 3.0.0）系统架构与核心执行逻辑

> 更新日期：2026-12-23  
> 规范参考：本文件描述 DX v2 当前 Rust 实现的模块落位与运行机制；语言无关的通用系统架构与跨服务协议规范见 [docs/rfc/README.md](rfc/README.md)（`RFC-0001`–`RFC-0012`）。

---

## 1. 整体架构、11 项能力矩阵与对外双边界

DX 采用六角防腐架构，将全部外部依赖收敛至 **11 项原子能力**（`market_daily`、`post_close_minute`、`aux_short_term`、`concept_catalog`、`concept_kp_mirror`、`news_feed_window`、`news_cdc_stream`、`rag_theme_member_search`、`rag_similar_news`、`llm_l2_extract`、`notify_dispatch`），严格区分 **BYO-Data（仅提供原料数据）** 与 **BYO-Service（整体提供外部服务）** 两条集成边界：

```text
  BYO-Data (规范数据契约)                      BYO-Service (标准通信协议 v1)
  ┌──────────────────────────────┐            ┌────────────────────────────────────┐
  │ 只读行情 SQL 视图             │            │ MarketRead v1 / NewsFeed v1        │
  │ • legacy_ifind 或             │            │ SemanticSearch v1 / EventExtract v1│
  │   dx_contract_v1 (4+1 视图)  │            │ OpenAI 兼容 LLM / 飞书·企微·Webhook │
  │ 概念目录标准 JSON/CSV 导入    │            │ 统一 OutboundHttpClient (rustls)   │
  └──────────────┬───────────────┘            └──────────────────┬─────────────────┘
                 │ MarketSqlProfile (只读)                        │ TLS/Auth/熔断重试
                 ▼                                               ▼
  ┌────────────────────────────────────────────────────────────────────────────────┐
  │                 DX Core：双层配置 + 11 项能力矩阵 + Port Traits                 │
  │   dx-deploy.toml (部署/Provider/鉴权)   +   dx-policy.toml (策略权重/3灯/宪章)   │
  ├────────────────────────────────────────────────────────────────────────────────┤
  │  • app (:18080)       /api/v2/* + Scoped Open API + 内置零 Node 6-Tab Web 终端  │
  │  • brief-scheduler    交易日 21:00 Asia/Shanghai 盘后复盘生成 + 异步推送守护     │
  │  • news-enricher      15s 轮询 CDC 消费与语义新闻富化守护                        │
  │  • dx mcp-serve       本机 stdio MCP 协议桥（默认隔离个人交割单）                │
  └────────────────────────────────────────┬───────────────────────────────────────┘
                                           ▼
                         dx_v2 (PostgreSQL 17 · 4 表精简模型)
             schema_identity | cls_concept_board | news_enrichment | daily_brief
```

### 1.1 双层配置与集中枚举目录
* **部署拓扑配置**（`src/infrastructure/deploy_config/`，模板 [../config/dx-deploy.example.toml](../config/dx-deploy.example.toml)）：集中解析 `DX_DEPLOY_CONFIG` 与环境变量覆盖，声明部署档位（`DeployProfile`）、11 项能力模式（`CapabilityMode`）与合法 Provider（`CapabilityProvider`，受 `CapabilityId::allowed_providers()` 白名单校验）、行情视图协议（`MarketSqlProfile`: `legacy_ifind` / `dx_contract_v1`，视图脚本见 [../deploy/sql/ifind_to_dx_views.sql](../deploy/sql/ifind_to_dx_views.sql)）、出站鉴权/超时/熔断、推送渠道（`NotificationChannelKind`）、Open API 令牌、LLM 与归一化封存开关。
* **业务策略配置**（`src/domain/policy_config.rs`，模板 [../config/dx-policy.example.toml](../config/dx-policy.example.toml)）：集中管理 5 维热度权重、3 灯相对体制阈值、盯盘过滤时间/换手与宪章风控阈值，支持零 I/O 静态冒烟校验（`dx policy-check`）并计算 `policy_version` + `policy_sha256` 写入响应与前端动态消费。
* **枚举与配置自省**：`dx policy-check --describe` 与 `GET /api/v2/system/config-schema` 统一输出所有可枚举配置值与说明。
* **收敛护栏**：单元测试永久锁定 `src/infrastructure/market_provider/` 之外禁止硬编码 `public.*` 行情表名、`src/infrastructure/deploy_config/` / `policy_config.rs` / `source_database.rs` 之外禁止散落 `std::env::var` 读取。

---

## 2. 4 表精简数据模型、归一化封存与分层缓存

迁移文件仅保留 `migrations/0001_lean_schema.sql`、`0002_sentiment_summary.sql` 与 `0003_perf_indexes.sql`：

1. **`schema_identity`**：单行护栏，强校验 `schema_family = 'dx-v2'`、`schema_version = '3.0.0'`。
2. **`cls_concept_board`**：存储约 400+ 个细粒度概念板块及成分股 JSON（含 `is_core`、`weight`、`assoc_desc`、`content_hash` 及成员双时态生命周期字段 `first_seen_at` / `removed_at`）。既支持通过 `dx concepts-import` 导入标准 JSON/CSV，也保留 `scripts/sync-concepts-pipeline.sh` 作为财联社采集适配器。
3. **`news_enrichment`**：`news-enricher` 守护进程经由 `DxDeployConfig` 消费新闻流 CDC Outbox，对每条终稿新闻执行规则直配 + `SemanticSearch v1` 混合重排 + `EventExtract v1` 门控 L2 结构化事件抽取，以 `public_id` 幂等落盘并附带 `content_hash` 与 `published_at` 时点索引。
4. **`daily_brief`**：
   * **只追加不变性**：由单一触发器 `daily_brief_append_only` 强制禁止 `UPDATE` / `DELETE`（SQLSTATE `55000`），同日重算通过不同 `revision_key` 追加新版本。
   * **交易日双闸门**：写端通过 `evaluate_trading_session_gate` 拒绝周末、法定休市日及当日日线尚未落盘的盘中时段；所有读路径统一过滤 `WHERE is_trading_day = true`。
   * **归一化瘦身封存（向后兼容）**：写路径支持按 `storage.normalize_brief_json = true` 将多个视图重复嵌套的板块详情归一化为 `boards_by_code` 字典，读路径透明反归一化并严格校验封存 `content_hash`。
   * **零 TOAST 读路径与多层缓存（`src/infrastructure/cache.rs`）**：
     - 响应级有界真 LRU 缓存（预编码 `plain + gzip` 字节 + 按 key 单飞去重 `singleflight`，绝不缓存降级值）；
     - 区间感知版本探针 `max_ingested_through(end_date)`，避免非当日写入击穿历史区间缓存；
     - 按不可变 `daily_brief.id` 缓存每交易日的记分卡摘要与环境分类（`scorecard_day_cache`，容量 `3000`），配合零磁盘溢出的纯标量 Stage 1 查询，并在窗口与 `regime` 切换间复用全量行情超集缓存（`scorecard_bars_cache`）；
     - 服务启动后异步执行 3 阶段预热（Phase 1：股票目录与列表；Phase 2：最新复盘、25 日轮动与默认记分卡；Phase 3：全量历史记分卡，最大 `2500` 日，覆盖 2020-02 至今），消除首次访问冷毛刺并实现跨窗口/跨体制毫秒级响应。

---

## 3. 核心领域引擎与开放生态

### 3.1 异步新闻富化与 L1/L2 权威催化评分（`news_enrichment.rs`、`news_scoring.rs`）
* **规则直配 + 语义重排**：优先按概念别名与上市日期边界确定性匹配；重点时段与 A/B 级电报调用语义检索端口补充隐性题材关联，领域层统一消费归一化 `[0.0, 1.0]` 相关度分数。
* **L1 五级权威分级与衰减**：区分 `T1 顶层定调 (5.0)`、`T2 部委政策 (3.0)`、`T3 硬事实/订单/业绩 (1.8)`、`T4 常规/澄清 (0.5)` 与摘要拼盘降权 (`0.2`)；对同板块重复报道递减求和，并计算 **10 个交易日回溯 + 5 日半衰期**的政策背书衰减分。
* **L2 门控结构化抽取**：仅抽取 `authority_tier`、`horizon`、`novelty`、`notice_flag` 与客观 `reason`（严禁预测多空方向）；抽取异常时显式降级 L1 并在 `disclosures` 披露。

### 3.2 盘后日线与有界分钟微结构（`microstructure.rs`）
* 仅在收盘后针对候选标的按优先级分批拉取 `stock_minute` 计算首封/终封时间、开板次数、尾盘占比、反拉幅度、分时均价承接率、水下时长、封板质量与角色标签；分钟能力关闭或缺失时全部保留 `None`。

### 3.3 5 维动态题材资金归因与双线共振（`domain/daily_brief/builder.rs`）
* 综合当日新闻直驱、纯血同侪反污染、首封分钟时间近邻因果、板块核心/连板权重判定唯一主驱主线 `primary_theme`，在满足独立共振条件时标出 `co_themes` 与 `dual_resonance`；无板块合力时诚实归类为 `独立逻辑`。

### 3.4 5 维板块热度、白盒排雷与主线族去重（`domain/daily_brief/heat_and_sentiment.rs`）
* **5 维热度分（`0–100`，显式标注未校准）**权重与阈值完全由 `dx-policy.toml` 驱动；
* **白盒排雷（`BoardTrapAnalysis`）**输出 `clean` / `caution` / `healthy_divergence` / `trap_warning` 及高标分歧并列证据；
* **独立主线族去重（`MainlineFamily`）**避免同源子母概念占满明日盯盘池。

### 3.5 短线情绪周期、异动监控与暗线萌芽（`heat_and_sentiment.rs`、`anomaly.rs`、`darkline.rs`）
* **6 阶段情绪状态机**（`冰点 / 退潮核按钮 / 震荡轮动 / 修复升温 / 主升活跃 / 高潮分歧`）+ 跨日拐点 + 2 日持续确认提示；
* **10 日/30 日严重异动偏离与明日安全空间**（`anomaly.rs`）；
* **探索性暗线萌芽**（`darkline.rs`），显式标注探索性线索并在前端透明呈现。

### 3.6 三灯相对体制门控、明日盯盘与昨日兑现（`macro_lights.rs`、`watchlist.rs`）
* 按 [trading-charter-v1.md](trading-charter-v1.md) 计算 60 日相对量能灯、120 日滚动情绪位置×方向灯、1% 主线占比灯，全部阈值读取生效 `dx-policy.toml`；
* 后端单一事实源生成 `charter_guidance`、`next_day_watchlist`（含白盒 4 灯审美体检、辨识度档案与防守锚）及 `prev_day_reconciliation`（「昨日盯盘 → 今日兑现」）。

### 3.7 多日轮动、滚动后验退化守卫、个股透视与交割体检
* **主线轮动**：基于行内 `rotation_summary` 计算多日热度矩阵与天数加权一日游/电风扇标记。
* **滚动 PIT 记分卡与风格退化守卫（`domain/scorecard.rs`）**：使用日期感知涨跌停阈值 `approx_limit_threshold_on`（修正 2020-08-24 创业板改革前口径），支持按 3 灯体制切片（`all/attack/thermometer/defense`），并对比近窗（30~60 日）与长期基线输出风格退化守卫灯。
* **个股透视（`infrastructure/stock_xray.rs`）**：支持 SQL 与 `MarketRead v1` 双路径，返回 60 日 K 线、细粒度概念、权威催化与历史上榜主线，前端提供滚轮缩放/拖拽/十字准星交互式 K 线。
* **无状态交割单体检（`domain/ledger_audit.rs` + `infrastructure/ledger_audit.rs`）**：纯内存 `Decimal` 核算，只读对齐行情，输出 Stage 1/2/3 晋级闸门、实盘/合规双线净值与破戒明细。

### 3.8 开放生态、主动触达、PIT 自审计与轻量前端扩展
* **Scoped Open API 与本机 MCP 桥（`api/open_gateway.rs`、`api/openapi.rs`、`infrastructure/mcp_server.rs`）**：支持双层令牌（Tier A 只读 / Tier B 扩展）、`/api/v2/openapi.json?tier=a|b` 动态导出、精简稳定 DTO（`/api/v2/daily-brief/compact`）与纯 Rust stdio `dx mcp-serve`（默认物理隔离个人交割单）。
* **事实驱动 AI 辅助（`infrastructure/ai_assistant.rs`）**：`POST /api/v2/ai/brief-commentary` 提供 NDJSON 流式复盘简评（硬护栏禁预测多空）；`POST /api/v2/ai/ledger-coach` 强制经 `/confirm-token` 非对称二次确认（HITL）后方可外发脱敏纪律摘要。
* **多渠道异步推送（`domain/notify.rs`、`infrastructure/notify.rs`）**：支持飞书交互卡片、企微（UTF-8 ≤4096B 安全截断）与通用 Webhook，内置冷却与边沿复位状态机，推送失败绝不影响复盘落盘。
* **PIT 自审计与契约验收（`domain/pit_audit.rs`、`infrastructure/verify_deps.rs`）**：`dx audit-pit` 执行未来截断、未来扰动与可重复性因果测试；`dx verify-deps` 逐项验证上游视图/服务及外部 RAG 的 PIT 截断红线；研究迭代记录于 [research-ledger.md](research-ledger.md)。
* **轻量前端定制（`src/web/js/*`）**：零 Node 嵌入式终端提供受控视图插槽与零 `eval` 显示表达式引擎，支持用户通过界面可视化创建/编辑/持久化自定义合成列。

---

## 4. 源码模块映射（模块化目录结构，所有 `.rs` / `.js` / `.css` 文件均 `<= 500` 行）

| 路径 | 职责 |
|---|---|
| `src/domain/daily_brief/` | `types/`、`builder/`（14 阶段流水线）、`heat_and_sentiment/`、`macro_lights/`、`watchlist/`、`compact/`、`markdown.rs`、`tests/` |
| `src/domain/policy.rs` & `policy_config.rs` | 业务策略参数模型、静态冒烟校验、指纹生成与前端动态策略载荷 |
| `src/domain/microstructure/` | 收盘后分钟线微结构提取（封板质量、炸板次数、尾盘偷袭、换手健康与角色标签） |
| `src/domain/anomaly/` & `darkline/` | 10 日 / 30 日严重异动安全空间与探索性暗线萌芽发现 |
| `src/domain/market_catalog/` | 证券主数据、概念词典、别名边界匹配与申万行业映射 |
| `src/domain/news_enrichment.rs` & `news_scoring/` | 异步新闻富化、L1 五级权威度评分、跨日政策衰减与 L2 合并护栏 |
| `src/domain/scorecard/` & `pit_audit/` | 滚动严格 PIT 记分卡、风格退化守卫与运行时 PIT 因果自审计 |
| `src/domain/ledger_audit/` | 纯 Rust `Decimal` 交割单闭环还原、行为纪律审计与三级扩仓闸门 |
| `src/domain/notify/` | 多渠道推送事件模型、冷却与边沿复位防骚扰状态机 |
| `src/infrastructure/deploy_config/` | 唯一部署配置与环境变量解析层（`types` / `loader` / `schema` / `tests`） |
| `src/infrastructure/capability_matrix/` | 11 项全链路能力状态聚合与健康探测 |
| `src/infrastructure/http_client/` & `ports.rs` | 统一出站安全 HTTP 客户端（`url_auth` / `transport`）与六角端口 Trait |
| `src/infrastructure/market_provider/` & `source_database.rs` | 唯一行情表名映射（`sql_profile`）、`MarketRead v1` 客户端（`http_client`）与只读上游连接池 |
| `src/infrastructure/cache.rs` & `store.rs` | 有界真 LRU / SingleFlight / 预压缩字节缓存、不可变旧行缓存与 3 阶段启动预热 |
| `src/infrastructure/daily_brief/` | `loaders.rs`、`queries/`（轮动/记分卡/详情/旧行兼容）、`runner/`（持久化/交易日门禁/回填/守护） |
| `src/infrastructure/news_enrichment/` & `knowledge_gateway/` | CDC 增量富化消费者（`daemon` / `enricher`）与 `NewsFeed` / `SemanticSearch` / `EventExtract` 适配器 |
| `src/infrastructure/stock_xray/` & `ledger_audit.rs` | 个股搜索/目录缓存/K 线透视（`catalog` / `kline` / `types`）与交割单只读行情对齐服务 |
| `src/infrastructure/concepts_import.rs` & `verify_deps/` | 标准概念谱系导入器与 `dx verify-deps` 契约/PIT 验收器（`db_checks` / `service_checks` / `runner`） |
| `src/infrastructure/notify.rs` & `ai_assistant/` & `mcp_server/` | 多渠道推送投递、NDJSON AI 简评/HITL 教练（`hitl` / `deterministic` / `streaming`）与 stdio MCP 协议服务（`bridge`） |
| `src/api/v2/` & `open_gateway/` & `openapi.rs` | `/api/v2/*` 路由（`assets` / `brief_handlers` / `ai_handlers`）、Scoped Open API 网关（`rules` / `tokens` / `middleware`）与 OpenAPI 3.1 生成 |
| `src/web/` | 嵌入式零 Node 6-Tab Web 终端（`index.html`、`css/01..09-*.css`、21 个有序模块化 `js/*.js`） |
| `tests/workbench/` | 独立 PG 17 端到端集成测试（`main` / `seed` / `verify_core` / `verify_gateway_ai`） |
