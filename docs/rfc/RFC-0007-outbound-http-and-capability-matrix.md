# RFC-0007：出站安全传输、防腐端口与全链路能力矩阵规范

- **编号**：RFC-0007
- **类别**：Standards Track（依赖治理与容错）
- **状态**：Final
- **依赖规范**：[RFC-0001](RFC-0001-storage-and-cache-architecture.md)、[RFC-0006](RFC-0006-config-split-and-policy-engine.md)

---

## 1. 摘要

本规范定义系统面向所有外部依赖的三项基础设施协议：(1) 统一出站 HTTP/HTTPS 安全传输层规范（含连接池、TLS、鉴权、精确重试、熔断与凭据脱敏）；(2) 将供应商私有协议细节隔离在核心业务之外的防腐端口（Anti-Corruption Ports）契约；(3) 覆盖行情、概念、新闻流、RAG、L2 抽取与推送的 **11 项全链路能力矩阵**及其运行期状态自省与门控语义。

---

## 2. 统一出站 HTTP/HTTPS 传输层规范

系统内部所有对外 HTTP 调用（新闻流、语义检索、结构化抽取、外部行情 API、消息推送 Webhook、可选 AI 端点）MUST 复用同一套出站传输客户端协议，严禁各模块各自拼装裸 TCP 短连接。

### 2.1 传输、TLS 与连接复用
1. **双协议支持**：MUST 同时支持 `http://`（本地内网服务）与 `https://`（TLS 1.2+，基于标准根证书验证服务端身份）；
2. **Keep-Alive 池化**：按 `(scheme, host, port)` 维护有界空闲连接池（建议上限 `8` 条、空闲有效期 `45s`）；复用空闲连接若遇对端优雅关闭或首次写入断链，MUST 自动丢弃旧连接并透明重建连接重试一次；
3. **响应体上限**：单次响应头与响应体 MUST 施加有界内存上限（如头部 `<= 64 KiB`、响应体 `<= 4 MiB`），防止上游异常响应导致内存耗尽；
4. **链路追踪**：每个出站请求 SHOULD 透传或生成 `X-Request-Id` 请求头，并设置明确的 `User-Agent` 标识。

### 2.2 鉴权与凭据脱敏
1. **鉴权模式**：支持无鉴权（`None`）、Bearer 令牌（`Authorization: Bearer <token>`）与自定义 API Key 请求头（`<header>: <token>`）；
2. **诊断脱敏（Secret Redaction）**：所有错误文本、告警日志与接口降级提示在输出前 MUST 经脱敏器清洗，强制掩码以下模式：
   - `Bearer <token>`；
   - 形如 `sk-...`、`dx_...`、`dxmcp_...` 的常见 API 密钥前缀；
   - URL 中嵌入的 `userinfo@` 凭据段；
   - 查询参数中键名包含 `token`、`secret`、`key`、`password`、`sign` 的值。

### 2.3 错误分类、退避重试与熔断器
1. **可重试错误**：传输层断链、读写超时、HTTP `408`、`429`、`500..=599`（采用有界指数退避，默认最多重试 2 次）；
2. **不可重试错误**：HTTP `400`、`401`、`403`、`404`、`422` MUST 立即返回失败，严禁无意义重试放大故障；
3. **轻型熔断器（Circuit Breaker）**：
   - 按目标能力/端点维护连续失败计数；
   - 连续失败达到阈值（默认 `5` 次）后进入打开态（`Open`），在冷却窗口（默认 `30s`）内直接快速失败，保护主循环与故障上游；
   - 冷却窗口到期后进入半开态（`Half-Open`）放行试探请求，成功则清零恢复闭合态（`Closed`），失败则重新打开。

---

## 3. 防腐端口（Anti-Corruption Ports）与私有耦合隔离

核心领域层 MUST 仅依赖以下抽象端口与归一化数据契约，严禁直接依赖特定第三方产品的内部表名、私有 HTTP 状态码语义或模型原始打分标尺：

| 端口名称 | 核心能力契约 | 必须由适配器内部消化的供应商私有细节 |
| :--- | :--- | :--- |
| `MarketReadPort` | 交易日历、证券主数据、批量日线、指数日线、可选盘后分钟线 | 私有数据库表名/列名、私有连接凭据方言、交易所单位换算 |
| `ConceptCatalogPort` | 读取/导入标准概念目录及成分元数据 | 网页爬虫格式、供应商私有板号前缀、外部同步脚本协议 |
| `NewsFeedPort` | 按时间窗 `[from, to]` 拉取终稿新闻；可选游标增量流 | 不同新闻中台的分页参数、私有字段命名、主备源切换记录 |
| `SemanticSearchPort` | 题材检索、成分检索、严格 PIT（`< before`）历史相似新闻检索 | 特定检索引擎的 `409` 版本冲突重试、编码器 token 截断长度、原始 logit 到归一化 `[0.0, 1.0]` 相关性分数的映射 |
| `EventExtractPort` | 输入新闻与相似历史上下文，输出受限客观事件 JSON | 特定推理服务的 Prompt 封装、模型特定参数兼容与响应格式解包 |
| `NotificationPort` | 发送结构化复盘摘要或告警事件 | 飞书签名/卡片模板、企业微信 4096 字节截断、自定义 Webhook 封装 |

