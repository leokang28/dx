# RFC-0001：精简持久化模型、不可变封存与分层缓存规范

- **编号**：RFC-0001
- **类别**：Standards Track（存储与性能）
- **状态**：Final
- **依赖规范**：无（基础规范）

---

## 1. 摘要

本规范定义盘后短线复盘系统的最小持久化数据模型、写时密码学封存与读时完整性核验协议、大对象旁路投影策略、数据库连接治理基线以及分层并发缓存语义。任何关系型或文档型存储实现只要满足本规范中的 4 实体模型、只追加不变性约束与读路径复杂度边界，均视为合规实现。

---

## 2. 核心设计目标与不变式

1. **写时封存、读时零重算**：每日盘后复盘产物一旦生成，MUST 在写入前完成全部确定性计算与内容哈希封存；读取路径 MUST 直接反序列化已封存产物并核验完整性，严禁在高频读请求中重新执行全量金融模型计算。
2. **精简四实体边界**：核心持久化层 MUST 收敛为 4 个逻辑实体（架构身份、概念目录、新闻富化、每日复盘），不得为临时统计、个人隐私账务或非核心中间状态无限扩张表结构。
3. **只追加不可变性（Append-Only Immutability）**：每日复盘存储实体 MUST 在存储引擎层强制禁止就地更新（`UPDATE`）与删除（`DELETE`）；同一交易日的重新计算 MUST 通过追加新的修订版本号（`revision_key`）实现。
4. **列表与聚合路径零大对象解压**：元数据查询、多日轮动矩阵、情绪历史曲线与跨年信号记分卡 MUST 仅读取行内标量字段或轻量级紧凑摘要投影，严禁全量读取或解压 MB 级完整复盘正文。

---

## 3. 四实体逻辑数据模型

### 3.1 实体一：架构身份守卫（`schema_identity`）

单行配置表，用于在服务就绪探针中校验存储结构与协议族的一致性。

| 字段 | 逻辑类型 | 约束 | 语义 |
| :--- | :--- | :--- | :--- |
| `singleton` | Boolean | 主键，强制为 `true` | 保证全表仅允许单行 |
| `schema_family` | String | 非空，恒定为系统协议族标识 | 防止误连旧版或不相容数据库 |
| `schema_version` | String | 非空语义版本号 | 当前逻辑模型版本 |
| `initialized_at` | Timestamp (TZ) | 非空 | 首次初始化时间 |

就绪探针（Readiness Probe）MUST 同时验证：(a) 所有持久化结构迁移均已完整应用且校验和一致；(b) `schema_identity` 单行存在且 `schema_family` 与当前服务声明完全一致；任一失败 MUST 返回服务不可用（HTTP `503`）。

### 3.2 实体二：概念目录（`concept_board`）

存储细粒度题材/概念及其成分证券集合。

| 字段 | 逻辑类型 | 约束 | 语义 |
| :--- | :--- | :--- | :--- |
| `board_code` | String | 主键，去空白后非空 | 概念唯一标识 |
| `board_name` | String | 去空白后非空 | 概念展示名称 |
| `is_thematic_concept` | Boolean | 非空，默认 `true` | 是否属于有效题材概念（区分宽泛风格/地域标签） |
| `member_count` | Integer | `>= 0` | 成分证券总数 |
| `core_count` | Integer | `>= 0` | 核心关联成分数量 |
| `members` | JSON Array | 必须为数组 | 成分对象数组（含代码、名称、核心标记、权重、业务关联描述及可选生命周期时间戳） |
| `content_hash` | String | 长度恒为 64（小写 hex） | 规范化内容 SHA-256 摘要 |
| `captured_at` | Timestamp (TZ) | 非空 | 上游采集时间 |
| `updated_at` | Timestamp (TZ) | 非空 | 本地写入更新时间 |

存储层 SHOULD 为高频有效题材查询建立部分索引：`(board_code) WHERE is_thematic_concept = true AND member_count BETWEEN 3 AND 400`。

### 3.3 实体三：异步新闻富化记录（`news_enrichment`）

存储经规则匹配与可选语义检索/事件抽取后的幂等新闻关联事实。

