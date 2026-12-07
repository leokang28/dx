# M1 当前可用入口

当前实现源库直读、不可变输入引用、新闻事件、市场异常与群体、可恢复盘后日报、CLI和本机API。实际报告可能为partial；行业/风格历史控制、严格研究资格及图容量限制分别展示。详细依据见[设计](m1-design.md)，验证见[实施记录](validation/m1-implementation.md)。

## 日常操作：一条命令评估一个交易日

在当前已部署的本机环境中运行：

```sh
cd /home/ksleo/code/dx
bash scripts/assess-day.sh 2026-11-17
```

把日期改为需要评估、且日线已完整入库的交易日。该入口固定以当日上海16:00为截止点，读取此前24小时新闻及81个价格交易日的全市场历史；会打印日期、范围和任务进度。它是本机客户端，复用已经运行的Docker应用和M1 worker，不另起调度器。首次使用需要本机Rust工具链、Docker Compose、jq和curl；源配置继续用项目`.env`，不需要复制密码或填写UUID。

结果保存在`.local/reports/日期/`：

| 文件 | 操作与用途 |
| --- | --- |
| `summary.md` | 先看涨跌分布与中位数，再看分方向异常、新闻共现限制和能力缺口；[阅读示例](m1-report-reading.md) |
| `anomalies.csv` | 用表格软件打开异常股票清单；按代码排序，不是推荐排名 |
| `stocks.csv` | 全体股票及不可用原因，包含没有异常的股票 |
| `news.jsonl` | 每行一个新闻候选，含原文证据、公司映射及行情响应 |
| `groups.jsonl` | 每行一个群体；空文件须结合summary中的graph_status判断原因 |
| `report.json` | 完整报告摘要、时点、输入和子运行身份 |
| `capture-status.json` / `report-status.json` | 采集/分析进度与错误码 |

`amount_cny`为元，`amount_ratio`为当日成交额相对历史中位数的倍数；`adjusted_change`是小数，0.05表示5%；`z`为价格残差异常分数。异常清单包含放量、异常上涨及异常下跌。空值表示缺失/不可算，不是0；具体原因看对应status。`partial`表示存在已列明的能力或数据缺口，仍可查看已完成的个股和新闻结果。

摘要中的“相对偏强/偏弱”按残差z正负分组，实际涨跌另列；成交额倍数不是看多程度，新闻`anomaly_observed`只表示同日报告异常共现，群体因容量超限为0不表示没有题材。当前入口产出盘后观察和复核线索，主线、核心角色及持续性判断仍待后续阶段。详细阅读方法见[报告解读](m1-report-reading.md)。

首次完整读取及计算通常需要数分钟，以终端进度为准。再次执行同一命令会沿用该目录已冻结请求，等待原任务或重新导出原报告；中断客户端不会取消后台任务。实际要重新采集、使用新规则或修复失败后新跑时，显式指定新目录：

```sh
bash scripts/assess-day.sh 2026-11-17 .local/reports/2026-11-17-rerun
```

默认本地导出每个集合最多10000项，超过时明确报错，报告仍留在数据库，可使用分页API继续读取；不把未导完的文件发布为完整结果。

取消尚未完成的评估：先按Ctrl+C退出本机客户端，再取消两个已创建的任务；成功的采集不会被删除。

```sh
for file in .local/reports/2026-11-17/capture-created.json .local/reports/2026-11-17/report-created.json; do
  if [ -f "$file" ]; then
    task_id=$(jq -r '.id // .job.id' "$file")
    docker compose --env-file .local/compose.env --profile m1 exec -T m1-worker dx m1-cancel "$task_id"
  fi
done
```

以下章节保留单独诊断、手动配置及接口操作方式。

## 读取已结束日线

```sh
cargo build --locked --bin dx
target/debug/dx read-market \
  --env-file .env \
  --from 2026-11-16 --to 2026-11-18 \
  --as-of 2026-11-18T08:00:00Z
```

