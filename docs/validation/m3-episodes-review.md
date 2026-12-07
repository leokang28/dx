# M3 已实现功能设计复核（2026-11-23）

用户目标：复核M3实现是否符合预期设计，发现明显逻辑错误后修改。工作区权威范围为[M3阶段设计](../m3-design.md)、总体设计§11.4及[片段规格](../../openspec/changes/track-theme-episodes/specs/theme-episode-tracking/spec.md)。当前仅M3-01—02有实现；状态/修复/扩散、未来结果及阶段集成仍未实现，本复核不把整个M3标为完成。

接手备份`.local/m3-review/source-before.tar.gz`；没有Git元数据，以解压后的`original/`比较最终源码/测试/文档。未改生产服务、来源库、既有迁移或已封存结果。

## 发现与修补

| 问题 | 原行为及影响 | 当前修补与证明 |
|---|---|---|
| 业务覆盖误判（P2） | M2的Complete仅表示选择无冲突，仍可有`unavailable_evidence_relations>0`；直接映射完整覆盖会将缺证据误计缺席，导致错误过期 | `episode_context::source_coverage`将该情况映射partial；既有missing=3遇缺证据仍为3、unknown增加，恢复完整空日才到4并过期 |
| 关系依据尚未公开（P2） | 只过滤known_at/effective_at并检查接收时间，提前采集的未来公开文章可以支持过去关系 | `episode_history::freeze_input`同时过滤文章published_at；同一关系在早期输入中不可见，公开后的新运行可见，旧冻结输入保持不变 |
| 关系证据复制放大（P2） | 合法100父×100000关系可产生10000000个64字符ID，未超过原候选/操作预算，却在最终64MiB检查前分配数百MiB以上内容并复制、哈希 | 每个父的唯一关系ID首次复制前累计JSON字节下界，超预算明确拒绝；完整结果以流式计数检查精确compact字节后才计算原hash。小预算反例和等值/超限/重复计费边界验证，不通过制造OOM验证 |
| 历史大JSON先加载后检查（P2） | 一页最多128份历史快照直接fetch_all，各快照来自不同合法旧运行，合计可远超128MiB才被解码预算拒绝 | 先读键与SQL文本尺寸，再按剩余预算拆批，逐项验证原hash与引用；真实PostgreSQL用小快照和预占预算验证精确边界、超1字节、顺序、错hash及缺行 |
| 历史长度差一（P3） | 创建允许10000前驱，查询却把当前运行也计入，合法边界运行无法读取timeline/relations | 查询只对previous_run_id链计祖先，再加入当前运行；真实SQL构造10000/10001边界，前者可分页及读父关系，后者继续拒绝 |

业务有效期正常结束仍属于完整来源下的未出现，不按证据缺失降级。M2旧汇总及原封存内容不重写；片段层负责正确解释覆盖。关系known_at语义和原接收校验保留，公开过滤在消费历史关系时执行。

所有原研究阈值、3/4日边界、规则版本、输入128MiB/输出64MiB及10000祖先上限保持不变。PostgreSQL JSON文本含分隔空格，因此单批传输上限取剩余compact预算的2倍；逐行decode及最终输入校验仍按精确compact字节核对，不把文本空格作为新增业务限制。规范hash算法不变；构建变化按原合同产生新构建身份，新计算使用新意图与新链。

## 要求到验证的对应

| 已实现要求 | 代码及当前验证入口 |
|---|---|
| 完整封存来源、无映射保留、当前名称提示隔离、hash/清单校验 | `episode_projection`及其领域测试；`tests/episode_sources.rs`跨128行分页、缺行/错hash/等数替换、旧来源环境、源表变化反例 |
| 日历连续、政策/构建兼容及历史时点 | `episode_context`、`episode_history`；来源日历/政策测试，未来known/effective/published、晚插关系冻结反例 |
| 精确匹配、延续、合并/拆分/重组及顺序确定性 | `episode_contract`、`episode_match`、`episode_tracking`及对应领域测试；整数阈值、全部直接边、原父不变、同分/乱序 |
| 缺席与unknown分开、过期重启 | 领域3/4日边界、有效父优先；真实SQL六日过期重启、来源覆盖回归 |
| 有界输入/输出/祖先工作量 | 候选/操作/边预算原测试；新增关系复制、精确compact输出、历史快照预检和10000/10001祖先反例 |
| 幂等任务、完整暂存、封存/检查点原子、租约及取消恢复 | `tests/episode_schema.rs`、`tests/episode_runs.rs`；同意图并发、独立意图重复、错hash/缺引用、旧owner、取消、停机锁释放恢复；封存后再次检查数据库时钟租约 |
| CLI/API、显式as_of、分支隔离、稳定分页与完整报告 | `tests/episode_interfaces.rs`及六日谱系页测试；真实子进程/TCP、跨运行游标、历史截止点、缺页/重复/缺父运行ID不发布摘要，成功旧摘要保留 |

上述矩阵覆盖已实现的七项OpenSpec要求。没有以编译通过替代业务语义验证，也没有为未实现的M3状态或未来标签列通过项。

