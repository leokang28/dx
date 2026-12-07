# 实验准备与固定读取

实验准备使用已封存的 M3 历史区间、候选、标签和证据。当前变更交付登记、样本/排除账本与能力限制；B0—B6拟合、样本外校准和成交模拟按M4后续变更实施。`job.state=succeeded`表示准备完整封存，`result.status=insufficient_data`表示四段中存在零合格样本；`prepared`也不授予研究有效性。判断样本口径时同时查看四段数量、未知标签、完整能力矩阵和排除原因。

命令使用匹配当前代码迁移版本的应用数据库，通过环境变量`DATABASE_URL`连接。源数据已经由M1—M3封存，实验命令通过应用库读取这些记录。实验请求及普通CLI读取参数文件最多8MiB，字段名和枚举按Rust契约校验；离线报告账本的较大容量另见第5节。

## 1. 配置和登记

先取得已封存历史区间的固定读取上下文，填入`ResearchRunRequest.histories`；每项包含`parent_id`、`through_day`、`as_of`及`prefix_hash`。显式选择目标窗口/指标、四段左闭右开时间区间及各段`label_read_as_of`，并提供隔离日历参数、16位十六进制随机种子和唯一`intent_key`。不能以后来成熟标签反选候选；参数合同见[实验设计](m4-design.md)和[实验规格](../openspec/changes/register-research-experiments/specs/research-experiment-registry/spec.md)。

```bash
dx research-rules > research-rules.json
dx research-request --file experiment.json > checked-experiment.json
dx research --file checked-experiment.json
```

前两条无需数据库，输出规则及经参数校验的完整请求；来源完整性在登记时核验。登记返回`job`、可空的`result`和执行错误`error`。登记会冻结完整输入和真实登记时间；相同意图重试返回原任务和原输入，配置或构建身份冲突明确拒绝。`queued`表示仍待执行。

```bash
dx research --file checked-experiment.json --run
dx research-status --id JOB_UUID
dx research-cancel --id JOB_UUID
```

`--run`沿用现有worker执行一次领取；成功封存返回0，未完成、失败、取消或重试等待返回非零，同时在可读取时输出持久任务状态。`retry_wait`遵循原退避时间，重新执行同一请求可接续；也可交给现有M1 worker处理。取消保留冻结输入和已提交批次。状态/取消命令只接受实验任务ID。

## 2. 固定视图和结果

`view-request.json`示例（把ID和真实读取时点替换为实际值）：

```json
{
  "job_id": "00000000-0000-4000-8000-000000000001",
  "read_as_of": "2026-11-26T06:00:00.000000Z",
  "through_batches": null,
  "include_result": true
}
```

`read_as_of`必须使用不超过微秒精度的显式时点，并且不能早于真实登记时间。它控制实验发布记录可见性；四段训练标签截止始终来自原配置。`through_batches`是固定批数，0表示空前缀，null表示本次选择全部可见已提交批。保留返回的完整`context`，以后按该上下文继续读取。

```bash
dx research-view --file view-request.json > view.json
jq '.context' view.json > context.json
dx research-result --file context.json
```

固定视图包含原构建、配置、预期数量、已提交数量、能力限制、批清单及可见结果。`partial=true`表示该视图没有完整可见汇总；已封存的零样本结果则为零批、零样本且`partial=false`。结果尚不可见时`research-result`失败，不能把空值当作已完成结果。

## 3. 样本和排除

分页请求采用视图返回的完整上下文和从0开始的批序：

```bash
jq '{context: .context, batch: 0}' view.json > page-request.json
dx research-page --file page-request.json > sample-page.json
dx research-exclusions --file page-request.json > exclusions-page.json
```

每批最多128个原始入册样本，包含原候选、标签、时间拆分、隔离和依赖。排除页是`partition_eligible=false`的投影，保留原原因及其来源样本hash；研究有效性字段单独解释。沿`next_batch`遍历，不能因为某页排除列表为空而停止。零批视图没有第0页。

完整导出需要核对每个固定批、全局样本顺序与完整数量，并把排除投影和实际样本页对应起来。不能只保存合格行、只数排除条数或把不同上下文的页面拼在一起。CLI提供底层读取，中文报告和自动完整导出见第5、6节。

## 4. HTTP入口

服务地址通过`DX_API_URL`指定。接口继续采用本机服务模型，无独立用户账号；部署绑定按已有部署说明配置。

