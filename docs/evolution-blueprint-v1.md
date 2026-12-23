# DX 总体架构演进蓝图（v1.0 定稿）

> 定稿日期：2026-12-23  
> 适用基线：DX v2（Schema `3.0.0`，见 [v2-architecture.md](v2-architecture.md) 与 [trading-charter-v1.md](trading-charter-v1.md)）  
> 核心定位：坚守 **A 股盘后短线复盘与主线追踪终端** 的精简锐利定位，在不破坏 4 表核心、盘后 PIT 安全与纯 Rust 性能边界的前提下，构建**全链路能力矩阵、可对外分发双边界规范、开放 AI/MCP 生态与零返工演进路线**。

---

## 一、顶层原则与六条不可妥协红线

1. **锁定短线复盘终端定位（不引入独立 `backtest` 模块）**：
   - 专注“定环境仓位 → 辨主线排雷 → 定明日盯盘池 → 定期实盘交割体检”闭环；
   - **明确排除**重型撮合回测、因子挖掘、网格优化与自动模拟盘，避免 A 股 10cm 打板场景的“伪可成交偏差”与重蹈 v1（129 表）/ M0–M5（40 表）膨胀覆辙；
   - 研究与风控科学性通过 **Tab 5 风格退化守卫灯 + 开发/CI 侧 `dx audit-pit` 因果门禁 + Tab 6 无状态交割单审计 + `docs/research-ledger.md` 迭代台账** 实现。
2. **严格盘后时点安全（PIT 零未来函数）**：
   - 仅消费盘后已完成日线、收盘后有界分钟微结构及严格 `published_at < as_of` 的终稿新闻；交易日双闸门绝不落盘 `is_trading_day = false` 占位复盘。
3. **4 表精简核心与只追加封存**：
   - 坚持 `schema_identity`、`cls_concept_board`、`news_enrichment`、`daily_brief` 四表核心及 `daily_brief_append_only` 触发器、读时 SHA-256 哈希核验；不引入第二套 Parquet/DuckDB 存储栈或散落 JSON 状态文件。
4. **上游只读与个人隐私零落盘**：
   - 上游行情/新闻库全程强制 `SET default_transaction_read_only = on`；个人交割单体检（`POST /api/v2/charter/audit-ledger`）永久保持纯内存无状态 `Decimal` 计算，零落盘、默认零外发外部模型或 MCP。
5. **诚实缺失与显式降级**：
   - 绝不用 `0` 填充缺失特征，绝不隐式过滤失败/退化样本，绝不静默切换数据源，绝不缓存降级响应。
6. **纯 Rust 确定性与零脚本执行**：
   - 坚持 Rust `edition = "2024"`、`unsafe_code = "forbid"` 与零 Node 嵌入式 Web 终端；绝不在主进程内引入任意第三方 Python/JS 代码 `exec`。

---

## 二、总体目标架构：六角核心 + 能力矩阵 + 对外分发双边界

为支持 `dx` 从“本机个人工具”平滑演进为“可部署给他人/团队使用的标准化系统”，外部依赖必须严格区分 **BYO-Data（对方仅提供原料数据，配套服务由我方提供并适配）** 与 **BYO-Service（对方整体提供外部服务，以标准通信协议解耦）** 两条边界：