| 字段 | 逻辑类型 | 约束 | 语义 |
| :--- | :--- | :--- | :--- |
| `public_id` | String | 主键，非空 | 上游新闻全局稳定幂等标识 |
| `source` | String | 非空 | 新闻来源标识 |
| `published_at` | Timestamp (TZ) | 非空 | 严格可信发布时间（严禁缺失时伪造当前时间） |
| `level` | String | 非空 | 原始电报级别（如 `A` / `B` / `C`） |
| `primary_topic` | String | 非空 | 初始主题分类 |
| `title` | String | 非空 | 新闻标题 |
| `rule_version` | String | 非空 | 产生该记录的规则引擎版本号 |
| `semantic_provider` | String | 可空 | 参与语义增强的提供方标识；纯规则直配时为 `null` |
| `enrichment_json` | JSON Object | 必须为对象 | 完整富化结构（概念关联、个股关联、权威分级与结构化事件） |
| `content_hash` | String | 长度恒为 64 | 规范化内容 SHA-256 摘要 |
| `enriched_at` | Timestamp (TZ) | 非空 | 富化落盘时间 |

存储层 MUST 建立按发布时间倒序的索引 `(published_at DESC)` 以支撑窗口扫描。

### 3.4 实体四：只追加每日复盘封存（`daily_brief`）

| 字段 | 逻辑类型 | 约束 | 语义 |
| :--- | :--- | :--- | :--- |
| `id` | UUID | 主键 | 单次封存版本唯一标识 |
| `report_date` | Date | 非空 | 复盘报告日期 |
| `market_session_date` | Date | 非空 | 对应的实际交易日 |
| `is_trading_day` | Boolean | 非空，默认 `true` | 是否为有效交易日 |
| `as_of` | Timestamp (TZ) | 非空 | 严格数据截断时点 |
| `as_of_shanghai` | String | 非空 | 北京时间可读时点文本 |
| `revision_key` | String | 非空 | 同日修订区分键 |
| `brief_version` | String | 非空 | 业务载荷格式版本（与源码构建指纹解耦） |
| `up_count` / `down_count` / `limit_up_approx_count` | Integer | 非空 | 行内市场广度标量 |
| `total_amount_billion_cny` | Float64 | 非空 | 行内两市成交额（亿元） |
| `equal_weight_mean_ret` | Float64 | 可空 | 行内全市场等权涨跌幅 |
| `top_concept` | String | 可空 | 当日榜首主线名称 |
| `evening_news_total` | Integer | 非空 | 盘后晚间新闻总量 |
| `rotation_summary` | JSON Array | 非空数组 | 紧凑行内主线轮动矩阵摘要（建议 <= 8 KB/日） |
| `sentiment_summary` | JSON Object | 非空对象 | 紧凑行内情绪周期指标与记分卡日摘要（建议 <= 8 KB/日） |
| `brief_json` | JSON Object | 非空对象 | 完整封存复盘载荷 |
| `content_hash` | String | 长度恒为 64 | `brief_json` 规范化内容 SHA-256 摘要 |
| `ingested_at` | Timestamp (TZ) | 非空 | 封存入库时间 |

强制约束与索引：
1. 唯一约束：`UNIQUE (report_date, revision_key, brief_version)`；
2. 不可变约束：存储引擎层触发器或等效权限机制 MUST 拒绝任何针对 `daily_brief` 的 `UPDATE` 与 `DELETE`，并抛出明确的不可变状态错误码（关系型 SQL 引擎推荐 ISO 错误码 `55000`）；
3. 最小应用权限：运行期应用账号 MUST NOT 拥有 `daily_brief` 删除权限或模式 DDL 变更权限；
4. 复合索引：
   - `(report_date DESC, ingested_at DESC)` 支撑按报告日取最新修订；
   - `(market_session_date DESC, ingested_at DESC) WHERE is_trading_day = true` 支撑所有交易日窗口查询、多日轮动与跨年记分卡。

---

## 4. 规范化内容哈希协议（Canonical Content Hash）

为确保任意语言、任意 JSON 序列化库计算出的摘要完全一致，内容哈希 MUST 按以下步骤计算：

1. 将目标业务对象转换为通用 JSON 数据树，且排除 `content_hash` 字段自身（置为空字符串或固定占位）；
2. 对所有 JSON Object 递归按键名 UTF-8 字节序进行字典序排序；
3. 对所有浮点数值进行规范化：有限数按固定精度（默认 6 位小数）舍入，`-0.0` 归零为 `0.0`，严禁出现 `NaN`/`Infinity`；
4. 以紧凑无空白格式（键与值之间无多余空格或换行）编码为 UTF-8 字节序列；
5. 计算 SHA-256 摘要并编码为 64 字符小写十六进制字符串。

