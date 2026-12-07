# 基准比较任务与固定结果读取

比较基于已完整封存的 M4 实验，复用原候选、目标、四段划分和来源能力。当前提供规则、请求校验、任务登记、执行、状态、取消及CLI/HTTP固定结果读取、离线中文报告及固定TCP原子导出；阶段整体集成、备份恢复和统一检查已验收，[比较任务](../openspec/changes/compare-research-baselines/tasks.md)85/85；统计验证与成交模拟继续独立实施。生产尚未部署本功能，运行时须使用当前构建及匹配迁移版本的应用库。

固定结果读取4.3b2/4.4b已通过专用库、实际CLI/TCP与真实全13页验收；保持样本不足、未选择和研究资格限制。

## 准备请求

按[实验操作](m4-research-usage.md)取得包含完整可见结果的实验视图，把返回的完整 `context` 原样放入比较请求的 `original`。部分实验、缺少原汇总或自行拼接的上下文不能登记。使用唯一 `intent_key`，事先指定原始分数阈值 `score_threshold`（`comparison` 为 `gt/ge/lt/le`，`threshold` 为精确十进制字符串）；连续目标需要的 `outcome_event` 按原目标合同指定，二元目标沿用原事件定义。阈值不是校准概率。

```bash
dx comparison-rules > comparison-rules.json
dx comparison-request --file comparison.json > checked-comparison.json
```

两条命令不连接数据库。第一条输出固定规则、规则 hash 与当前构建指纹；第二条校验完整请求，并规范化精确阈值和默认规则/重试配置。请求必须是最多 8MiB 的普通 JSON 文件，未知字段明确拒绝。离线校验不证明原实验实际存在或具备拟合资格；完整来源核验发生在登记时。

## 登记、执行与接续

通过环境变量 `DATABASE_URL` 连接应用库；凭证不放进请求文件或命令行。命令读取已封存证据，无需行情、新闻源库连接。

```bash
dx comparison --file checked-comparison.json
dx comparison --file checked-comparison.json --run
dx comparison-status --id JOB_UUID
dx comparison-cancel --id JOB_UUID
```

不带 `--run` 只登记并返回持久任务；带 `--run` 使用原 worker 执行一次领取，按原提交点恢复。相同意图、请求和构建重复返回原任务，不重新冻结输入；不兼容的重复请求明确拒绝。`--run` 不循环领取、不重置重试次数或截止时间。`retry_wait` 须等待原退避时间；到期后用同一请求接续，或交给现有 worker。

登记/执行输出 `{ "job": {...}, "error": null }`。`job` 包含状态、已提交进度、总单位数、尝试次数、截止时间和 `last_error`。`error` 仅表示本次调用直接返回的执行错误；worker 已记录的失败也可能是 `error=null`，必须同时检查任务状态和退出码。

| 命令结果 | 退出码与含义 |
| --- | --- |
| 不带 `--run` 的登记成功 | 0；只确认任务已登记，可能仍排队或已处于终态 |
| 带 `--run` 且任务 `succeeded` | 0；工程计算和封存完整完成 |
| 带 `--run` 仍排队、被其他 worker 持有、等待重试、失败或取消 | 非零；可读取时先输出持久状态，保留已提交进度 |
| 状态/取消 | 成功返回原比较任务；其他类型任务 ID 拒绝，终态取消保持原记录 |

`succeeded` 不代表模型已经拟合、获得预测增益或具备研究资格。真实训练/调参为空时，原不足、未选择及失败原因仍保留在结果中。CLI 任务状态不能替代后续模型和完整汇总读取。

输出失败也不撤销已提交的登记或计算。遇到断开管道、进程中断或未知响应，使用同一请求/任务 ID 查询及接续；不要换新意图假定之前未执行。将 stdout 重定向到已有文件会由 shell 先截断文件，需要保存旧状态时先写临时文件，并仅在确认退出码后发布。


## 固定结果读取

先用comparison-view选择一次读取时点，保存返回的完整`payload.view.context`。之后各命令携带该context，后续发布不会改变本次固定前缀；`read_as_of`是本次读取截止时间，不改变原训练、调参或标签的时间边界。

```json
{"job_id":"JOB_UUID","read_as_of":"2026-12-01T16:00:00+08:00","through_units":null}
```

上例替换实际任务ID及读取时刻后保存为view-request.json。命令及输入文件结构如下；摘要和固定目录直接使用完整context对象，不在外面再包context字段。

| 命令 | --file文件内容 |
| --- | --- |
| comparison-view | job_id、read_as_of及可选through_units |
| comparison-fixed-view | 返回的完整context对象 |
| comparison-model | `{"context":完整context,"baseline":"B0"}`；模型为B0—B6 |
| comparison-summary | 返回的完整context对象 |
| comparison-prediction | `{"context":完整context,"input_page":0}` |
| comparison-exclusions | `{"context":完整context,"input_page":0,"filter":{"baseline":"B0","axis":"prediction_input"}}` |

