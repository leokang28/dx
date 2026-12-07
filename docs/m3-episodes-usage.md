# M3 盘后片段追踪

本入口连接封存M2关联运行的完整候选集合，输出延续、拆分、合并、重组、重启及未出现记录。它只表示候选身份的时间连续性，不确认产业题材、独立成员、市场状态或预测。当前仅支持exploratory；状态、修复、扩散和未来结果仍是后续独立变更。

## 创建与重复执行

使用包含0023迁移的同一构建连接项目数据库。读取和计算只需要本地数据库，不需要新闻或行情源库凭证。先完成部署环境的备份和迁移；不要用不同构建接续同一运行链。

```bash
dx episode-rules
dx episode-request --intent-key episodes-2026-11-13 --evidence-run-id <封存M2关联运行ID> > episode-request.json
dx episodes episode-request.json --run
```

后续日期生成请求时增加`--previous-run-id <前一交易日片段运行ID>`。不能跳过交易日；来源覆盖不完整仍需运行并记录unknown。需要重试时保留原请求和intent_key；不同上下文必须新建意图。独立重算可以换intent_key，但来源、前驱业务结果、规则和构建须一致，业务hash才可比较。

`--run`只执行一次已有任务尝试；未成功以非零退出，输出中的job状态及last_error说明原因。正常持续worker也能领取`theme_episodes`任务。队列、运行、失败、取消和成功空结果分开表示。查询旧封存来源不要求其原数值环境等于当前程序；同一片段链各日报仍要求原数值政策坐标一致。

## 查询与导出

```bash
dx episode-result <运行ID> --as-of 2026-11-13T08:00:00Z
dx episode-page page-request.json
DX_API_URL=http://127.0.0.1:18080 bash scripts/episode-report.sh episode-request.json output/episodes
```

page-request.json示意：

```json
{
  "run_id": "<运行ID>",
  "as_of": "2026-11-13T08:00:00Z",
  "collection": "snapshots",
  "limit": 20,
  "after": null
}
```

collection可选`snapshots`、`relations`、`absences`、`timeline`。普通集合as_of必须等于运行原时点；timeline可取更早时点，范围仅为该运行及其祖先，不含其他分支。下一页把next_cursor原样填入after，其余参数保持一致。limit为1..128，单页最多8MiB；超界返回capacity_exceeded，降低limit重试，不会静默裁切。

HTTP接口：

| 路径 | 方法与输入 |
|---|---|
| `/episodes/rules` | GET，无数据库规则输出 |
| `/episodes/jobs` | POST，片段请求JSON，最多32KiB |
| `/episodes/jobs/{id}` | GET，任务状态 |
| `/episodes/jobs/{id}/cancel` | POST，取消指定片段任务 |
| `/episodes/runs/{id}` | GET，必需as_of |
| `/episodes/runs/{id}/{collection}` | GET，as_of、limit、可选after；四集合取值同上 |

报告目录保存固定请求、任务记录、结果、三类完整JSONL和中文summary.md。报告会检查上下文、全部分页、唯一性、数量及父子证据；缺页或冲突不会发布新摘要。重复导出到同一目录必须内容相同，不覆盖旧成功结果。

## 覆盖与运维边界

- 无映射新闻仍有快照和来源引用。当前名称提示计入omitted_name_hints，不进入成员重叠。
- 只有来源覆盖complete的未出现交易日增加missing_sessions；partial/unavailable增加unknown_sessions。完整缺席超过3日后身份延续失效，下次匹配新建片段并记录restart。它不是inactive/declining市场状态。
- M2业务汇总即使标为Complete，只要仍有不可用依据关系，片段业务覆盖也会降为partial；正常有效期结束后的完整空日仍可累计缺席。事件关系的依据文章必须在原分析时点前已经公开，提前接收不代表提前公开。
- 日历版本可以随采集移动，但来源与重叠日期必须一致，前驱必须是当前冻结日历的前一开市日。规则、收益政策等改变须新建链。
- 观察/前驱/重启候选各21024项、成员引用100000、输入128MiB、输出64MiB、前驱祖先最多10000步（不重复计入当前运行）。超界明确失败；不按得分删候选。历史大快照先核对尺寸再拆批传输，关系证据在放大复制前检查预算。
- 任务创建冻结事件关系和所有输入；同意图重试不读取后来追加的关系。暂存每批128行，封存与检查点同事务；旧租约、取消及不完整输出不能封存。
- 0023为追加迁移。旧程序的ready要求精确schema，因此回退必须使用理解新增schema的兼容构建；不能简单用旧镜像宣称ready，更不能删除新结果或迁移记录。

具体实现、真实样本结果和部署边界见[片段验收记录](validation/m3-episodes.md)。
