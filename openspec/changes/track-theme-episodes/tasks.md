## 1. 片段领域规则

2026-11-23后续设计复核发现并修补覆盖、发布时间和容量/历史边界问题；具体反例与最新检查见[设计复核](../../../docs/validation/m3-episodes-review.md)。下列原交付记录保留，不将旧279项检查冒充最新构建验证。

- [x] 1.1 实现注册规则、盘后上下文、观察/前驱快照及内容身份合同。依赖：设计；验收非法规则、重复身份、未来/跨链/非盘后输入拒绝，集合顺序不改身份。证据：episode_contract及4项领域测试通过，日志`.local/m3-start/episode-contract-tests.log`。
- [x] 1.2 实现整数交并比、来源/事件关系匹配和有界倒排。依赖：1.1；验收阈值边界、未知映射、refutes、未来关系、候选对及边预算。证据：episode_inputs/episode_match及累计10项定向测试通过，日志`.local/m3-start/episode-match-tests.log`。
- [x] 1.3 实现一对一延续及合并/拆分/复杂重组谱系。依赖：1.2；验收同分稳定、旧快照不变、所有父子关系完整。证据：episode_tracking，延续、拆分后合并、多对多及空候选测试通过；累计14项，日志`.local/m3-start/episode-lineage-tests.log`。
- [x] 1.4 实现完整缺席、覆盖未知及超间隔重启。依赖：1.3；验收3/4日边界、缺数据不计缺席、重启不复用旧ID。证据：episode_tracking的完整缺席/未知覆盖、3/4日延续重启及有效父优先测试通过，日志`.local/m3-start/episode-gap-tests.log`；合成证券命名空间复核后累计22项定向测试通过，见`episode-projection-tests.log`。

## 2. 封存来源与运行输入

- [x] 2.1 实现完整M2观察/关联到发现快照的投影。依赖：1.1；验收无映射仍保留、名称提示不冒充成员、来源数量/hash核对及批次预算。
  - 2026-11-23补齐只读一致快照中的128行keyset加载，核对来源政策坐标、逐行hash、完整数量及manifest。4项真实PostgreSQL测试覆盖145观察/跨页关联、缺行/错hash/等数量替换拒绝、无映射保留、源表消失不改封存投影、旧构建和旧numeric_environment读取；日志`.local/m3-resume/source-tests-final.log`。已有领域测试继续覆盖名称提示与混合来源拒绝；旧M2业务hash使用原封存值，不以当前构建重算。
- [x] 2.2 实现前驱日历/政策核对、历史前沿与重启父、可见事件关系加载。依赖：2.1、1.4；验收跳交易日、跨链、未来关系拒绝/过滤和来源变化不改封存结果。证据：滚动日历/政策/覆盖7项来源测试与六日过期重启、未来关系过滤、晚插关系只影响新意图通过；`.local/m3-resume/source-schema-tests-fixed.log`、`run-recovery-tests.log`。

## 3. 持久化与恢复

- [x] 3.1 追加片段运行/快照/关系/前沿迁移及约束。依赖：1.1；真实PostgreSQL验收新建、升级、重复迁移、来源FK及不可变。证据：0023追加7表、来源观察FK、完整封存计数及不可变；schema两项与真实SQL根链/六日链测试通过。已有真实备份副本从schema20升级至23、重复迁移通过，24个旧封存产物hash不变，`.local/m3-resume/real/validation.log`、`migrate.log`、`before-hashes.txt`及`after-hashes.txt`。
- [x] 3.2 实现幂等暂存和完整manifest封存。依赖：3.1、2.2；真实数据库验收重复冲突、错hash/缺行不封存及旧结果不改写。证据：128行暂存、逐页内容/全量封存核对、同意图并发、独立意图业务hash重复、错hash/缺引用拒绝且检查点不推进通过，`.local/m3-resume/run-recovery-tests.log`。
- [x] 3.3 接入有界任务执行、取消与租约恢复。依赖：3.2；验收提交前后退出、旧所有者、重复运行和检查点原子性。证据：复用M1租约/提交事务，CPU取消守卫、暂存锁等待停机释放、旧租约拒绝、取消阻止封存、接管保留暂存时间及提交后重复通过，`.local/m3-resume/run-recovery-tests.log`。首轮遗漏claim类型过滤的失败与修复日志保留。
- [x] 3.4 实现运行/快照/谱系历史查询与稳定分页。依赖：3.2；验收as_of隔离、游标上下文、同分顺序及完整分页。证据：快照、关系、缺席及祖先timeline；跨运行游标拒绝、六日缺席多页/重启父关系/历史截止点测试通过，`.local/m3-resume/interfaces-tests-final.log`。

## 4. 用户入口

- [x] 4.1 实现CLI创建/执行/查询及规则输出。依赖：3.3、3.4；真实CLI验收固定请求重复、失败退出码及无来源凭证读取。证据：episode-rules/request、episodes --run、episode-result/page接入；真实子进程创建/执行/重复、未封存查询非零退出及无来源凭证运行通过，日志同上。
- [x] 4.2 实现HTTP任务/结果/时间轴接口。依赖：3.3、3.4；真实HTTP验收请求限制、结构化错误及上下文过滤。证据：/episodes任务/结果/4集合接口、显式as_of、超limit及缺查询结构化错误、真实TCP导出通过，日志同上。
- [x] 4.3 实现可读片段报告与导出。依赖：4.2；真实TCP验收谱系、未知原因、重复导出和不完整响应不发布摘要。证据：episode-report.sh及summary.jq核对全分页/唯一性/父子证据/完整数量，暂存成功后发布摘要；真实TCP重复字节一致，不完整/重复条目渲染拒绝，日志同上。

## 5. 集成证据

- [x] 5.1 完成真实多日片段验收与固定输入重复。依赖：4.1—4.3；预先声明2026-11-13、16、17及完整候选范围，最终构建每意图重试/独立链重放/hash一致、真实HTTP两次完整导出和24旧hash不变通过。三日670/356/618快照，无匹配边，市场partial及业务unavailable如实保留。证据`.local/m3-resume/real-final/validation.log`、`three-day-summary.json`、报告及`validated.dump`；初轮和查询修补前后计划保留，见[验收记录](../../../docs/validation/m3-episodes.md)。
- [x] 5.2 统一检查、OpenSpec严格校验、使用文档及阶段进度记录。依赖：5.1；最终`bash scripts/check.sh`通过fmt、锁文件all-target Clippy及279项测试，日志`.local/m3-resume/full-check-final.log`。OpenSpec严格校验通过；9份文档90个本地链接无缺失，使用说明/README/AGENTS/实施计划及持续进度已同步。相对接手备份审阅改动，既有领域代码、依赖、001—0022迁移保留；真实旧产物及查询兼容通过。尚未部署，M3状态、未来结果及阶段集成未完成。