日期为 Asia/Shanghai，左闭右开，单次至多 7 个自然日；当前会话规则已验证范围为 2026-07-06 至 2026-12-31。as-of 必须覆盖窗口最后一日收盘，实际读取时也须已收盘。参数校验通过后才读取配置/连接来源。这里的 as-of 仅约束诊断日期范围，不授予严格历史研究资格；真实接收时间另行返回。

不传 `--securities` 表示来源该窗口全证券；可添加 `--securities 000001.SZ,600000.SH` 限定范围。证券范围不依赖今天的证券状态或名单。空集合、非法代码和超过 10000 个代码的显式范围被拒绝。

来源配置继续读取 `.env` 的 `EXTERNAL_DB_*`，复用原密码注释约定和只读连接器；不使用 shell 加载配置。此命令无需 `DATABASE_URL`；原有 migrate/import/seal/worker/serve 等命令仍要求本项目数据库配置。

## 输出及限制

输出 JSON 的 `summary` 包含范围、扫描/合格/拒绝数量、页数、原始字节数、实际开始/首读时间、耗时、投影/解析版本和内容指纹；最多附 8 个拒绝原因。页数包括实际执行的分页查询，因此正好整页结束时还包含最后的空页查询。CLI 不输出原始载荷；Rust 读取结果同时保留合格记录和全部拒绝引用，供后续业务使用。

`scan_complete=true` 仅表示当前源快照在请求范围内遍历完成；`data_quality=has_rejections` 表示存在字段错误，不能把这些行算作合格行情。`research_eligible` 当前始终为 false，不能把读取成功当作候选发现或研究验收。缺值不填零；原价不乘除 adj_factor。

单元上限为 70000 行、128 MiB 原始投影，每页 1024 行，单行 1 MiB，单查询 5 秒，扫描及转换共 30 秒；连接建立另受连接器的 8 秒获取超时约束。超限或来源失败返回非零退出状态，不返回截断成功结果。128 MiB 为累计原始字节预算，非进程 RSS 承诺。

同一单元所有页在一个只读 REPEATABLE READ 事务内读取，业务标准化在源事务提交后执行。内容摘要不含读取时点/分页大小；摘要相同不证明数据过去已经被读取，需要重放时使用下面的封存输入清单；新扫描不会自动获得旧清单身份。

## 查询计划诊断

```sh
cargo run --locked --example direct_market_plan -- .env 2026-11-16 2026-11-18
```

只读输出生产查询的 EXPLAIN（不使用 ANALYZE）及有界行数核对，不修改源库索引。统一工程检查仍为 `bash scripts/check.sh`；OpenSpec 四个变更分别执行严格验证。


## 新闻直读与来源提示字典

以下命令只连接来源，无需本项目 DATABASE_URL：

```sh
target/debug/dx read-news --from 2026-11-15T16:00:00Z --to 2026-11-16T16:00:00Z --as-of 2026-11-17T08:00:00Z
target/debug/dx news-rules > news-rules.json
target/debug/dx news-dictionary > current-dictionary.json
```

新闻窗口为左闭右开、至多24小时；每页32篇、每单元100000篇/128 MiB/30秒。字典由当前 stock_info 的 code/name 构成，只产生 current_dictionary_hint，不能授予历史名称资格。字典和规则文件必须显式传入后续请求；同版本不同内容会报冲突。

## 封存输入与可恢复读取

持久化命令需要本项目数据库 DATABASE_URL，先由迁移账户执行 `dx migrate`，随后使用项目业务账户运行。当前新增迁移仍与应用一起交付，不应让旧应用连接未经配套升级的数据库。来源 `.env` 的高权限账号只用于只读连接。

采集请求文件结构（可混合行情、新闻单元；不能重叠）：

```json
{
  "intent_key": "news-20261116-exploratory-v1",
  "plan": {
    "version": "direct-plan-v1",
    "as_of": "2026-11-17T08:00:00Z",
    "mode": "exploratory",
    "units": [{"kind":"news","window":{
      "from":"2026-11-15T16:00:00Z",
      "to":"2026-11-16T16:00:00Z",
      "as_of":"2026-11-17T08:00:00Z"
    }}]
  }
}
```

