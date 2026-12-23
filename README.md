# DX v2 — A 股盘后短线复盘与主线追踪终端

Rust 1.97 (`edition = "2024"`, `unsafe_code = "forbid"`) / PostgreSQL 17 / 单镜像 Docker（内置零 Node.js 六视图 Web 工作台）。

DX 面向 A 股收盘后的结构化短线复盘场景，整合**盘后日线 + 收盘后有界分钟微结构 + 终稿财经新闻 + 细粒度概念目录**，提供三灯相对体制仓位开关、主线热度与白盒排雷、5 维动态资金归因、多日轮动矩阵、交互式个股透视、滚动样本外信号后验与退化守卫、无状态个人交割单行为体检，以及 Open API / 本机 MCP / 事实驱动 AI 辅助闭环。

---

## 1. 系统边界、11 项能力矩阵与渐进式部署

DX 通过双边界架构与外部依赖解耦，支持按需启用 **11 项原子能力**（每项独立配置 `mode = disabled | managed | external`，运行态统一由 `GET /api/v2/system/capabilities` 输出 `usable | degraded | fallback | disabled`）：

| 层级 | 能力与对接形态 | 说明 |
|---|---|---|
| **L0 核心（必需）** | `market_daily` + `concept_catalog` | 最小可运行闭环：盘后复盘、3 灯环境、连板梯队、纯行情排雷、轮动、记分卡与交割单体检。支持 **BYO-Data**（SQL 只读视图 `legacy_ifind` 或规范视图 `dx_contract_v1`，模板见 [deploy/sql/ifind_to_dx_views.sql](deploy/sql/ifind_to_dx_views.sql)）或 **BYO-Service**（`MarketRead v1` HTTP）；概念通过 `dx concepts-import` 导入 |
| **L0+ 微结构与扩展** | `post_close_minute`、`aux_short_term` | 收盘后有界分钟线微结构（封板质量/开板/点火时间轴）与可选短线辅助维度；缺失时诚实留空 `null`，绝不填 `0` |
| **L1 新闻与触达** | `news_feed_window`、`news_cdc_stream`、`notify_dispatch` | 对接 `NewsFeed v1`（或本地只读备源）完成 L1 五级权威评分与 10 日政策衰减，并通过飞书卡片 / 企微 / Webhook 异步推送复盘与高优催化 |
| **L2 语义与 AI** | `concept_kp_mirror`、`rag_theme_member_search`、`rag_similar_news`、`llm_l2_extract` | 对接 `SemanticSearch v1` 与 `EventExtract v1` 解锁混合重排题材关联、历史 PIT 相似催化与 L2 门控事件抽取；可选接入 OpenAI 兼容端点启用事实驱动 AI 简评与非对称 HITL 交割单教练 |

---

## 2. 双层配置与集中枚举目录

所有可调参数拆分为两份独立配置模板，启动与校验时自动输出版本与 SHA-256 指纹：

* **部署拓扑配置**（`DX_DEPLOY_CONFIG`，模板 [config/dx-deploy.example.toml](config/dx-deploy.example.toml)）：部署档位（`l0_core` / `l1_news` / `l2_semantic`）、11 项能力模式与 Provider（`pg_sql_view` / `market_read_v1` / `local_db` / `news_feed_v1` / `knowledge_platform_v2` / `semantic_search_v1` / `event_extract_v1` / `notify_multi_channel` 等）、SQL 视图契约（`legacy_ifind` / `dx_contract_v1`）、TLS/鉴权/超时/熔断、推送渠道（`feishu` / `wecom` / `webhook`）、Open API 令牌、AI LLM 端点与复盘归一化存储开关。
* **业务策略配置**（`DX_POLICY_CONFIG`，模板 [config/dx-policy.example.toml](config/dx-policy.example.toml)）：5 维热度权重、3 灯相对体制阈值、明日盯盘时间/换手过滤参数与交易宪章风控阈值（支持零 I/O 静态冒烟校验，并与前端动态同步）。
* **集中枚举自省**：运行 `dx policy-check --describe` 或调用 `GET /api/v2/system/config-schema`，即可查看全部可枚举配置项、合法取值及含义。

---

## 3. 4 表精简数据库模型（`migrations/0001`–`0003`）

