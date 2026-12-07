## 1. 冻结合同与基准

- [x] 1.1 注册成员规则和运行请求合同。依赖：无；交付版本/阈值/预算及来源ID/context校验；验收未知字段、非法参数、未注册版本和不支持模式拒绝，默认规则hash固定。证据：member_rules/member_request三项领域测试及all-target Clippy通过；18项规则变更拒绝、显式来源/数值环境校验、业务与重试身份分离。m2-member-v1规则hash固定为c0ea0986c3618a6ae09a285689c36112a1348d64aff051eae9504f50e5b96924。
- [x] 1.2 冻结发现池与上一时点验证池。依赖：1.1；验收来源错配、未封存、等时/未来前序拒绝，新成员不进入当期验证池，无映射观察合法保留。证据：member_pools三项领域测试（含10项拒绝场景、过期/缺日历、重复hash）及all-target Clippy通过，日志.local/m2-member-pools-tests.log、m2-member-pools-clippy.log。
- [x] 1.3 核验事先业务和独立事件核心资格。依赖：1.2；验收真实事实引用、有效期、单主体reported事实；普通名称、仅代码出现、计划/否认/冲突及未来证据不授予核心。证据：重建M1新闻和M0业务原始引用、当期/评估有效期及确认时间；member_core三项正反例测试通过（成员领域共9项），all-target Clippy通过，日志.local/m2-member-core-tests.log、m2-member-core-clippy.log。
- [x] 1.4 实现固定参考选择和留一相对强度。依赖：1.2；验收精确成交额排序/并列、剔除自身、至少3同伴、缺失分母不缩减、bootstrap不冒充正式强度。证据：三项领域测试覆盖大额微小差别、确定性并列排序、单股冲击、缺失固定分母及12位小数；成员领域共12项及all-target Clippy通过，日志.local/m2-member-reference-tests.log、m2-member-reference-clippy.log。

## 2. 独立窗口验证

- [x] 2.1 对齐冻结日后20交易日及来源特征。依赖：1.1；验收发现日排除、假期/非交易日、未成熟与缺目标日期分开，收益/残差规则或数值环境冲突拒绝。证据：member_window三项测试覆盖20/19会话、假期、迟评估缺首日、日历/收益/残差/环境冲突及训练前视；成员领域共15项及all-target Clippy通过，日志.local/m2-member-window-tests.log、m2-member-window-clippy.log。
- [x] 2.2 计算完整窗口留一残差共同响应。依赖：1.4、2.1；验收已知正/负/恒定/缺失序列、完整参考、参考不按未来表现重选及固定输入数值重复。证据：member_response三项测试覆盖正/负/恒定、单股改变不改同伴、全窗口缺失、bootstrap及未成熟窗口；成员领域共18项和all-target Clippy通过，日志.local/m2-member-response-tests.log、m2-member-response-clippy.log。
- [x] 2.3 执行注册块置换最大统计量对照。依赖：2.2；验收固定种子、候选家族、999轮尾部、预算/取消不发布有效尾部，合成共同因子反例不获因果资格。证据：member_null三项测试覆盖999轮固定hash、全部候选/可评价家族、正负/恒定及共同信号的非因果限制、整块独立重排、部分预算/取消/超时；成员领域共21项及all-target Clippy通过，日志.local/m2-member-null-tests.log、m2-member-null-clippy.log。
- [x] 2.4 推导成员状态及确认有效期。依赖：1.3、2.3；验收无先验核心可bootstrap、通过后追加responsive、等待/不足/未通过区分、超龄重新验证与新确认不倒填旧时点。证据：member_state三项测试覆盖bootstrap后进入下一时点正式池、过期/重新验证、等待/部分检验、core优先、前序独有成员和当前冲突；成员领域共24项及all-target Clippy通过，日志.local/m2-member-state-tests.log、m2-member-state-clippy.log。

## 3. 存储与恢复

