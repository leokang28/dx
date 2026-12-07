# M3 区间回放实施记录（2026-11-26完成隔离验收）

完整M4目标的最后一个M3前置，[replay-theme-history](../../openspec/changes/replay-theme-history/tasks.md)完成15/15。冻结M3构建527项统一检查及真实完整区间已通过；不能用该次数代表后续M4代码树。启动备份为`.local/m3-history/source-before.tar.gz`，生产仍M2/schema22。以下按实施顺序保留过程状态，末节为最终验收。

区间复核发现三日缺席后重现的确定冲突：episode-v1允许继续原身份，state-v1却已经Inactive并拒绝重现。`state-compatibility-red.log`先证明失败。新增注册m3-state-v2，仅将Inactive最小连续条件改为4；旧v1参数/hash原样保留，历史入口默认并要求v2。新增0026兼容迁移，状态分页和未来状态消费者按封存version/hash解析；CLI/API可显式查询两个版本。v1仍是独立状态入口的兼容默认，不能拿它冒充新的区间组合。

19项区间规则/请求、跨层兼容和现有历史边界测试通过（`history-contract-tests-pg.log`），含连续交易日、容量、确定性业务hash、3日续接/4日过期及v1哈希锁定。真实PostgreSQL验证v1/v2共存、分页、未来结果使用两版本状态、SQL未知版本拒绝和旧hash保留通过（`state-compatibility-sql-api.log`）；原状态完整CLI/HTTP/TCP导出回归通过（`state-interface-regression.log`）。all-target锁文件Clippy通过（`contract-clippy.log`），v2规则CLI检查通过。

过程失败保留：首次直接`cargo test --lib history`误包含两个需要数据库的既有历史测试，缺DATABASE_URL而失败，改用专用数据库入口后通过；新SQL测试最初错误要求两版本触发状态的plan_hash相等，而触发状态hash本应绑定计划，已改为验证计划身份不同、证券池/收益相同及真实状态hash保留。没有放宽产品校验。

完整来源冻结的3项真实PG测试通过（`source-tests-final.log`），覆盖逐日全候选、当前/先验成员、前驱、单连接读取、旧数值环境只读、129条关系跨页及迟到追加不改变已冻结集合。首轮测试假设默认夹具有无映射事件而失败；补充两日真实M1/M2链路能识别的无映射订单及有映射扩产事件后通过，完整性断言保留，失败日志为`source-tests.log`。

状态前缀计划8项测试通过（`state-plan-tests.log`），覆盖全frontier/首次expiry/结构替代、21帧换窗、固定缺先验及未来扰动。未来结果计划13项测试通过（`outcome-plan-tests.log`），覆盖实际延迟锚点、H1/3/5/10与末端去重、12来源上限、固定核心及连续前驱。两个计划器静态审阅未发现确认的P1/P2；真实子任务封存与归属仍须第2组验证，不能把领域计划测试当成编排验收。

区间持久进度、waiting、worker、接口、真实全量候选回放及M3阶段集成尚未完成。M4实验登记、基准、样本外验证及日线成交模拟仍继续排在M3集成之后。

持久编排基础正在实现：0027保存父意图、来源、细游标、独占子工作、逐日计划/结果及微收据。当前9项真实PG测试通过（`storage-plan-pg-tests.log`）：首次冻结并发幂等、不可变来源、旧owner拒绝、未记账子任务取消、max_attempts=1时等待超过运行进展预算仍正常恢复、完整状态/结果页不可跳过；包含来源与状态版本回归。38项区间领域测试及6项日结果合同测试通过（`domain-history-tests.log`、`day-contract-tests.log`），Box封装仅调整内存布局，JSON合同不变。阶段任务在该轮仍为5/15：超过1024微步骤、多次等待、全区间封存和单worker完整推进尚未验收。

过程证据继续保留：`frozen-child-tests-final.log`记录0027顶层IF内CASE缺括号导致语法失败；补括号后迁移通过。`storage-pg-tests.log`记录缺progress时SQL异常分类不明确及测试时钟更新尚有延迟触发器事件，分别改为明确23514和先执行延迟约束后恢复测试触发器。`storage-pg-tests-final.log`记录对应错误文案断言随后按缺失对象区分；未删完整性断言。审查确认超大day转换截断和游标提前跳阶段，已修并增加真实SQL回归。另确认work可能接管已有外部同意图任务，正在增加唯一预约所有权及并发反例，修复验证完成前不勾选持久化/取消任务。

