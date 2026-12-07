# M2-06—09角色验收

2026-11-19。变更：[identify-theme-roles](../../openspec/changes/identify-theme-roles/tasks.md)。本记录区分工程行为、真实样本诊断与研究有效性；逐项状态以任务清单为准。使用方式见[角色查询](../m2-roles-usage.md)。

## 实现与定向验证

六种角色由独立领域函数实现，不改变原成员资格。输入只读封存成员运行、两端日报/特征及原始请求，重新核验目标20日窗口和行hash。请求、完整成员集、规则、收益/日历/数值坐标均有约束；没有新表或后台任务，schema保持22。

角色规则为`m2-role-v1`，hash `09e1b40a1598ab35a5599ea97b075cf29146d4056c92df58137f7ea94f979ee4`。阈值在真实查询前注册；历史领先是固定非重叠条件对照，韧性是先验核心与正式留一同伴的负向冲击/3日修复。完整公式和缺失语义见[设计](../../openspec/changes/identify-theme-roles/design.md)，不能将候选解读为因果或已验证预测。

定向日志在`.local/m2-roles/`：

- `ranking-tests.log`：10项领域测试，包括原时点、未来确认/残差、行hash冲突、窗口缺失、六角色、精确大额排序及并列、顺序无关hash。
- `interfaces-tests.log`：4项独立PostgreSQL/真实CLI测试；来源变化后封存结果稳定、损坏行拒绝，128行跨批次，1024成员完整6144证据，1025拒绝，主键索引可达，HTTP状态/请求ID/8KiB预算及查询不写业务或任务。
- `report-tests.log`：真实TCP报告重复、18条角色完整CSV、unknown与限制展示、请求冲突和截断响应拒绝，失败保留此前文件。
- 代码自查补充冻结日收盘后但冻结as_of前已确认的先验核心边界，使用冻结as_of判定资格；冲击日仍使用日线结束时刻，测试进入统一入口。

## M2整体反例与验收索引

统一入口`scripts/check.sh`复用下列既有和新增测试；当前无CI，不声称已配置流水线。合成夹具只验证工程合同，真实样本另列。

| 范围/反例 | 可执行证据 | 真实证据/限制 |
| --- | --- | --- |
| M2-01业务/新闻/交易来源隔离 | theme_evidence、theme_news、theme_market领域测试及theme存储/接口测试 | [关联验收](m2-evidence.md)：507新闻证据、453交易关联；业务来源unavailable |
| 多公司混杂、否认/终止、当前名称提示 | `multiple_company_clause_does_not_assign_the_statement_to_each_company`；`binds_direction_to_each_company_clause_and_preserves_real_observation`；`current_dictionary_ambiguity_and_unmapped_articles_remain_distinct` | 当前名称不升级为历史业务事实 |
| M2-02发现池不能自证、未来成员 | `discovery_never_promotes_itself_and_unmapped_observations_survive`；`frozen_pool_rejects_foreign_unsealed_or_future_sources` | 固定25只新闻发现成员，无冻结前正式池 |
| M2-03单股支配/缺同伴分母 | `strength_excludes_self_and_never_shrinks_a_missing_denominator`；`bootstrap_reference_cannot_produce_formal_relative_strength` | 正式相对强度均unknown |
| M2-04独立事实、完整响应、未成熟窗口 | member_core_tests、member_response_tests、member_window_tests、member_state_tests、member_null测试 | [成员验收](m2-members.md)：20日/999轮，3只responsive、22只candidate、0只core |
| 来源不足、取消/重试/故障恢复 | member_runs、member_storage、api_members、member_report真实数据库/TCP测试 | 旧封存产物不可变；不以文档或编译替代恢复验证 |
| M2-05多题材重叠及并列 | `ten_competing_sources_keep_ties_and_overlaps_without_forced_attribution`；explanation_overlap测试 | [解释验收](m2-explanations.md)：22来源/231对真实样本返回unknown |
| 无新闻异动、强新闻无响应 | `market_anomaly_without_news_is_unknown_and_numeric_strings_remain_exact`；`independent_facts_and_response_are_separate_and_postclose_news_cannot_explain_the_bar` | 无行情响应不能由新闻分数填补；盘后新闻不解释此前日线 |
| M2-06日线首次、负向、缺早期值、并列 | role_simple first_response及role_result排名测试 | 日线不推断盘中先后 |
| M2-07未完成次日、剔除自身、样本不足 | role_lead条件事件/中性对照测试 | bootstrap单列；没有因果或显著性宣称 |
| M2-08a/b/c弹性、流动性、趋势 | role_simple三类测试及role_result精确排序 | 日线量额不等于盘口深度，残差和不等于可执行总收益 |
| M2-09未来核心、过期、修复未完 | role_resilience两项测试 | 当前强股不回填为旧核心；个股修复与群体修复分开 |