```text
                       【部署方的 3 种交付形态】
   ┌────────────────────────┐   ┌────────────────────────┐   ┌───────────────────────┐
   │ 形态 A: BYO-Data        │   │ 形态 B: BYO-Service     │   │ 形态 C: 全套参考栈     │
   │ 对方仅提供原料数据       │   │ 对方整体提供外部服务     │   │ Docker Compose Profiles│
   │ (自有库/CSV/行情或新闻) │   │ (自有新闻/RAG/LLM/推送) │   │ 一键按 L0/L1/L2 拉起   │
   └───────────┬────────────┘   └───────────┬────────────┘   └───────────┬───────────┘
               ▼                            ▼                            │
   ┌────────────────────────┐   ┌────────────────────────┐               │
   │ 边界一: 规范数据契约 v1  │   │ 边界二: 标准通信协议 v1  │               │
   │ • 行情 4+1 逻辑只读视图 │   │ • HTTPS/TLS + Bearer   │               │
   │ • 概念标准 JSON/CSV    │   │ • X-Request-Id + 熔断  │               │
   │ • 原料新闻入库规范      │   │ • PIT 强制参数(before) │               │
   │   ↓ 喂给配套底座服务    │   │ • 异构协议外挂 Sidecar │               │
   │ [managed news-feed/KP] │   │   (零入侵 DX 核心仓)    │               │
   └───────────┬────────────┘   └───────────┬────────────┘               │
               └────────────────────────────┼────────────────────────────┘
                                            ▼
             ┌─────────────────────────────────────────────────────────────┐
             │      DX Core 统一能力矩阵 (11 项原子能力 + Port Traits)      │
             │   每项独立配置: mode = disabled | managed | external         │
             │   统一输出状态: usable | degraded | fallback | disabled      │
             ├─────────────────────────────────────────────────────────────┤
             │  盘后确定性领域引擎 + dx-policy.toml 外部规则(静态冒烟)       │
             │  PostgreSQL 17 (4 表) + LRU / SingleFlight / Pre-Gzip       │
             │  双闸门 Open API + 纯 Rust dx mcp-serve + 多渠道异步推送      │
             │  零 Node 嵌入式 Web 终端 (受控插槽 + 零 eval 合成列 + 状态灯) │
             └─────────────────────────────────────────────────────────────┘
```

---

## 三、11 项全链路能力与依赖矩阵

所有上游依赖（行情、概念、新闻流、RAG 检索、L2 抽取、消息推送）统一收口至单一权威注册表，由 `GET /api/v2/system/capabilities` 对外暴露，前后端统一以 `usable` 为门控真源：

| 分层 | 能力 ID | 级别 | 绑定模式 | 核心观测指标 | 不可用 / 降级时的显式语义 |
| :--- | :--- | :---: | :---: | :--- | :--- |
| **行情层** | `market_daily` | **必需 (L0)** | `managed` / `external` | 连通性、最新交易日 | 交易日门禁拒绝出报并返回明确阻断原因 |
| | `post_close_minute` | 可选 (L0+) | `disabled` / `managed` / `external` | 覆盖率、批拉耗时 | 封板质量/开板/时间轴保留 `None`，绝不填 0 |
| | `aux_short_term` *(预留)* | 可选 | `disabled` / `external` | 龙虎榜/封单额更新日 | 仅隐藏附加列，不影响核心主线判定 |
| **概念层** | `concept_catalog` | **核心 (L0)** | `managed` / `external` | 板块数、最后同步时间 | 超陈旧阈值标黄提示；缺失时退回纯行业视角 |
| | `concept_kp_mirror` | 可选 (L2) | `disabled` / `managed` / `external` | 与远端语料库 hash 差 | 标注“语义题材索引滞后”，防止隐性检索失配 |
| **新闻层** | `news_feed_window` | 可选 (L1) | `disabled` / `managed` / `external` | 生效源、窗口文章数 | 主备切换（如 HTTP → `NEWS_DB`）强制标 `fallback_active` |
| | `news_cdc_stream` | 可选 (L1) | `disabled` / `managed` / `external` | CDC 游标滞后 `lag_s` | 停滞告警，防盘后复盘缺近期富化新闻 |
| **RAG / 语义层** | `rag_theme_member_search` | 可选 (L2) | `disabled` / `managed` / `external` | 可达性、P95 延迟 | 显式退回规则直配并在复盘中披露直配/语义占比 |
| | `rag_similar_news` | 可选 (L2) | `disabled` / `managed` / `external` | 可达性、索引覆盖窗 | 直接门控“相似历史催化”入口（未就绪即置灰提示） |
| | `llm_l2_extract` | 可选 (L2) | `disabled` / `managed` / `external` | 开关、近 24h 降级率 | 退回 L1 权威评分并将降级占比写入 `brief.disclosures` |
| **触达层** | `notify_dispatch` | 可选 (L1+) | `disabled` / `external` | 最近投递状态与失败数 | 独立异步队列，推送失败绝不影响复盘落盘 |

### 渐进式部署阶梯（`L0 → L1 → L2`）
- **`L0` 最小可运行核心**：仅需 `market_daily` + `concept_catalog`（其余显式 `disabled`），5 分钟即可完整运行盘后复盘、3 灯环境、连板梯队、纯行情排雷、多日轮动、记分卡与无状态交割单体检。
- **`L1` 新闻催化与主动推送版**：叠加 `news_feed_window` / `news_cdc_stream` + `notify_dispatch`，解锁 L1 权威评分、10 日政策背书衰减与 21:00/T1T2 飞书企微推送。
- **`L2` 全功能语义版**：叠加 `concept_kp_mirror` + `rag_*` + `llm_l2_extract`，解锁混合重排题材关联、30 日新颖度查重、L2 门控抽取与历史相似催化。

