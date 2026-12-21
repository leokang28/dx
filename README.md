# DX v2 — A 股盘后短线复盘与主线追踪终端

Rust 1.97.1 (`edition = "2024"`, `unsafe_code = "forbid"`) / PostgreSQL 17 / 单镜像 Docker（内置零 Node.js 六视图 Web 工作台）。

DX 面向 A 股收盘后的结构化复盘场景，整合**盘后日线 + 收盘后有界分钟微结构 + 终稿财经新闻 + 财联社细粒度概念目录**，提供全市场情绪周期、主线热度与排雷、动态资金归因、多日轮动矩阵、个股透视、滚动样本外信号后验以及个人交割单行为纪律体检。

> **架构演进说明**：v1 历史基线锁定在 Git tag `v1-pre-refactor-baseline`，早期 129 表 / 40 表 M0–M5 阶段规划与验收记录归档于 `docs/m0..m5-*` 及 [docs/validation/v1-archive-log.md](docs/validation/v1-archive-log.md)。现行系统已收敛为 **4 表精简架构（`schema_version = 3.0.0`）**，详见 [docs/v2-architecture.md](docs/v2-architecture.md)。

---

## 1. 系统边界与外部依赖

| 组件 | 角色与边界 | 默认地址 |
|---|---|---|
| **DX (`dx-v2`)** | 盘后复盘计算、只追加封存、Web 终端、21:00 定时任务、CDC 新闻富化消费者、无状态交割单体检 | `http://127.0.0.1:18080` |
| **本地数据库 (`dx_v2`)** | 4 张原生业务表，与旧生产库（`dx-postgres-1`）完全隔离 | `127.0.0.1:5432/dx_v2` |
| **上游行情库 (`ifind_db`)** | **严格只读**（`SET default_transaction_read_only = on`），读取 `tradingdays`、`stock_info`、`index_daily`、`stock_daily` 及受控盘后 `stock_minute` | 配置于 `.env` / `/run/dx/source.env` |
| **新闻源服务 (`news-feed-service`)** | 提供终稿财经新闻按时间窗查询与增量 CDC Outbox 消费 | `http://127.0.0.1:18040` |
| **知识平台 (`knowledge-platform`)** | 提供混合检索（BM25 + 向量 + 重排）用于概念/个股语义富化、历史类似催化检索及 L2 门控结构化事件抽取 | `http://127.0.0.1:18090` |

---

## 2. 4 表精简数据库模型（`migrations/0001`–`0002`）

| 表名 | 职责 | 关键约束与性能设计 |
|---|---|---|
| `schema_identity` | 单行身份护栏（`schema_family = 'dx-v2'`, `schema_version = '3.0.0'`） | 防止误连旧库 |
| `cls_concept_board` | 财联社细粒度概念目录及成分股 JSON（含核心标识、权重与关联描述） | 幂等 upsert，同步镜像至 `knowledge-platform` (`cn_themes` / `cn_theme_members`) |
| `news_enrichment` | 异步 CDC 新闻富化结果（规则直配 + RAG 混合重排 + L2 门控事件信号） | 按 `public_id` 幂等，带 `content_hash` 校验与 `published_at` 时点索引 |
| `daily_brief` | 每日盘后联动复盘不可变归档 | `daily_brief_append_only` 触发器禁止 `UPDATE`/`DELETE`；行内冗余 `rotation_summary` 与 `sentiment_summary` 实现零 TOAST 毫秒级跨日查询；读取与调度双闸门严格过滤 `is_trading_day = true` |

---

## 3. 核心执行逻辑与 Web 终端（6 个视图）

访问 `http://127.0.0.1:18080/` 即可使用内置单页终端（原生 HTML/CSS/JS，嵌入在 Rust 二进制内）：

1. **今日复盘**：市场脉搏与交易宪章 v1.0 仓位档位（`3成进攻` / `1成温度计` / `0成空仓`）→ 主线热度/领涨/晚间/领跌/哑火/申万六视图 → 5 维热度拆解与排雷标记 → 盘中/晚间 L1 权威分层催化新闻（支持历史类似催化 PIT 检索）→ 成分股梯队与 5 维动态资金归因（主驱主线与双线共振）→ 明日重点盯盘自选清单（`风向锚` / `主力盯盘` / `20cm弹性` / `10cm首板备选`，一键复制 6 位代码）。
2. **情绪·异动**：6 阶段短线情绪周期（`冰点 / 退潮核按钮 / 震荡轮动 / 修复升温 / 主升活跃 / 高潮分歧`）与转折节点、15 日情绪走势、连板动态题材阵营与申万大类阵营、10 日/30 日严重异动偏离与明日安全空间雷达、炸板与大面参照。
3. **主线轮动**：多日主线热度矩阵、天数加权一日游与电风扇识别、全市场成交/封板/炸板/跌停时间轴。
4. **个股透视**：60 日 K 线、所属财联社细粒度概念与关联逻辑、近期权威催化时间轴、历史上榜主线记录。
5. **信号后验**：滚动严格 PIT 样本外记分卡（支持近一月 / 一季 / 全年 / 两年 / 四年牛熊窗口），对比不同交易载体、主线方向与晚间催化的次日/3 日真实表现，完整保留失败样本。
6. **交割体检**：纯内存无状态交割单审计入口（支持拖拽上传 GB18030/GBK/UTF-8 编码 `.xls`/`.tsv`/`.csv`，绝不落盘入库），对齐只读 `ifind_db` 行情还原买点与交易日持仓，输出交易宪章 Stage 1/2/3 晋级闸门、实盘 vs 合规单双线净值对照及逐笔行为破戒明细。

