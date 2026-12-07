## 1. 注册合同

- [x] 1.1 注册解释规则和单股请求。依赖：无；交付版本/评分/预算及显式上下文；验收未知字段、重复/超界ID、非法代码/时间/模式拒绝，ID顺序规范化和规则hash固定。证据：两项领域测试与all-target Clippy通过，日志.local/m2-explanations/contract-*.log；规则hash897469654f4d13c2e31c39db2cee1e6a1783af6457d7cb848af6105ec11d9f09。
- [x] 1.2 实现封存输入上下文校验。依赖：1.1；交付纯输入合同；验收未来、未封存、其他评估报告、未声明成员来源及同主题多版本拒绝。证据：封存输入领域测试通过，评分阶段再次通过6项领域及all-target Clippy；含来源时间/模式、规则版本及成员上下文检查。

## 2. 证据解释

- [x] 2.1 实现三通道向量和证据评分。依赖：1.2；验收重复不加分、提示/反证/过期/收盘后不升格、core与responsive独立保留，精确数值不转换。证据：评分正反例覆盖提示/重复/反证/到期、事实与响应分离、收盘后排除和精确字符串；6项领域及all-target Clippy通过，日志score-tests.log、score-clippy.log。
- [x] 2.2 实现剔除自身的来源重叠。依赖：1.1；验收仅自身重叠、空并集、阈值边界、十来源完整配对、顺序与重复确定性。证据：overlap-tests.log 中8项领域测试及all-target Clippy通过。
- [x] 2.3 汇总并列、unknown与行情上下文。依赖：2.1、2.2；验收强新闻无响应/无新闻异动、单/多候选及重叠不强制归一，固定输入结果hash一致。证据：result-tests.log 中10项领域测试及all-target Clippy通过，覆盖10来源45对、精确金额和顺序无关hash。

## 3. 只读数据接入

- [x] 3.1 实现有界封存投影读取。依赖：1.2；交付SQL加载器；真实PostgreSQL验收精确来源及行hash、scope限制、128条批次和超量拒绝，并检查访问计划。 证据：真实PostgreSQL跨128条批次、4096超界、行hash损坏拒绝和索引可达性验证通过。 日志interfaces-tests.log及interfaces-clippy.log。
- [x] 3.2 验证完整只读用例。依赖：2.3、3.1；验收真实数据库不同上下文拒绝、源表变化不改变结果、重复hash及业务表/任务无写入，空成功与数据不足分开。 证据：封存来源重复、源表修改/删除不影响结果、上下文拒绝和任务/业务快照不变通过。 日志interfaces-tests.log及interfaces-clippy.log。

## 4. 用户入口与交付

- [x] 4.1 提供规则、请求生成及解释CLI。依赖：3.2；真实进程验证原时点请求、无源凭证执行、失败非零和重复结果。 证据：真实CLI进程生成原时点请求、清空来源环境后重复执行及错误非零通过。 日志interfaces-tests.log及interfaces-clippy.log。
- [x] 4.2 提供单股解释API。依赖：3.2；真实HTTP/数据库验收输入/错误/完整响应/请求ID和上下文拒绝，无内部租约信息泄露。 证据：真实数据库/API合同验证成功、非法字段/模式/时点/超大请求、请求ID和无内部租约泄露通过。 日志interfaces-tests.log及interfaces-clippy.log。
- [x] 4.3 输出可读解释报告。依赖：4.2；实际TCP导出、重复/请求冲突、完整性、并列/unknown和证据含义验收。证据：report-tests.log 的真实TCP导出、同请求逐文件重复、请求冲突及不完整响应拒绝通过；resume-report-domain.log 补验十来源并列/高度重叠、单/多候选、unknown与精确数值展示通过。
- [x] 4.4 完成真实样本与发布。依赖：全部；统一检查、固定请求重复、旧数据/行数不变及备份副本通过后部署并记录实际结果；不因分数或样本表现调整规则。证据：断电后重跑统一入口224项及fmt/all-target Clippy通过；SELECT-only备份副本CLI/HTTP与正式HTTP导出重复一致，16份旧产物hash、60张表行数不变；schema22、新镜像与ready核对通过。真实603893.SH保留响应候选，000001.SZ及22来源的000402.SZ均unknown。详见docs/validation/m2-explanations.md；外部源库断电恢复造成采集worker暂不可用独立记录，不影响只读解释。
