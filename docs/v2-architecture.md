# DX v2（Schema 3.0.0）系统架构与核心执行逻辑

> 更新日期：2026-12-21  
> 基线与演进：v1 原始 129 表基线保留在 Git tag `v1-pre-refactor-baseline`；2026-12-07 v2 初稿曾规划 40 表 M0–M5 平台；2026-12-08 起进一步收敛为**现行 4 表盘后短线复盘与主线追踪终端（`schema_version = 3.0.0`）**，聚焦日常盘后实战复盘、多日轮动、样本外信号后验与个人交易纪律闭环。

---

## 1. 整体架构与跨服务边界

```text
  上游数据源（外部只读）                     协作基础服务（本机容器化）
  ┌─────────────────────────┐          ┌──────────────────────────────────┐
  │ ifind_db (PostgreSQL)   │          │ news-feed-service (:18040)       │
  │ 只读: tradingdays       │          │ 财联社终稿新闻 + CDC Outbox      │
  │      stock_info / daily │          └───────────────┬──────────────────┘
  │      index_daily        │                          │ HTTP 增量拉取
  │      stock_minute(盘后) │          ┌───────────────▼──────────────────┐
  └────────────┬────────────┘          │ knowledge-platform (:18090)      │
               │ SQL 只读              │ search-engine-rs (:18030) + PG18 │
               │                       │ Qdrant (:18083) + TEI 编码/重排  │
               │                       │ 语料: news / cn_themes / members │
               │                       └───────────────┬──────────────────┘
               ▼                                       │ 混合检索 / L2抽取
  ┌────────────────────────────────────────────────────▼──────────────────┐
  │                      DX v2 单镜像 Rust 服务集群                        │
  │  • app (:18080)          HTTP /api/v2/* + 内置零 Node 6-Tab Web 终端   │
  │  • brief-scheduler       交易日 21:00 Asia/Shanghai 盘后复盘生成守护   │
  │  • news-enricher         15s 轮询 CDC 消费与语义新闻富化守护           │
  └────────────────────────────────────┬──────────────────────────────────┘
                                       ▼
                        dx_v2 (PostgreSQL 17 · 4 张表)
           schema_identity | cls_concept_board | news_enrichment | daily_brief
```

核心职责切分：
* **DX 不重复造搜索引擎与爬虫**：新闻采集由 `news-feed-service` 负责，向量索引/BM25/重排/LLM 结构化提取全部通过 `knowledge-platform (18090)` 公共 HTTP 契约调用；
* **DX 专注盘后金融领域计算与呈现**：行情特征、微结构、题材动态归因、情绪周期、排雷、滚动后验与交割纪律审计全部在纯 Rust 领域层确定性执行。

---

## 2. 4 表精简数据模型与读路径性能优化

迁移文件仅保留 `migrations/0001_lean_schema.sql` 与 `migrations/0002_sentiment_summary.sql`：

1. **`schema_identity`**：单行护栏，强校验 `schema_family = 'dx-v2'`、`schema_version = '3.0.0'`。
2. **`cls_concept_board`**：存储约 400+ 个财联社细粒度概念板块及成分股数组（含 `is_core`、`weight`、`assoc_desc`、`content_hash`）。通过 `scripts/sync-public-concepts.py` 定期抓取（对 `SEED_SUPPLEMENTAL_PLATES` 如 `海南 cls80013` 免除常规地域过滤），再经 `scripts/sync-concepts-to-kp.py --changed-only` 增量镜像到 `knowledge-platform` 的 `cn_themes` 与 `cn_theme_members` 语料库。
3. **`news_enrichment`**：`news-enricher` 守护进程消费 `news-feed-service` CDC Outbox，对每条终稿新闻结合规则词典直配 + `knowledge-platform` 混合重排 + 门控 L2 结构化事件抽取，以 `public_id` 幂等落盘并附带 `content_hash` 与 `published_at` 索引。
4. **`daily_brief`**：
   * **只追加不变性**：由单一触发器 `daily_brief_append_only` 强制禁止 `UPDATE` / `DELETE`（SQLSTATE `55000`），同日重算通过不同 `revision_key` 追加新版本。
   * **交易日双闸门**：写端通过 `evaluate_trading_session_gate` 拒绝周末、法定休市日及当日日线尚未落盘的盘中时段；读端 `list_daily_briefs`、`get_daily_brief`、`get_mainline_rotation_as_of`、`get_signal_scorecard` 与 `stock_xray` 统一过滤 `WHERE is_trading_day = true`。
   * **零 TOAST 毫秒读**：表上冗余标量字段（`up_count` / `down_count` / `limit_up_approx_count` / `total_amount_billion_cny` / `top_concept`）以及两个精简行内 JSONB 列——`rotation_summary`（前排主线紧凑矩阵与龙头摘要）和 `sentiment_summary`（情绪周期标量指标 + 滚动后验日摘要）。列表、25 日轮动与 2~4 年滚动记分卡均无需解压数十 MB 的 `brief_json` TOAST 列，冷读亚秒、热读毫秒级。

