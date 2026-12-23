# RFC-0005：运行时因果时点（PIT）自审计与研究迭代台账规范

- **编号**：RFC-0005
- **类别**：Standards Track（正确性与防泄漏）
- **状态**：Final
- **依赖规范**：[RFC-0001](RFC-0001-storage-and-cache-architecture.md)、[RFC-0002](RFC-0002-post-close-linkage-and-microstructure-engine.md)

---

## 1. 摘要

本规范定义盘后金融计算引擎的**运行时反事实因果审计协议（Runtime Causal PIT Proofing）**与**研究迭代负知识台账纪律**。通过自动化执行“未来截断 + 未来扰动 + 重复性对照”三重实验，以数学确定性证明历史日期的计算产物绝对不依赖截断点之后的任何行情或新闻输入，从机制上消灭隐性未来函数泄漏。

---

## 2. 动机与问题定义

仅依赖人工代码审查或常规单元测试无法可靠拦截隐性未来函数（例如：对全历史序列做归一化分位、未按截止日过滤交易日历、跨日新闻回溯越界、或在多线程/哈希表无序遍历下产生非确定性哈希）。任何声称满足严格时点安全（Point-in-Time Safety）的金融计算系统，MUST 具备可自动化执行的运行时因果证伪工具。

---

## 3. 反事实因果审计协议

### 3.1 截断点选择
给定包含 $N$ 个有序交易日 $[d_0, d_1, \dots, d_{N-1}]$ 的完整多日数据集 $\mathcal{D}$（含日线、指数、新闻与富化记录）与目标截断数 $K \ge 1$：
- 截断索引 $i$ MUST 满足预热下界（保证截断前已有足够多日历史窗口）与未来上界（保证截断后至少保留 2 个未来交易日，即 $i \le N - 3$）；
- 在可用区间内均匀抽取至多 $K$ 个截断点 $c_1 < c_2 < \dots < c_m$，每个截断点对应的截断时刻为当日盘后基准时点 `as_of(c)`。

### 3.2 三重反事实检验

对每个截断点 $c$ 及其对应 `as_of(c)`，设确定性计算函数为 $H(\mathcal{D}, c, \text{as\_of}) \to \text{SHA-256}$：

```text
  完整数据集 D
     │
     ├── (0) Baseline:  h_base = H(D, c, as_of)
     │
     ├── (1) Truncate:  构造 D_trunc = 严格移除所有日期 > c 的交易日/日线/指数，
     │                  以及所有 published_at > as_of 的新闻与富化记录
     │                  h_trunc = H(D_trunc, c, as_of)
     │                  断言: h_trunc == h_base
     │
     ├── (2) Perturb:   构造 D_pert = 保留所有未来记录的形状，但对每个日期 > c
     │                  的第 k 个未来交易日，将开/高/低/收/成交额/成交量/换手/市值
     │                  乘以渐进扰动因子 s_k = 1.5 + 0.03 * k，并篡改所有
     │                  published_at > as_of 的新闻标题、正文与级别
     │                  h_pert = H(D_pert, c, as_of)
     │                  断言: h_pert == h_base
     │
     └── (3) Repeat (对照组，仅当 Truncate 或 Perturb 任一失败时执行):
                        在未经任何修改的完整数据集 D 上连续运行两次:
                        h_r1 = H(D, c, as_of),  h_r2 = H(D, c, as_of)
                        • 若 h_r1 != h_r2 -> 裁定 NonDeterministic (引擎非确定性缺陷)
                        • 若 h_r1 == h_r2 -> 裁定 FutureLeakDetected (确认存在未来函数泄漏!)
```

### 3.3 输出报告契约（JSON）

```json
{
  "verdict": "clean | future_leak_detected | non_deterministic",
  "cutoffs_checked": ["2026-11-10", "2026-11-13", "2026-11-19"],
  "checks": [
    {
      "cutoff_date": "2026-11-10",
      "kind": "truncate | perturb | repeat",
      "passed": true,
      "baseline_hash": "<64-hex>",
      "actual_hash": "<64-hex>",
      "note": "human-readable diagnostic"
    }
  ],
  "summary": "concise audit conclusion"
}
```

命令行或 CI 门禁契约：
- 当 `verdict == "clean"` 时返回退出码 `0`；
- 当 `verdict` 为 `future_leak_detected` 或 `non_deterministic` 时 MUST 返回非零退出码阻断发布；
- 审计工具 MUST 内置一套不依赖外部数据库的自包含多日合成基准数据集（覆盖涨停梯队、盘中/晚间新闻、语义富化记录与多板块竞争），确保在任意隔离 CI 环境中秒级执行。

---

## 4. 确定性不变式要求

为通过 `Repeat` 检验并保证跨节点、跨运行期的规范内容哈希（[RFC-0001](RFC-0001-storage-and-cache-architecture.md) §4）100% 可复现，计算引擎 MUST 遵守以下确定性规则：
1. 任何无序哈希集合/映射在转换为有序列表或用于决定排序平手项（tie-break）前，MUST 按确定性主键（如 `security_id`、`board_code`、`public_id`）显式排序；
2. 任何归入 `content_hash` 计算范围的业务字段 MUST NOT 依赖实时系统时钟（`now()`）或随机 UUID；
3. 浮点归约顺序 MUST 确定，防止无序累加导致末位舍入差异破坏比特级一致性。

---

## 5. 研究迭代与负知识台账纪律

为防止规则和权重调优陷入“反复全历史试错导致隐性过拟合”，任何策略规则演进 MUST 配合书面迭代台账遵守以下纪律：
1. **一次性 Holdout 封印**：启动一轮参数/规则研究前，MUST 将最近 20% 历史交易日封印为一次性样本外验证窗，严禁在调参期间反复窥探 Holdout 指标；
2. **强制记录负知识**：被证伪、放大尾部回撤或仅在单一周期有效的假设 MUST 与采纳的变更同等登记，注明假设、样本窗、大面率/失败样本变化及证伪原因；
3. **因果门禁前置**：每次登记采纳的规则变更，MUST 附带通过本规范因果审计（`verdict = clean`）的证据记录。

---

## 6. 合规验收标准

1. 对合规盘后复盘引擎执行至少 3 个历史截断点的 `truncate` + `perturb` 检验，裁定结果 MUST 为 `clean`；
2. 向测试桩故意注入读取末尾未来交易日价格的缺陷，审计器 MUST 准确裁定 `future_leak_detected` 且 `repeat` 对照组通过；
3. 向测试桩注入每次调用递增变化的非确定性状态，审计器 MUST 准确裁定 `non_deterministic` 且 `repeat` 对照组失败。
