# M3 未来结果验收记录

这是完整M4目标的必要前置，范围为M3-06—10。任务清单：[label-future-outcomes](../../openspec/changes/label-future-outcomes/tasks.md)16/16完成；领域、来源、schema25存储、任务、CLI/API、完整报告及真实三日区间验收通过。M3区间编排与整体验收仍独立进行，M4完整目标保持未完成。

已实现注册规则、完整候选与整数权重、基准配置与原政策hash、合法收盘/未来锚点、1/3/5/10交易所交易日终点、日历不足/右删失、逐指标资格及合法零值。13项领域测试和all-target锁文件Clippy通过，日志`.local/m4-outcomes/availability-tests.log`、`availability-clippy.log`；没有将前置331项全量检查冒称为最新整个代码树验证。

按现有`time::availability`与稳定日线契约，exploratory可以使用明确未核验的收盘锚点。实际批次接收仍从封存输入的`metadata.first_read_at`追溯，独立保留，报告时间限制为`exploratory_not_research_eligible`；没有公开锚点才后备使用实际接收。初版新合同仅使用实际接收，复核既有模式后已修正，避免擅自收紧用户已确认的探索性口径；尚无已发布结果受此影响。数据公开资格、结果可计算和研究有效性继续分开。

固定初始份额、现金分红不再投、顺序股份变动、独立指数超额、停牌估值和明确零现金回收已实现。共同收盘风险含d=0；中间缺价保留可独立计算的端点，不能补成路径风险；缺行动覆盖则后续总回报持续不完整。每指标保存模式可用时间、实际接收及限制。63项针对性测试及all-target锁文件Clippy通过，证据`.local/m4-outcomes/return-tests.log`、`return-tests-clippy.log`；尚未再次运行全工程统一检查。

连续观察再增加固定分母活跃率/持续、独立日残差、成交额、成交额HHI及触发时核心占比变化；动态发现/确认与未来状态保留独立池，缺证据不转负样本。73项针对性测试及all-target Clippy通过，证据`.local/m4-outcomes/observation-tests-reviewed.log`、`observation-clippy-reviewed.log`。首次新增测试因夹具模块引用未编译，修正后通过，原失败记录保留。

追加版本与显式窗口读取已完成领域实现，92项测试及all-target锁文件Clippy通过，日志`version-tests-final.log`、`version-clippy-final.log`。更正后再补齐的指标时间曾退回历史收盘，负向证明`inherited-correction-red.log`保留；现已继承前驱累计更正下限。初版/补齐沿用探索模式时钟，更正采用服务端实际知识门槛；时间可消费不等于具备研究资格。唯一初版/后继与真实父级绑定尚待数据库证明。

封存读取复用现有状态来源校验；抽取前后专用PostgreSQL来源测试均通过，日志`source-refactor-before-bash.log`、`source-refactor-final.log`。首次直接执行脚本因无执行位失败，改用原有bash调用；不改权限。新入口保持128行/8MiB逐页投影，避免把最多2GiB原始特征全部汇入内存。

封存来源和存储任务的9项专用PostgreSQL测试通过，日志`source-storage-tests.log`：保留逐单位真实接收、原表删除可重复；跨分支/错误坐标/缺接收拒绝；无映射仍保留四窗；变化来源的动态确认不倒填触发核心；同意图并发单一冻结、四窗封存、缺窗事务回滚、旧owner拒绝及新owner恢复、取消后新意图重建、并发发布唯一结果，以及历史补齐→服务端更正→继续补齐的累计时间下限。直接SQL伪造父计划/hash/floor被拒绝。来源变化反例原夹具只有1成员而续接门槛为3，改为通过正常M1流程生成3个共同成员，不改变产品阈值。schema25仅在专用测试库运行，生产未升级。

入口与分页领域共96项针对性测试通过，日志`query-domain-tests.log`；两项真实PostgreSQL接口测试通过，日志`interface-tests.log`，覆盖CLI/HTTP、显式时点/版本、游标绑定、真实TCP完整重复导出以及缺窗/资格字段拒绝且旧产物不变。使用说明见[操作指南](../m3-outcomes-usage.md)。最后审阅发现CLI明细未核对摘要与正文，`cli-metadata-red.log`已证明失败；现共享应用层明细校验，回归纳入统一检查，不假称早期接口通过已覆盖该修正。

专用schema24真实备份恢复后升级至25，选择2026-11-13触发、11-16/17观察的386证券市场群体及0证券无映射新闻。市场群体H1分析坐标覆盖385/386，保持原分母并输出incomplete；公司行动和指数不足分别降级。H3/5/10的冻结日历仅至17日，明确calendar_pending，不推断未来交易日；无映射四窗保留not_applicable。全部结果仍为exploratory、研究资格false。运行、同意图重试、从导出冻结输入独立重算逐字段相同、完整真实TCP重复导出通过；55项旧封存产物hash不变。证据在`.local/m4-outcomes/real/`的`run.log`、`recompute.log`、`export.log`及前后hash文件，报告为`market-report/summary.md`与`unmapped-report/summary.md`。未修改生产服务。

来源没有真实指数或完整公司行动能力：M1市场因子是其他证券收益的等权代理，不能冒充指数；来源原价×因子单列analysis_price，不能填充总回报或成交收益。当前全部完整行动/指数/特殊证券路径均为明确synthetic验证。

最终`bash scripts/check.sh`通过：脚本语法/报告校验、fmt、锁文件all-target Clippy（`-D warnings`）和439项测试，日志`full-check.log`；包含新增CLI摘要冲突回归通过。OpenSpec严格校验和Markdown文件引用检查通过，日志`spec-validation-final.log`、`doc-links.log`。最终实际差异保存在`review/outcome.diff`；复核来源/版本/事务/恢复、抽取后的状态来源和完整报告，无未处理P1/P2。当前仍无CI，本记录为本地专用PostgreSQL验证。

真实备份`.local/m4-outcomes/real/validated.dump`的SHA-256为`06654e1b7c1e333846ce7c151dad5608751b4488e3ec62859d5ed15b7285c0a2`；执行二进制`dx-outcomes`为`f96b0fd16b22b3084af52e3fad0d02d975a212ebb502f0ca2ab7fd4245cba2e7`。CLI校验修补后的`dx-outcomes-final`为`d869fd9a2a01a11b27561298a42c477fa94f07c05122013c7f356dabbca2c232`，已通过真实旧版本CLI/HTTP明细一致性检查（`final-read.log`）；未改写原封存build/hash。专用容器验收后清理，备份和完整证据保留；生产继续M2/schema22。
