# RFC-0008：外部数据适配契约与跨服务通信协议规范（Data & Wire Contracts v1）

- **编号**：RFC-0008
- **类别**：Standards Track（系统边界与集成）
- **状态**：Final
- **依赖规范**：[RFC-0001](RFC-0001-storage-and-cache-architecture.md)、[RFC-0002](RFC-0002-post-close-linkage-and-microstructure-engine.md)、[RFC-0003](RFC-0003-news-enrichment-and-authority-scoring.md)、[RFC-0007](RFC-0007-outbound-http-and-capability-matrix.md)

---

## 1. 摘要

本规范确立系统面向多组织、异构基础设施分发部署时的**双边界接口标准**：
- **边界一 · 规范数据契约（BYO-Data Contracts v1）**：当部署方仅提供原始行情、概念或新闻数据时，应满足的标准化数据模式与单位口径，以便直接接入系统配套底座服务；
- **边界二 · 跨服务通信协议（BYO-Service Wire Protocols v1）**：当部署方整体提供外部新闻、RAG 检索、事件抽取或行情服务时，跨进程通信的语言无关 HTTP/JSON 协议规范；
- **一致性验收协议（Dependency Conformance Verification）**：上线前验证任意外部数据或外部服务合规性（尤其是外部 RAG 零未来函数红线）的标准化检查方法。

---

## 2. 边界一：规范数据契约（BYO-Data Contracts v1）

当部署方仅提供原料数据而不自建配套服务时，MUST 通过逻辑视图、标准文件导入或独立 Data Adapter Sidecar 将数据归一化至以下三份契约。

### 2.1 行情数据契约（`dx-market-contract v1`）

提供 4 张必需逻辑只读关系视图/表与 1 张可选盘后分钟视图：

1. **交易日历（`v_dx_trading_days`）**：
   - `trade_date`（Date，主键，唯一）
   - `is_open`（Boolean，开市日为 `true`）
2. **证券主数据（`v_dx_stock_info`）**：
   - `security_id`（String，`<6位>.<SH|SZ|BJ>`）
   - `security_name`（String，非空）
   - `exchange`（String，`SH` | `SZ` | `BJ`）
   - `industry`（String，一级行业名称，可空）
   - `status`（String，在市/退市状态）
   - `list_date`（Date，上市日期，可空）
   - `delist_date`（Date，退市日期，可空）
3. **日线行情（`v_dx_stock_daily`）**：
   - `security_id`（String）、`trade_date`（Date）——复合唯一键
   - `open`、`high`、`low`、`close`（Float64，**不复权原始成交价**，人民币元，`> 0`）
   - `adj_factor`（Float64，后复权累计因子，`> 0`，用于跨日收益率与复权均线计算）
   - `volume`（Int64，成交股数，单位：股，`>= 0`）
   - `amount`（Float64，成交额，单位：人民币元，`>= 0`）
   - `turnover_pct`（Float64，可空，换手率百分数，如 `5.2` 表示 `5.2%`）
   - `float_cap_cny`（Float64，可空，流通市值，单位：人民币元）
4. **指数日线（`v_dx_index_daily`）**：
   - `index_code`（String，至少覆盖上证指数 `000001.SH`、深证成指 `399001.SZ`、创业板指 `399006.SZ` 及科创宽基指数）、`trade_date`（Date）
   - `open`、`high`、`low`、`close`、`volume`、`amount`
5. **盘后分钟线（`v_dx_stock_minute`，可选）**：
   - `security_id`（String）、`trade_date`（Date）、`bar_time`（`Asia/Shanghai` 墙钟时间 `HH:MM:SS`，范围 `09:25:00..=15:05:00`）
   - `open`、`high`、`low`、`close`（原始价）、`volume`（股）、`amount`（元）

### 2.2 概念目录契约（`dx-concept-contract v1`）

标准导入文件支持 UTF-8 JSON 对象或 JSON Lines：