---

## 4. HTTP API（`/api/v2/*` 与健康检查）

* **健康检查**：`GET /health/live`、`GET /health/ready`
* **每日复盘与导出**：
  * `GET /api/v2/daily-brief/list?limit=60`（仅返回 `is_trading_day = true` 交易日）
  * `GET /api/v2/daily-brief/latest[?date=YYYY-MM-DD]`（读时校验 `content_hash`）
  * `GET /api/v2/daily-brief/markdown[?date=YYYY-MM-DD]`
* **多日分析与后验**：
  * `GET /api/v2/daily-brief/rotation?days=25[&end_date=YYYY-MM-DD]`
  * `GET /api/v2/daily-brief/scorecard?days=25`（默认 `25`，最大 `1000`）
* **个股检索与透视**：
  * `GET /api/v2/stocks/search?q=<关键词或代码>&limit=15`
  * `GET /api/v2/stocks/{symbol}/xray?days=60`
* **历史类似催化检索（PIT）**：`POST /api/v2/rag/similar-news`
* **交割单无状态行为体检**：`POST /api/v2/charter/audit-ledger`（上限 8MB，纯内存计算）

---

## 5. 常用 CLI 与维护脚本

### Rust CLI（可通过 `bash scripts/run-local.sh <子命令>` 自动注入 `.local/compose.env` 数据库连接）

```sh
# 1. 显式执行数据库迁移（需 owner 权限，不随 serve 自动执行）
cargo run --locked -- migrate

# 2. 启动 HTTP 服务与内置 Web 终端（默认 127.0.0.1:18080）
bash scripts/run-local.sh serve --bind 127.0.0.1:18080

# 3. 手动生成单日交易日盘后复盘（遇周末/节假日或当日日线未落盘将拒绝写入占位记录）
bash scripts/run-local.sh daily-brief-run --env-file .env --date 2026-12-18 --out-dir .local/daily-briefs

# 4. 批量分块回填历史交易日复盘
bash scripts/run-local.sh daily-brief-backfill --env-file .env --from 2026-01-01 --to 2026-12-18 --skip-existing

# 5. 查看已封存复盘（JSON 或 Markdown）
bash scripts/run-local.sh daily-brief-show --date 2026-12-18 --markdown

# 6. 常驻调度守护进程（仅在交易日 21:00 Asia/Shanghai 触发，未落盘时每 10 分钟最多重试 4 次）
bash scripts/run-local.sh daily-brief-daemon --env-file .env --hour 21 --minute 0 --out-dir .local/daily-briefs

# 7. 单次 / 常驻消费 news-feed-service CDC 并通过 knowledge-platform 异步富化新闻
bash scripts/run-local.sh news-enrichment-sync --max-items 300 --semantic-lookback-hours 48
bash scripts/run-local.sh news-enrichment-daemon --poll-interval-secs 15 --semantic-lookback-hours 48
```

### 配套脚本

* `bash scripts/check.sh`：统一交付门禁（JS 语法、Python 语法、`cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked --lib`、`bash scripts/test-db.sh`）。
* `bash scripts/test-db.sh`：拉起独立临时 PostgreSQL 17 容器与随机端口跑全套数据库/HTTP 集成测试，不触碰任何本机库。
* `bash scripts/sync-concepts-pipeline.sh [--force]`：同步最新财联社细粒度概念目录到 `dx_v2.cls_concept_board`（需设置 `DATABASE_URL`，或显式指定 `DX_PG_CONTAINER`），并增量推送/清理至 `knowledge-platform`。
* `python3 scripts/audit-ledger.py <交割单.xls> --since 2026-12-22 --stage 1 [--capital 200000] [--no-db]`：本地命令行交割单行为纪律体检工具。

---

## 6. Docker Compose 部署

`compose.yaml`（项目名 `dx-v2`）包含 3 个常驻服务：`app`（Web 终端与 API，监听 `127.0.0.1:18080`）、`brief-scheduler`（21:00 交易日复盘调度器，已移除 `--run-on-start` 防止盘中重启误触发）、`news-enricher`（15 秒轮询 CDC 新闻富化消费者）。

```sh
# 需预先在 .local/compose.env 配置 DX_DB_APP_PASSWORD / DX_DB_OWNER_PASSWORD，并在 .env 配置只读源库连接
docker compose --env-file .local/compose.env up -d --build

# 如需执行迁移（tools profile）
docker compose --env-file .local/compose.env --profile tools run --rm migrate
```

---

## 7. 文档索引

### 现行权威文档
* [AGENTS.md](AGENTS.md) — 不可妥协的工程边界、数值分层与交付门禁
* [docs/v2-architecture.md](docs/v2-architecture.md) — DX v2（Schema 3.0.0）系统架构、数据模型与核心算法执行逻辑
* [docs/trading-charter-v1.md](docs/trading-charter-v1.md) — 个人交易宪章 v1.0（仓位档位、买点窗口、止损与三级扩仓机制）

### 历史设计底稿与早期归档
* [design.md](design.md) — 早期第一性研究设计原稿（M0–M5 理论设计背景，工程落地已收敛至 4 表架构）
* `docs/m0-*.md` ~ `docs/m5-*.md`、`docs/implementation-plan.md`、`docs/validation/*` — v1 及早期 40 表里程碑历史归档记录