---

## 4. 11 项全链路能力矩阵规范

系统将全链路外部依赖拆分为 11 项可独立路由、独立探测、独立门控的原子能力，顺序固定如下：

| 序号 | 能力 ID | 所属层 | 最低级别 | 必需性 | 不可用/降级时的强制行为 |
| :---: | :--- | :--- | :---: | :---: | :--- |
| 1 | `market_daily` | `market` | `L0` | **必需** | 阻断复盘生成并明确报告缺数原因 |
| 2 | `post_close_minute` | `market` | `L0+` | 可选 | 微结构字段保持 `null`，界面提示无分钟数据 |
| 3 | `aux_short_term` | `market` | 可选 | 可选 | 隐藏龙虎榜/封单额等附加维度，不干扰主线计算 |
| 4 | `concept_catalog` | `concept` | `L0` | **核心** | 超陈旧阈值标 `degraded` 提示；空目录时退化为行业视图 |
| 5 | `concept_kp_mirror` | `concept` | `L2` | 可选 | 本地概念与远端语料库存在哈希差时标 `degraded` |
| 6 | `news_feed_window` | `news` | `L1` | 可选 | 启用备用只读新闻源时 MUST 显式标 `fallback` 而非静默伪装正常 |
| 7 | `news_cdc_stream` | `news` | `L1` | 可选 | 记录游标滞后秒数；超时停滞标 `degraded` |
| 8 | `rag_theme_member_search` | `rag` | `L2` | 可选 | 退回规则词典直配并记录直配/语义占比 |
| 9 | `rag_similar_news` | `rag` | `L2` | 可选 | 直接门控前端“相似历史催化”入口，未就绪立即展示原因 |
| 10 | `llm_l2_extract` | `rag` | `L2` | 可选 | 退回 L1 确定性评分并在当日披露中注明降级占比 |
| 11 | `notify_dispatch` | `notify` | `L1+` | 可选 | 推送失败记录错误计数，绝不阻断复盘落盘 |

### 4.1 能力状态机与墓碑原则（Tombstone Principle）
每项能力的运行期状态 MUST 为以下四态之一：
- `usable`：已启用、配置完整且最近探活健康（布尔门控 `usable = true`）；
- `fallback`：主源不可用且已显式切入经配置的合法备源（`usable = true`，同时必须附带 `reason` 说明当前处于备源状态）；
- `degraded`：已启用但配置缺凭据、连通性失败、熔断打开或数据陈旧（`usable = false`，附带脱敏 `reason`）；
- `disabled`：按部署配置或 `deploy_profile` 显式关闭（`usable = false`，无故障告警）。

**墓碑原则**：若某项能力被配置为 `mode = "external"` 但缺失必要 URL 或环境变量凭据，矩阵 MUST 注册为 `degraded` 墓碑占位并明确说明缺失项，**严禁静默回退到本机默认地址或另一供应商**。

### 4.2 能力自省接口契约（`GET /api/v2/system/capabilities`）

响应状态码 `200 OK`，`Content-Type: application/json`，主体结构：

```json
{
  "deploy_profile": "L0 | L1 | L2 | custom",
  "checked_at": "2026-12-23T13:05:00Z",
  "summary": {
    "usable": 2,
    "fallback": 0,
    "degraded": 0,
    "disabled": 9
  },
  "capabilities": [
    {
      "id": "market_daily",
      "layer": "market",
      "label": "盘后日线与交易日历",
      "required": true,
      "mode": "external",
      "provider": "sql_view",
      "status": "usable",
      "usable": true,
      "reason": null,
      "freshness": "2026-12-23"
    }
  ]
}
```

性能与缓存约束：能力探活结果 SHOULD 使用短 TTL（如 `30s`）缓存配合单飞互斥锁并发探活，禁止在高频业务读路径中同步阻塞探测所有外部网络服务。

---

## 5. 合规验收标准

1. 出站传输层对 `4xx` 立即返回不重试、对 `5xx` 执行有界重试、连续失败达阈值触发熔断并在冷却期后半开恢复；
2. 脱敏函数能 100% 清除错误消息中的 Bearer Token、常见前缀密钥与 URL 查询凭据；
3. `deploy_profile = "L0"` 模式下仅配置行情与概念目录时，系统正常启动且其余 9 项能力均报告 `disabled`；
4. 任意 `mode = "external"` 能力缺失必填端点或凭据时，能力矩阵报告 `degraded` 而非静默指向本机回环地址；
5. `GET /api/v2/system/capabilities` 始终返回完整 11 项能力且汇总计数与明细一致。