行情单元为 `{"kind":"market","window":{"from":"2026-11-16","to":"2026-11-18","as_of":"2026-11-17T08:00:00Z","securities":null}}`。单元最多256个；`securities:null` 读取当日来源完整范围。长窗按至多7自然日拆分。`cargo run --locked --example m1_market_plan -- 2026-11-17 2026-11-17T08:00:00Z` 可生成81价格交易日的完整日历、注册规则和读取计划。

```sh
target/debug/dx capture-inputs capture-request.json --run
target/debug/dx m1-status JOB_UUID
target/debug/dx m1-worker --once --job JOB_UUID
target/debug/dx m1-cancel JOB_UUID
```

不传 `--run` 只入队；持续工作进程为 `m1-worker`。任务显式创建，不自动执行定时扫描。返回的 manifest_id 在任务成功后可用。页和清单封存保存主键/指纹/拒绝原因，不复制整份行情或新闻正文。取消和旧代次不能提交；进程崩溃后等待租约到期重新领取，已封存单元保留。重试未完成单元重新读取，不将两个源快照拼接。已封存来源改变/消失会报错。

## 发现新闻事件

创建 `NewsRunRequest` JSON：intent_key、input_manifest_id、as_of、mode，以及上面导出的完整 rules 和 dictionary 对象；as_of/mode 必须与封存输入匹配。输入须含新闻单元，整体跨度不超过7日。

```sh
target/debug/dx news-discover news-request.json > news-result.json
target/debug/dx news-result RUN_UUID
```

结果保留 unclassified_article、title_only、无公司映射和全部转载引用；每个候选含原文偏移、有限片段及锚点来源身份/指纹。market_response_status=not_evaluated 表示尚未分析行情响应；新闻抽取不以涨跌过滤。再次执行相同意图返回旧结果，新意图读取同一清单仍核验旧源键，不吸入后补文章。

`event-relation FILE` 追加 from_event/to_event/kind/evidence_id/effective_at/known_at/reason；kind 为 merge、split、updates、refutes。`event-relations EVENT_ID --as-of TIMESTAMP` 同时过滤生效与获知时间。关系不改写旧事件 ID 或已封存候选成员。

真实验收证据与当前限制见 [持续实施记录](validation/m1-implementation.md)。

## 市场分析与完整日报

正式全市场使用 release 构建，保证规则文件与 worker 来自同一构建/数值环境。debug和release的数字环境指纹不同，不能混用。调用示例中的JSON由命令生成；`jq`仅用于本机组装请求，不是服务运行依赖。

```sh
cargo build --release --locked
cargo run --release --locked --example m1_market_plan -- 2026-11-17 2026-11-17T08:00:00Z > market-plan.json
target/release/dx market-rules > market-rules.json
target/release/dx news-rules > news-rules.json
target/release/dx news-dictionary > dictionary.json
jq '{intent_key:"daily-input-20261117-v1",plan:(.plan | .units += [{kind:"news",window:{from:"2026-11-16T08:00:00Z",to:"2026-11-17T08:00:00Z",as_of:"2026-11-17T08:00:00Z"}}])}' market-plan.json > capture-request.json
target/release/dx capture-inputs capture-request.json --run > capture-result.json
jq -n --slurpfile input capture-result.json --slurpfile plan market-plan.json --slurpfile market market-rules.json --slurpfile news news-rules.json --slurpfile dictionary dictionary.json '{intent_key:"daily-report-20261117-v1",input_manifest_id:$input[0].manifest_id,session_date:"2026-11-17",as_of:"2026-11-17T08:00:00Z",mode:"exploratory",news_rules:$news[0],dictionary:$dictionary[0],market_rules:$market[0].rules,return_policy:$market[0].return_policy,calendar:$plan[0].calendar,numeric_environment:$market[0].numeric_environment,retry:{lease_seconds:30,heartbeat_seconds:5,unit_timeout_seconds:300,progress_timeout_seconds:360,max_attempts:3,total_timeout_seconds:1800,backoff_seconds:1,max_backoff_seconds:30}}' > report-request.json
target/release/dx discover report-request.json --run > daily-report.json
```