```bash
dx comparison-view --file view-request.json > view.json
dx comparison-fixed-view --file context.json > fixed-view.json
dx comparison-model --file model-request.json > model.json
dx comparison-summary --file context.json > summary.json
dx comparison-prediction --file page-request.json > prediction-page.json
dx comparison-exclusions --file exclusions-request.json > exclusions-page.json
```

所有读取请求在连接数据库前校验，仍限8MiB普通JSON文件。`filter`省略时为全部排除；其baseline为null表示全部模型，axis为null表示全部排除轴。四轴为prediction_input（预测输入资格）、label_use（标签使用资格）、prediction_output（输出失败/未选择）及outcome_evaluation（结果评估资格）。显式`filter:null`和未知字段/模型/轴拒绝。

响应为version、kind、payload、response_hash。模型、汇总和页面保留完整context及实际目录index；原数值、分母、失败、未选择和未知状态不会被简化成单个评分。公开发布引用使用publication_id，原source_content_hash与公开response_hash含义不同：后者校验版本、类型和完整公开payload，不能用公开正文重算前者。原始响应分数仍不是校准概率。

input_page从0开始，沿返回的next_input_page读取到null。筛选后空排除页仍可能有下一页；scanned_samples是原输入页扫描数，不是筛选结果数量。固定前缀可以尚未完成整个比较；必须结合目录partial、完整原页数及完整原母集判断，不能把最后一张当前可见页当作全部任务完成。

读取只访问已封存应用库，不需要行情或新闻来源凭证，不领取任务、不推进进度。旧构建和已取消任务的已发布结果仍可读取；未发布或损坏明确失败。完整零样本可返回七模型及零汇总，但不存在第0张预测页。整次读取按原300秒预算执行，SIGINT/SIGTERM中断读取会返回非零且不取消原比较任务。stdout写入/flush失败也返回非零；完整JSON与成功退出码须同时确认，本节重定向不代替后续原子导出。

## HTTP 比较任务操作

现有本机HTTP服务增加以下入口；请求中的原实验context仍需从完整研究结果获取，不能省略或用当前日期补齐。与CLI使用同一ComparisonRequest和持久任务。

| 方法与路径 | 请求 | 成功响应 |
|---|---|---|
| GET /comparison/rules | 无 | 200，rules、rule_hash、build_fingerprint |
| POST /comparison/jobs | comparison请求JSON | 202，登记或返回同意图原任务 |
| GET /comparison/jobs/{id} | 无 | 200，当前工程状态 |
| POST /comparison/jobs/{id}/cancel | 无 | 200，取消或保持已有终态 |

任务响应固定包含job_id、state、completed_units、total_units、last_error、run_id；last_error和run_id始终存在，空值为null，只有工程succeeded时run_id才为任务ID。不返回owner_token或领取代次；工程成功不代表模型拟合、校准或研究有效。

登记只冻结输入并创建持久任务，已有M1 worker按原计划执行；不接受run附加字段。同意图和等价精确阈值重试返回原任务，不重复登记、不重置失败/取消/期限；同意图不同业务内容返回409。HTTP响应丢失时先查询或用同一原请求重试，不能通过新intent_key推断前次未执行。状态/取消只接受比较任务；其他类型和不存在ID均404。

登记请求上限8MiB，HTTP总预算330秒；内部准备继续使用原请求unit_timeout_seconds（上限300秒）。其他任务操作保持15秒HTTP预算。请求未知/缺失/错误类型或非JSON返回400，超限body返回413，原上下文/意图冲突409，单位或HTTP超时503且retryable=true。错误沿统一error.code/retryable/field结构，每个响应带x-request-id；不输出SQL、连接配置或来源正文。固定目录/模型/汇总及分页HTTP读取继续4.4b。

HTTP任务操作4.4a已通过专用PG及真实隔离数据TCP验收，尚未部署生产；固定HTTP读取4.4b也已验收。

## HTTP 固定结果读取

4.4b已通过专用PG及真实全13页TCP验收，尚未部署生产。全部读取都绑定原比较时点和可见发布前缀；先获取目录中的`payload.view.context`，后续原样携带。

| 方法与路径 | 请求 |
|---|---|
| GET /comparison/runs/{id}?read_as_of=...&through_units=... | read_as_of必需；through_units可省略，首次选定当时可见前缀 |
| POST /comparison/runs/{id}/view | 完整ComparisonReadContext对象 |
| POST /comparison/runs/{id}/model | `{"context":{...},"baseline":"B0"}`，B0—B6 |
| POST /comparison/runs/{id}/summary | 完整ComparisonReadContext对象 |
| POST /comparison/runs/{id}/pages | `{"context":{...},"input_page":0}` |
| POST /comparison/runs/{id}/exclusions | `{"context":{...},"input_page":0,"filter":{"baseline":"B0","axis":"prediction_input"}}` |

表内`{...}`仅表示原完整context，不能作为实际请求省略字段。POST body上限8KiB；路径id必须与context.job_id相同。filter可省略为全部模型/排除轴，显式null拒绝；四类axis及原页序与CLI一致。未知字段、缺失/错误类型、非JSON为400；超限413；上下文或数据冲突409；不存在或不在原前缀的正文/页面404；内部存储或超时错误503。每个响应带x-request-id和统一错误结构。

