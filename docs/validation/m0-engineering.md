# M0 工程验收 G0-A

日期：2026-11-18。结论：**G0-A 通过；G0-B 按已声明的日线接入/覆盖核算/探索性回放范围通过，M0 完成。** 本文合成工程夹具为 TEST.* / synthetic，真实来源证据另见 [G0-B](m0-source.md)。未产生预测、题材或买卖判断，未取得严格历史研究资格。

当前版本已通过 77 项测试、fmt/Clippy 和实际容器检查；使用 14 个迁移。最新镜像、构建指纹与真实回放见本文末尾“逐日交易范围更新”。以下初次验收及后续更新按发生顺序保留，不将早期镜像或测试数量作为当前版本。

## 初次构建与运行证据（历史记录）

- Rust 1.97.1，Cargo.lock 固定，PostgreSQL 17，Docker Compose。
- 初次验收镜像：`sha256:fddde591517d9643e28470c8760b5f8a7dc4671f749f1317d405524420ef6e8d`。
- 服务 build_fingerprint：`aadc639888e579bc10b50d516f74470d30656671fdba7e86c2da2760d9f56beb`。由源码/迁移/工具链/锁文件内容计算；当前目录没有 Git 仓库，不伪造 commit SHA。
- 基础镜像摘要见 Dockerfile/compose.yaml；正式构建 `--locked`。13 个迁移成功；独立测试空库与重复迁移均通过。
- 运行地址 `http://127.0.0.1:18080`；app 与 postgres 容器均已实际启动。应用为非 root、只读根文件系统，数据库端口不发布；应用与迁移账户分开。
- 完整 `bash scripts/check.sh`：59 个测试通过，0 失败；包含格式检查与全部 target 的 Clippy（告警视为失败）。随后原始 JSON 保真调整再次通过全 target Clippy 与 news_mapping/news_source 专项测试。`bash -n scripts/source-news-local.sh` 通过且脚本已实际使用。
- OpenSpec 严格校验通过；文档工件 complete 不作为代码完成依据。

## 强制场景与证据位置

| 场景 | 真实验证 |
|---|---|
| 后发新闻、修订正文、撤回、原文不能冒充当前版本时间 | tests/pit_news.rs、news.rs、news_mapping.rs、领域 time 测试 |
| 迟到行情、未完成日线、会话和区间 | tests/pit_market.rs、pit_calendar.rs、calendar.rs |
| 未来关系、后来获知、修订有效区间后不回退旧版 | tests/pit_relations.rs、pit_security.rs；增加互不重叠独立区间回归 |
| 精确值、非法精度/无时区入隔离 | tests/market.rs、ingestion.rs、value 测试；NUMERIC 真实往返 |
| 原在线输入、封存后补录、未提交版本隔离 | tests/datasets.rs、consistent_reads.rs；同一只读事务及准确成员清单 |
| 并发重复导入、解析器升级、不可变事实/快照 | tests/facts.rs、快照数据库测试；唯一约束与不可变触发器 |
| 两个实际 worker 子进程竞争 | tests/process_recovery.rs；最终一次尝试、一份结果 |
| 快照写入未提交时 SIGKILL | 同上；用专用测试库 advisory lock 确定屏障，事务整体回滚，接管重做 |
| 快照已提交、终态提交前 SIGKILL | 同上；保留检查点与原哈希，接管只完成剩余步骤，不重复快照 |
| 旧代次、心跳、重试预算、无进展、总时限、关闭及取消竞态 | tests/leases.rs、checkpoints.rs、recovery.rs、worker.rs、control.rs、finish.rs |
| 成功空输入与质量不足、来源空/失败/未采集 | tests/finish.rs、news_quality.rs、quality_gate.rs、news_source.rs |
| CLI 时间不能回填、fixture 模式显式、封存入口 | tests/cli.rs；实际 dx 子进程测试 |
| 健康、幂等创建、状态、未来过滤、稳定分页、质量参数 | tests/health.rs、api_create.rs、api_status.rs、api_snapshots.rs、api_quality.rs |