意图所有权已增加不可变唯一预约，既有M1任务回填普通所有权；先注册的普通任务不能被history接管，history先预约则仅允许对应专属请求。两种真实事务竞争顺序、外部任务不随父取消、state origin与实际快照绑定均通过，连同前述基础测试共13项通过（`ownership-pg-tests-final.log`）。新worker分支最初使深层集成测试栈溢出（`ownership-pg-tests.log`）；测量run_m1_owned静态future为27232字节，在新增history分支单处堆分配后为16872字节，默认栈13项通过。仅测量前尺寸时使用较大测试栈，正式复测未提高栈配置；临时测量源码与前后日志保存在`.local/m3-history/`，不加入常规测试计数。完整两日单worker及恢复验收正在执行，阶段任务未因此提前勾选。

完整两日单worker及“子结果已封存、父尚未确认”的恢复测试2项通过（`worker-integration-tests.log`）。逐日targets、全部初版、尾日补齐、专属子成功、父尝试次数不随等待增加、原M1/M2/M3 hash及重复读取均有断言。0027持久化任务2.1已完成，当前6/15；>1024真实微步骤、创建已提交但未登记的恢复、依赖失败/全局期限等剩余边界仍继续验证，不用这两例代替整个区间验收。

持久编排第2组全部完成，当前10/15。270条独立订单经过正常capture/M1/M2形成完整候选，真实单worker跨过1024微步骤时日checkpoint仍0/1；重建store和worker后全部封存，仅生成1条M1日收据，正常等待attempt仍1，旧hash保留（`capacity-pg-tests.log`）。首轮默认栈运行288.84秒；为完整测试套件并发留下有依据的余量，仅将测试外层期限由300秒调至600秒，2500次调用上界与产品重试/期限均不变，未靠反复运行取得该通过结果。

另外3项真实PG恢复测试通过（`recovery-pg-tests.log`）：子任务创建已提交但父未登记时lease接管不重复执行；failed/cancelled依赖唤醒父并明确终止；waiting总期限耗尽仅取消专属未完成child，显式M2/成员/前驱和无关任务均保留。旧M1生命周期4项回归通过（`m1-lifecycle-regression.log`）。严格OpenSpec通过（`spec-validation-6.log`）。CLI/HTTP、完整中文报告、真实全候选区间与最后统一检查尚未完成，生产仍M2/schema22。

CLI及HTTP/固定前缀读取已完成，当前12/15。9项查询合同测试通过（`query-contract-tests.log`），5项真实PG查询/接口测试通过（`query-pg-tests.log`、`interface-pg-tests.log`）：单个CLI连续驱动全部父子任务、重复输出、未知版本/参数/容量拒绝、取消保留外部来源、部分状态非零退出、固定前缀不随后日变化、全部分页与四窗口十资格、晚查询不成熟旧标签、单连接无嵌套获取，以及篡改正文同步改行hash、缺窗口/缺已提交日拒绝。查询静态审阅发现并修复状态快照source_hash与整次input_hash混比、窗口未关联封存result两项问题；真实SQL回归保留。资格投影抽取前后原3项与新增3项测试均通过（`eligibility-before.log`、`eligibility-after.log`、`eligibility-projection-tests.log`），锁文件all-target Clippy通过（`interfaces-clippy.log`）。

真实schema25备份已恢复到新的专用容器，准备升级schema27及运行11月13/16/17三日全部候选；来源中无封存成员结果，成员池按空能力保留。新二进制保存在`.local/m3-history/real/dx-history`。中文报告、真实运行与最终统一检查尚未完成；[使用说明](../m3-history-usage.md)不作为完成证据。

完整中文报告及使用说明已完成，当前13/15。真实TCP集成测试通过（`history-reports.log`）：完整两日全部状态/结果导出、同目录逐字节重复、缺条目/缺资格/混入其他上下文三类响应拒绝且全部旧产物不变，独立partial前缀明确仅一日。脚本语法纳入统一检查。真实三日候选数670/356/618；在1853微步骤、首日checkpoint仍0时实际SIGINT退出并保留进度，原二进制/请求已恢复执行，未重置期限。完整候选运行和最终统一检查正在进行，不提前记为通过。

第一轮统一检查未通过，日志保留为`full-check-before-budget-fix.log`：旧schema20升级夹具调用当前scheduler时访问尚不存在的schema27表。实际产品要求先迁移，故仅将该夹具的升级前领取按当时协议显式事务执行，再运行真实报告worker；旧M0/M1产物、升级后当前领取和重复迁移断言完整保留，针对性验证通过（`legacy-schema-fixture.log`），不新增运行时旧schema探测回退。

