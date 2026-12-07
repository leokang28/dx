# M0 使用与接口契约

当前提供输入版本、封存、质量与日线时点回放。题材、预测、定时采集和分钟分析尚未实现。回放执行器由同一 Rust 程序和 PostgreSQL 组成：`serve` 同时运行 HTTP 和单个 worker；也可用 `worker` 单独消费任务，无需 Redis。任务领取轮询不等于按时刻自动发起研究。

## 本地命令

`DATABASE_URL` 指向本项目数据库，通过环境传入；迁移账户与应用账户分开。来源 `.env` 不作为应用数据库配置自动加载。

| 命令 | 输入与结果 |
|---|---|
| `dx migrate` | 显式迁移；普通服务启动不迁移 |
| `dx import PAGE.json [--synthetic]` | 每页最多 256 记录、8 MiB；返回 batch_id、版本 ID、计数、错误、游标、exhausted 和覆盖限制 |
| `dx seal SEAL.json [--synthetic]` | 校验不可变政策并封存来源当前全部合格版本；返回 data_version 对应的 id |
| `dx serve --bind 127.0.0.1:8080` | HTTP 与回放 worker；SIGTERM 后停止领取并有界收尾 |
| `dx worker [--once]` | 处理持久队列；once 一次领取后退出，不保证该任务最终成功，须查状态 |
| `dx status UUID` | 当前状态、冻结配置、检查点及尝试历史 |
| `dx cancel UUID` | 按读取到的当前代次执行取消；竞争导致上下文变化时失败，可重新查询 |
| `dx source-news --from RFC3339 --to RFC3339 [--env-file .env] [--limit 16] [--after-batch UUID]` | 终稿新闻只读单页接入；窗口左闭右开，最多 7 天，每页 1–32 行 |
| `dx source-security [--env-file .env] [--limit 16] [--after-batch UUID]` | 证券当前表按 code 单页只读接入，1–32 行；状态从首次采集生效，历史状态保留未知 |
| `dx source-calendar --from YYYY-MM-DD --to YYYY-MM-DD [--env-file .env]` | 沪深北正常竞价日历；当地日期左闭右开，每次最多 7 天，使用已核验的 2026-07-06 至 2026-12-31 区间 |
| `dx source-market --from YYYY-MM-DD --to YYYY-MM-DD [--env-file .env] [--limit 16] [--after-batch UUID]` | 不复权正常日线标准化入库；保留原值及采集证据，价格不换算 |
| `dx source-market-raw --from YYYY-MM-DD --to YYYY-MM-DD [--env-file .env] [--limit 16] [--after-batch UUID]` | stock_daily 原始证据采集；来源本地日期左闭右开，最多 7 天、1–32 行，未解释为标准化行情 |

导入/封存只有显式 `--synthetic` 才接受 `TEST.*` 合成数据；对应质量报告始终阻断研究结论。真实导入的 ingested_at 由本项目数据库时钟赋值，载荷传入的时间另存审计。失败或有隔离记录返回非零退出码；`partial` 且没有隔离记录可返回零，表示该页已持久化，不表示历史覆盖完整。

标准化页结构见 `ImportPage`，五类记录见 `NormalizedRecord`；均位于 `src/application/ingestion.rs` 和 `src/domain/record.rs`。十进制必须为 JSON 字符串，最多 28 位有效数字、10 位小数；时间必须带时区并在微秒精度内。金额/数量单位、价格口径和原始证据显式填写。未知字段拒绝；缺失、空值与零不同。

`SealRequest.policies` 包含版本、内容及规范 JSON 的 SHA-256。可用示例生成器产生正确契约文件；calendar 的 revision_ids 来自导入返回值，不凭空填写。政策版本一经使用不可改内容。单封存清单限 10,000 版本、32 MiB 标准化证据、10,000 批次；超出返回 capacity_exceeded。

## 合成端到端示例

先按 README 启动并迁移 Docker 服务。下面的目录只保存合成文件与本地验收结果：

```sh
cargo run --locked --example m0_fixture -- pages .local/demo
docker compose --env-file .local/compose.env run --rm -T -v "$PWD/.local/demo:/input:ro" app import /input/reference.json --synthetic > .local/demo/reference-result.json
docker compose --env-file .local/compose.env run --rm -T -v "$PWD/.local/demo:/input:ro" app import /input/news.json --synthetic > .local/demo/news-result.json
docker compose --env-file .local/compose.env run --rm -T -v "$PWD/.local/demo:/input:ro" app import /input/market.json --synthetic > .local/demo/market-result.json
task_calendar_id=$(jq -r '.revision_ids[0]' .local/demo/reference-result.json)
cargo run --locked --example m0_fixture -- seal .local/demo "$task_calendar_id"
docker compose --env-file .local/compose.env run --rm -T -v "$PWD/.local/demo:/input:ro" app seal /input/seal.json --synthetic > .local/demo/dataset.json
task_dataset_id=$(jq -r '.id' .local/demo/dataset.json)
cargo run --locked --example m0_fixture -- jobs .local/demo "$task_dataset_id"
curl -fsS -H 'content-type: application/json' --data-binary @.local/demo/job-a.json http://127.0.0.1:18080/replay/jobs
```

