# RFC-0010：多渠道异步事件推送与防骚扰状态机规范

- **编号**：RFC-0010
- **类别**：Standards Track（事件触达）
- **状态**：Final
- **依赖规范**：[RFC-0002](RFC-0002-post-close-linkage-and-microstructure-engine.md)、[RFC-0003](RFC-0003-news-enrichment-and-authority-scoring.md)、[RFC-0007](RFC-0007-outbound-http-and-capability-matrix.md)、[RFC-0009](RFC-0009-concept-lifecycle-and-compact-brief-schema.md)

---

## 1. 摘要

本规范定义盘后短线复盘系统的多渠道异步事件推送架构、结构化事件模型、三层防骚扰去重状态机（冷却时间、边沿触发与显式复位、单日去重）以及面向飞书交互卡片、企业微信 Markdown 与通用签名 Webhook 的消息封装和字节安全截断协议。

---

## 2. 架构边界与异步隔离不变式

1. **严禁阻塞业务主链路**：所有外部推送投递 MUST 在独立的异步任务队列或工作通道中执行；推送超时、对端 5xx 或配置错误 MUST NOT 阻塞、延迟或回滚每日复盘落盘与新闻 CDC 游标推进；
2. **复用统一传输层**：所有推送通道 MUST 复用 [RFC-0007](RFC-0007-outbound-http-and-capability-matrix.md) 的统一出站 HTTPS 客户端、重试退避策略（4xx 不重试、5xx/网络错误最多重试 3 次）与凭据脱敏日志；
3. **绝对隐私隔离**：推送载荷 MUST 仅包含公开行情、公开复盘摘要、公开权威新闻与公开异动红线，**严禁推送任何个人交割单明细或私人账户资产信息**；
4. **可读中文呈现**：用户可见消息正文 MUST 使用自然中文标签，严禁直接泄漏内部枚举名、错误堆栈或调试字段。

---

## 3. 事件类型与载荷契约

系统定义三类标准推送事件（`NotificationEvent`）：

| 事件类型 | 触发时机 | 核心载荷内容 |
| :--- | :--- | :--- |
| `daily_brief_ready` | 交易日盘后复盘封存入库完成 | 报告日、3 灯环境与仓位档位、市场广度与成交额、Top-3 主线与排雷态、明日盯盘核心（含 6 位代码）、严重异动红线、探索性暗线萌芽 |
| `high_authority_catalyst` | 异步新闻富化捕获 `T1` 或 `T2` 级非摘要重点催化 | 权威等级、发布时间、新闻标题、匹配题材/标的、L1/L2 客观归因摘要（不含多空预测） |
| `anomaly_redline_alert` | 盘后监测到强势高标进入 `imminent` 或 `triggered` 状态 | 证券代码与名称、连板数、10 日/30 日偏离度、明日剩余安全空间、主驱题材 |

---

## 4. 三层防骚扰与恢复状态机

为防止重复轮询、游标重试或跨界重复新闻造成消息轰炸，推送网关 MUST 内置三层确定性防骚扰门控：

1. **事件键冷却去重（Cooldown Dedup）**：
   - 按 `(event_type, target_key)` 记录最近成功投递时间戳 `last_sent_at`；
   - 在配置冷却窗口 `cooldown_secs`（例如重点催化默认 `1800s`，盘后复盘按 `report_date` 唯一键）内，重复触发 MUST 被静默抑制并计入抑制计数。
2. **边沿触发与显式复位（Edge Trigger & Explicit Reset）**：
   - 对状态型告警（如异动红线），维护状态表 `active_state[(event_type, target_key)] -> bool`；
   - 仅在状态由 `false -> true` 跃迁时触发推送；
   - 当标的退出告警列表时，MUST 将其状态**显式复位为 `false`**（而非从映射表中删除键），确保其后续再次触线时能正确重新触发而不是被误判为首次观测基线。
3. **单日幂等键（Once-Per-Session Key）**：
   - `daily_brief_ready` 按 `(report_date, brief_version)` 保证每个交易日默认仅推送一次（显式人工测试命令除外）；
   - `high_authority_catalyst` 按 `public_id` 保证同一条新闻最多推送一次。

---

## 5. 多渠道消息封装与安全截断协议

### 5.1 飞书自定义机器人（`feishu`）
- **消息形态**：优先发送 `msg_type = "interactive"` 的 `lark_md` 结构化卡片，单卡片字符上限控制为 `28,000` 字符以内；
- **安全签名**：若配置 `secret_env`，每次投递尝试 MUST 使用当前 Unix 秒级时间戳重新计算签名：
  - 待签字符串：`"<timestamp>\n<secret>"`；
  - 算法：`Base64(HMAC-SHA256(key = "<timestamp>\n<secret>", msg = ""))`；
  - 在 JSON 顶层注入 `timestamp`（字符串）与 `sign`；
- **业务错误识别**：HTTP 200 但响应体 `code != 0` 时视为投递失败，且业务错误码不触发无意义重试。

### 5.2 企业微信群机器人（`wecom`）
- **消息形态**：`msg_type = "markdown"`；
- **UTF-8 字节精确截断（强要求）**：企业微信 API 硬限制 Markdown 内容不超过 **4,096 UTF-8 字节**（非字符数）。发送前 MUST 按 UTF-8 字节边界安全截断至 `<= 4,000` 字节（预留省略提示尾注），严禁在多字节中文字符中间切裂导致非法 UTF-8 序列。

### 5.3 通用 JSON Webhook（`webhook`）
- 以 `POST` 发送标准 `NotificationEvent` JSON 载荷；
- 若配置 `secret_env`，在请求头注入 `X-DX-Timestamp`（Unix 秒）与 `X-DX-Signature: sha256=<hex(HMAC-SHA256(secret, timestamp + "." + raw_body))>`，便于接收方验签。

---

## 6. 合规验收标准

1. 飞书 HMAC-SHA256 签名在固定时间戳与密钥下与标准测试向量逐字节一致；
2. 企业微信字节截断函数对包含 3 字节中文、4 字节 Emoji 与 ASCII 混排的超长 Markdown 截断后，输出始终为合法 UTF-8 且字节长度 `<= 4000`；
3. 防骚扰状态机在冷却期内抑制重复触发、退名单复位 `false` 后再次进入能准确重触发、同一 `public_id` 不重复推送；
4. 推送目标返回 4xx 时不重试、5xx 时按有界退避重试、且整个失败过程不影响调用方业务成功返回。