最终旧代码差异审阅另找到回收批外任务可突破预算的确定问题。两条真实PG红测证明max_attempts=1仍被再次领取为2（`reaper-budget-red.log`）。已将回收锁过滤移到LIMIT前，并保持父先于子；领取入口独立检查自身及父的尝试/进展/总期限，waiting例外不变。6项M1回归通过（`reaper-budget-green.log`），父预算跨批次和最终完整检查继续验证。真实区间继续由冻结构建`f45b66c5327db39ba6469c2677c508453464380da3b7bd9ef371bf334b0c9c39`执行，未改写运行指纹；最终新构建另验证旧产物读取和完整独立重算。

父预算跨批次反例通过（`parent-budget-green.log`）；小数时间`.12Z`/`.120Z`等价时钟重复导出回归通过（`history-reports-fractional-clock.log`）。M3最终冻结构建`1a00c1ce64620441791e47bcdbc7632e884dc481830d70ab480112d619968e13`的统一检查527项、fmt及锁文件all-target Clippy全部通过（`full-check.log`，进程退出0）。源码/测试/脚本冻结在`source-final.tar.gz`，差异在`source-final.diff`，摘要见`implementation-artifacts.sha256`；不含后续M4领域文件。最终锁序与预算差异再次审查无未解决P1/P2。新构建已成功重复导出旧构建首日全部候选报告，字节相同（`real/partial-final-export.log`）。真实全区间及全部子结果独立重算仍未结束，M3阶段不提前标完成。

2026-11-25接续核查：上一轮属于实际进展（M3冻结构建527项检查及M4独立合同/候选/拆分代码），但真实全区间没有完成证据。进程清单无旧worker，`docker inspect dx-m3-history-validation-1277746`明确返回对象不存在；旧worker.log止于11月23日23:43、checkpoint=2/3，run.json为空。旧隔离库使用`--rm`且没有持久卷，当前已不存在，不能按“仍在运行”继续等待，也不能从部分导出恢复数据库正文。本次保留全部旧证据，从已核验schema25备份恢复新的专用副本，使用命名卷与可重启容器，避免再次因临时容器清理丢失验收进度。新证据目录`.local/m3-history/real-20261125/`，生产与外部来源不变。3.4/3.5继续未完成；重新执行完整候选，不缩小范围。

新持久副本使用最终冻结构建1a00c1ce执行原完整670/356/618候选。于1418微步骤实际SIGINT退出，退出码1与完整中断状态保留；同请求恢复后4633步、checkpoint=1/3，attempt_count仍1、deadline仍2026-11-26T10:42:24.384086Z（`real-20261125/interrupted.json`、`recovery-progress.json`）。这证明恢复正在推进，尚不作为完整三日完成证据；终态、全部子结果独立复算、TCP重复导出和最终备份仍待验收。

M3 Docker交付准备（2026-11-25）：从`source-final.tar.gz`独立恢复构建上下文，使用固定基础镜像摘要及锁文件生成`dx-m3-history:20261125`，没有混入当前M4文件。镜像摘要`sha256:cc3472093740f58043993bcf52dc0f10b30b9e59867dd65049ebe52cb3961f8a`，release构建`216d6a2e88013f7084ae9a31da53f9b325902688403860a44a2c9752bb4c411d`。默认非root用户在专用副本读取原debug构建首日前缀，CLI与原二进制逐字节一致，真实HTTP完整首日报告重复两次一致，ready返回release构建；日志`release-build-20261125.log`与`release-validation/read-smoke.log`。临时读取容器已退出；没有部署生产，也不使用release构建接管当前debug构建的未完成意图。该检查仅证明交付产物构建与旧前缀读取，完整三日门槛仍待下文后续终态证据。


2026-11-25深夜恢复核对：主机启动时间为23:42:49，前轮进程和观察器均已消失；持久副本保留父`e8688bfd-9b06-415f-b35b-244d796ca321`在checkpoint2/3、10328微步骤、第三日outcomes。重新用原冻结binary驱动时，停机已超过该请求原360秒无进展期限，任务按既有合同终止为`progress_timeout`。没有改期限、重置状态或删掉失败证据；`.local/m3-history/real-20261125/`保留pre-reboot-worker.log、reboot-progress.json和失败run.json。前文“仍在运行”是当时记录，不能作为当前状态。