---

## 3. 核心领域引擎执行逻辑

### 3.1 异步新闻富化与 L1/L2 权威催化评分（`news_enrichment.rs`、`news_scoring.rs`）
* **规则直配 + RAG 混合重排**：优先通过概念词典别名与个股上市日期边界做确定性匹配；对重点时段（盘后晚间及 A/B 级电报，自动跳过复盘摘要类拼盘稿）调用 `knowledge-platform` 混合检索 + TEI 重排补充隐性题材与产业链标的关联。
* **L1 五级权威分级与衰减**：按信源层级区分 `T1 顶层定调 (5.0)`、`T2 部委政策 (3.0)`、`T3 硬事实/订单/业绩 (1.8)`、`T4 常规/澄清 (0.5)` 及摘要拼盘降权 (`0.2`)；对同板块重复报道采用递减求和防止刷屏虚高，并计算 **10 个交易日回溯 + 5 个交易日半衰期**的**跨日政策背书衰减分**。
* **L2 门控结构化事件抽取**：对高优先级催化调用 `/v2/extract` 抽取 `authority_tier`、`horizon`（时间久期）、`novelty`（新颖度）、`notice_flag`（澄清/监管/外部压制客观标记）与 `reason`（**严格禁止预测多空涨跌方向**）。

### 3.2 盘后日线与有界分钟微结构（`microstructure.rs`）
* 仅在当日收盘后、针对涨停/触板/强势候选标的按业务优先级排序并分批（240 只/批）拉取 `ifind_db.public.stock_minute` 计算客观日内微结构：
  * 首封时间 `first_seal_time`、终封时间 `last_seal_time`、开板次数 `open_board_count`（含分钟内 `low < 涨停价` 瞬开回封）；
  * 尾盘成交占比 `late_session_amt_ratio`、盘中低点反拉幅度 `intraday_rebound_amp`、分时均价承接率 `vwap_support_ratio` 与水下运行时长占比 `underwater_time_ratio`；
  * 封板质量分类（一字顶板 `one_word` / 早盘硬封 `early_iron` / 盘中稳封 `mid_steady` / 分歧回封 `re_sealed_divergence` / 尾盘偷袭或回封 `late_raid`）、换手健康度（`健康换手` / `爆量分歧`）及个股角色标签（`空间龙` / `容量中军` / `弹性先锋` / `尾盘偷袭`）。
* 所有微结构均严格在盘后 `as_of` 生成，不回填至盘中时间。

