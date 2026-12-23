# RFC-0009：概念成员双时态生命周期、归一化复盘载荷与区间缓存协议

- **编号**：RFC-0009
- **类别**：Standards Track（数据演进与传输）
- **状态**：Final
- **依赖规范**：[RFC-0001](RFC-0001-storage-and-cache-architecture.md)、[RFC-0002](RFC-0002-post-close-linkage-and-microstructure-engine.md)、[RFC-0008](RFC-0008-external-data-and-service-wire-contracts.md)

---

## 1. 摘要

本规范解决盘后复盘系统在长期运行中的三项数据演进问题：(1) 在不扩张 4 实体精简核心的前提下，为概念成员引入**双时态生命周期元数据**，逐步根治静态概念词典历史回溯偏差；(2) 通过 **`boards_by_code` 字典归一化**与**精简摘要 DTO（`CompactDailyBriefSummary`）**消除多榜单重复嵌套导致的 MB 级载荷膨胀，为开放 API、MCP 与消息推送提供稳定低字节契约；(3) 定义**区间感知缓存版本探针**，避免新交易日落盘连带击穿所有历史区间缓存。

---

## 2. 概念成员双时态生命周期协议

### 2.1 动机
若概念目录仅以原地覆盖方式保存最新成分清单，历史日期回填与长期滚动记分卡会产生“用今日新增概念解释数月前涨停”的前视偏差。同时，为守护 [RFC-0001](RFC-0001-storage-and-cache-architecture.md) 的 4 实体精简边界，不应为概念历史引入复杂的独立时序宽表。

### 2.2 成员对象扩展 Schema
在 `concept_board.members` JSON 数组的每个成分元素中，允许并推荐维护以下可选生命周期字段（向后兼容未携带该字段的既有记录）：

```json
{
  "code": "000001.SZ",
  "name": "示例证券",
  "is_core": true,
  "weight": 95,
  "assoc_desc": "核心业务说明",
  "first_seen_at": "2026-10-01T13:00:00Z",
  "last_seen_at": "2026-12-23T13:00:00Z",
  "removed_at": null
}
```

合并（Merge-Upsert）规则：
1. 新导入批次中首次出现的成员：设置 `first_seen_at = captured_at`，`last_seen_at = captured_at`，`removed_at = null`；
2. 既存在成员在本次导入中仍保留：保留原 `first_seen_at` 不变，更新 `last_seen_at = captured_at`，若此前曾标记剔除则重置 `removed_at = null`；
3. 原有活跃成员未出现在本次全量导入中：保留成员历史元数据（或按归档上限保留），标记 `removed_at = captured_at`；
4. 活跃成员计数 `member_count` 与 `core_count` MUST 仅统计 `removed_at == null` 的活跃成员；
5. **按时点过滤（As-Of Membership Filtering）**：面向历史截断时刻 `as_of` 构建复盘时，仅采纳满足 `(first_seen_at IS NULL OR first_seen_at <= as_of) AND (removed_at IS NULL OR removed_at > as_of)` 的成员。

---

## 3. 归一化复盘载荷与精简摘要 DTO

### 3.1 `boards_by_code` 归一化去重视图
完整盘后复盘对象中包含多个概念榜单（热门主线、领涨、领跌、晚间发酵、哑火及四象限），直接嵌套完整板块与成分股对象会导致同一板块在同一 JSON 中重复出现 2–4 次（典型载荷 2.5–3.5 MB）。

归一化编码规范（`NormalizedBriefEnvelope`）：
1. 顶层提供单一字典 `boards_by_code: Map<board_code, BoardSnapshot>`，每个板块仅完整序列化一次；
2. 各榜单数组（`top_hot_codes`、`top_strong_codes`、`top_weak_codes`、`evening_buzz_codes`、`silent_news_codes`）仅存储有序 `board_code` 字符串引用；
3. 客户端或服务端反序列化时按引用 O(1) 还原完整对象；对于既有的旧版封存行，读路径 MUST 保持 100% 向后兼容。

