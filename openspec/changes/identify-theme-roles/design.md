## Context

依据总体设计§7、§9、§17和M2-06—09。已有MemberRun封存发现/先验池、冻结参考、20日窗口、成员确认及两端日报hash；daily_security_feature保留最多60日残差与拟合范围、当日量额及20日历史中位数。无需新来源即可实现有明确限制的角色诊断。

## Goals / Non-Goals

**Goals:** 六类独立诊断、证据时间/样本/精确值、同分并列、unknown与无候选、只读CLI/API/报告和M2集成验收。

**Non-Goals:** 唯一龙头、综合权重、因果带动、概率、策略买卖、跨日身份/生命周期、未来标签。情绪连板、盘口深度、成交冲击及制度可成交性列为unavailable；不把日线金额排名称为可成交保证。

## Decisions

### 1. 请求、时点与输入

RoleRequest绑定member_run_id及其原ReportReadContext，规则m2-role-v1，仅exploratory。拒绝未来/未封存/上下文冲突；不默认最新版本。范围是完整封存成员集合（发现及先验），不按当日涨幅再筛选。沿用冻结时参考名单，当前新确认成员不能加入历史基准。

输入包括MemberRun、冻结/评估日报及其MarketRunRequest、FrozenSecurity/MemberState及两端SecurityFeature；读取行hash，核对冻结行记载的feature hash、运行父hash、模式、日期、规则/收益/日历坐标。复用align_window核查完整性，以冻结后首20个交易日为目标，不替换成更晚方便窗口；评估日期不是目标末日时完整窗口角色不能借当日量额冒充窗口末日。首次异常允许展示已结束的部分目标窗口。全部输出available_at=原评估as_of，明确这是exploratory冻结分析边界，不冒充实际采集时刻；window_end与available_at不得晚于as_of。

每条角色证据有kind/status/reasons/window_start/window_end/available_at/sample_count/rule_version、value、rank、typed details。unknown不排名；完整数据但不满足角色条件为no_candidate；符合注册诊断为candidate而非有效性已确认。按角色独立排名，相同精确值或日期同rank，代码仅固定显示顺序。保留成员原资格与确认时间；角色不改变成员状态。

### 2. 预注册角色规则

所有阈值在读取真实结果前注册，不为得到正例调参。沿用M1市场残差（market_only），decimal字符串精确比较/求和，派生比值最终half-even 12位；不经过f64。输入非法或溢出明确报错，缺数据输出unknown。

| 角色 | 规则与排序 |
|---|---|
| first_response / M2-06 | 冻结日及随后已结束的至多20个交易日，首个有效拟合且绝对z≥3的日期升序；保留符号（可为负向首次异常），同日并列。任一较早日缺失则不能断言首次；无异常为no_candidate。不推断盘中先后。 |
| historical_lead / M2-07 | 完整20日目标窗口，固定每两日一组（t,t+1），剔除自身的冻结response_references至少3只且全部值有效。只用同日同伴平均残差≤0的组；own z≥3为正向异常样本，abs(z)<1为中性对照，其余不纳入。两类各至少3组，比较次日同伴平均残差的事件均值与对照均值；差值>0为候选并降序排序。保留每组起止日、同日/次日同伴值、事件/对照数量与均值；未完结组绝不参与。bootstrap与prior_validated明确区分，共同新闻及风格混杂未控制，不宣称统计显著/因果领先。 |
| elasticity / M2-08a | 完整20日市场残差，至少一天正向z≥3且峰值残差>0；按峰值正向残差降序，另存峰值日/z和窗口残差和。全负/无正向异常为no_candidate。 |
| liquidity / M2-08b | 评估日有效来源及完整前20日金额中位数；金额单位CNY，当前金额与中位数均>0时按中位数降序，另存当前金额及原倍数。缺失、零基线、低成交能力分别说明；不将金额当净流入，不推造盘口/涨停成交能力。 |
| trend / M2-08c | 完整20日市场残差，残差和>0且正残差日≥12，按残差和降序；保存正日数、总日数和最长连续正日数。这是市场相对趋势代理，不冒充可执行累计总收益。 |
| resilience / M2-09 | 只使用冻结时已有独立事实核心资格且在冲击时仍有效的股票；formal_references剔除自身至少3只，全部先验确认在冲击时有效且有完整数据。固定同伴日均残差≤-0.02为冲击；观察冲击日及后续3日，选择不重叠完整事件（事件后跳4日），未结束事件单列pending。保存冲击日自身减同伴值、随后3日自身/同伴残差和、修复差、群体正残差广度；以冲击相对值与修复差均非负的完整事件为支持。至少1个完整事件且两项平均均≥0、冲击平均>0时为候选，按冲击平均相对值降序。没有先验核心/正式参考/完整数据为unknown；无冲击为not_applicable；只有未结束冲击为waiting_window；不得以单股反弹替代群体修复。 |

### 3. 有界只读执行与接口

RoleRepository在REPEATABLE READ READ ONLY事务读取已封存投影，每页128行，使用run/security主键；最多1024成员、128MiB输入、16MiB输出，limit+1探测拒绝超量，不截断。单SQL5秒、应用20秒、HTTP25秒。每只成员最多21日和20组事件，计算有界，不新增后台任务或结果表；请求失败可安全重试。input_hash绑定全部父版本与实际行，content_hash绑定规范结果、规则和构建。

CLI role-rules / role-request --member-run-id / roles 请求.json；API GET /roles/rules、POST /roles/query（8KiB请求）。响应完整有界，无内部租约或数据库凭证。原API保持兼容。报告客户端保存request/result/summary/roles.csv，同目录绑定同请求，检查成员/六角色/引用/完整计数，失败不发布半摘要。

### 4. 验收与停止条件

任务分别覆盖输入合同、封存投影、六类计算、排名、CLI、API、TCP报告与M2集成。真实样本固定已有成员运行db010933-fefe-41af-a99e-1583d544c768，不因unknown换窗口/成员/阈值。优先使用封存数据；外部源库恢复不阻塞独立工作。备份副本以SELECT-only账户执行、重复hash和旧父hash/表行数不变后部署。全部任务与M2既有反例统一入口通过，记录真实限制才宣告M2工程完成；M3/M4未实现不宣称研究有效。

## Risks / Trade-offs

短窗口/样本少 → 明示unknown及样本、无显著性/预测表述。bootstrap未独立确认 → 只给描述性领先，不授予核心；韧性坚持先验独立事实。缺行业/风格/共同新闻 → 保留market_only和混杂限制。来源未复原 → 查询只依赖封存输入，采集运行状态单列。缺价格全路径 → 趋势/修复采用残差诊断，禁止称为资金或可执行收益。

## Migration Plan

schema保持22，无表迁移。统一检查、独立备份恢复/重复迁移、真实样本CLI/HTTP和旧数据核对后发布app/worker同镜像；失败可恢复旧镜像，保留数据与备份。

## Open Questions

当前无需新增来源确认。尚未核验的情绪/盘口/历史制度能力明确降级；后续M4单独判断角色诊断是否具有增量价值。