### 3.3 5 维动态题材资金归因与双线共振（`daily_brief.rs`）
解决“一只股票同时属于多个概念，当天究竟是被哪条主线资金拉起”的问题，综合 5 项盘后客观证据为每只涨停/强股归属唯一主驱主线 `primary_theme`，并在满足条件时识别独立双线共振 `co_themes`：
1. **当日新闻直驱**：该股或所属概念存在直接匹配的盘中/隔夜催化证据；
2. **纯血同侪反污染**：优先参考仅属于单一主线的“纯血股”涨停密度，避免热门宽泛标签（如泛汽车、国企改革）靠跨界重合股虚增权重；
3. **交易分钟时间近邻因果**：对比该股首封时间与各候选板块纯血先锋的首封时间差，识别真正同步共振拉升的资金群体（剔除上午封板却归因到下午 14:48 尾盘板块的伪关联）；
4. **板块核心与连板锚定权重**：结合板块热度、容量与连板身位权重；
5. **双线共振判定**：当次优独立概念本身同样具备强同侪共振与相近驱动强度（非母子重合家族）时，显式标出 `co_themes` 与 `theme_evidence = "dual_resonance"`；若无板块合力则诚实归类为 `独立逻辑`，且在板块盯盘清单中剔除被其他主线拉动的跨界借壳股。

### 3.4 5 维板块热度、排雷检测与主线族去重（`daily_brief.rs`）
* **5 维截面热度分（`0–100`，显式标注为探索性未校准指标）**：资金加权相对大盘偏离（25%）+ 放量吸金与大票活跃度（25%）+ 龙头 5 日高度与涨停梯队（25%）+ 高位收盘承接韧性（15%）+ L1/L2 消息催化权重（10%）。
* **白盒排雷检测（`BoardTrapAnalysis`）**：识别高炸板率、冲高回落资金占比过高、抢跑兑现（`front_run_dump`）、尾盘偷袭（`late_raid_pulse`）、熊市 20 日线下反抽、纯微盘无容量脉冲与仅软新闻驱动，综合输出 `clean` / `caution` / `healthy_divergence`（主线分歧·盯承接）/ `trap_warning`；当板块内存在 ≥3 板非 ST 高标同时后排出现分歧时，标记 `high_streak_divergence` 并列呈现正反证据。
* **独立主线族去重（`MainlineFamily`）**：将成分股高度重叠的同源概念（如子分支与母题材）归并为独立主线家族，避免明日盯盘清单被同一条主线占满。

### 3.5 短线情绪周期、异动监控与暗线萌芽（`daily_brief.rs`、`anomaly.rs`、`darkline.rs`）
* **6 阶段情绪状态机（`classify_sentiment_stage`）**：综合非 ST 涨停数、最高连板高度、昨日涨停次日溢价与收盘收益、1 进 2 晋级率、炸板率、大面家数与全市场红盘率，输出 `冰点` / `退潮核按钮` / `震荡轮动` / `修复升温` / `主升活跃` / `高潮分歧` 及跨日情绪拐点 `inflection_node`。
* **10 日 / 30 日严重异动监控（`anomaly.rs`）**：按交易所对应基准指数计算精确滚动偏离度与明日涨停安全空间 `next_day_headroom`，标记 `imminent` / `triggered`。
* **探索性暗线萌芽（`darkline.rs`）**：从当日未进入主线前排的涨停/强股中，基于近 3 交易日新闻共现、细分冷门概念与业务描述聚类发现早期暗线线索，显式标注探索性并区分可换手载体与全一字观望。

### 3.6 交易宪章仓位映射、执行卡、审美体检与明日盯盘自选（`daily_brief.rs`、`api/v2.rs`）
* **单一事实源派生字段**：`/api/v2/daily-brief/latest` 在保留已封存 `brief_json` 及其 `content_hash` 不变的前提下，于响应顶层附加 `charter_guidance`、`next_day_watchlist`（含次日涨跌停参考价、异动触发价、`ma5_px`、`today_low_px` 防守锚、白盒 4 灯审美检查 `共振/主动/承接/无雷` 与近 20/60 日客观辨识度档案 `高记忆老龙/近期熟脸/新面孔`）及 `prev_day_reconciliation`（「昨日盯盘 → 今日兑现」闭环摘要）。
* **明日重点盯盘（`build_next_day_watchlist_full`）**：从最多 3 条独立排雷稳健主线中提炼**最多 12 只**标的（每条主线最多 3 只强封核心 + 1 只 `10cm 首板备选`）：`风向锚`（≥2 板一字或异动高标，只看不追）、`主力盯盘`（剔除 14:15 后尾盘/回封、≥3 次开板烂板、爆量分歧、异动红线、“独立逻辑”及跨界借壳股后的干净 10cm 强封）、`20cm弹性`（干净 20cm 先锋），并补充 `10cm 首板备选`。板块详情同时展示**锚标状态灯**与 `09:30→15:00` 横向**日内点火时间轴**（无午休断层）。

