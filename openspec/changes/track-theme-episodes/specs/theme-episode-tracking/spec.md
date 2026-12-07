## ADDED Requirements

### Requirement: Complete immutable post-close input
系统 MUST 从显式指定的完整封存M2关联运行构造盘后发现快照，绑定原日报上下文、日历、规则与前驱；保留无映射新闻，不能用未来成员或当前名称提示制造历史成员。

#### Scenario: Empty mapped set remains an observation
- **WHEN** 新闻候选没有可信证券映射
- **THEN** 仍生成空成员候选快照并保留原观察引用，不删除候选或伪造归属

#### Scenario: Future or mismatched source
- **WHEN** 输入未封存、上下文冲突、前驱来自未来或遗漏中间交易日
- **THEN** 拒绝运行并保留结构化原因，不发布部分成功结果

### Requirement: Deterministic continuation and restart
系统 SHALL 使用注册的整数Jaccard阈值与当时已知事件身份/关系匹配，保持输入排序无关的身份与输出；间隔超过规则上限 MUST 新建片段。

#### Scenario: One parent and one child
- **WHEN** 一个有效父片段与一个当日观察构成独立匹配分量
- **THEN** 保持episode_id，新增cluster_snapshot_id，保留成员交并比或事件关系证据

#### Scenario: Expired parent returns
- **WHEN** 已有候选超过3个完整观察的未出现交易日后再次出现
- **THEN** 新建episode_id并保存已找到历史父的restart关系，旧快照和身份不变

#### Scenario: Reordered input and equal matches
- **WHEN** 同一组父快照、当日观察和同分匹配以不同顺序输入
- **THEN** 输出身份、关系排序和业务hash相同

### Requirement: Append merge and split lineage
系统 MUST 为一对多、多对一和多对多匹配创建新片段及完整父子谱系，旧父快照和冻结组合不变。

#### Scenario: Split and later merge
- **WHEN** 父片段分裂成两个观察，之后两个子片段合并
- **THEN** 每次结构变化新建对应片段，保存split与merge父子关系，不将子片段当作无关联样本

#### Scenario: Competing many-to-many candidates
- **WHEN** 多个父与多个子形成连通分量
- **THEN** 新建子片段，记录restructure及直接匹配证据，不用数据库行顺序任意挑选延续对象

### Requirement: Missing coverage is not absence
系统 MUST 分别记录来源覆盖、完整观察下未出现次数及身份连续性，不能把缺数据判为市场衰退。

#### Scenario: Complete empty day
- **WHEN** 来源覆盖完整且当天没有匹配候选
- **THEN** 增加未出现交易日计数，超过上限停止延续资格，保留历史

#### Scenario: Unavailable group discovery
- **WHEN** 行情群体来源partial或unavailable
- **THEN** 未匹配片段的缺失计数不增加，输出coverage_unknown，不输出市场inactive结论

#### Scenario: Business projection has unavailable evidence
- **WHEN** 封存M2业务投影没有来源选择冲突，但仍有因依据不可用而未投影的关系
- **THEN** 片段业务覆盖为partial，未匹配的旧业务片段只增加unknown，不因该日提前过期

### Requirement: Bounded durable publication
系统 SHALL 有界读取与匹配，使用幂等任务及带所有权的原子封存保存完整输出；超过注册预算 MUST 明确失败而非截断。

#### Scenario: Crash after commit and stale worker
- **WHEN** 结果提交后进程退出并重试，或旧租约进程重新提交
- **THEN** 同一业务结果只保存一次，检查点不回退，旧所有者不能发布

#### Scenario: Capacity exceeded
- **WHEN** 成员引用、候选对、边或字节超过规则预算
- **THEN** 返回capacity_exceeded，未封存部分结果不可查询为成功

#### Scenario: Repeated evidence or large historical pages
- **WHEN** 关系证据按多个历史父放大，或历史页包含多个大型快照
- **THEN** 复制关系ID前累计输出字节下界，读取快照正文前按尺寸和剩余输入预算拆批；最终输出在完整哈希前检查精确compact体积，不先构造无界载荷

### Requirement: Historical interfaces and preserved evidence
系统 MUST 提供CLI、HTTP及可读报告，历史查询绑定运行和as_of，返回全部分页及完整父子引用；新版本不能改写旧来源产物。

#### Scenario: Late event relation
- **WHEN** 新追加的事件关系在原查询as_of之后才可用
- **THEN** 原历史查询和固定输入重复结果不变，新关系仅影响显式选择它的新运行

#### Scenario: Received but unpublished relation evidence
- **WHEN** 关系known_at与effective_at均不晚于as_of，但依据文章的published_at晚于as_of
- **THEN** 该关系不进入本次冻结片段输入；只有公开时间也满足截止点的新运行才能使用它

#### Scenario: Maximum supported predecessor history
- **WHEN** 已封存运行恰有10000个前驱祖先
- **THEN** 时间轴和谱系查询仍可读取该运行，当前运行不重复计入祖先预算；10001个祖先仍明确拒绝

#### Scenario: Repeated export and context conflict
- **WHEN** 固定请求重复导出或使用其他运行的游标
- **THEN** 重复导出内容一致，跨运行游标被拒绝，不发布缺页报告