`job-b.json` 使用不同幂等键和同一冻结输入，可用于跨运行内容哈希比对。示例政策名 a1/s1/c1/u1/q1 是合成专用名称；同一数据库中若已用这些名称封存其他内容，不覆盖政策，需更换明确版本名称。

## HTTP

默认 Docker 地址 `http://127.0.0.1:18080`。当前无用户账户，只部署在本机；无需开放公网。每次响应含服务端生成的 `x-request-id`，JSON 日志记录请求耗时/状态及任务关联，避免正文、密码、连接串和所有者令牌。

| 接口 | 契约 |
|---|---|
| `GET /health/live` | 进程可响应；返回 build_fingerprint |
| `GET /health/ready` | 检查迁移版本、checksum 和成功标志；连接或迁移不匹配返回 503 |
| `POST /replay/jobs` | JSON 为 JobRequest 的明确上下文、时间范围与幂等键；返回 202、run_id、状态、数据版本、时点数、构建指纹 |
| `GET /replay/jobs/{id}` | 运维状态不是历史事实查询；返回进度、尝试记录、终态、质量摘要，不返回所有权令牌或代次 |
| `GET /replay/jobs/{id}/snapshots?as_of=...` | 必须有 as_of；data_version 可由运行唯一解析，若传入则校验相同；limit 默认 20，范围 1–100 |
| `GET /data-quality?run_id=...&as_of=...&data_version=...` | 三项必填；读取该运行精确时点已持久化的质量报告，不用临近日期替代 |

创建请求的 context 必填：as_of（计划时点）、mode、data_version、availability_policy_version、source_selection_policy_version、calendar_version、universe_version。支持 strict_live / historical_public / exploratory；每种模式按来源证据独立判断资格，不自动切换。日历必须在计划时点可见并覆盖请求每个日期；时间范围至多一年、366 个日收盘时点。可选 output 仅支持 input_snapshot，granularity 仅支持 daily；其他值返回 422。expected_build 不匹配也返回 422。缺省 retry 的租约/心跳/单元/无进展/总时限分别为 30/5/10/60/3600 秒，最多 3 次尝试；自定义值按领域上限校验。HTTP 请求体上限 1 MiB，处理上限 15 秒。

快照按 as_of 升序分页。next_cursor 是不透明游标，绑定运行、查询时点、数据版本及首次查询时已提交快照上界；原样携带，保持相同查询上下文，翻页期间新增快照不混入。返回精确输入版本 ID、冻结上下文和质量，原始值可沿不可变版本在本库审计。质量查询未执行的时点返回 404；运行 succeeded 可以同时是质量 unknown/insufficient，empty_result 独立表示新闻/行情观测为空。

错误格式：`{"error":{"code":"context_conflict","retryable":false,"field":"data_version"}}`。参数/契约错误 400，资源不存在 404，幂等或版本冲突 409，能力/容量不支持 422，数据库或请求超时 503，不变量破坏 500。未实现接口返回 404，不提供占位预测结果。重试 POST 必须保留同一幂等键和请求内容。

## 真实新闻接入边界

已提供的新闻 endpoint 是宿主机回环地址（可包含本机转发）。容器内的 127.0.0.1 指向容器自身，不能照搬使用。本机 Linux Docker 环境使用以下脚本在宿主机运行 Rust 读取器，目标仍写入本项目 Docker PostgreSQL；脚本读取自建应用账户，不发布数据库端口，不改用户 `.env`：

```sh
bash scripts/source-news-local.sh --env-file .env --from '2026-11-17T00:00:00+08:00' --to '2026-11-18T00:00:00+08:00' --limit 4
```

若自定义部署，可自行设置 DATABASE_URL 后用同一脚本。该辅助脚本依赖本机 Rust、Docker，适用于 Linux Docker 桥接地址可达的环境。来源地址可从容器访问时也可直接运行容器内 source-news，但不要将本机隧道地址误当成容器内服务。