---

## 四、外部适配规范：BYO-Data vs. BYO-Service 与私有耦合清理

### 4.1 边界一：BYO-Data 规范数据契约 v1（仅提供数据）
1. **`dx-market-contract v1`**：定义 4 张只读逻辑视图（`v_dx_trading_days`、`v_dx_stock_info`、`v_dx_stock_daily`、`v_dx_index_daily`）+ 1 张可选 `v_dx_stock_minute`，硬锁定原始价 + 复权因子、成交额（元）、成交量（股）、标准代码（`000001.SZ`）与北京时间。PG/ClickHouse 用户建薄 SQL 视图零代码接入；文件/HTTP 数据源挂独立 Data Adapter Sidecar。
2. **`dx-concept-contract v1`**：标准概念谱系 JSON/CSV，经 `dx concepts-import` 幂等入库（记录成员 `first_seen_at / removed_at` 生命周期，并在 `daily_brief` 封存当日上榜概念快照，在 4 表框架下逐步消除静态词典前视偏差）。
3. **`dx-news-ingest v1`**：定义最小新闻入库字段（`public_id`、`source`、`published_at` RFC 3339、`title`、`content`、`level`、`primary_topic`），喂给我方 Compose Profile 配套的 `news-feed-service` + `knowledge-platform`。

### 4.2 边界二：BYO-Service 标准通信协议 v1（整体提供服务）
- **统一传输基线**：复用已有 `rustls` 构建唯一出站 HTTP 传输层，支持 `https://`、`Authorization: Bearer` / `X-API-Key`、`X-Request-Id` 透传、Keep-Alive 连接池、按服务独立超时/熔断重试（408/429/5xx 重试，400/401/403/404 立即失败）及凭据脱敏。
- **4 份版本化协议**：
  - `NewsFeed v1`：窗口拉取与可选游标增量流，严禁缺失时间伪造 `now()`；
  - `SemanticSearch v1`：统一返回归一化 `relevance_score ∈ [0.0, 1.0]`；历史相似新闻强制携带 `before: RFC3339`，严禁返回 `published_at >= before`；
  - `EventExtract v1`：受限 JSON Schema，禁多空预测字段，DX 端强校验失败即降级 L1；
  - `MarketRead v1` *(可选 HTTP 行情替代直连 SQL)*：显式声明 `pct_unit` 与复权口径。
- **防腐原则**：凡第三方服务与标准协议不一致，一律在外部通过轻量 Adapter Sidecar 翻译，绝不污染 `dx` 核心仓。

### 4.3 必须提前剥离的 4 处现存源码私有耦合
1. `src/infrastructure/knowledge_gateway.rs`：移除仅限 `http://` 限制，补齐 TLS/Auth/熔断；将 `knowledge-platform` 私有的 `409 Conflict` 重试与 68 字符截断封装进独立 `KnowledgePlatformV2Adapter`。
2. `src/infrastructure/news_enrichment.rs`：解除对 TEI 原始 `rerank_logit` 与 `sigmoid_score` 的直接依赖，领域层统一消费归一化 `[0, 1]` 分数。
3. `src/infrastructure/source_database.rs` 及 5 处行情查询模块：收口散落 `ifind_db` 原始 SQL 为 `PgMarketViewProvider`，清理本地 `EXTERNAL_DB_PASSWORD` 的 `$$ -> $` 私有转义约定，并收口 `src/infrastructure/daily_brief/runner.rs` 内的临时连接池/客户端。
4. `scripts/sync-public-concepts.py`：降级为众多可选采集适配器之一，由 `dx concepts-import` 接管标准入库与镜像触发。

### 4.4 契约一致性验收工具：`dx verify-deps`
部署方完成数据视图或外部服务配置后，运行 `dx verify-deps` 自动逐项体检：
- 校验行情代码、交易日连续性、复权因子、单位与零未来日期；
- 校验新闻时间窗闭合性与 RFC 3339 时区解析；
- **实测外部 RAG 服务 PIT 红线**：传入历史 `before` 时间戳，只要返回任意 `published_at >= before` 的文章立即红灯拦截；
- 校验 L2 Schema 合规性、超时降级与推送 Dry-run。