```json
{
  "contract_version": "dx-concept-contract-v1",
  "captured_at": "2026-12-23T13:00:00Z",
  "boards": [
    {
      "board_code": "cls82534",
      "board_name": "示例算力概念",
      "is_thematic_concept": true,
      "members": [
        {
          "code": "000001.SZ",
          "name": "示例证券",
          "is_core": true,
          "weight": 95,
          "assoc_desc": "核心产业链业务关联说明"
        }
      ]
    }
  ]
}
```

校验不变式：`board_code` 与 `board_name` 非空；`members[].code` MUST 符合 `<6位>.<SH|SZ|BJ>` 正则；单板块重复成员代码 MUST 在导入前去重归一化。

### 2.3 原料新闻入库契约（`dx-news-ingest v1`）

供部署方将原始资讯写入只读视图 `v_dx_news_article` 或推送至配套新闻服务：

| 字段 | 类型 | 必填 | 约束 |
| :--- | :--- | :---: | :--- |
| `public_id` | String | 是 | 全局唯一稳定幂等键 |
| `source` | String | 是 | 来源标识（如 `cls`、`exchange`、`custom`） |
| `published_at` | RFC 3339 Timestamp | 是 | 必须含时区偏移，严禁缺失 |
| `title` | String | 是 | 非空标题 |
| `content` | String | 否 | 正文文本（缺省为空串） |
| `level` | String | 否 | `A` / `B` / `C`（缺省为 `C`） |
| `primary_topic` | String | 否 | 主题标签（缺省为 `其他`） |

---

## 3. 边界二：跨服务通信协议（BYO-Service Wire Protocols v1）

所有协议均基于 HTTP/1.1+（生产跨网段 MUST 使用 HTTPS/TLS）、UTF-8 `application/json` 载荷、支持 [RFC-0007](RFC-0007-outbound-http-and-capability-matrix.md) 统一鉴权与 `X-Request-Id` 透传。

### 3.1 统一错误响应包络

非 `2xx` 响应 SHOULD 返回结构化错误体：

```json
{
  "error": {
    "code": "invalid_request | unauthorized | forbidden | rate_limited | upstream_unavailable | internal",
    "message": "concise human-readable diagnostic without secrets",
    "retryable": false
  }
}
```

### 3.2 新闻服务协议（`NewsFeed v1`）

1. **窗口分页拉取**：`GET /v1/articles?from=<RFC3339>&to=<RFC3339>&limit=<1..500>&cursor=<optional>`
   - **语义**：返回满足 `from <= published_at <= to` 的终稿新闻列表，按 `(published_at ASC, public_id ASC)` 稳定排序；
   - **响应**：
     ```json
     {
       "items": [
         {
           "public_id": "news-001",
           "source": "cls",
           "published_at": "2026-12-23T08:30:00Z",
           "title": "...",
           "content": "...",
           "level": "B",
           "primary_topic": "科技"
         }
       ],
       "next_cursor": null
     }
     ```
2. **增量游标流（可选，支持 CDC 能力）**：
   - `GET /v1/cdc/outbox?consumer_id=<id>&limit=<1..300>` → `{ "cursor": "<opaque>", "items": [...] }`
   - `POST /v1/cdc/cursor` 请求体 `{ "consumer_id": "<id>", "cursor": "<opaque>" }` → `200 OK`

### 3.3 语义检索协议（`SemanticSearch v1`）

1. **题材语义匹配**：`POST /v1/search/themes`
   - 请求：`{ "query": "<text>", "limit": 5 }`
   - 响应：`{ "items": [{ "board_code": "cls82534", "board_name": "...", "relevance_score": 0.87, "evidence": "hybrid" }] }`
   - **分数不变式**：`relevance_score` MUST 为归一化有限数值且位于 `[0.0, 1.0]`，数值越大表示相关性越强。
2. **概念成分语义匹配**：`POST /v1/search/theme-members`
   - 请求：`{ "board_code": "cls82534", "query": "<text>", "limit": 5 }`
   - 响应：`{ "items": [{ "board_code": "cls82534", "security_id": "000001.SZ", "relevance_score": 0.84, "evidence": "hybrid" }] }`