只读取 NEWS_DB_HOST/PORT/USERNAME/PASSWORD/DATABASE；值按字面解析，支持整行注释和成对外层引号，不做 shell 变量替换或行内注释。新闻密码不套用行情密码的 `$$` 转义约定。仅源端连接启用默认只读、单连接、8 秒连接获取、5 秒语句及 1 秒锁等待；查询还显式设置只读事务。单行原始 JSON 上限 1 MiB，单页标准化证据预算 7 MiB，超过限制显式失败或继续下一页，不截断正文。

来源终稿以 `(published_at, public_id COLLATE "C")` 键集分页，续页必须与原批次相同窗口。目标事实去重按来源身份及完整投影内容哈希。按用户确认的稳定终稿契约，news-final-row-v2 使用 published_at 作为正文公开时间；source_modified_at/updated_at/change_sequence 保留审计，不驱动发布、修订、撤回流程。历史公开模式使用发布时间加冻结延迟，严格实盘模式保留本库首次采集边界。

`--after-batch` 在重启或重连后从已提交批次继续；失败批次保持进入该页之前的游标。对可能后来补入的终稿，重新执行相同 from/to 且不传 after-batch，再逐页续读：新记录入库，已有记录复用。每次查询有界，不在一次命令中无限循环；终稿假设并不要求发布时间等于入库顺序。

批次保留 `final_news_window_coverage_unverified`，partial 表示所声明来源窗口覆盖仍需政策核验，已不表示缺少新闻修订/撤回能力。来源失败保存 failed，不能当作成功空页。升级解析器只追加解释，旧来源原值和首次采集时间不变；新封存须显式选择 news-final-row-v2，并确保范围内全部已捕获原值有该解释。旧解析和旧封存可继续复现。

## 证券与行情原始采集

复用宿主机运行入口，不修改来源配置：

```sh
bash scripts/run-local.sh source-security --limit 4
bash scripts/run-local.sh source-market-raw --from 2026-11-16 --to 2026-11-18 --limit 4
```

这两个命令只读取 EXTERNAL_DB_*；仅 PASSWORD 按用户文件注释将 `$$` 解码为 `$`，其他字段及 NEWS_DB_PASSWORD 保留字面值。连接的只读、超时与单连接边界和新闻入口一致。

证券批次按 code 排序，返回事实 revision_ids；上市日只作原始证据，不作为当前 ST 等状态的历史起点。当前标签没有证明的 ST=false、停牌、板块等保留未知；批次始终 partial。其 coverage_start/end 是这次遍历的 UTC 采集日期分组，不是历史证券覆盖区间；续页沿用批次分组，各版本真实接收时间仍独立记录。

行情原始批次返回 capture_ids（不是 revision_ids），按 `(time, code COLLATE "C")` 排序。`--after-batch` 必须对应同一日期窗口；重跑相同原值复用证据，变值追加。双精度列保存数据库 round-trip 文本及网络字节序 IEEE 原值，null 保留；价格已确认不复权；此原始证据入口不生成标准化事实。需要日线映射时使用下述 source-market；逐版本发布时间仍未知。该入口不采集分钟数据，不证明完整变更/撤回覆盖；失败返回 failed、非零退出码且保持原游标，成功空页仍 partial。

## 正常交易日历接入

```sh
bash scripts/run-local.sh source-calendar --from 2026-11-13 --to 2026-11-17
```

使用同一 EXTERNAL_DB_* 只读连接；一次处理最多 7 个日期，每日生成 SSE/SZSE/BSE 三条记录。日期必须在来源表中显式存在，tradingdays 等于 days 为开市，NULL 为休市；缺日期或字段矛盾返回 failed，不以周末或工作日补造。

正常竞价时段为 09:15–09:25、09:30–11:30、13:00–14:57、14:57–15:00（Asia/Shanghai）。量额不含盘后/大宗交易；15:00 是会话结束边界，实际可用时间仍需满足发布/采集规则。休市日没有会话。原始行与规则引用一并保存，重复命令复用记录。

该入口不将来源 updated_at 当作历史公告时间，当前只从实际采集起提供 strict_live 时间证据。批次 partial 的限制是历史公告/临时调整证据尚未核验；它不是成交时段未知。新行情原始采集批次也已移除 session 未核验标记，使用 raw_only_final_daily_window_coverage_unverified；已有不可变批次保留当时的旧标记。


## 不复权日线接入

按用户最终更正，OHLC 使用 raw 价格类型，直接保存来源值，不乘除 adj_factor。当前支持已核验会话规则区间 2026-07-06 至 2026-12-31；日期窗口左闭右开、最多 7 天，每页 1–32 行。

```bash
bash scripts/run-local.sh source-market --from 2026-11-16 --to 2026-11-18 --limit 4
# 用上一次返回的标准化 batch_id 续页（与 source-market-raw 批次不同）
bash scripts/run-local.sh source-market --from 2026-11-16 --to 2026-11-18 --limit 4 --after-batch <batch-id>
```