---

## 五、零返工依赖拓扑推进路线（Wave 0 → Wave 3）

严格遵循**“先护栏 → 再底座 → 再契约 → 最后并行上外设功能”**的依赖顺序，避免重复造 HTTP 客户端、两轮拆配置/连接池、或开放外部 API/MCP 后被迫破坏 DTO 兼容：

```text
Wave 0: 止血基线 + PIT 安全网 (1 周)
  ├── 修复 5 项源码实测缺陷:
  │     • src/web/js/sentiment.js:387 renderRankList() -> renderConceptRank()
  │     • src/domain/scorecard.rs:335,862 改用日期感知 approx_limit_threshold_on
  │     • src/infrastructure/daily_brief/queries.rs:230 legacy_rot_meta_cache 改 LruCache
  │     • src/infrastructure/database.rs:59 显式补全 test_before_acquire(true)
  │     • src/web/js/audit.js & daily.js 补齐 AbortController + reqSeq
  ├── 删除 src/web/js/watchlist.js 重复筛选逻辑(后端单一事实源)，渲染 emerging_clues 与 disclosures
  └── 前置上线 dx audit-pit (未来截断 + 未来扰动 + 重复性对照测试门禁)、compose.yaml healthcheck 与 docs/research-ledger.md
      ▼
Wave 1: 冻结三大基础设施底座 (2 周)
  ├── 配置一次拆清两份:
  │     • dx-deploy.toml (11 项能力 disabled|managed|external 绑定、URL/鉴权/超时/熔断)
  │     • dx-policy.toml (热度权重/3灯/盯盘/宪章 Stage 参数 + 零 I/O 静态冒烟 + policy_version/sha256)
  ├── 建唯一出站 HTTP 传输层 (rustls TLS + Keep-Alive + Auth + X-Request-Id + 熔断重试 + 凭据脱敏)
  ├── 抽 Port Traits + 剥离 4 处私有耦合 + 收口全部托管连接池
  └── 上线 GET /api/v2/system/capabilities + 顶部状态灯，验证 L0 最小启动闭环
      ▼
Wave 2: 一次锁死数据与外部协议契约 (1–2 周)
  ├── 冻结 Data Contract v1 与 Wire Protocol v1，上线 dx verify-deps 契约验收工具
  ├── 4 表兼容数据契约演进:
  │     • cls_concept_board 成员生命周期时间戳 + daily_brief 固化上榜概念快照
  │     • brief_json 归一化 boards_by_code 瘦身 (体积降 >= 40%)
  │     • 区间感知版本探针 max_ingested_through(end_date)
  └── 定型对外稳定 CompactDailyBriefSummary 等精简 DTO
      ▼
Wave 3: 上层高价值功能零耦合并行落地 (按急迫度自由排先后，互不返工)
  ├── 轨道 A (主动触达): 飞书交互卡片 / 企微 UTF-8 4096B 截断 / Webhook 异步推送 (21:00 复盘 + T1/T2 催化 + 冷却/边沿复位)
  ├── 轨道 B (AI & Open API): 双闸门 Scoped Open API + 自动 /api/v2/openapi.json?tier=a + 纯 Rust dx mcp-serve (8 个 compact 工具，隔离交割单)
  ├── 轨道 C (复盘科学度): Tab 5 风格退化守卫灯 (近 30~60 日 vs 2 年基线，缺数封顶观察) + 3 灯环境切片 + 2 日情绪确认提示
  └── 轨道 D (轻量 UX & 扩展维度): 零 Node 受控插槽 + 250 行零 eval 显示表达式与合成列 + URL/LocalStorage 持久化 + 交互式 K 线 + 事实驱动 AI 简评/交割教练(非对称 HITL + 禁预测护栏) + 龙虎榜/封单额只读扩展接入
```

### 交付验收底线
- 每个 Wave 合并前均必须完整通过 `bash scripts/check.sh`（JS/Python 语法校验、`cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked --lib`、`bash scripts/test-db.sh`）。
- 任何性能或缓存改动均须附冷/热延迟、压缩后响应体积与关键 SQL `EXPLAIN (ANALYZE, BUFFERS)` 实测结果验收。