| 表名 | 职责 | 关键约束与性能设计 |
|---|---|---|
| `schema_identity` | 单行身份护栏（`schema_family = 'dx-v2'`, `schema_version = '3.0.0'`） | 防止误连旧库 |
| `cls_concept_board` | 细粒度概念目录及成分股 JSON（含核心标识、权重、关联描述与双时态生命周期字段） | 幂等 upsert，支持标准 JSON/CSV 导入及增量镜像至远端语义语料库 |
| `news_enrichment` | 异步 CDC 新闻富化结果（规则直配 + 语义重排 + L2 门控事件信号） | 按 `public_id` 幂等，带 `content_hash` 校验与 `published_at` 时点索引 |
| `daily_brief` | 每日盘后联动复盘不可变归档 | `daily_brief_append_only` 触发器禁止 `UPDATE`/`DELETE`；行内冗余 `rotation_summary` / `sentiment_summary` 配合不可变旧行缓存与 3 阶段启动预热实现毫秒级多日查询；可选 `boards_by_code` 归一化封存压缩体积；读写双闸门严格过滤 `is_trading_day = true` |

---

## 4. 内置 Web 终端（6 视图 · 零 Node.js 运行时）

访问 `http://127.0.0.1:18080/` 即可使用编译嵌入在二进制内的单页工作台（顶部实时展示 11 项能力状态灯与当前生效策略版本）：

1. **今日复盘**：市场脉搏与 3 灯相对体制仓位档位（`进攻` / `温度计` / `防守`）→ 六视图主线排行（支持用户自定义零 `eval` 合成列与受控显示表达式）→ 5 维热度拆解、白盒排雷与日内点火时间轴 → 盘中/晚间 L1/L2 催化与历史类似催化 PIT 检索 → 5 维动态资金归因与双线共振 → 明日重点盯盘池（含 4 灯审美体检与昨日兑现复盘）→ 流式事实驱动 AI 盘后简评。
2. **情绪·异动**：6 阶段短线情绪周期与 2 日确认提示、15 日情绪走势、连板动态题材/申万阵营、10 日/30 日严重异动偏离与明日安全空间雷达、炸板与大面参照。
3. **主线轮动**：多日主线热度矩阵、天数加权一日游与电风扇识别、全市场成交/封板/炸板/跌停时间轴。
4. **个股透视**：支持滚轮缩放、拖拽平移与十字准星悬停的交互式 60 日 K 线、所属细粒度概念与关联逻辑、近期权威催化时间轴、历史上榜主线记录。
5. **信号后验**：滚动严格 PIT 样本外记分卡（支持近一月 / 一季 / 一年 / 两年 / 四年 / 2020 至今全量牛熊窗口 + 3 灯环境切片 + 风格退化守卫灯），完整保留失败样本。
6. **交割体检**：纯内存无状态交割单审计（支持 GB18030/GBK/UTF-8 `.xls`/`.tsv`/`.csv`，绝不落盘入库），对齐只读行情还原买点与交易日持仓，输出 Stage 1/2/3 晋级闸门、实盘 vs 合规双线净值对照，并支持经非对称确认令牌（HITL）按需触发 AI 纪律复盘教练。

---

## 5. HTTP API（`/api/v2/*` 与健康检查）

* **健康与系统元信息**：
  * `GET /health/live`、`GET /health/ready`
  * `GET /api/v2/system/capabilities`、`GET /api/v2/system/policy`、`GET /api/v2/system/config-schema`
  * `GET /api/v2/openapi.json[?tier=a|b]`（Scoped Open API 规范导出）
* **每日复盘与多日分析**：
  * `GET /api/v2/daily-brief/list?limit=60`（仅返回 `is_trading_day = true`）
  * `GET /api/v2/daily-brief/latest[?date=YYYY-MM-DD]`（读时核验 `content_hash`）
  * `GET /api/v2/daily-brief/compact[?date=YYYY-MM-DD]`（面向外部程序/LLM 的精简稳定摘要 DTO）
  * `GET /api/v2/daily-brief/markdown[?date=YYYY-MM-DD]`
  * `GET /api/v2/daily-brief/rotation?days=25[&end_date=YYYY-MM-DD]`
  * `GET /api/v2/daily-brief/scorecard?days=25[&regime=all|attack|thermometer|defense]`（最大 `2500`）
* **个股与催化检索**：
  * `GET /api/v2/stocks/search?q=<关键词或代码>&limit=15`
  * `GET /api/v2/stocks/{symbol}/xray?days=60`
  * `POST /api/v2/rag/similar-news`（强制 PIT 截断）
* **交割单审计与 AI 助手**：
  * `POST /api/v2/charter/audit-ledger`（上限 8MB，纯内存无状态 `Decimal` 计算）
  * `POST /api/v2/ai/brief-commentary`（NDJSON 流式事实驱动盘后简评，无未来预测）
  * `POST /api/v2/ai/ledger-coach/confirm-token` & `POST /api/v2/ai/ledger-coach`（非对称 HITL 二次确认交割单教练）