- [x] 3.1 追加成员运行/冻结池/逐证券结果表。依赖：1.1、2.4；验收真实PostgreSQL来源引用、唯一身份、不可变封存及旧M0/M1/M2数据保留。证据：新增0022，真实PostgreSQL两项来源/封存测试及迁移重复测试通过，旧日报/关联hash不变；外键、错主题/证券、未封存/等时前序、伪造和倒填确认、未完成封存、封存后改写及空成功均有验证。all-target Clippy通过，日志.local/m2-member-storage-tests.log、m2-member-storage-clippy.log。该小任务验收时尚未迁移正式数据库；最终发布见4.4。
- [x] 3.2 加载封存来源与前序成员投影。依赖：1.2、1.3、2.1；验收上下文/版本、来源能力、后加事实隔离及有界读取，不重读来源当前态替换旧证据。证据：每批128条、每类128 MiB预算、只读所需特征且校验逐行hash；真实数据库中修改并删除合成源表后重复输入hash一致，错误上下文/收益政策/超界读取拒绝，封存前序确认和来源可还原。四项数据库测试及all-target Clippy通过，日志.local/m2-member-inputs-tests.log、m2-member-inputs-clippy.log。
- [x] 3.3 实现幂等分批保存和hash封存。依赖：3.1、3.2；验收同意图冲突、同批重试、等数量不同内容/缺输出不能封存、独立意图结果相同。证据：MemberOutputManifest逐行绑定来源/冻结池/结果；每批128行，封存与既有任务检查点/回执同事务。三项新真实数据库测试及四项存储读取回归通过，领域24项与all-target Clippy通过；日志.local/m2-member-staging-final-tests.log、m2-member-output-domain-tests.log、m2-member-runs-clippy.log。另复现并修复“有正文但事实仅在标题”误授核心，前后证据m2-member-title-regression-before.log与上述领域测试。
- [x] 3.4 接入现有worker提交与状态。依赖：3.3；验收进程/批次恢复、旧租约/取消不能发布、退出后继续，保留已有任务类型行为。证据：并发抢占、部分批次/实际记录时间保留、过期所有者、取消、预先退出、实际数据库锁等待中退出与接续均通过；成员5项及原M1/M2任务9项回归通过，all-target Clippy通过。日志.local/m2-member-worker-tests.log、m2-member-worker-clippy.log。

## 4. 可查看交付

- [x] 4.1 提供规则导出和成员运行CLI。依赖：3.4；验收可从既有运行ID生成请求、明确上下文/缺能力、失败非零退出及无凭证输出。证据：member-rules/member-request/members/member-result真实进程与数据库验收通过，包括无源凭证生成/执行、重复、未封存/错时点拒绝、取消非零退出；all-target Clippy通过。日志.local/m2-member-cli-tests.log、m2-member-cli-clippy.log；操作写入docs/m2-members-usage.md。
- [x] 4.2 提供成员/冻结池分页API。依赖：3.3；验收HTTP与真实数据库游标绑定、原上下文、未封存拒绝、顺序与全量遍历无遗漏重复。证据：真实PostgreSQL/HTTP测试覆盖三成员逐页遍历、来源context、过滤、跨运行/集合/筛选游标拒绝、未封存/错误时点拒绝、重复意图及取消类型隔离；all-target Clippy通过。日志.local/m2-member-api-tests.log、m2-member-api-clippy.log；合同docs/m2-members-api.md。
- [x] 4.3 报告呈现资格、相对强度和验证证据。依赖：4.1、4.2；验收候选/core/responsive及bootstrap/正式池分开、等待/缺失可读，不引入角色或概率结论。证据：scripts/member-report.sh及member-summary.jq支持完整分页导出、请求绑定和重复查看；真实TCP/数据库验收及合成呈现案例通过，覆盖三种资格、正式/bootstrap、等待、统计未完成与未通过分开、精确字符串及不完整/重复导出拒绝。日志.local/m2-member-report-tests.log；统一检查入口已加入脚本语法验证，操作文档已更新。
- [x] 4.4 完成反例、真实窗口和发布验收。依赖：全部；验收统一检查、固定输入重复、旧产物兼容、实际运行/操作文档；真实窗口预选2026-10-20冻结并按随后20交易日评价（2026-11-17已存在候选日报可核对日历），不足或无候选如实记录，不按结果更换阈值。证据：修复真实副本发现的JSON键null路径封存错误，正反数据库回归通过；最新统一检查208项、fmt/all-target Clippy通过。原81日采集越出7月6日已核验边界而拒绝；明确限制为71日输入，0交易群体，按冻结来源规则选择25只新闻关联候选；20日/999轮完整，3只responsive、22只candidate，bootstrap下正式强度均unknown。副本独立意图及正式运行hash一致，旧3份日报、2份关联和10份M0快照hash不变；镜像dx-m2-members:20261119已部署、schema22、ready正常。完整证据docs/validation/m2-members.md，实际报告.local/reports/2026-10-20-members-limited/member-validation/summary.md。
