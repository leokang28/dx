# RFC-0011：作用域开放接口、本机 MCP 协议桥与事实驱动 AI 交互规范

- **编号**：RFC-0011
- **类别**：Standards Track（AI 与开放生态）
- **状态**：Final
- **依赖规范**：[RFC-0001](RFC-0001-storage-and-cache-architecture.md)、[RFC-0007](RFC-0007-outbound-http-and-capability-matrix.md)、[RFC-0009](RFC-0009-concept-lifecycle-and-compact-brief-schema.md)

---

## 1. 摘要

本规范定义系统面向外部脚本、自动化工具与 AI Agent 的四层安全开放协议：(1) 网络门禁前置的**双闸门作用域开放接口（Scoped Open API）**与单一事实源 OpenAPI 文档生成；(2) 零业务逻辑重复的**本机 MCP（Model Context Protocol）stdio 协议桥**；(3) 严格防止隐私泄露与多空预测越界的**事实驱动 AI 流式研报协议**。

---

## 2. 双闸门作用域开放接口（Scoped Open API）

### 2.1 双通道分离原则
- **本机交互终端通道**：直连回环地址的浏览器交互终端维持低摩擦访问体验；
- **外部程序 / Agent 令牌通道**：所有携带 `Authorization: Bearer <token>` 请求头的外部调用 MUST 依次通过以下两道闸门：

```text
Incoming API Request (with Bearer Token)
  │
  ├─ Gate 1 [Network Gate — 验令牌前前置裁决!]
  │     • 若令牌前缀为 `dxmcp_` -> MUST 为直连本机回环 (127.0.0.1 / ::1)
  │       且严禁存在任何代理转发头 (Forwarded / Via / X-Real-IP / X-Forwarded-*)
  │     • 若开启 local_only (默认开启) -> 非回环/内网来源直接返回 403 Forbidden
  │       (不查令牌库、不消耗限流桶、不向公网探测者泄露令牌有效性!)
  │
  └─ Gate 2 [Token + Scope + Sliding-Window Rate Limit]
        • 按 SHA-256 哈希查验有效未吊销令牌 -> 无效返回 401 Unauthorized
        • 按路由规则表匹配所需 Scope -> 未授权或路径不在白名单返回 403 Forbidden
        • 按令牌维度执行每分钟滑动窗口限流 (默认 120 req/min) -> 超限返回 429 Too Many Requests
          并附带 Retry-After、X-RateLimit-Limit、X-RateLimit-Remaining 响应头
```

### 2.2 令牌存储与作用域矩阵
1. **令牌格式与安全存储**：
   - 普通开放 API 令牌前缀：`dx_`；
   - 本机 MCP 专用令牌前缀：`dxmcp_`（修改前缀将导致哈希校验失败，不可混用）；
   - 明文令牌仅在创建时一次性展示，持久化侧 MUST 仅存储其 SHA-256 哈希与权限元数据，配置文件权限限本用户只读（`0600`）。
2. **四级最小权限作用域（Scope Matrix）**：

| Scope | 允许的只读/计算端点 | 默认是否可授 MCP |
| :--- | :--- | :---: |
| `read:brief` | `GET /api/v2/daily-brief/{list,compact,latest,markdown,rotation,scorecard}`、`GET /api/v2/system/{capabilities,policy}` | **是** |
| `read:market` | `GET /api/v2/stocks/search`、`GET /api/v2/stocks/{symbol}/xray` | **是** |
| `read:rag` | `POST /api/v2/rag/similar-news` | **是** |
| `audit:ledger` | `POST /api/v2/charter/audit-ledger` | **严禁默认授予** |

管理类与配置修改类路径**不在开放规则白名单内**，任何 Bearer 令牌访问均直接返回 `403`。

### 2.3 单一事实源 OpenAPI 契约（`GET /api/v2/openapi.json?tier=a`）
开放接口文档 MUST 直接由运行期作用域规则表动态过滤生成（标注 `x-tier: "a"` 与对应 `x-required-scope`），确保对外文档与网关真实鉴权边界永不漂移。

---

## 3. 本机 MCP（Model Context Protocol）协议桥规范

### 3.1 架构定位与安全边界
MCP 服务作为一个极简的 **JSON-RPC 2.0 over stdio** 协议桥运行，零业务逻辑复制，具备以下安全硬约束：
1. **仅限直连本机**：客户端与服务端双重限制基地址必须为 `127.0.0.1`、`localhost` 或 `[::1]`，禁用环境变量代理与 HTTP 重定向；
2. **上下文预算保护（Compact First）**：区别于直接吐出数 MB 原始 JSON 撑爆模型上下文窗口的粗放设计，所有复盘类工具 MUST 默认返回精简结构（单次响应典型 `< 20 KiB`），并对超长结果实施确定性字节/条数截断且显式标注 `truncated: true`；
3. **可读错误自纠**：遇到 `4xx`/`5xx` 或连接失败时，工具 MUST 返回包含状态码与脱敏说明的可读错误文本而非崩溃 stdio 会话，使上层 Agent 能够单轮自我修正参数；
4. **隐私边界**：个人交割单审计工具默认**不在 MCP 工具清单中暴露**。