测试使用 scripts/test-db.sh 创建的专用临时 PostgreSQL 容器，每个 sqlx::test 单独建库；没有向用户来源数据库迁移或写入。强杀测试在专用库中人为令租约到期以避免等待默认租约，应用接管代码和真实子进程照常执行。

## Docker 实际端到端

按 [使用说明](../m0-usage.md) 生成、导入 reference/news/market 三个文件，共五类事实，封存后提交两个独立幂等键。

| 项目 | 实际值 |
|---|---|
| data_version | `44e69e61-205b-44d6-95e8-b7ea16da1b8d` |
| run A | `56fa5b31-538f-440f-8b23-cba582bd3d26` |
| run B | `6690f780-e895-4a03-8788-51bca7c9dc10` |
| 时点 | `2026-01-05T07:00:00Z` |
| 两运行内容哈希 | `6a6bd7ff27c3c3a1413e32f0d4d987187ddbccfa027ae179339a6ce361e42c38` |
| 运行状态 | 两者 succeeded，checkpoint=1，attempt_count=1 |
| 输入 | 5 个选中版本，2 个新闻/行情观测 |
| 质量 | complete，但 research_blocked=true，原因 synthetic_input |

实际调用 `/health/ready`、创建/状态/快照/质量接口，输出存于被忽略的 `.local/demo/`。之后导入真实新闻并分别重启 PostgreSQL、应用容器，readiness 恢复，原快照内容与哈希保持不变。未删数据卷。

容器验收发现 CLI seal 缺少显式 synthetic 开关，已修正并补进 tests/cli.rs；最终镜像与上述结果包含该修复。失败尝试不算作通过，实际重新完成了整条链路。

## 2026-11-18 继续实施后的回归验收

本轮新增当前证券采集锚定及只读适配、行情原始证据分页采集和独立暂存迁移 0014。`bash scripts/check.sh` 全量通过：fmt、Clippy 全 targets 告警为错误、65 项测试；新增用例覆盖首次采集并发复用、旧哈希兼容、未知状态、来源只读、精度原值证据、分页重复及批次提交失败后的原子回滚。最终日志保存在 `.local/check-current-final.log`；OpenSpec 严格验证通过。

Docker 镜像为 `sha256:c7edee758ec93e6bf1e0fc393b9247094e0ba85771908f59587979172ad00cb2`，运行构建指纹为 `15b9f15459a73a5575665520aa69f4be7c2f317a49a6880b9cd9f532113ff3ff`。已完成显式迁移、应用更新及 readiness 核验；本轮没有重复执行完整合成 demo，新功能的真实小样本验收见 [G0-B 记录](m0-source.md)。追加证券与行情原始证据、更新容器后，已核对上表运行 A 的既有快照哈希保持不变；G0-B 仍未通过。

## 当前限制

正常交易时段确认后，新增正常竞价日历适配及来源读取；`bash scripts/check.sh` 全量 70 项测试、fmt/Clippy 通过，日志为 `.local/check-regular-session.log`，OpenSpec 严格验证通过。新增覆盖午休、15:00 收盘、显式休市、规则范围、有界只读、重复导入、缺日期失败及收盘前不可读取完整日线。批次审计修正为保存结果 exhausted，失败不能在数据库中误标为已耗尽；已有不可变审计记录不重写。

本次无结构迁移。Docker 镜像为 `sha256:02271f6e0b20cd8637190e730c7549a1ccf99e6fa94dd33ceb93a81e929d3a6e`，构建指纹为 `90bf21dff77add3a8b757e536deb09e6b1c4f867e598aaaab0fc9c37b31beb42`。已更新应用容器，readiness=ready，运行 A 既有快照哈希仍与上表一致。真实日历 12 条及重复复用见 [G0-B 记录](m0-source.md)。

