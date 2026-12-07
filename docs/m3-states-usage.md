# M3 盘后状态、扩散与修复

本入口从指定的封存片段、M2成员和M1日报计算十种状态，是M4研究的前置能力。仅支持exploratory。`supported`表示当前未校准规则满足，不能读成已确认题材、未来结果或有效预测。部署前须完成0024迁移与备份；当前实现和验收状态见[实施记录](validation/m3-states.md)。

## 创建与执行

请求只接受来源ID、时点、规则和任务参数，不接受客户端提供的成员、价格或状态。来源选择文件示意：

```json
{
  "intent_key": "states-example-v1",
  "episode_id": "<目标片段64位ID>",
  "sources": [
    {"episode_run_id": "<首日封存运行UUID>", "as_of": "2026-11-16T08:00:00Z", "member_run_id": null},
    {"episode_run_id": "<下一交易日运行UUID>", "as_of": "2026-11-17T08:00:00Z", "member_run_id": null}
  ],
  "prior_member_run_id": null,
  "previous": null
}
```

```bash
dx state-rules
dx state-rules --version m3-state-v2
dx state-request state-sources.json > state-request.json
dx states state-request.json --run
```

`state-request`校验封存来源并补全默认规则，尚不注册任务；正式创建任务才冻结输入。窗口为1—21个连续交易日，来源逐日连接同一片段分支。`prior_member_run_id`指定首日前已封存的独立验证成员池，不能用当日确认回填先验；未指定则冻结池为空，指标保留缺失和原因。每一天的`member_run_id`独立表示该日完整确认来源，未提供不等于新增确认为零。证券池、核心及核心失效时点冻结；新发现或新确认不会扩大旧分母。

`previous`可指定`{"run_id":"<旧状态运行UUID>","snapshot_as_of":"<旧快照时点>"}`，必须来自相同片段、政策、规则、构建和紧邻片段前驱。新窗口指标与固定份额重新冻结；前驱继承状态、状态变更时间及hash链，不把新窗口未完成的持续期当作已满足。已失活片段重新出现必须由片段追踪创建新episode。

任务kind为`theme_states`，复用现有worker、租约、取消与恢复。`--run`执行一次尝试，未成功以非零退出并保留job状态。相同intent_key只允许相同请求，重试使用已冻结输入；独立重复须更换intent_key，保持来源及构建一致后比较结果hash。计算使用本地封存派生输入，不需要源库凭证，不重拟合原M1残差。

`state-rules`默认仍输出原`m3-state-v1`，保持已封存参数/hash。区间回放使用新注册的`m3-state-v2`：仅将Inactive最小持续期由3改为4日，与片段“3日缺席可续接、4日过期”一致；v1在3日缺席后重现的组合反例会拒绝状态计算，不能用于新历史编排。选择v2时将其完整规则对象放入请求，不能只改版本字符串。v2需要0026兼容迁移；两个版本可共存并按各自hash读取，禁止跨版本前驱衔接，参数研究有效性仍未验证。

## 读取与报告

```bash
dx state-result <状态运行UUID> --as-of 2026-11-17T08:00:00Z
dx state-page state-page.json
DX_API_URL=http://127.0.0.1:18080 bash scripts/state-report.sh state-request.json output/states
```

分页请求为`{"run_id":"<状态运行UUID>","as_of":"2026-11-17T08:00:00Z","limit":20,"after":null}`。as_of必须是所选运行窗口末时点；读取更早日期须明确选择当时截止的运行，不默认读最新。下一页只替换after为next_cursor。游标绑定运行、片段、内容hash、时点和limit；limit为1—21，单页128MiB上限，超出明确报错。

| HTTP路径 | 方法与输入 |
|---|---|
| `/states/rules` | GET：规则、hash、构建；可选version=m3-state-v1或m3-state-v2，默认v1 |
| `/states/jobs` | POST：完整请求，最多64KiB |
| `/states/jobs/{id}` | GET：任务状态 |
| `/states/jobs/{id}/cancel` | POST：取消该状态任务 |
| `/states/runs/{id}` | GET：必需as_of，封存摘要 |
| `/states/runs/{id}/snapshots` | GET：as_of、limit、可选after，完整快照 |

未封存结果不可读。非法参数返回400，错时点/游标或未准备返回409，容量不足返回422；沿用error.code/retryable/field合同。服务继续是现有本地私有部署，没有新增用户权限体系。

报告目录保存固定请求、任务记录、结果、全部snapshots.jsonl及中文summary.md。摘要列出状态、证据和反证、指标状态、样本/分母、扩散、修复与限制。全部分页、内容和数量核对通过后才发布摘要；同一目录的完整结果不可覆盖，失败保留原成功报告。

## 解释边界与预算

- 广度、活跃持续、群体修复保留原验证池分母，缺失成员不能删除后冒充改善。动态发现与新增独立确认分开，新增不自证。
- 固定初始份额收盘路径使用原价乘当日正adj_factor；不修改原始OHLC，不宣称可执行总回报。修复分母非正为not_applicable，缺路径为unknown，保持期未完成为waiting_window。
- 核心反弹不能代替全体验证成员修复，核心资格独立到期。未知的高优先级条件阻止确定转换，保留前态并标insufficient_data。
- 阈值为`unvalidated_research_parameters`；状态与未来标签、预测概率、策略收益分开。来源缺少历史ST、完整公司行动、严格历史公开时刻等能力，本入口不补造。
- 冻结输入最多128MiB、21日×10000证券及210000观测，原封存来源累计读取最多2GiB、128行/8MiB分批；领域输出64MiB，SQL JSON与导出预算128MiB。超限报告capacity_exceeded，不静默截断。
