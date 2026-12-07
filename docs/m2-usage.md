# M2 关联证据使用

本入口给现有盘后日报添加可追溯的股票关联证据。新闻表述、当前名称提示、候选交易群体和业务事实分别展示。成员独立验证、角色、生命周期和预测在后续变更实现。

## 已有日报生成证据报告

先确保新版本机服务及 `m1-worker` 已启动，0021迁移已应用。对已有日报目录执行：

```bash
bash scripts/link-report.sh .local/reports/2026-11-17-capacity-v2
```

默认生成目录下的 `theme-evidence/summary.md`、`links.csv`、`links.jsonl`、`observations.jsonl`、`result.json`。这个步骤只读本地封存结果，不重新导入或读取来源行情/新闻，也不修改原日报。客户端退出后重跑同一命令继续查询同一任务。可用第二个参数指定新的证据输出目录；构建或规则变化后新一轮生成必须使用新目录/新意图。

先读 summary.md，再在 links.csv 按股票代码定位：查看是哪种关联、代码/名称如何匹配、原文是支持/反证/未知、何时公开。links.jsonl保留每条关联对应的来源观察和引用，方便核查原候选；没有业务数据集时明确显示业务能力缺失，不猜产业归属。

## CLI

从已有 report.json 生成请求，不需要手工推算时点或输入ID：

```bash
jq '{intent_key:("theme-"+.id),report_id:.id,context:{as_of,mode,input_manifest_id}}' \
  .local/reports/2026-11-17-capacity-v2/report.json > .local/theme-request.json
dx theme-links .local/theme-request.json --run
```

CLI使用业务库 `DATABASE_URL`，`--run`通过既有worker执行一次尝试，无需来源库凭证。省略 `--run`只创建任务，由常驻worker执行。成功输出 `job` 和 `result`；未完成时result为null，指定--run但未成功会非零退出。状态/取消沿用 `dx m1-status ID` / `dx m1-cancel ID`。

`dx theme-result RUN_ID --as-of 原报告时点 --mode exploratory --input-manifest-id 原输入ID`读取封存摘要；时点或模式不一致拒绝，未封存拒绝。API分页、证券/题材筛选和原新闻引用读取见 [M2 API](m2-api.md)。本机脚本默认从Compose取得端口，测试或其他本机端口可设置 `DX_API_URL=http://127.0.0.1:PORT`。

## 可选业务数据

已核验业务事实仍走 M0 的 SecurityRelation 输入、政策和封存数据集；请求可添加 `business_context`，使用该数据集及其政策版本，时点/模式与M1报告一致。当前真实来源没有提供历史业务关系，默认入口不填该字段。新闻提及、概念标签、同日行情共现不会被自动转换成业务事实。

## 发布状态

代码和定向验收不代表本机服务已升级。正式发布及真实日报的结果、产物hash和检查证据记录于 [持续实施记录](validation/full-plan-progress.md)。
