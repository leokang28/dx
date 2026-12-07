# 题材角色证据查询

角色查询使用明确指定的封存成员运行，输出首次异常、历史领先、弹性、流动性、趋势、韧性六类独立证据。它是只读操作，无需行情/新闻源凭证，不创建后台任务。规则和验收依据见[角色设计](../openspec/changes/identify-theme-roles/design.md)、[任务](../openspec/changes/identify-theme-roles/tasks.md)。

## CLI与报告

规则可在无数据库连接时查看：`dx role-rules`。以下命令复用本机部署的应用账户，成员运行固定为既有真实样本；请求保留该运行原始时点，不选择“最新”数据：

```sh
mkdir -p .local/role-requests
docker compose --env-file .local/compose.env exec -T app \
  dx role-request --member-run-id db010933-fefe-41af-a99e-1583d544c768 \
  > .local/role-requests/2026-11-17.json
bash scripts/role-report.sh .local/role-requests/2026-11-17.json \
  .local/reports/2026-11-17-roles
```

已安装本地二进制且设置应用`DATABASE_URL`时，也可直接执行`dx role-request --member-run-id ID > 请求.json`和`dx roles 请求.json`。角色计算依赖被冻结的数值环境；正式输入应使用同工具链和release数值环境的部署镜像，不能用不同环境的调试构建冒充重复验证。

输出目录包含`request.json`、`result.json`、`summary.md`、`roles.csv`。同目录重复须保持请求和结果指纹相同；修改查询或构建版本后使用新目录。原报告不被冲突或截断响应覆盖。`DX_API_URL`可指定本机API地址，默认读取Compose端口。

## HTTP合同

- `GET /roles/rules`返回固定`m2-role-v1`、规则hash和构建指纹。
- `POST /roles/query`接受下列JSON；`rule_version`省略时固定为`m2-role-v1`，未知字段拒绝。

```json
{
  "member_run_id": "db010933-fefe-41af-a99e-1583d544c768",
  "context": {
    "as_of": "2026-11-17T08:00:00Z",
    "mode": "exploratory",
    "input_manifest_id": "361e5ba8-6b5c-45eb-b65a-b2080252a2db"
  },
  "rule_version": "m2-role-v1"
}
```

成功返回完整`members`，每只六条`evidence`；每条含角色、状态、原因、窗口、available_at、样本量、规则版本、指标原值、独立排名和类型化详情。`source`及行hash可追溯成员、冻结/评估日报和原关联运行，`input_hash`绑定实际封存输入，`content_hash`还绑定规则和构建。金额、残差和比值均为十进制字符串，消费端不要先转二进制浮点再排序。

输入8KiB、最多1024成员、128MiB输入投影和16MiB输出；数据库每页128行，单SQL5秒、应用20秒、HTTP25秒。超量返回422 `capacity_exceeded`，不截断；模式缺能力422；上下文冲突/未封存409；不存在404；请求非法400；存储/超时503。错误包含`error.code/retryable/field`，响应头带`x-request-id`。仅本机部署，无账户和远程服务授权模型变更。

## 判断范围

| 状态 | 含义 |
| --- | --- |
| candidate | 满足该角色注册规则，可在该角色内排名 |
| no_candidate | 数据足够，但未满足规则 |
| unknown | 资格、窗口、同伴或数值不足，不按0处理 |
| not_applicable | 有合格先验池，但没有适用的负向冲击 |
| waiting_window | 存在冲击，但修复窗口未结束 |

同值并列；六类排名不合并，不强制唯一龙头。角色候选不会改变原成员的core/responsive/candidate资格。首次异常可以是负向，日线不判断盘中先后。领先证据只有完整20日目标窗口的非重叠条件对照，bootstrap同伴单独标识；韧性需要冻结前独立核心资格及正式同伴，后来确认不能倒填。

流动性只表示历史成交额代理，无盘口深度或实际成交保证。趋势及修复使用市场残差，不能称为可执行总收益。当前无行业/风格/共同新闻控制，无历史连板情绪能力；因果未识别，未做独立样本外预测验证。available_at是exploratory封存分析边界，不能冒充严格真实接收时点。M3生命周期和M4研究有效性不属于本次交付。
