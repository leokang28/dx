# M3 阶段验收索引（2026-11-26已完成隔离验收）

范围为收盘后日线与新闻。M3-01—11及区间集成已完成实现与隔离验收；完整三日执行、全部子结果复算、重复导出和备份恢复通过。生产仍为M2/schema22，M3未部署。M4实验和研究有效性单独验收。

| 计划项 | 实现与验证入口 | 完成依据 |
|---|---|---|
| M3-01 片段匹配、重启 | [匹配](../../src/domain/episode_match.rs)、[追踪测试](../../src/domain/episode_tracking/tests.rs) | [片段验收](m3-episodes.md)、[后续复核](m3-episodes-review.md)；同分顺序、缺席及重启反例 |
| M3-02 合并、拆分 | [片段合同](../../src/domain/episode_contract.rs)、[追踪](../../src/domain/episode_tracking.rs) | 父快照不可变、全部匹配组件及真实三日无匹配结果保留；正例标记synthetic |
| M3-03 价格、群体修复 | [状态特征测试](../../src/domain/state_feature_tests.rs)、[精确计算](../../src/domain/state_numeric.rs) | [状态验收](m3-states.md)；核心与全体分开、缺池不补零、精度反例 |
| M3-04 状态规则 | [注册规则](../../src/domain/state_rules.rs)、[版本兼容SQL测试](../../tests/common/history_compatibility.rs) | 原v1/hash保留；v2的4日Inactive边界与片段3日容忍/4日过期一致 |
| M3-05 状态转移 | [状态机](../../src/domain/state_tracking.rs)、[区间状态计划测试](../../src/domain/history_state_plan_tests.rs) | 优先级、滞回、持续、缺失、窗口续接和未来扰动；真实不足数据不宣称支持 |
| M3-06 成熟计划 | [结果计划](../../src/domain/outcome_plan.rs)、[区间结果计划测试](../../src/domain/history_outcome_plan_tests.rs) | [未来结果验收](m3-outcomes.md)；H1/3/5/10、延迟锚点、日历不足与右删失 |
| M3-07 冻结份额、超额 | [持仓](../../src/domain/outcome_holdings.rs)、[收益测试](../../src/domain/outcome_return_tests.rs) | 固定份额、完整分母、公司行动、独立指数；分析价单列，不冒充总回报 |
| M3-08 收盘路径风险 | [收盘路径](../../src/domain/outcome_path.rs)、[结果测试](../../src/domain/outcome_result_tests.rs) | MAE/MFE/回撤含d=0，共同收盘路径；中途缺价不能用端点伪造路径 |
| M3-09 特殊证券与缺失 | [估值](../../src/domain/outcome_valuation.rs)、[收益测试](../../src/domain/outcome_return_tests.rs) | 停牌/退市/行动需证据；实际385/386覆盖不重新归一，缺能力保留incomplete |
| M3-10 追加标签与时点 | [版本测试](../../src/domain/outcome_version_tests.rs)、[读取测试](../../src/domain/outcome_access_tests.rs)、[存储测试](../../tests/common/outcome_storage.rs) | 唯一前驱、补齐/更正累计知识下限、旧版本不可变；未来结果不能回流状态特征 |
| M3-11 活跃、动态扩散 | [持续观察](../../src/domain/outcome_observations.rs)、[观察测试](../../src/domain/outcome_observation_tests.rs) | 触发固定池、当前动态池及各自分母分别留存，未知不作为负例 |

区间集成入口为[history worker测试](../../tests/common/history_worker.rs)、[恢复测试](../../tests/common/history_recovery.rs)、[容量测试](../../tests/common/history_capacity.rs)、[所有权测试](../../tests/common/history_ownership.rs)、[分页测试](../../tests/common/history_queries.rs)及[真实TCP报告测试](../../tests/common/history_reports.rs)。覆盖完整候选、超过1024微步骤、子创建/封存后父未确认、单worker等待、租约接管、期限/取消、前缀不变和损坏报告拒绝。统一入口为`bash scripts/check.sh`，当前尚无CI。

M3冻结构建`1a00c1ce64620441791e47bcdbc7632e884dc481830d70ab480112d619968e13`已通过527项锁文件测试、fmt及all-target Clippy；源码、完整差异、日志和摘要位于`.local/m3-history/`。11月25日重新核对归档及二进制摘要全部一致；后续M4新增领域/来源实现及模块和测试注册；当前工作树另将既有单日详情读取提取为同事务内部函数，提取前后同3项真实PG查询测试通过，公开行为不变。冻结的M3归档和二进制未改。M4当前62项领域检查单独记录，不能用527代表包含M4的新代码树。

实际三日使用2026-11-13、16、17完整670/356/618候选，不筛选成功样本。副本没有先验成员、完整公司行动或真实指数，市场partial、业务unavailable；不补造这些能力，也不调整规则获得正面结果。旧临时容器消失后从schema25备份重建到独立schema27持久副本，前轮1418步中断曾成功恢复；后来主机重启导致10328步现场超出原进展期限而失败，证据保留。现用新意图重跑，同来源/构建不变，109步受控中断后恢复为attempt2，原总期限不变。最新执行状态、全部失败过程和待完成事项以[区间记录](m3-history.md)和[任务清单](../../openspec/changes/replay-theme-history/tasks.md)为准。

真实完整运行、同请求重复及6682个全部封存子结果独立重算已通过；完整HTTP重复导出、57项旧产物身份/hash不变、最终备份恢复及本索引复核全部通过。备份恢复在独立数据库核对11876项产物及全部历史工作清单；完整证据见[最终验收](m3-history.md#2026-11-26最终隔离验收)。合法未知候选分别为0/1/2条，汇总修正保留三态语义及失败日志。所有真实研究资格仍为false，62个分析价窗口仅有时间资格，不能解释为预测验证。部署独立于隔离验收，操作见[区间使用说明](../m3-history-usage.md)。M4基准、样本外校准、保守成交模拟以及M5不因M3验收自动完成。
