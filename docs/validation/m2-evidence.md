# M2 关联证据验收

2026-11-19，`link-theme-evidence` 11/11任务完成，覆盖M2-01。完整M2仍需成员独立验证、相对强度、多题材解释和角色；M3—M5未因本项完成获得资格。

## 已交付行为

- 新闻/交易/业务来源独立引用，保留支持、反证、未知，时间证据和source/synthetic。无映射/未分类新闻仍有观察记录。
- 0021追加运行、观察和关联表，真实来源外键、上下文校验和不可变约束；128条批次，最多21024观察和100000关联。封存前核对完整身份/hash清单，数量相同但内容替换仍拒绝。
- 复用m1_job租约、恢复、取消和检查点；封存/完成同事务。旧所有者不能提交，等待批次数据库锁时也可退出并恢复。
- theme-links/theme-result CLI、创建/控制及历史分页API、股票/题材组合筛选、绑定游标、来源追溯；link-report.sh生成MD/CSV/JSONL，assess-day.sh已接入。

## 自动检查与问题修复

`scripts/check.sh`最终通过171项测试、cargo fmt和all-target Clippy，日志`.local/m2-full-check.log`。重点包括theme_storage 3项、theme_runs 5项、api_themes及真实TCP theme_report各1项；旧M0/M1数据库、恢复和HTTP回归一并通过。报告预览合并相同股票/新闻候选后，theme_report端到端再通过，日志`.local/m2-report-tests.log`。

统一检查曾发现新提交SQL对所有M1任务引用theme_run_id，导致在仅迁移至0020的升级夹具中生成旧日报失败。修复为仅theme_evidence分支写新列，旧任务保留原SQL合同；原升级测试不削弱，最终通过。新版本ready仍要求完整迁移，不宣称可直接部署在旧schema。

## 最终镜像和发布

镜像 `dx-m2-evidence:20261119`，ID `sha256:40851f72e8259654069bbf3f9323e260eeb837f1fcb600baf6278da7e93426f1`，构建指纹 `b6384f57d604019812a597529a83fa3de75891ff2c6864d4685e9c4a5f3c070e`。Compose兼容标签仍为dx-m0:local；app与m1-worker使用相同镜像，迁移21，HTTP ready正常。

发布前业务库备份`.local/m2-evidence/before.dump`约101 MiB，权限0600。先在隔离PostgreSQL恢复备份，升级及重复迁移，再用最终镜像对原真实日报执行两个独立意图。两次均成功且业务hash相同；来源行情/新闻没有重读或写入。旧2份M1报告和10份M0快照的身份/hash在副本升级及正式部署后完全一致。证据为preflight.log、before-hashes.txt、clone-after-hashes.txt、after-hashes.txt、deploy.log。

保留旧镜像dx-m1-capacity:20261118和备份。新增schema使旧版严格ready失败，回退必须处理兼容部署，不把单纯切旧标签或破坏性恢复称为安全回滚。

## 正式真实结果

输入日报 `410f48c8-2112-4f51-a2a1-bec034d9034a`（2026-11-17）；关联运行 `0a126ffd-a499-4ee6-8cd7-591588c1b768`；结果hash `9c003e4ccfe42c1e0a9746fb2594119a9b4cd0492f0d272e097b444b1e6ee310`，与最终镜像的隔离副本独立重复相同。

| 结果 | 数量/状态 |
| --- | --- |
| 新闻观察 | 617，未映射514、未分类528，计数可重叠 |
| 新闻关联证据 | 507，对应310个股票—新闻候选组合 |
| 新闻质量 | 当前名称提示482条，明确代码25条；其中原文支持17条均是名称提示，其余未知 |
| 交易群体 | 1个未命名、未通过原注册统计对照的候选群体 |
| 交易关联 | 453条，全部未独立验证 |
| 业务关联 | 0；来源能力unavailable，不能理解为不存在相关业务 |
| 全部分页 | 618观察、960关联，数量及唯一身份检查通过 |

可读产物：[关联报告](../../.local/reports/2026-11-17-capacity-v2/theme-evidence/summary.md)、[完整CSV](../../.local/reports/2026-11-17-capacity-v2/theme-evidence/links.csv)，目录为`.local/reports/2026-11-17-capacity-v2/theme-evidence/`。客户端同目录重复成功，复用原任务和固定结果。原日报不变。

预览优先明确代码，并合并同股票/候选的多条证据；完整明细不删。当前名称可能命中普通词，明确代码也只表示代码出现，不证明标题事项的主体；保留原文方向和引用，不把这些结果升级为因果、已验证成员或概率。

操作见[使用说明](../m2-usage.md)和[API契约](../m2-api.md)。下一独立变更处理M2-02—04。