## 发布验收

最终统一入口`bash scripts/check.sh`通过：240项测试、fmt和all-target Clippy（`-D warnings`），日志`.local/m2-roles/full-check.log`。固定Rust1.97.1、Cargo.lock和摘要基础镜像的最终构建完成，日志`final-build.log`。新增精度检查后的11项角色领域测试及完整统一检查均通过，较早239项日志只作为过程记录保留。

真实样本固定成员运行`db010933-fefe-41af-a99e-1583d544c768`，冻结2026-10-20、评估2026-11-17，共25只成员，原3只responsive、22只candidate、0只core保持不变。规则未因结果调整，完整返回150条角色记录：

| 角色 | candidate | no_candidate | unknown | 解释 |
| --- | ---: | ---: | ---: | --- |
| 首次异常 | 23 | 2 | 0 | 23只均为正向残差z首次异常，多只同日并列；不能理解为盘中先后 |
| 历史领先 | 0 | 0 | 25 | 固定条件事件/中性对照未达到每类至少3组 |
| 弹性 | 20 | 5 | 0 | 目标20日正向异常残差峰值 |
| 流动性 | 25 | 0 | 0 | 完整前20日成交额中位数代理 |
| 趋势 | 6 | 19 | 0 | 残差和与正日持续性符合注册条件 |
| 韧性 | 0 | 0 | 25 | 冻结时没有先验独立核心资格 |

真实报告：[角色摘要](../../.local/reports/2026-11-17-roles/summary.md)、[完整JSON](../../.local/reports/2026-11-17-roles/result.json)。候选不授予成员核心资格或预测有效性；历史领先/韧性缺少真实合格样本，正反例仅由标记synthetic的测试证明工程行为。

备份`before.dump`为600权限，独立PostgreSQL恢复后重复执行迁移，两次均保持schema22。角色CLI、HTTP与报告均由只有SELECT权限的账户执行，无来源凭证；固定输入重复及正式部署输出相同。新镜像还读取既有603893.SH解释请求，与前次发布相比，除构建指纹及由它绑定的结果hash外全部语义相同；CLI/HTTP/正式结果也一致。16份旧封存父产物（3日报、2关联、1成员、10快照）的hash及60张public表行数完全不变。日志分别以`M2_ROLES_PREFLIGHT_PASSED`、`M2_ROLES_DEPLOYMENT_PASSED`结束。

- 镜像：`dx-m2-roles:20261119`，兼容标签`dx-m0:local`；摘要`sha256:bc9ece446437e8ef37ec222350ad1e8ba1f1e659976b9fb5c46743885884b9a3`。
- 构建指纹：`7dc8bdef566d56af302d80f9aacc8440a408f6bdb99d4d8420fc3b784a5628cf`。
- 输入hash：`9b909211519b6b3ee1221b3ecb3d67df6c734a819ba17e75b516a4e01660c0c8`。
- 结果hash：`722cf804d1946c20350fe5c14b55d7b78faa47819b5e66f75231a7e676f6f72e`。

正式app/worker使用相同镜像，schema22、ready正常；旧镜像及备份保留。脚本和全部证据在`.local/m2-roles/`，已结束的preflight不得重跑覆盖备份。

外部来源于本次角色验证期间自行恢复：`touyan-postgres-1`恢复健康，M1 worker持续运行；此前断电后的startup fsync不再作为当前阻塞。角色查询只依赖已有封存输入，未修改来源数据。

M2-01—09工程门槛已满足，阶段整体完成。业务关系历史、行业/风格控制、分钟先后、盘口深度及历史连板情绪等缺失能力仍明确限制输出；没有独立样本外预测验证结论。后续进入M3生命周期，再按原计划处理M4/M5；本次不扩展实施。
