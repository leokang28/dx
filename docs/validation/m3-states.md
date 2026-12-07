# M3 状态与修复实施记录

本变更是[M4目标](../m4-design.md)的必要前置，对应M3-03—05、11。任务清单：[track-theme-states](../../openspec/changes/track-theme-states/tasks.md)，13/13完成代码与隔离副本验收，尚未部署。它不能作为整个M3或M4交付验收。

后续区间集成发现v1三日缺席后重现与片段身份规则不兼容，已保留原版本并注册v2的4日Inactive边界；反例、SQL共存及消费者兼容验证见[区间记录](m3-history.md)。以下原v1验收和哈希仍保留，不据此宣称原规则组合可完成全部历史回放。

## 已验证的领域合同

规则注册、完整冻结池、广度/残差/成交额分布与HHI、固定初始份额价格修复、全体成员修复、核心资格、已完成保持、活跃持续/动态扩散、十种状态的优先级/滞回/持续与未知语义已实现。参数未验证，supported只表示规则满足。

第一轮统一入口`bash scripts/check.sh`通过fmt、all-target锁文件Clippy及318项测试（原287+31项领域/精度测试），日志`.local/m4-start/state-domain-full-check.log`。源码差异在`state-domain-diff.txt`。无CI，未部署，未运行真实业务样本。

自查反例：不足日被计入持续天数、截短新日历跳过交易日、精确乘积先检查scale而误拒绝可表示值，以及先28位再12位的双重舍入。前两项失败日志`state-review-red.log`；后两项以原函数配新测试负控，日志`state-numeric-red.log`，受保护源文件已恢复且比对一致。修补不关闭检查或降低断言。

## 来源装配的阶段证据

来源阶段新增服务端请求合同、确认投影及封存来源读取。逐行核验封存来源hash，不重读实时源库，不重新拟合已有M1统计，保留exploratory限制。窗口只接纳选中分支的连续片段运行及指定的旧成员来源；当前确认与冻结池分别记录。

新增3项领域测试覆盖滚动日历合并、核心/响应资格分开到期及排除原因；`state-source-domain.log`记录34项领域测试通过。来源代码最新all-target Clippy通过，日志`state-source-clippy-fixed.log`。

专用PostgreSQL的`state_sources_freeze_prior_members_and_reuse_sealed_features_without_live_sources`通过完整M1→M2确认→M3片段→状态输入装配：1名事先独立新闻核心，封存价格/成交基准存在；删除该测试库的原始行情/新闻表后重复输入hash相同；错时点、当日确认冒充先验、来源hash损坏拒绝。夹具包含合法超过4MiB的冻结字典，日志`state-source-db-large.log`。这些是synthetic工程证据，不是实际市场研究。

复用真实SQL祖先夹具核验状态来源10000前驱+当前运行可读，10001前驱拒绝，日志`state-source-ancestry.log`。初次来源测试缺少MemberRunRequest必需rules字段，修正夹具后通过，保留`state-source-db-attempt1.log`。首次SQLx编译拒绝动态SQL字符串，已改为枚举选择静态SQL；Clippy的两项风格问题已修正，失败日志保留。

## 任务与存储阶段证据

0024追加状态意图、来源、运行与快照，区分领域输入hash和完整冻结包装hash。输入和来源同事务完整注册，快照分项幂等暂存，最终封存、任务检查点与回执同事务提交。计算在可取消的阻塞线程执行，复用现有租约和心跳。

`state-storage-db-reviewed.log`记录5项专用PostgreSQL测试通过：相同意图并发/独立重复、缺快照不能封存或推进检查点、hash损坏拒绝、失效owner拒绝发布、停机锁等待释放/恢复、前驱快照与选中分支、四表不可变、缺来源意图整体回滚。自查补上SQL片段归属约束，伪造episode_id即使与请求/冻结输入相互一致也因不属于所选祖先链而拒绝。当前仍需接口/报告及真实副本集成，不能据此标整个变更完成。

CLI/HTTP、分页和报告已经验证，操作合同见[使用说明](../m3-states-usage.md)。启动备份`.local/m4-start/source-before.tar.gz`不含凭证或业务库；历史服务仍为M2/schema22，现有M3片段验收不覆盖。真实验收从先前保留的M3副本另行恢复到专用容器，不连接用户来源库。

## 接口与真实来源副本

CLI规则/请求/执行/摘要/快照、HTTP任务/取消/显式时点/游标与完整TCP导出通过，见`state-interfaces-attempt1.log`。跨运行、时点、limit游标拒绝，封存前不可见；删去diffusion而保持行数的响应不能发布摘要，已有完整报告保持不变。初次接口编译试图使用未引入的reqwest，已改用现有Axum测试工具，未新增依赖；真实TCP由正式shell导出客户端访问监听器。

从`.local/m3-review/real/validated.dump`恢复独立PostgreSQL，将schema23升级24。前后51项旧封存产物hash完全相同；真实2026-11-13、16、17的选中片段执行三日状态、同意图重试和独立重复，结果hash均为`fc55b5c9a7fe982822fda703fe24ba1b2589eb7b2b995f85bdb513fc981da23f`。另将首日和后两日拆为两个明确运行，验证previous来源分支、hash链和完整HTTP导出，三个报告均重复两次一致。证据在`.local/m4-start/real/`：`run.log`、`verify.log`、`acceptance-summary.json`及`*-report/`。

副本中没有先验M2成员运行；尝试从旧日报创建M2成员时因原数值环境与当前程序不同被既有契约拒绝，证据`member-environment-mismatch.log`。未改写环境或伪造确认。三日输出保留`anomaly / insufficient_data`、冻结分母0与未知广度；选中新闻无股票映射，当日发现证券数0。真实报告不宣称状态改善、修复或预测有效。完整先验池和核心、价格/群体修复的工程正反路径由明确synthetic及SQL测试验证；该数据限制仍需在后续M3/M4真实研究中独立处理。

构建`7d1a55bca7870e505fe3ecb67dd0e7e79147743f063dab5461c1b5f06efdefac`，规则hash`7f46b9a9fbd93b90f9a85c3716a349b75de2edd5a77af62dd5fe29dba3cbc0a5`。已保留独立副本备份及冻结二进制；dump SHA256为`8431fd7925c8c52047224b9889bc53d028909aea87513642bef806da072e4c28`，二进制SHA256为`2d61d1693e3a6213fda57a716cb9e6a129445a82db8774c39bddc9704a3d0f66`。备份目录验证通过，专用容器已清理，生产服务未迁移或部署。

## 最终工程检查与下一步

统一入口`bash scripts/check.sh`通过shell检查、已有摘要检查、cargo fmt、锁文件all-target Clippy及331项测试，日志`state-full-check.log`。OpenSpec严格校验通过，日志`state-final-spec-validation.log`。最终差异与文件清单保存在`.local/m4-start/review/`；无CI，未把本地检查称为流水线。较早318项记录是领域阶段，不代表当时已交付数据库和真实接入。

下一变更为`label-future-outcomes`（M3-06—10），随后另做M3阶段区间集成；M4基准、共同样本、时间拆分、样本外评估/校准和保守成交模拟仍未完成。真实来源数值环境、先验确认及公司行动能力限制继续独立保留。