终稿新闻契约更新后，`bash scripts/check.sh` 全量 66 项测试、fmt 与 Clippy 通过，日志为 `.local/check-final-news.log`；OpenSpec 严格验证通过。Docker 镜像更新为 `sha256:62007c9acd6f93f85716ddbf05c364e01f6c9b8721375ee8c327dd7c87b804ba`，运行构建指纹为 `a8ea70aa39e5742d5416df154094fea88a6bfb83bd627d6a4a392c9edc81953d`。本次无数据库结构变更；容器更新后 readiness=ready，旧运行 A 快照哈希仍与上表一致。真实新闻 v2 的 8 条解释及重复复用见 [终稿验收](m0-source.md#终稿新闻契约验收v2当前有效)。

首版只支持日线输入回放、固定规模清单及本机 CLI/API，无前端或预测模块。封存捕获完整性只针对本库当前已提交的版本，不等于外部来源完整。新闻终稿、已核验规则范围的正常交易日历及不复权稳定日线已接入，真实采集上下文复核和探索性历史回放已通过，详见 [G0-B 状态](m0-source.md)。日线稳定终稿契约已解除修改/删除日志要求；未知准确公开时刻、日历历史公告证据和缺失历史证券状态仍限制严格历史研究资格。新闻修订/撤回、量额交易时段及价格方向未知均已移出当前阻塞条件。未配置 CI；统一检查入口可供后续 CI 使用。


## 不复权日线接入更新（2026-11-18）

`bash scripts/check.sh` 全量 73 项测试、fmt/Clippy 通过，日志 `.local/check-unadjusted-market.log`；新增真实复核示例后额外 Clippy 全目标及 fmt 检查通过，示例以实际清单执行 freeze/verify 并验证后续补录不改变旧结果。OpenSpec 严格验证通过。本次没有新增数据库结构迁移，仍为 0001–0014。

Docker 镜像：`sha256:fd71db6e7ca7d88a7cc8cf7d114ddb6617a619f527f31614a6a19e702a45623a`；构建指纹：`a79d390af753b016a27adfe1281035eb8f1ef718551dc3fb34adee55b83f44ae`。已更新应用容器，live/ready 均正常；既有运行 A 的快照哈希仍为 `6a6bd7ff27c3c3a1413e32f0d4d987187ddbccfa027ae179339a6ce361e42c38`。真实 12 条日线、重复 4 条复用及 36 版本清单复核见 [来源验收](m0-source.md)。CI 仍未配置。


## 稳定日线终稿与真实探索性回放更新（2026-11-18）

`bash scripts/check.sh` 全量 75 项测试、fmt/Clippy 通过（`.local/check-final-daily-complete.log`）。新增验证覆盖：终稿解析升级不改来源证据及首次采集、旧游标前迟到日线的补扫，以及探索性模式即使数据质量 complete 也不能取得研究资格。两个真实 Docker 回放各完成 2 个日收盘时点，追加新行情后完整快照相同；详见 [来源验收](m0-source.md)。

构建指纹：`da6f82c434e67d21f7085f819bb081715d26fd16e30c736c33d07adb384dd30a`；镜像：`sha256:b438d2877170367c6f1f044f9928e25e2e8bbb81f13861bc45b72ae375e82c42`。应用已更新且 ready；本次没有结构迁移。既有 G0-A 快照及真实 strict_live 采集清单复核仍一致。P0 完成与未完成的逐项证据见 [完成审计](p0-completion-audit.md)。

## 逐日交易范围更新（当前版本，2026-11-18）

`bash scripts/check.sh` 全量 **77 项测试**、fmt 和 Clippy 通过，日志 `.local/check-observed-daily-complete.log`。新增真实 PostgreSQL 测试验证独立名单分母、缺行、缺日期、未来日期不投射、名单冲突、严格模式限制、补采不改旧快照；旧 JSON/政策哈希兼容测试通过。先执行了 6 项相关测试，再执行全量检查；没有重复执行无关验证。

构建指纹：`e143da2ec525bd0e5fa17aa99d0ae67f42a8139f6c5c3567f9c2e7e4d006d259`。镜像：`sha256:4258538056144c8e78bdc1bdebd57a2554a7fac8be25c130c665ba58a23b32bf`。已更新本项目应用容器，ready 正常；未新增结构迁移，仍为 0001–0014。新真实回放与旧真实 strict_live 快照复核通过，见 [来源验收](m0-source.md)。G0-A/G0-B 在当前声明范围通过，CI 仍未配置。
