# M1 规划、审计与首批实现验收

日期：2026-11-18。目标为具体规划全部 M1、反复审计并开始开发；不是声明整个 M1 完成。依据：[总体设计](../../design.md)、[M1 详细设计](../m1-design.md)、[三轮设计审计](m1-design-audit.md)。

## 阶段规划结果

M1 回答“当天有哪些事件、异常股票和候选群体，证据是什么”。已拆成源库直读、新闻事件、行情群体、候选日报四个独立 OpenSpec 变更，共 51 个小任务；每项有依赖和验收条件。三轮审计记录 21 个发现/风险点及修正，区分设计闭合、实现验证和外部能力待证。

## 首批实现与逐项证明

| 任务 | 实现 | 验证 |
|---|---|---|
| direct 1.1 | domain/source_read.rs 日期/证券范围、源身份、合格与拒绝结果 | 单元测试覆盖空/非法证券集合、反向/超长窗口、未收盘和微秒精度 |
| direct 1.2 | market_capture.rs 共用 DAILY_QUERY；证券身份规则归于领域 | 原 market_capture、market_source、security_source 共 8 项针对性回归通过，文本及浮点字节证据保持 |
| direct 1.3 | direct_market.rs 单元共享只读快照，唯一键分页及证券过滤 | 真实 PostgreSQL 测试在扫描期间用数据库锁设置屏障，再插入后页记录：旧扫描 3 条，新扫描 4 条；写源被拒，本库事实数为零 |
| direct 1.4 | 复用原精确值与行情标准化；拒绝记录、范围/行/字节/时间上限 | 缺价/超精度独立拒绝；零量额保留；非法键/时间、超限、查询失败都不返回完整结果；读时点由客户端实测，哈希排除分页和当前时间 |
| direct 1.5 | main.rs read-market；纯源读取不连接本库 | 真实 CLI 子进程在无 DATABASE_URL 时读取/筛选成功；错误先校验参数；旧 migrate 缺本库配置仍失败；摘要与错误不输出秘密 |
| direct 1.6 | 两个交易日全市场直读及生产查询计划诊断 | 以下真实来源证据；未保存原始副本，不写来源和本库事实表 |

上述六项已勾选，M1 为 **6/51**；源库直读变更为 **6/15**。后续引用封存、新闻直读/事件、行情统计与群体、候选日报均保持未完成，具体状态以对应 tasks.md 为准。

## 真实来源运行

运行命令见 [使用说明](../m1-usage.md)。诊断子进程显式移除 DATABASE_URL，仅连接行情来源。2026-11-16（含）至 2026-11-18（不含）、全证券、as_of=2026-11-18T08:00:00Z 的结果：

| 指标 | 实测 |
|---|---:|
| 源端独立有界 COUNT / 实际扫描 | 11159 / 11159 |
| 接受 / 拒绝 | 11145 / 14 |
| 页数 | 11 |
| 原始投影字节 | 8331913 |
| 扫描及标准化耗时 | 5488 ms |
| 完整 CLI 耗时（含连接） | 6.044 s |
| 峰值 RSS（debug 构建） | 43840 KiB |

实际客户端开始时间 2026-11-18T12:06:59.518345Z，完整接收首读时间 2026-11-18T12:07:02.642733Z；没有倒填到行情日或请求 as_of。内容摘要为 `a0d5c34cd1608ebe03822d114f125092f2eb74ee7d82a8bed8b2efc35186d233`。扫描完成，但存在 14 条拒绝记录；CLI 展示的前 8 条均为 volume 缺失，未将缺失补成零，未声称全部数据合格。

EXPLAIN 显示日期范围使用 Timescale 分块上的 stock_daily_time_idx，随后对 time/code COLLATE C 作 Incremental Sort 和 LIMIT。此为估算计划，不声称执行过 EXPLAIN ANALYZE；容量结论仅来自上述真实两日运行，不能推广为 80 日或新闻吞吐保证。

本地详细证据（不含凭证）：`.local/m1-read-market.json`、`.local/m1-read-market-measurement.json`、`.local/m1-direct-market-plan.json`。这些是诊断摘要，不是封存输入清单。

## 工程及兼容检查

针对性命令：`cargo test --locked --lib source_read`、`bash scripts/test-db.sh --test market_source --test market_capture --test security_source`、`bash scripts/test-db.sh --test direct_market --test cli`。全部通过；真实数据库测试使用临时专用 Docker 容器，无业务库迁移。

旧 M0 真实 strict_live 快照通过 `python3 .local/run-source-check.py verify .local/source-capture-check` 复核，equal=true，哈希仍为 `38095e824d0cd35c35a67558555a082460736833223d2da4d58ada2dce1b0a19`，研究限制仍保留。仅验证旧快照，不创建新事实或覆盖旧数据。

`bash scripts/check.sh` 已完整通过：格式检查、全部 target 的 Clippy（-D warnings）、84 项测试，0 失败；日志为 `.local/m1-start-check.log`。四个 M1 变更的 OpenSpec 严格验证已通过。本轮没有新增迁移，没有重新部署常驻 app 容器；新功能使用本地 Rust CLI，部署状态与代码状态分开。

## 下一批

先完成 direct 2.1—2.3 新闻终稿业务投影与只读扫描，再完成 direct 3.1—3.6 输入引用封存/重放/长窗口恢复；新闻文本规范化任务可独立推进。然后新闻事件、行情成交异常、收益资格及群体、候选冻结和日报分别逐项实现。收益复权因子的语义、历史行业/风格证据、零假设实际性能仍需在对应任务核验，不妨碍当前直读与新闻模块开发。