### 3.7 主线轮动、滚动后验、个股透视与交割体检
* **主线轮动（`infrastructure/daily_brief.rs`）**：基于行内 `rotation_summary` 聚合多日热度矩阵；电风扇标记采用**天数加权孤立一日游占比**（防止连续 8 天主升主线被早期 2 次试探误标为电风扇）。
* **滚动 PIT 信号后验（`domain/scorecard.rs`）**：严格按历史封存的 `sentiment_summary.scorecard` 对照后续真实 `stock_daily` 验证不同交易载体、主线方向与晚间催化的样本外表现，完整保留失败样本。
* **个股透视（`infrastructure/stock_xray.rs`）**：整合 `ifind_db` 60 日 K 线、本地 `cls_concept_board` 关联描述、`news-feed-service` 近期权威新闻与历史 `daily_brief` 主线上榜记录。
* **无状态交割单体检（`domain/ledger_audit.rs` + `infrastructure/ledger_audit.rs`）**：纯内存解析券商交割单（`Decimal` 账务核算），只读拉取 `ifind_db` 对齐交易日与买点，专注审核跨模式通用的行为与风控纪律（下跌补仓、持仓做 T、亏损扛单 >2T、击穿 -10% 熔断、卖后急换、垃圾时段下单与碎单摩擦），输出 Stage 1/2/3 晋级闸门与实盘/合规双线净值对比。

---

## 4. 源码模块映射

| 路径 | 职责 |
|---|---|
| `src/domain/daily_brief.rs` | 每日盘后复盘主引擎、5 维热度/归因/排雷、情绪周期、宪章档位、盯盘清单与 Markdown 渲染 |
| `src/domain/microstructure.rs` | 收盘后分钟线微结构提取（封板质量、炸板次数、尾盘偷袭、换手健康与角色标签） |
| `src/domain/anomaly.rs` | 10 日 / 30 日严重异动偏离与明日安全空间计算 |
| `src/domain/darkline.rs` | 探索性暗线萌芽发现 |
| `src/domain/market_catalog.rs` | 证券主数据、概念词典、别名边界匹配与申万行业映射 |
| `src/domain/news_enrichment.rs` | 异步新闻富化模型、语义策略门控与内容哈希 |
| `src/domain/news_scoring.rs` | L1 权威度 5 级评分、递减权重、跨日政策背书衰减与 L2 合并护栏 |
| `src/domain/scorecard.rs` | 滚动严格 PIT 样本外信号后验记分卡 |
| `src/domain/ledger_audit.rs` | 纯 Rust `Decimal` 交割单闭环还原、行为纪律审计与扩仓闸门 |
| `src/infrastructure/daily_brief.rs` | `daily_brief` 持久化、交易日调度门禁、批量回填、轮动矩阵与记分卡加载 |
| `src/infrastructure/news_enrichment.rs` | CDC 增量消费者与异步富化持久化 |
| `src/infrastructure/knowledge_gateway.rs` | `knowledge-platform (18090)` 与 `news-feed-service (18040)` HTTP 客户端 |
| `src/infrastructure/stock_xray.rs` | 个股搜索与 60 日 K 线/概念/新闻透视 |
| `src/infrastructure/ledger_audit.rs` | 无状态交割单只读 `ifind_db` 行情对齐服务 |
| `src/api/v2.rs` & `src/web/*` | `/api/v2/*` 路由与嵌入式 6-Tab Web 终端 |