### 3.2 对外稳定精简摘要契约（`CompactDailyBriefSummary`）

面向开放接口、MCP 工具与推送模板，系统 MUST 提供高信息密度的精简复盘摘要端点（`GET /api/v2/daily-brief/compact?date=YYYY-MM-DD`），典型未压缩体积 MUST 控制在 **20 KiB 以内**（gzip 后 `< 6 KiB`）：

```json
{
  "schema_version": "dx-brief-compact-v1",
  "report_date": "2026-12-23",
  "market_session_date": "2026-12-23",
  "as_of_shanghai": "2026-12-23 21:00:00",
  "content_hash": "<64-hex>",
  "market_pulse": {
    "up_count": 3120,
    "down_count": 1840,
    "limit_up_count": 72,
    "limit_down_count": 8,
    "total_amount_billion_cny": 1520.4,
    "equal_weight_mean_ret": 0.0082
  },
  "macro_lights": {
    "volume_label": "常态",
    "emotion_label": "中位·转强↑",
    "mainline_label": "有真主线",
    "charter_tier": "进攻档",
    "position_cap_pct": 30
  },
  "sentiment_stage": "主升活跃",
  "max_limit_up_streak": 5,
  "top_mainlines": [
    {
      "rank": 1,
      "board_code": "cls82534",
      "board_name": "示例主线",
      "heat_score": 88.4,
      "board_ret": 0.042,
      "limit_up_count": 9,
      "amount_billion_cny": 412.5,
      "trap_verdict": "clean",
      "leaders": ["000001.SZ 证券A(3板)"]
    }
  ],
  "next_day_watchlist": [
    {
      "security_id": "000001.SZ",
      "security_name": "证券A",
      "board_name": "示例主线",
      "slot_kind": "primary",
      "slot_label": "主力盯盘",
      "streak_days": 3,
      "first_seal_time": "09:38",
      "watch_note": "..."
    }
  ],
  "emerging_clues": [
    {
      "clue_phrase": "示例暗线",
      "clue_source": "news_co_mention",
      "stock_count": 3,
      "limit_up_count": 2,
      "actionable_candidates": ["000002.SZ"]
    }
  ],
  "disclosures": ["..."]
}
```

---

## 4. 区间感知缓存版本探针协议（Range-Aware Cache Probing）

### 4.1 动机
若单日复盘或历史区间轮动缓存键绑定全表全局 `max(ingested_at)`，每当新交易日 $T+1$ 封存入库时，所有早于 $T+1$ 的历史日期查询缓存都会被连带失效。

### 4.2 区间截断探针规则
1. 查询任意截止于 `target_date` 的单日复盘或历史区间 `[start, end_date]` 聚合数据时，标量版本探针 MUST 限定为：
   $$\text{version\_stamp}(end) = \max\{\text{ingested\_at} \mid \text{is\_trading\_day} = \text{true} \land \text{market\_session\_date} \le end\}$$
2. 仅当请求未指定截止日期（查询“最新交易日”）时，探针才取全表全局最大 `ingested_at`；
3. 历史交易日一旦封存且未在 `<= end` 区间内追加修订版本，其预压缩响应体在 LRU 缓存中永久保持有效，不受后续新交易日入库影响。

---

## 5. 合规验收标准

1. 对同一概念目录执行两轮成员增删导入后，新增成员正确记录 `first_seen_at`，保留成员维持原 `first_seen_at` 不变，移除成员标记 `removed_at` 且不计入活跃 `member_count`；
2. 归一化编码与还原后的复盘对象在语义上 100% 等价，且重复板块较多的典型复盘载荷体积显著下降；
3. `GET /api/v2/daily-brief/compact` 输出结构完整、总字节数满足紧凑预算且支持预压缩 gzip；
4. 写入新交易日 $T+1$ 的封存记录后，指定历史日 $T$ 的缓存版本探针值保持不变。