去掉 --after-batch 从窗口起点补扫，可发现游标之前的新增或当前值变化。相同原始行重复导入复用事实版本；变化追加，不能证明两次扫描之间未观察到的覆盖或删除。量额以股/元保存；adj_factor 及所有来源浮点文本/字节保留在原始证据中。缺字段、超精度数值进入隔离，不补零或静默舍入。

标准化批次返回 revision_ids，可按明确政策封存；它与原始区分别记录首次接收时间，不倒填早期原始采集批次时间。严格模式从实际首次接收起可用；未知公开时间使其不能用于更早的 historical_public。页耗尽仍为 partial，限制 final_daily_publication_time_and_window_coverage_unverified 不再含价格或修订日志未知。当前源没有可信修订顺序，多版冲突保留诊断，不按最后入库的行任取“最新”。


## 已采集真实输入复核

使用本项目应用账户设置 DATABASE_URL，再运行以下验收工具。calendar-receipt.json 应为实际 source-calendar 输出，不是手工编造 ID；输出目录应为空，避免覆盖既有验收证据。

```bash
cargo run --locked --example m0_source_check -- freeze .local/source-check <calendar-receipt.json>
cargo run --locked --example m0_source_check -- verify .local/source-check
# 后续正常导入新数据后，再用同一目录 verify；固定时点和清单的结果应不变。
```

工具只使用本库已捕获数据，不修改上游；freeze 会在本库保存不可变政策及清单。需要四类真实输入都已接入；snapshot.json 保存固定时点快照，verify 检查完整内容相等。它保留证券范围和质量政策未知所导致的研究阻断，不生成日收盘历史回放任务，也不替代 G0-B 历史研究验收。


## 稳定日线与真实探索性回放

当前解析器为 stock-daily-final-row-v2。用户确认日线收盘后稳定且无修改/删除；准确发布时间仍未知，收盘锚点明确标为 unverified，仅供 exploratory 使用。strict_live 仍使用真实首次接收，historical_public 不具备资格。旧 v1 解释及旧清单继续保留。新的封存必须确保范围内每条已捕获行情均已有 v2 解释；可按原窗口重新读取，复用原始证据及首次采集时间。

设置本项目 DATABASE_URL，并确保来源数据及所需日期日历已导入后：

```bash
cargo run --locked --example m0_source_replay -- .local/source-replay 2026-11-16T00:00:00Z 2026-11-17T07:00:00Z
curl -fsS -H 'content-type: application/json' --data-binary @.local/source-replay/job-a.json http://127.0.0.1:18080/replay/jobs
# 查询 run_id 对应状态，成功后读取快照；后续补采后再提交 job-b.json 比对。
```

生成器只访问本项目库，冻结最多 7 天的真实探索性回放请求，并固定构建指纹。政策使用 24 小时新闻窗口、100% 完整性要求、必需正文；这是流程验收规则，不是已校准的研究参数。历史证券池为未知，模式明确 exploratory，结果禁止研究有效性主张。任务成功表示读取及持久化成功，不能将 unknown 质量或缺历史状态改写为正常。

## 最新行情与完整来源逐日名单

用户确认日 K 不漏日后，使用以下只读工具查询最新行情、样本最后交易日及独立来源完整名单。日期为 Asia/Shanghai，范围两端均包含，最多 7 日；每个日期最多 10000 证券，超限拒绝，不生成截断名单。输出文件必须不存在，避免覆盖旧证据。

```bash
cargo run --locked --example source_daily_coverage -- .env .local/daily-roster.json 2026-11-16 2026-11-17
# 本项目 DATABASE_URL 已设置，四类来源及所需日历已导入后：
cargo run --locked --example m0_source_replay -- .local/roster-replay 2026-11-16T00:00:00Z 2026-11-17T07:00:00Z .local/daily-roster.json
curl -fsS -H 'content-type: application/json' --data-binary @.local/roster-replay/job-a.json http://127.0.0.1:18080/replay/jobs
```

可选的最后一个参数冻结 `observed_daily`；省略时保持此前未知范围行为。使用独立名单时，不需要先导入历史 ST/停牌/退市状态；覆盖率分母为对应日的来源完整名单，分子为已封存合格日线，少量导入仍报告缺行。名单只适用于 exploratory，不放开严格历史模式；最新日线日期仅用于诊断，不推断退市日期。`source_daily_coverage` 仅读来源，`m0_source_replay` 只写本项目不可变清单及本地请求文件。实际回放和比较步骤同上一节。
