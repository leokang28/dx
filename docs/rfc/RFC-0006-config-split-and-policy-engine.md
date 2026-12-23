# RFC-0006：部署拓扑与业务策略双层配置及静态冒烟校验规范

- **编号**：RFC-0006
- **类别**：Standards Track（配置与治理）
- **状态**：Final
- **依赖规范**：[RFC-0001](RFC-0001-storage-and-cache-architecture.md)、[RFC-0002](RFC-0002-post-close-linkage-and-microstructure-engine.md)、[RFC-0004](RFC-0004-trading-charter-scorecard-and-ledger-audit.md)

---

## 1. 摘要

本规范定义系统的**双层配置物理隔离架构**：将面向运行环境的“部署拓扑与外部能力绑定配置”与面向金融算法的“声明式业务策略配置”彻底分离，并规定零 I/O 静态冒烟校验、失败关闭（Fail-Closed）加载语义、策略指纹计算与只读配置自省接口。

---

## 2. 双层隔离原则

| 配置层 | 逻辑文档标识 | 职责边界 | 对业务哈希的影响 | 脱敏与版本管理 |
| :--- | :--- | :--- | :---: | :--- |
| **部署配置层** | `deploy-config`（可采用 JSON/YAML/TOML 等结构化文档） | 11 项外部能力绑定模式（`disabled`/`managed`/`external`）、服务端点 URL、鉴权环境变量名（`token_env`）、超时与熔断阈值、开放接口鉴权与推送目标 | **零影响** | 仅存环境变量引用名，严禁明文写入密钥 |
| **业务策略层** | `policy-config`（可采用 JSON/YAML/TOML 等结构化文档） | 3 灯宏观阈值、5 维热度权重、盯盘硬过滤参数、交割单纪律与台阶晋级规则、关键词/别名补充词典 | 产生规范 `policy_hash` | 100% 无密钥，可安全纳入版本控制与跨机分享 |

核心不变式：
1. **默认等价性**：未提供外部策略文件时，内置默认策略 MUST 与基准业务规则数值 100% 等价；
2. **显式文件失败关闭（Fail-Closed）**：一旦用户通过启动参数或环境变量显式指定了外部配置文件路径，若该文件不存在、语法非法或未通过静态冒烟校验，系统 MUST 立即报错终止启动，**严禁静默吞错回退至默认配置**；
3. **单一事实源**：前端界面与辅助命令行工具 MUST 从统一策略接口或共享引擎获取当前生效阈值，严禁在客户端重复硬编码第二份筛选或门槛参数。

---

## 3. 业务策略配置规范（`policy-config`）

### 3.1 结构定义（序列化格式无关示例）

```json
{
  "policy_version": "policy-v1",
  "charter_start_date": "2026-12-22",
  "macro_lights": {
    "volume_expand_ratio": 1.15,
    "volume_shrink_ratio": 0.85,
    "emotion_low_pct": 0.30,
    "emotion_high_pct": 0.70,
    "mainline_min_limit_up": 5,
    "mainline_min_board_ret": 0.025,
    "mainline_min_mkt_share": 0.010
  },
  "heat_weights": {
    "weighted_excess": 0.25,
    "volume_liquidity": 0.25,
    "leader_echelon": 0.25,
    "close_resilience": 0.15,
    "news_catalyst": 0.10,
    "capacity_floor_share": 0.020,
    "capacity_min_damper": 0.76
  },
  "watchlist": {
    "max_families": 2,
    "max_total_stocks": 6,
    "min_board_mkt_share": 0.020,
    "early_seal_cutoff": "10:00",
    "late_raid_cutoff": "14:15",
    "max_open_board_count": 2,
    "min_primary_amount_yi": 2.0
  },
  "charter_audit": {
    "buy_window_start": "09:30",
    "buy_window_end": "10:00",
    "forbid_window_start": "10:30",
    "forbid_window_end": "14:30",
    "min_order_amount_cny": 5000.0,
    "quick_switch_secs": 300,
    "cooldown_secs": 3600,
    "max_loss_hold_days": 2,
    "hard_stop_loss_pct": 0.10,
    "stages": [
      {
        "stage": 1,
        "name": "Stage 1 · 验证期",
        "attack_cap_pct": 30,
        "thermo_cap_pct": 10,
        "defense_cap_pct": 0,
        "min_closed_trades": 30,
        "min_compliant_pf": 1.30,
        "max_severe_rate": 0.05,
        "max_drawdown_pct": 0.10
      }
    ]
  }
}
```