后续在同一隔离容器和命名卷中，以完全相同来源/政策/重试参数及原构建登记新的验收意图，父`30dd696d-9b6d-4f29-82e2-c45f4db5f4c9`，证据目录`.local/m3-history/real-20261125b/`。新的受控SIGINT发生在109微步骤，退出时queued、attempt1；同请求恢复后按既有queued释放合同计attempt2，原deadline保持。该恢复与此前waiting恢复不增加attempt的场景分别记录，不能强制改成相同次数。独立驱动链在后台依次执行完整重放、重复、所有子结果独立复算、TCP导出、57旧hash核验、真实备份恢复及汇总；这些后续步骤尚待实际终态。生产仍M2/schema22，M3维持13/15。


2026-11-26新意图主任务完成：父30dd696d-9b6d-4f29-82e2-c45f4db5f4c9已succeeded、checkpoint3/3、attempt2，累计13432微步骤、1644触发候选。原deadline仍2026-11-26T15:53:13.865358Z；同请求重复执行后run.json与retry.json逐字节一致，resume-exit-status=0，证据在real-20261125b。受控109步骤中断及主机重启导致的另一父失败现场仍保留。全链驱动已转入6682个封存子结果的独立复算，后续完整TCP两次导出、57旧hash、备份恢复与最终汇总尚未完成；不能把主任务成功代替完整阶段验收，仍13/15，生产仍M2/schema22。


2026-11-26全子结果独立复算完成：real-20261125b/recompute.log显示6682/6682通过，其中片段3、状态3340、结果3339；使用原冻结M3构建和只读单连接，实际传输JSON文本462265813字节，耗时525.63秒。核验来源和运行构建均为1a00c1ce，完整复算清单sha256为c60c9f9b47dd85d953dc7f0b2c1580ad16cd86921daee1314c8412a5ed99135a。首次完整TCP导出完成，第二次重复及备份恢复仍在进行，阶段门槛继续未勾选。该证明不授予研究有效性。

完整TCP重复导出随后也已通过，full-export.log出现两次完成及REAL_HISTORY_FULL_TCP_REPEAT_COMPLETE；driver已进入pg_dump/备份恢复阶段，最终恢复和汇总尚未完成。

## 2026-11-26最终隔离验收

`replay-theme-history`15/15及M3阶段集成完成，生产尚未部署。真实证据位于`.local/m3-history/real-20261125b/`，父`30dd696d-9b6d-4f29-82e2-c45f4db5f4c9`、冻结构建`1a00c1ce64620441791e47bcdbc7632e884dc481830d70ab480112d619968e13`。2026-11-13、16、17的完整670/356/618候选全部保留；13432微步骤、3/3成功，实际中断后attempt2及原deadline不变，run.json与retry.json逐字节一致。

- 全部6682个封存子结果独立复算通过：片段3、状态3340、未来结果3339；只读单连接，525.63秒。复算清单摘要`c60c9f9b47dd85d953dc7f0b2c1580ad16cd86921daee1314c8412a5ed99135a`，日志recompute.log。
- 全区间真实TCP导出两次逐字节一致，包含全部候选、H1/3/5/10和十类资格字段；见full-export.log、full-report/。
- 57项原产物身份/hash全部保留；完整11876项产物清单及全部历史任务清单在pg_dump恢复至独立`dx_backup_verify_20261125b`后逐字节相同。备份validated.dump摘要`4f23d6cfce90b96428bc8bc6054eb64e2f3424c5bd1a07dc505baa394438661d`，恢复日志、清单及old-hash-proof.json保留；acceptance-exit-status=0。
- 汇总首次把合法`candidate=null`直接相加而失败。保留summary-candidate-null-failure.log、旧脚本和driver-exit-status=1；按既有Option<bool>语义仅统计true，并单列unknown与false后，summary-exit-status=0、acceptance-summary.json生成。三日未知候选为0/1/2，不将它们归为负例，不重算或改写业务产物。原driver失败与汇总恢复成功分别记录。
- 所有真实结果research_eligible仍为false；分析价四指标各有62个时间合格窗口，其余指标时间合格为0。pending/calendar_pending/anchor_pending/ended分别1025/10632/4/1695；缺成员、公司行动、真实指数和未来日历继续保留，短区间不授予增益结论。

冻结源码/最终差异/二进制摘要再次核对一致，见artifact-integrity-20261126.log；既有最终diff审阅及回收预算红绿回归证据保持有效。full-check.log复核为76组、527项通过、0失败，fmt与锁文件all-target Clippy通过，见frozen-check-audit-20261126.json；本次未将M4树当作冻结M3重新验证。M3四变更严格校验、阶段索引和文件引用复核结果见stage-spec-20261126.log、stage-doc-links-20261126.json。验收编号见[M3阶段索引](m3-stage.md)。M4来源真实验证可继续，完整实验、基准、校准、成交模拟及后续阶段仍分别实施。