读路径完整性契约：从存储层读取 `brief_json` 或 `enrichment_json` 后，服务 MUST 重新计算其规范化内容哈希并与存储列 `content_hash` 比对；若不匹配 MUST 拒绝返回并上报存储完整性异常。

---

## 5. 资源池化与分层并发缓存规范

### 5.1 连接池治理基线
所有持久化库与外部只读数据库连接池 MUST 在应用级单例中初始化并全局复用，严禁按请求现建现拆，且 MUST 显式配置：
- `max_connections`：必须大于等于单请求最大内部并发查询数（杜绝 `max_connections = 1` 导致的“假并发”）；
- `acquire_timeout`：有界获取超时（本地主库建议 5s，跨网段只读源库建议 15s）；
- `idle_timeout` 与 `max_lifetime`：主动回收长空闲与老化连接；
- `test_before_acquire = true`：出池前探活，防止跨网段或云数据库静默断链；
- 会话级安全护栏：本地主库设置语句超时（如 `10s`）与锁超时（如 `3s`）及 UTC 时区；所有上游源库连接池 MUST 在建连钩子中强制开启只读事务模式并禁止打印含敏感数据的 SQL 语句日志。

### 5.2 分层缓存与防击穿协议
高频只读端点 MUST 遵循“毫秒标量探针 + 版本键缓存 + 单飞去重 + 预压缩响应体”模式：

```text
HTTP Request (Accept-Encoding: gzip?)
  │
  ├─ 1. 毫秒级标量探针查询版本键 (仅查行内索引列，绝不碰大对象)
  ├─ 2. 查进程内有界真 LRU 缓存
  │      └─ 命中 -> 直接返回预压缩 gzip/plain 字节流 (零反序列化、零压缩 CPU)
  └─ 3. 未命中 -> 按版本键获取 SingleFlight 异步互斥锁 (并发冷请求合并为 1 次计算)
         ├─ 二次查缓存 (Double-Check)
         ├─ 并行加载所需子数据 (独立 I/O 必须并发)
         ├─ 重 CPU 编解码/哈希/压缩下放至阻塞工作线程池，严禁阻塞异步事件循环
         └─ 仅当上游全部健康无降级时写入缓存；任意降级响应 MUST NOT 写入缓存
```

缓存淘汰与压缩约束：
1. **平滑逐出**：所有进程内缓存 MUST 设置明确容量上限并采用真 LRU（或带 TTL 的真 LRU）单条逐出策略，**严禁**使用“达到阈值清空整张表（cliff-edge clear）”的暴力逐出方式；
2. **目录类缓存**：低频变更的概念目录与证券主数据 MUST 在内存中构建倒排索引并按版本戳 `(count, max(updated_at))` 或短 TTL 复用，写入路径 MUST 同步失效本地缓存；
3. **预压缩与最小阈值**：响应体大小 `>= 1024 bytes` 的可压缩文本/JSON/脚本资源 SHOULD 预压缩并同时缓存 `plain` 与 `gzip` 字节流；客户端不支持 gzip 或显式声明 `gzip;q=0` 时返回 `plain`，并统一附加 `Vary: accept-encoding` 响应头；
4. **启动异步预热**：服务监听端口就绪后 SHOULD 异步预热概念目录、证券目录及高频默认首页缓存，消除首次访问冷毛刺。

---

## 6. 兼容性与合规验收标准

任何实现被认定符合 RFC-0001，MUST 通过以下最小验收集合：
1. 重复执行迁移脚本呈幂等无操作；
2. 持久化层仅包含规范定义的 4 个核心业务实体；
3. 对 `daily_brief` 执行任意 `UPDATE` 或 `DELETE` 均被存储引擎拦截报错；
4. 相同业务对象以不同键顺序序列化产生完全一致的 64 位 SHA-256 哈希；
5. 缓存容量满载插入新键时仅逐出最久未访问的单条记录；
6. 同一冷键并发到达 $N$ 个请求时，底层只执行 1 次完整计算与加载；
7. 上游依赖降级产生的残缺结果不会被写入热缓存。