### 3.2 零 I/O 静态冒烟校验规则（Static Smoke Validation）

加载任何策略配置前 MUST 同步执行以下纯内存校验，返回全部违反项列表而非遇到首错即止：

1. **版本非空**：`policy_version` 去空白后非空；`charter_start_date` 若存在 MUST 满足 `YYYY-MM-DD` 合法日期格式；
2. **数值有限性**：全部浮点配置项 MUST 为有限数值（拒绝 `NaN` / `±Inf`）；
3. **热度权重归一化**：5 项权重均在 `[0.0, 1.0]` 且满足 $|\sum w_i - 1.0| \le 10^{-6}$；`capacity_floor_share ∈ [0.0, 0.5]`，`capacity_min_damper ∈ (0.0, 1.0]`；
4. **宏观三灯单调性**：`0.0 < volume_shrink_ratio < volume_expand_ratio`；`0.0 < emotion_low_pct < emotion_high_pct < 1.0`；`mainline_min_limit_up >= 1`；`mainline_min_mkt_share ∈ (0.0, 0.5]`；
5. **盯盘与时间围栏单调性**：`1 <= max_families <= 5`、`1 <= max_total_stocks <= 20`、`early_seal_cutoff` 与 `late_raid_cutoff` 均符合 `HH:MM`（`09:15..=15:00`）且满足 `early_seal_cutoff < late_raid_cutoff`；
6. **交易宪章与台阶规则合法性**：
   - 四个时间边界均符合 `HH:MM` 且严格满足 `buy_window_start < buy_window_end <= forbid_window_start < forbid_window_end`；
   - `quick_switch_secs <= cooldown_secs`；`hard_stop_loss_pct ∈ (0.01, 0.50]`；`min_order_amount_cny >= 0.0`；
   - `stages` 非空，所有 `stage` 编号互不重复，且 `0 <= defense_cap_pct <= thermo_cap_pct <= attack_cap_pct <= 100`，`min_compliant_pf >= 1.0`，`max_severe_rate ∈ [0.0, 1.0]`，`max_drawdown_pct ∈ (0.0, 1.0]`。

### 3.3 策略内容指纹（`policy_hash`）
通过静态校验的策略对象 MUST 按 [RFC-0001](RFC-0001-storage-and-cache-architecture.md) §4 的规范化内容哈希协议计算 64 位小写十六进制 `policy_hash`，用于版本追踪、接口暴露及实验台账归档。

---

## 4. 部署拓扑配置规范（`deploy-config`）

### 4.1 分级预设（Deploy Profile）
部署配置支持顶层 `deploy_profile` 字段，取值限定为：
- `L0`：仅启用 `market_daily` 与 `concept_catalog`，其余 9 项能力默认 `disabled`；
- `L1`：在 `L0` 基础上默认启用 `post_close_minute`、`news_feed_window`、`news_cdc_stream`；
- `L2`：全功能模式，在 `L1` 基础上默认启用 `concept_kp_mirror`、`rag_theme_member_search`、`rag_similar_news`、`llm_l2_extract`；
- `custom`：由显式逐项能力块完全指定。

### 4.2 单项能力绑定结构与凭据隔离
每项能力块包含：
- `mode`：`disabled` | `managed` | `external`；
- `provider` / `protocol`：协议适配器标识（如 `sql_view`、`wire_v1`、`sidecar_adapter`）；
- `url`：外部或托管服务基地址（支持 `http://` 与 `https://`）；
- `auth_header` 与 `token_env`：鉴权请求头名称与**环境变量名**（运行期从环境变量读取实际密钥，严禁在配置字段中鼓励明文存储 Secret）；
- `timeout_secs`（`1..=120`）、`max_retries`（`0..=5`）、`circuit_breaker_threshold`（`1..=50`）、`circuit_breaker_cooldown_secs`（`5..=600`）。

优先级规则：显式环境变量覆盖 > `deploy-config` 显式能力块 > `deploy_profile` 预设默认值。

---

## 5. 自省接口与离线校验工具契约

1. **只读策略自省接口**：`GET /api/v2/system/policy`
   - 返回 `200 OK` JSON 对象，包含 `source`（`"builtin_default"` 或配置文件名，严禁暴露完整宿主机绝对路径）、`policy_version`、`policy_hash` 与完整脱敏 `policy` 对象；
2. **离线预检命令**：提供无副作用静态检查入口（如 `policy-check`），同时校验策略文件与部署文件合法性，打印 `policy_hash`、各能力生效模式与任何告警/错误项，存在任意错误时以非零状态码退出。