3. **严格 PIT 历史相似新闻检索**：`POST /v1/search/similar-news`
   - 请求：`{ "query": "<text>", "before": "<RFC3339>", "exclude_public_id": "<optional>", "limit": 8 }`
   - 响应：`{ "items": [{ "public_id": "...", "published_at": "<RFC3339>", "title": "...", "snippet": "...", "similarity_score": 0.82 }] }`
   - **强制 PIT 不变式**：响应中每一条记录 MUST 严格满足 `published_at < before` 且 `public_id != exclude_public_id`。违反此条件的外部检索服务将被一致性验收工具直接判为不合规。

### 3.4 结构化事件抽取协议（`EventExtract v1`）

- 端点：`POST /v1/extract/news-signal`
- 请求：
  ```json
  {
    "public_id": "news-001",
    "published_at": "2026-12-23T08:30:00Z",
    "level": "B",
    "title": "...",
    "content": "...",
    "similar_context": ["[2026-12-10] 既往相关公告摘要"]
  }
  ```
- 响应：
  ```json
  {
    "authority_tier": "T2",
    "horizon": "multi_day",
    "novelty": "first_release",
    "notice_flag": "none",
    "reason": "部委正式发布产业支持细则，此前30日无相同政策落地"
  }
  ```
- 强校验约束：枚举字段不在合法集合内或包含禁止的多空方向预测语义时，调用方 MUST 判定抽取失败并安全回退 L1 确定性评分。

### 3.5 可选 HTTP 行情读协议（`MarketRead v1`）

供不愿开放数据库直连的部署方提供 HTTP 只读行情服务：
- `GET /v1/market/trading-days?from=YYYY-MM-DD&to=YYYY-MM-DD`
- `POST /v1/market/daily-bars`（支持按日期区间或证券代码集合批量拉取，响应 MUST 显式声明 `price_basis: "raw"` 与 `turnover_unit: "percent" | "decimal"`）
- `POST /v1/market/minute-bars`（仅盘后批量查询指定交易日与代码集合的 1 分钟序列）

### 3.6 异构服务适配原则（Sidecar ACL Pattern）
当外部现有服务接口路径、鉴权方式或字段命名与上述 Wire Protocol v1 存在差异时，部署方或集成方 SHOULD 在外部部署独立轻量 **Adapter Sidecar** 完成协议翻译与分数归一化，严禁在核心业务代码中为特定私有第三方服务编写特化分支。

---

## 4. 外部依赖一致性验收协议（Dependency Conformance Verification）

任何新环境上线或切换外部数据源/外部服务前，MUST 运行无副作用的一致性验收程序（`verify-deps`），逐项输出 `pass | warn | fail` 诊断：

| 检查域 | 核心断言项 | 失败级别 |
| :--- | :--- | :---: |
| **行情数据契约** | 交易日连续无重复；证券代码匹配标准后缀；`close > 0`、`adj_factor > 0`、`amount >= 0`；无晚于今日的未来交易日脏数据 | `fail` |
| **概念目录契约** | 有效题材数 `>= 1`；无非法证券代码；最后更新时间在新鲜度阈值内（超期报 `warn`） | `fail` / `warn` |
| **新闻协议契约** | 窗口查询仅返回 `[from, to]` 内文章；`published_at` 100% 为合法 RFC 3339；`public_id` 非空且无重复 | `fail` |
| **RAG PIT 防泄漏红线** | 构造过去时间点 `before` 探针请求，**校验所有返回条目的 `published_at < before`**，且 `relevance_score ∈ [0.0, 1.0]` | **`fail`（强制阻断）** |
| **L2 事件抽取契约** | 发送脱敏样例新闻，校验响应 JSON 枚举值合法、无多空预测字段、超时熔断可优雅退回 L1 | `warn` / `fail` |
| **推送连通性** | Dry-run 验证签名计算与通道可达性（可选） | `warn` |