上述新闻窗口为明确的24小时，不是隐含自然日；需要自然日时显式改为上海00:00到次日00:00。请求指定日期和时点必须匹配输入及日历。只计算市场可用 `market-discover market-request.json`：字段与report-request的市场部分相同，但 `market_rules` 改名 `rules`、无新闻/重试字段，增加intent_key；结果查看 `market-result RUN_UUID`。

日报任务有3个原子单元：新闻、市场、汇总。单元计算和来源读取在事务外，最终封存与检查点同事务；市场单元最多300秒，单源窗口仍30秒。每5秒心跳、30秒租约，阶段间支持优雅停机；进程中断重做未封存单元、复用已经提交单元。报告成功后仍可能overall_status=partial，例如历史不足、非法因子、图候选超过登记容量或零假设预算不足。当前capacity-v2上限为1024，旧baseline-v1报告仍为256。CLI `--run`执行一次尝试，未成功返回非零；retry_wait由持续worker继续。

扩容后示例：`bash scripts/assess-day.sh 2026-11-17 .local/reports/2026-11-17-capacity-v2`。独立目录冻结新规则，原目录保持旧报告身份；重复同一目录复用原任务。新报告得到1个453成员候选群体，尚未通过注册统计对照。中文摘要分别显示候选数量、统计通过数量和最大群体大小，不能将其视为一个已确认产业题材。见[扩容验收](validation/m1-capacity.md)。

```sh
target/release/dx m1-status JOB_UUID
target/release/dx m1-cancel JOB_UUID
target/release/dx report REPORT_UUID --as-of 2026-11-17T08:00:00Z --mode exploratory --input-manifest-id MANIFEST_UUID
```

日期内全部证券状态保留；来源稳定原价不改。收益为相邻交易日 `(close[t] * adj_factor[t]) / (close[t-1] * adj_factor[t-1]) - 1`，含精确值/证据引用及不可用原因。新闻未分类、无映射和无行情响应均保留。接口与分页见 [M1 API契约](m1-api.md)。

## Docker运行

沿用既有compose项目和 `dx-m0:local` 镜像标签以保持本地操作兼容，内容已包含M1；不新增Redis。源库配置文件只读挂载到独立M1 worker，不写入镜像或HTTP请求。迁移前保留本库备份，迁移后再启动配套应用；M0快照和作业保留。

```sh
docker compose --env-file .local/compose.env build app
docker compose --env-file .local/compose.env run --rm migrate
docker compose --env-file .local/compose.env --profile m1 up -d app m1-worker
```

可通过 `DX_SOURCE_ENV_FILE` 指定来源文件路径，默认项目`.env`；文件须可由容器UID65532读取。M1 worker只处理显式排队的输入/日报任务，服务端没有自动定时创建日报。API创建时使用部署镜像导出的规则和numeric_environment；历史报告查询不要求当前构建与旧报告一致。

Docker worker设置`DX_SOURCE_LOOPBACK_HOST=host.docker.internal`并通过host-gateway解析；只把源配置中的localhost/127.0.0.1/::1映射到宿主机，外部RDS地址不变。主机CLI未设置该变量时继续使用原配置。服务保持只读连接，凭证仍从原文件读取。

Docker CLI操作请求文件可使用一次性容器（挂载只读输入目录）：

```sh
docker compose --env-file .local/compose.env run --rm -T app market-rules > market-rules.json
docker compose --env-file .local/compose.env --profile m1 run --rm -T -v "$PWD:/input:ro" m1-worker capture-inputs /input/capture-request.json --env-file /run/dx/source.env
curl -fsS -H 'content-type: application/json' --data-binary @report-request.json http://127.0.0.1:18080/candidate/jobs
```

采集命令只入队，由持续worker处理；读取m1-status显示succeeded后，将manifest_id填写到report-request.json再创建日报。报告请求numeric_environment使用上面部署镜像导出的值。