---

## 6. CLI 安装、常用命令与维护脚本

### 安装或直接运行 `dx`

```sh
# 方式 1：安装至 ~/.cargo/bin/dx 后直接全局执行 `dx <子命令>`
cargo install --path . --locked

# 方式 2：无需安装，通过本地包装脚本自动注入 .local/compose.env 数据库连接运行
bash scripts/run-local.sh <子命令> [参数...]
```

### 全量 CLI 子命令

```sh
# 数据库迁移与核心服务
dx migrate
dx serve --bind 127.0.0.1:18080

# 盘后复盘生成、回填、查看与常驻调度
dx daily-brief-run --env-file .env --date 2026-12-23 --out-dir .local/daily-briefs
dx daily-brief-backfill --env-file .env --from 2026-01-01 --to 2026-12-23 --skip-existing
dx daily-brief-show --date 2026-12-23 --markdown
dx daily-brief-daemon --env-file .env --hour 21 --minute 0 --out-dir .local/daily-briefs

# 新闻 CDC 增量同步与富化守护
dx news-enrichment-sync --max-items 300 --semantic-lookback-hours 48
dx news-enrichment-daemon --poll-interval-secs 15 --semantic-lookback-hours 48

# 治理、契约验收与开放生态
dx policy-check --describe                                   # 校验策略并列出全部集中枚举配置目录
dx audit-pit                                                 # 运行时 PIT 因果泄漏自审计门禁
dx verify-deps --env-file .env                               # 逐项验收行情视图/外部服务/RAG PIT 红线
dx concepts-import --file concepts.json                      # 导入标准概念谱系（JSON/CSV）
dx notify-test --dry-run                                     # 测试飞书/企微/Webhook 通知链路
dx token-create --tier a --scopes brief:read,stocks:read     # 签发 Scoped Open API 访问令牌
dx mcp-serve                                                 # 启动本机 stdio MCP 服务器（隔离个人交割单）
```

### 配套维护脚本

* `bash scripts/check.sh`：统一交付门禁（JS 语法、Python 语法、`cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked --lib`、`bash scripts/test-db.sh`）。
* `bash scripts/test-db.sh`：拉起独立临时 PostgreSQL 17 容器与随机端口跑全套数据库/HTTP 集成测试，不触碰任何本机库。
* `bash scripts/sync-concepts-pipeline.sh [--force]`：抓取并同步最新财联社细粒度概念目录到 `dx_v2.cls_concept_board`，并增量镜像至远端知识平台。
* `python3 scripts/audit-ledger.py <交割单.xls> --since 2026-12-22 --stage 1 [--capital 200000] [--no-db]`：本地命令行交割单行为纪律体检工具。

---

## 7. Docker Compose 部署

`compose.yaml`（项目名 `dx-v2`）包含 `app`（`127.0.0.1:18080`）、`brief-scheduler`（21:00 交易日调度守护）与 `news-enricher`（CDC 新闻富化守护），默认只读挂载 `.local/dx-policy.toml` 与 `.local/dx-deploy.toml`。需要按 `L0 / L1 / L2` 档位启停组件时可叠加 `compose.profiles.yaml`。

```sh
# 需预先在 .local/compose.env 配置数据库口令，在 .env 配置上游只读源库，并准备好 .local/dx-policy.toml 与 .local/dx-deploy.toml
docker compose --env-file .local/compose.env up -d --build

# 按档位启动（例如仅启动 L0 核心服务，不启动 news-enricher）
docker compose -f compose.yaml -f compose.profiles.yaml --env-file .local/compose.env --profile l0 up -d

# 显式执行数据库迁移（tools profile）
docker compose --env-file .local/compose.env --profile tools run --rm migrate
```

---

## 8. 现行权威文档

* [AGENTS.md](AGENTS.md) — 不可妥协的工程边界、配置/SQL 收敛规则与交付门禁
* [docs/v2-architecture.md](docs/v2-architecture.md) — DX v2（Schema `3.0.0`）系统架构、存储缓存与核心模块映射
* [docs/trading-charter-v1.md](docs/trading-charter-v1.md) — 个人交易宪章 v1.0（3 灯仓位档位、买点窗口、止损与三级扩仓机制）
* [docs/research-ledger.md](docs/research-ledger.md) — PIT 研究迭代与负知识登记台账
* [docs/rfc/README.md](docs/rfc/README.md) — 12 份语言无关、环境无关的通用系统与协议 RFC 规范集（`RFC-0001` ~ `RFC-0012`）
