# M2 多题材解释验收

变更：[explain-multiple-themes](../../openspec/changes/explain-multiple-themes/tasks.md)，对应M2-05，11/11项已完成并部署。提供显式封存上下文的单股三通道证据、分数、剔除自身的来源重叠、并列和unknown，以及CLI/API和可读报告。用法见[操作说明](../m2-explanations-usage.md)。M2-06—09角色仍未实施，M2整体尚未完成。

## 断电恢复与工程验证

2026-11-19恢复时已有9/11项记录。报告客户端与真实TCP测试已完成，但尚未勾选；原full-check.log和build.log均止于编译，没有完成证据。本次保留原日志，补充十来源并列/高度重叠、单/多候选、无新闻异动unknown和精确金额展示断言，未更改产品规则或调参。

恢复后的统一入口`bash scripts/check.sh`成功：224项测试、`cargo fmt --check`及`cargo clippy --locked --all-targets -- -D warnings`通过。日志`.local/m2-explanations/resume-full-check.log`，补充断言日志`resume-report-domain.log`。测试使用独立临时PostgreSQL，未连接业务库；本机尚无CI，未声称流水线通过。OpenSpec严格验证通过。

验证覆盖未来/未封存/跨评估日报/未声明来源/同来源多版本拒绝、重复证据不加分、反证与收盘后证据不升格、事实与响应独立、精确字符串、十来源45对与并列、128行批次及4096条预算、封存行hash损坏拒绝、源表变更不影响旧解释、只读查询不新建任务。索引检查证明既有索引可用于限定投影，不作为全市场性能结论。真实进程/TCP导出覆盖固定请求重复、目录请求冲突、不完整响应拒绝及失败不发布摘要。合成正例标记synthetic，不冒充真实研究有效性。

## 备份副本与真实样本

发布前确认无活跃M0/M1任务，保存业务库备份`before.dump`（600权限，148656908字节）和旧镜像身份。独立临时PostgreSQL恢复备份，两次运行迁移保持schema22；解释CLI和HTTP使用只有SELECT权限的账户，不提供来源凭证。每只股票CLI执行两次、HTTP报告导出两次，结果hash及input_hash一致，副本使用后已清理，备份保留。

评估日报固定为`410f48c8-2112-4f51-a2a1-bec034d9034a`，截止2026-11-17T08:00:00Z、exploratory；选择当日关联`0a126ffd-a499-4ee6-8cd7-591588c1b768`、10月20日冻结关联`d9bc9a6e-c0b0-4973-9288-fe11f1efd049`和已部署成员运行`db010933-fefe-41af-a99e-1583d544c768`。未使用当前时间生成历史请求。

预选603893.SH和000001.SZ；多重提及样本在评分前按所选封存关联中的不同新闻来源数量降序、证券代码升序选取，得到000402.SZ（22个来源）。选择依据见`selected-multiple.json`及`preflight.sh`，没有依据分数、收益或结果改选样本。

| 股票 | 来源/关联数 | 重叠配对数 | 结果 | 含义 |
|---|---:|---:|---|---|
| 603893.SH | 2/2 | 1 | single_candidate | 一个已确认共同响应来源，交易通道2分；正式相对强度仍unknown |
| 000001.SZ | 1/1 | 0 | unknown | 所选证据没有达到独立支持层级 |
| 000402.SZ | 22/22 | 231 | unknown | 22条提示全部保留并列，未因提及数量升格 |

603893.SH的响应来源为`72acbc11be903460568c0026bde3af9ee561b13565baee1cc9c8b8c68931f348`，沿用已封存的20日bootstrap共同响应，确认从2026-11-17T08:00:00Z生效，没有倒填为10月20日已知结论。业务来源unavailable；全部解释仍为causal_status=unidentified，不提供概率、注意力分配、产业因果或买卖结论。真实样本没有出现多个受支持候选；该分支由合成场景验证，不伪造真实正例。

## 发布与正式结果

镜像`dx-m2-explanations:20261119`已部署为兼容标签`dx-m0:local`。镜像ID `sha256:df57b839f4a05e5229e22b35198d727cd0101b8f0f1cc164bd4f78924fbb96b2`；构建指纹`3da6daebd86245d079a7260a89ccb3f322f99d4b0a8ea4ea07e18d6085028e5e`；规则m2-explanation-v1的hash仍为`897469654f4d13c2e31c39db2cee1e6a1783af6457d7cb848af6105ec11d9f09`。锁文件及固定基础镜像未变化，没有新增迁移，schema仍为22。

正式app/worker镜像身份一致，app的ready正常，服务为http://127.0.0.1:18080。三个正式请求各导出两次，与副本结果一致。原3份日报、2份关联、1份成员结果、10份M0快照的16份父hash，以及全部60张public表（含迁移表）行数在副本和正式查询前后均不变。旧镜像`dx-m2-members:20261119`及备份保留，发布脚本准备了检查失败时恢复原镜像的路径，本次未触发回退。

| 股票 | 正式报告 | 结果hash |
|---|---|---|
| 603893.SH | [summary.md](../../.local/reports/2026-11-17-explanations/603893.SH/summary.md) | `866361240a5203f66afbc535cf00cf6b55aa7a070f8d1807b6c85624d0e7d1e7` |
| 000001.SZ | [summary.md](../../.local/reports/2026-11-17-explanations/000001.SZ/summary.md) | `de799aacbbb002a1b14174db4e59c7a2b2c77839dbb561c15f67f246d9533968` |
| 000402.SZ | [summary.md](../../.local/reports/2026-11-17-explanations/000402.SZ/summary.md) | `e1892fb0f7a5033e94ee2e3d160d708f87868cfa7a72a7eef50f05a8df986745` |

完整证据位于`.local/m2-explanations/`：resume-build.log、resume-full-check.log、preflight.log、preflight-summary.json、deploy.log、deployed-ready.json、before/clone-after/after-hashes.txt及对应counts.txt。运行会话均已结束，不必重启已完成的副本验收。工作区无可用Git元数据；本次修改保存了原文件并做文件diff，另核查解释领域、加载器、API及客户端边界，没有声称执行Git diff。

## 断电后的外部运行限制

截至2026-11-19 16:10（Asia/Shanghai），外部行情来源容器touyan-postgres-1仍在startup阶段执行数据目录fsync，日志显示路径持续推进，尚未接受连接。旧版本worker在发布前已因来源连接失败反复启动；发布后该外部依赖限制仍存在，不能据app ready声称采集worker已恢复。未重启、清理或修改来源数据库以跳过恢复。记录见source-recovery.log及deployed-services.txt。

本次解释仅消费本地封存产物，因此上述来源暂不可用不阻碍解释查询，也不导致改写旧数据；新的源库采集须等待来源恢复并另行检查worker。此限制与M2-05功能验收分开记录。