| 操作 | 方法与路径 | 输入 |
| --- | --- | --- |
| 规则 | `GET /research/rules` | 无 |
| 登记 | `POST /research/jobs` | 完整实验请求，最多8MiB |
| 任务状态 | `GET /research/jobs/{id}` | 实验任务ID |
| 取消 | `POST /research/jobs/{id}/cancel` | 实验任务ID |
| 固定视图 | `GET /research/runs/{id}` | 必填`read_as_of`，可选`through_batches`、`include_result` |
| 可见汇总 | `POST /research/runs/{id}/result` | 完整固定上下文 |
| 样本批 | `POST /research/runs/{id}/pages` | 固定上下文和`batch` |
| 排除批 | `POST /research/runs/{id}/exclusions` | 同一样本批请求 |

后三类POST正文最多8192字节。ID须与正文上下文一致。示例沿用前述文件：

```bash
curl --fail --silent --show-error --max-time 340 \
  -H 'Content-Type: application/json' --data-binary @checked-experiment.json \
  "$DX_API_URL/research/jobs" > job.json

# 用实际返回的实验ID；读取时点采用UTC、最多微秒精度。
curl --fail --silent --show-error --max-time 140 --get \
  --data-urlencode 'read_as_of=2026-11-26T06:00:00.000000Z' \
  "$DX_API_URL/research/runs/$JOB_ID" > view.json
jq '.context' view.json > context.json
curl --fail --silent --show-error --max-time 140 \
  -H 'Content-Type: application/json' --data-binary @context.json \
  "$DX_API_URL/research/runs/$JOB_ID/result"
```

登记返回202和任务状态；`run_id`只在准备成功后返回。HTTP登记不执行worker，使用已有M1 worker或CLI的`research --run`。同一意图重复登记返回原任务；客户端超时后仍须用同一意图确认，不能假定没有登记。研究登记HTTP期限330秒、固定读取130秒，底层来源读取仍120秒、准备仍300秒。

错误为`{ "error": { "code": "...", "retryable": false, "field": "..." } }`，响应头含`x-request-id`。无可见结果/无任务为404，上下文冲突409，请求超大413，字段错误400，容量/能力限制422，可恢复存储错误或超时503。未知、零样本、部分前缀和最终不足状态按前述合同解释。

## 5. 离线核验与中文报告

下载后的固定账本目录包含`view.json`，以及按批号排列的`pages/000/samples.json`和`pages/000/exclusions.json`（从000开始，直至固定视图最后一批）。使用当前二进制核验这些原构建账本，无需数据库：

```bash
dx research-check-view --file ledger/view.json > checked-view.json
dx research-render --directory ledger > summary.pending.md
# 仅在退出码为0后，才把暂存文本视为完整报告。
```

视图上限128MiB、每页160MiB、累计输入2GiB、报告输出1GiB。渲染逐页重算正文并验证完整排除投影和四段数量；缺页、混上下文、正文变化或超量均返回非零。stdout在退出前只是暂存，直接重定向到已有报告会由shell提前截断旧文件；需要自动下载和保留旧报告时使用第6节脚本。

中文报告包含全部已提交样本、四段完整登记分母和当前导出数量、原训练截止、七个基准能力、十一类逐日证据及排除原因。精确数值沿用原字符串，完整原始字段保存在JSON页。`partial`只表示固定视图未包含完整可见汇总，不推断任务当前在运行；零样本完整结果与零批部分视图分别显示。

## 6. 自动完整导出

```bash
# 使用当前构建，以及运行同版本接口的服务地址。
export DX_BIN="$PWD/target/release/dx"
export DX_API_URL='http://127.0.0.1:8080'
bash scripts/research-report.sh view-request.json .local/research-report
```

成功后阅读输出目录的`summary.md`，完整配置/能力在`view.json`，逐批原始样本与排除账本在`pages/`。默认二进制为`target/release/dx`；未设置服务地址时沿用本项目Docker Compose端口发现方式。脚本不会迁移数据库或启动实验。

目录首次绑定原读取请求，并在取得有效视图后保存固定上下文。即使请求的`through_batches`为空，重复导出也只使用首次冻结的批数和汇总可见性；任务后来完成不会改变旧部分报告。查看更多批次或更晚的结果请使用新目录和新请求。

脚本沿用`curl`、`jq`、`flock`，下载全部固定样本/排除页后调用Rust完整核验，成功才发布`summary.md`。已有完整报告只进行一致性比较；缺页、混页、正文变化、网络失败或不同请求均不覆盖旧报告。每页排除为空仍继续下一固定批；零样本结果没有样本页。

输入请求8192字节，单次读取最多140秒，累计最多1026次响应/2GiB下载，所有发布产物合计1GiB，总时限3600秒。同一目录只允许一个导出进程；失败可以按同一请求重试，实际公开截止及训练截止都保持原值。