成功响应为application/json，与同一固定请求的CLI公开响应逐字节一致（HTTP不附加CLI末尾换行）。保留version/kind/payload/response_hash及原source_content_hash，精确计算值保留原字符串表示，计数仍为整数；不输出所有权凭据，不把模型原始分数当作概率。单次读取/编码共享300秒及原128MiB预算，HTTP包含请求提取的总预算330秒；读取不会取消任务或推进进度。

预测和排除均按原input_page/next_input_page顺序遍历；排除筛选后空页不等于扫描结束，scanned_samples保留原页分母。完整零输入有七模型与零汇总，但没有预测页；部分前缀或未发布汇总返回明确限制。传输中断不能把收到的部分正文当完整结果；完整导出与原子发布继续4.6。

## 离线中文报告

4.5a完整输入核验和4.5b中文渲染/离线命令均已验收。输入目录包含同一固定上下文的完整公开响应：`view.json`、所有可见的`models/B0.json`至`B6.json`、可见时的`summary.json`，以及全部`pages/000/{prediction,exclusions}.json`等原序页。排除文件必须使用未筛选投影；不能用筛选结果代替原完整排除账本。未发布的模型、汇总和预测页不添加占位文件。

```bash
DX_COMPARISON_EXPORT=/path/to/exported-comparison
./target/release/dx comparison-check-view --file "$DX_COMPARISON_EXPORT/view.json"
./target/release/dx comparison-render --directory "$DX_COMPARISON_EXPORT" > "$DX_COMPARISON_EXPORT/report.staging.md"
```

`comparison-check-view`核对公开目录响应及原视图，输出完整View对象；后续请求使用其中的`context`。`comparison-render`逐项核验并生成Markdown，无需数据库连接。报告中的JSON链接相对于输入目录，发布报告时保留这些文件的目录结构。只有命令成功退出且输出完整后才能发布暂存文件；缺页、混页、损坏、超限、写入或flush失败均返回非零，已经写出的前半部分不能当作完整报告。完整TCP导出与目录发布见下节。

报告依次解释固定工程前缀、四段样本和实际模型能力，再保留B0两种控制、B1—B6全部候选及原Tune选择、逐日/四段/片段的完整分母和逐样本原始分数。Common与Detector分别说明样本口径；数值失败、样本不足、未知和不适用保持各自含义。来源限制使用中文解释并保留原代码；无独立事件起点时，仅展示同片段登记参照下的相对时间。研究资格未通过时，报告不授予有效预测或校准概率。

完整零样本、部分前缀及取消后仍可见的结果均可核验展示，报告会标明其范围。读取累计上限2GiB、共享工作预算128MiB，输出上限1GiB；超过限制明确失败，不截断尾页或删除未知样本来获得成功状态。

## TCP完整导出与原子发布

4.6已通过实际路由专用PG和真实全量公开响应的TCP回放验收；4.7已完成当前构建的整阶段真实集成及备份恢复，证据见[比较记录](validation/m4-baselines.md)。使用上文的view-request.json，显式指定读取时刻；through_units可省略以选择首次读取时可见的前缀。脚本需要bash、curl、jq及GNU coreutils/diffutils/util-linux，使用当前dx构建；不需要数据库或来源凭证。

```bash
DX_BIN=./target/release/dx DX_API_URL=http://127.0.0.1:8080 \
  bash scripts/comparison-report.sh view-request.json .local/my-comparison
```

不设置DX_API_URL时，沿项目已有`.local/compose.env`查询Docker Compose的app端口。成功后打开`.local/my-comparison/report/report.md`；全部目录、模型、汇总、预测与未筛选排除JSON位于同一report目录，报告中的链接可直接访问。已有生产M2尚不支持这些入口，须使用匹配版本的隔离服务或后续正式部署。

输出根中的request.json绑定规范化读取请求，context.json保存首次通过核验的完整上下文。下载中断后重跑原命令，继续使用该上下文；源任务后来新增的发布不会进入旧报告。要读更新前缀，明确选择读取时刻并使用新目录。只有request/context而没有report/表示尚未成功交付，不能作为完整报告使用。

每次先下载到本次临时目录，全部输入核验与报告输出成功后才一次重命名发布report/。已有完整report/不覆盖；重复下载须与它的文件集合及字节一致，否则失败。并发导出同一目录会拒绝。网络故障、损坏、INT/TERM或容量耗尽均返回非零并保留旧报告；SIGKILL可能留下`.comparison-export.*`临时目录，未成为report/的目录不算发布。本机制保证进程中断下的完整目录可见性，不提供断电fsync保证。若发布后的终端输出失败，可以按report/及原固定请求复核，不能据非零退出推断目录一定未发布。

预算固定为单响应128MiB、累计响应2GiB、最多1033次请求、连接10秒、单请求340秒、整次3600秒；报告输出另限1GiB。请求及固定上下文限8KiB。不自动重试、不跳过失败页、不筛除未知样本；手动重跑遵循原固定范围。