### 3.2 标准 MCP 工具清单（8 个高密度只读工具）

| 工具名 | 所需 Scope | 底层端点 / 数据契约 | 典型返回体积与用途 |
| :--- | :--- | :--- | :--- |
| `dx_daily_brief_summary` | `read:brief` | `GET /api/v2/daily-brief/compact` | ~8–15 KiB；获取 3 灯仓位、Top 主线、明日盯盘与暗线总览（首选入口） |
| `dx_board_detail` | `read:brief` | 按 `board_code` 从复盘中抽取单板块详情 | ~6–12 KiB；下钻单个主线的领涨梯队、微结构、排雷证据与直接新闻 |
| `dx_darkline_clues` | `read:brief` | 抽取当日 `emerging_clues` | ~2–5 KiB；专门获取未进前排主线的探索性暗线萌芽 |
| `dx_mainline_rotation` | `read:brief` | `GET /api/v2/daily-brief/rotation` | 跨日主线热度矩阵、龙头接力与电风扇轮动判定 |
| `dx_stock_xray` | `read:market` | `GET /api/v2/stocks/{symbol}/xray` | 个股行情摘要、所属核心概念、近期直接催化与历史上榜记录 |
| `dx_signal_scorecard` | `read:brief` | `GET /api/v2/daily-brief/scorecard` | 样本外滚动信号记分卡与风格退化守卫灯 |
| `dx_similar_news` | `read:rag` | `POST /api/v2/rag/similar-news` | 严格 PIT（`< before`）历史相似催化新闻检索 |
| `dx_capabilities_status` | `read:brief` | `GET /api/v2/system/capabilities` | 查询 11 项依赖能力当前是否 `usable` 及数据新鲜度 |

### 3.3 支持的 JSON-RPC 2.0 最小方法集
- `initialize` → 返回协议版本（如 `2024-11-05`）、服务端元信息与 `capabilities.tools`；
- `notifications/initialized` → 无响应确认；
- `ping` → `{}`；
- `tools/list` → 返回按授权 Scope 过滤后的工具定义及完整 JSON Schema `inputSchema`；
- `tools/call` → 执行工具并返回标准 `{ "content": [{ "type": "text", "text": "..." }], "isError": false }`。

---

## 4. 事实驱动 AI 流式研报与非对称 HITL 协议

当系统可选接入文本生成模型提供“盘后复盘讲评”或“交割纪律教练”时，MUST 遵守以下四项硬规范：

1. **统一 NDJSON 心跳流协议**：
   - 响应 `Content-Type: application/x-ndjson`，每行输出一个独立 JSON 帧：`meta` → `delta*` → `done | error`；
   - 在深度思考模型长静默期间，每 `15s` 自动注入一行 `{"type":"ping"}` 保活帧，防止代理或客户端超时断链。
2. **不可覆盖合规护栏**：
   - 任何自定义用户提示词尾部 MUST 强制拼接不可覆盖的系统护栏：仅允许归纳已给定的白盒客观事实、正反证据与风控纪律偏差，**严禁预测次日涨跌、给出目标价或推荐具体买卖点**。
3. **非对称人机确认（Asymmetric HITL）**：
   - 任何涉及个人私密数据（如交割单脱敏统计摘要）外发至外部模型前，MUST 要求用户逐次显式确认（确认超时按拒绝处理，fail-closed），且**严禁提供“私密读免确认”开关**。
4. **图表与数值确定性下沉**：
   - 所有行情价格、收益率、分位与图表数据 MUST 由后端确定性工具产出并由前端确定性渲染，严禁由生成式模型手写数值或拼装图表。

---

## 5. 合规验收标准

1. `dxmcp_` 令牌经带 `X-Forwarded-For` 代理头的请求访问时 MUST 被 Gate 1 直接以 `403` 拒绝；
2. 令牌无 `read:rag` 权限调用 `/api/v2/rag/similar-news` MUST 返回 `403`，超出限流配额返回 `429` 且携带 `Retry-After`；
3. `GET /api/v2/openapi.json?tier=a` 列出的每条路径均与网关规则表 100% 一致；
4. MCP stdio 端到端走通 `initialize` → `tools/list` → `tools/call(dx_daily_brief_summary)` 且响应体受紧凑预算约束。