## 验证过程与证据

- 接手后原17项片段集成测试重跑通过：`.local/m3-review/baseline-tests.log`。
- 四项缺陷的原行为均由失败反例复现：`matching-red.log`、`business-red.log`、`evidence-red.log`、`history-limit-red.log`，分别表现为超预算仍返回Ok、Complete而非Partial、未来公开关系已进入输入、10000合法祖先查询被拒。
- 发布时间反例初版错误地从全局`news_event`锚点查找未来文章，重复事件会保留旧锚点，因而先失败于RowNotFound，尚未证明业务断言。修正为读取`news_run_candidate`当次证据并避开自关系；移除新published_at条件作负对照，反例实际失败于“未来关系已进入输入”，随后恢复条件。夹具失败和负对照分别保存在`evidence-fixture-failed.log`、`full-check-fixture-failed.log`及`evidence-red.log`；未靠重复运行掩盖失败。
- 领域与祖先修补后的26项定向检查通过：`domain-queries-fixed.log`。之后补充的历史快照预算SQL测试及最终统一检查另记录，不能用这次定向结果覆盖尚未执行的检查。
- 所有数据库检查均使用专用临时PostgreSQL。长链查询和边界载荷使用显式synthetic独立schema，仅验证真实SQL行为，不冒充真实来源或完整10000日业务回放。

最终`bash scripts/check.sh`退出0：格式、`cargo clippy --locked --all-targets -- -D warnings`、脚本检查及287项锁文件测试全部通过，日志`full-check.log`（原279项，新增8项）。其中新增发布时间反例已触及并通过目标断言；业务覆盖、关系预算、精确输出体积、历史快照预检及祖先上限均有对应通过结果。OpenSpec严格校验通过，日志`spec-validation.log`；文档本地链接检查无缺失。当前无CI，未把本地结果称作流水线通过。

最终相对接手备份审阅差异，日志`final-diff.txt`：仅修改五个M3实现文件及相关测试/文档，Cargo.toml、Cargo.lock、迁移和M0—M2实现未改。交叉审查未发现其他需修补的明确问题。容量数字是编码和工作量预算，不能解释为进程RSS上限；未运行真实OOM负载。

## 真实来源副本与旧产物兼容

从此前验收的`.local/m3-resume/real-final/validated.dump`恢复专用副本，保持原2026-11-13、16、17完整候选与预注册规则。修补构建`b0c715aa4ffbe0f4f7f60f8a95ee7610ef26a4bdfaab55979cb1eda92e976f8e`，规则hash仍为`54087dfa9101aaba9b635b8145f544051b826099c16b05a0bfc69d7b815a9b3d`。每请求重试、独立意图三日重放和真实HTTP两次导出完成，日志`real/validation.log`含`THREE_DAY_EPISODE_ACCEPTANCE_PASSED`。

| 日期 | 快照 / 前沿 / 关系 | 同构建独立重放内容hash |
|---|---|---|
| 2026-11-13 | 670 / 670 / 0 | `3605011b3f669e15b92f831478a58ab7ac8fec53d6facaf798b26426d2146bc1` |
| 2026-11-16 | 356 / 1026 / 0 | `5413254535c89f7840d46b402349772a604c25354434ec391f38ae3cd844dd10` |
| 2026-11-17 | 618 / 1644 / 0 | `08c2e169082b27cbf06b77432cb14f9f1d365bbffe24e4a678e594c6d4181e74` |

三日数量、匹配计数和覆盖与上次一致；没有匹配边，市场partial、业务unavailable仍保留，不把本样本说成真实延续/合并/拆分质量验证。业务缺证据和未来公开文章的缺陷以专用反例证明。

按原有身份核对42个旧封存产物hash均未变；新程序读取旧三日报告的结果及三类完整JSONL，与原导出一致，日志`real/old-exports.log`。初版hash脚本直接比较升级前后全部结果集，将本次新增行误判为旧数据变化；改为以升级前身份逐项检查不存在缺行/重复/hash变化，未删除新旧结果。该脚本失败保存在`real/validation-attempt1.log`，后续只重新执行核对/备份，没有重跑已完成计算。

最终请求、结果、报告、匹配计数、备份及SHA256在`.local/m3-review/real/`。备份目录校验通过，dump SHA256为`869a8e32126f42160322bfbc1b15525e25fbfe3fa1b24452583448f1e4ab6382`，冻结二进制SHA256为`9d72ce9abd9993adfa3173235e4a29330f1725e3fb03bfd81b8acd9a9b2b826b`。专用验收容器已清理；现有服务ready仍返回原M2构建，证据`existing-ready.json`。

## 部署与阶段结论

本次已完成全部已实现M3功能的设计复核及上述5项修补，验收证据见要求矩阵与最终检查。没有发现尚待处理的明确缺陷，不据此宣称研究有效性或整个M3完成。本次不部署，已有M2/schema22服务不变。片段旧封存结果继续作为原构建产物保留；修补不会回写过去结果。M3状态/修复/扩散、未来结果及阶段集成仍按[持续进度](full-plan-progress.md)继续开发。
