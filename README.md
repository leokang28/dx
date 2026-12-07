# DX 时点数据基础

Rust 1.97.1 / PostgreSQL 17 / Docker。M0数据与时点基础、M1盘后候选及M2关联证据、成员验证、多题材解释和六类角色已交付并部署；M3片段追踪、状态/修复/扩散和未来结果已实现并在隔离副本验收，尚未部署。M3区间编排及阶段集成也已完成隔离验收；M4实验登记已完成隔离验收，基准比较、统计验证、成交模拟和M5仍待完成。距离整个系统可用的差距见[实施计划](docs/implementation-plan.md)，最新进度见[持续实施记录](docs/validation/full-plan-progress.md)。两个来源已完成只读接入，能力边界见[来源审计](docs/data-source-audit.md)。命令、合成示例与HTTP契约见[M0使用说明](docs/m0-usage.md)。G0-A与G0-B分别记录，不将工程通过当作真实研究能力。

M1提供新闻/行情直读、冻结引用、事件与异常候选、群体及可恢复日报，含CLI和本机API。用法见[M1使用说明](docs/m1-usage.md)、[API契约](docs/m1-api.md)，真实验收及partial限制见[实施记录](docs/validation/m1-implementation.md)。探索性候选不代表研究有效或已完成整个系统。

M2可按股票查看显式封存来源、三通道证据、并列和unknown，见[多题材解释说明](docs/m2-explanations-usage.md)。六类角色分别输出首次异常、历史领先、弹性、流动性、趋势和韧性，不合并为唯一龙头，见[角色查询](docs/m2-roles-usage.md)、[真实角色报告](.local/reports/2026-11-17-roles/summary.md)及[M2整体验收](docs/validation/m2-roles.md)。最终240项检查通过；真实领先/韧性因样本或先验资格不足保留unknown，研究有效性尚待M4验证。2026-11-19断电后的来源PostgreSQL及worker已恢复运行；封存查询仍独立于来源库。

M3片段追踪连接完整封存M2候选，保存跨日身份、合并/拆分/重启谱系及覆盖未知，支持可恢复任务、CLI/API、历史分页和报告。用法见[片段追踪](docs/m3-episodes-usage.md)，真实三日范围与限制见[验收记录](docs/validation/m3-episodes.md)。它仅对应M3-01—02，不能替代生命周期状态、未来结果或M3整体验收；当前运行服务仍为M2/schema22。

2026-11-23追加[设计复核与修补](docs/validation/m3-episodes-review.md)，覆盖业务证据缺失、未来公开依据、关系/历史载荷预算及10000祖先边界；旧产物保持不变。

M3状态/修复/扩散已完成13项任务及331项统一检查，提供冻结池指标、状态规则、可恢复任务、时点分页和完整报告，见[使用说明](docs/m3-states-usage.md)与[验收记录](docs/validation/m3-states.md)。真实副本因无先验成员保留insufficient_data，不宣称预测有效；当前按[M4实施设计](docs/m4-design.md)接续样本外研究与基准比较，生产服务仍为M2。

M3未来结果提供1/3/5/10交易日连续指标、独立分析坐标、追加版本及历史读取，见[操作指南](docs/m3-outcomes-usage.md)和[验收记录](docs/validation/m3-outcomes.md)。439项统一测试通过；真实386证券候选保持缺失分母，公司行动/指数不足不伪造总回报，全部研究资格仍为false。

M3区间回放已完成完整候选逐日编排、恢复和固定上下文导出，操作见[历史回放](docs/m3-history-usage.md)，阶段证据见[M3验收](docs/validation/m3-stage.md)。

M4实验登记已提供完整候选/能力、四段隔离、不可变实验、可恢复执行及中文全量报告；已完成38/38及最终760项统一测试。CLI、HTTP及一键导出见[实验操作](docs/m4-research-usage.md)，真实1644候选/13批及备份恢复见[验收记录](docs/validation/m4-research.md)。现有三日实验训练段为空，保留insufficient_data；基准比较仍在实施，新增任务命令见[比较操作](docs/m4-comparison-usage.md)，统计验证尚未完成。生产服务仍为M2/schema22。

来源连接正常时，可生成已结束且日线已入库交易日的盘后观察报告：

```sh
bash scripts/assess-day.sh 2026-11-17
```

完成后查看`.local/reports/2026-11-17/summary.md`与`anomalies.csv`；同一命令重跑沿用冻结输入，完整操作见[M1指南](docs/m1-usage.md)，如何理解结果见[报告解读](docs/m1-report-reading.md)。

## 本地开发

```sh
cargo check --locked
bash scripts/test-db.sh
bash scripts/check.sh
```

测试脚本创建专用临时 PostgreSQL 容器、随机密码和随机本机端口，每个数据库测试再创建独立数据库；结束自动移除临时容器。脚本不会连接现有数据库，不挂持久数据卷。直接执行数据库测试需要自行提供专用测试服务器的 `DATABASE_URL`，不可指向业务库。

`scripts/check.sh` 是报告脚本检查、格式、全部 target 的 Clippy（告警视为失败）及真实数据库测试的统一入口。当前仓库没有 CI；该入口可直接用于后续流水线。修改 OpenSpec 文档还须执行 `openspec validate <change-name> --strict`。

生产迁移显式执行（连接串通过环境变量提供，不写进命令行、文档或提交记录）：

```sh
cargo run --locked -- migrate
```

迁移使用独立所有者账户。应用启动不会自动执行迁移。已有事实数据后，保留持久卷和备份，使用兼容的前向迁移，不能靠删库解决升级失败。

## Docker

```sh
bash scripts/configure-local.sh
docker compose --env-file .local/compose.env build app
docker compose --env-file .local/compose.env up -d postgres
docker compose --env-file .local/compose.env run --rm migrate
docker compose --env-file .local/compose.env up -d app
```

HTTP 仅绑定 `127.0.0.1:18080`；数据库不发布主机端口。应用账户无超级用户或建表权限，迁移单独用所有者账户。`docker compose ... down` 保留数据卷；不要在已导入数据的部署使用 `down -v`。构建上下文不包含`.env`。M1 profile仅将来源配置只读挂载到独立worker；HTTP容器不接收来源凭证。

本地密码自动生成在 `.local/compose.env`，不要复制生产来源凭证。改密码需同步数据库角色，不会因修改环境变量而自动更改已有卷的密码。
