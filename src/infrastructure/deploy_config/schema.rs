//! Machine- and human-readable catalog of all enumerable DX configuration values.
use super::types::{CapabilityMode, DeployProfile, NotificationChannelKind};
use crate::infrastructure::ports::{CapabilityId, CapabilityProvider};

/// Machine-readable & human-readable single-source-of-truth catalog of ALL enumerable DX configs
/// (`dx policy-check --describe` and `GET /api/v2/system/config-schema`).
pub fn build_config_enum_catalog() -> serde_json::Value {
    let deploy_profiles: Vec<serde_json::Value> = DeployProfile::ALL
        .iter()
        .map(|p| {
            serde_json::json!({
                "value": p.as_str(),
                "description": p.description(),
            })
        })
        .collect();
    let capability_modes: Vec<serde_json::Value> = CapabilityMode::ALL
        .iter()
        .map(|m| {
            serde_json::json!({
                "value": m.as_str(),
                "description": m.description(),
            })
        })
        .collect();
    let capability_providers: Vec<serde_json::Value> = CapabilityProvider::ALL
        .iter()
        .map(|p| {
            serde_json::json!({
                "value": p.as_str(),
                "description": p.description(),
            })
        })
        .collect();
    let capabilities: Vec<serde_json::Value> = CapabilityId::ALL
        .iter()
        .map(|c| {
            let allowed: Vec<&str> = c.allowed_providers().iter().map(|p| p.as_str()).collect();
            serde_json::json!({
                "id": c.as_str(),
                "layer": c.layer(),
                "label": c.label(),
                "required": c.required(),
                "allowed_providers": allowed,
            })
        })
        .collect();
    let notification_channel_kinds: Vec<serde_json::Value> = NotificationChannelKind::ALL
        .iter()
        .map(|k| {
            serde_json::json!({
                "value": k.as_str(),
                "description": k.description(),
            })
        })
        .collect();
    let open_api_scopes = serde_json::json!([
        {
            "value": crate::api::open_gateway::SCOPE_READ_BRIEF,
            "mcp_allowed": true,
            "description": "只读复盘简报（compact/latest/markdown/rotation/scorecard）、系统能力与策略查询及 AI 复盘简评"
        },
        {
            "value": crate::api::open_gateway::SCOPE_READ_MARKET,
            "mcp_allowed": true,
            "description": "只读个股搜索与个股透视 X-Ray"
        },
        {
            "value": crate::api::open_gateway::SCOPE_READ_RAG,
            "mcp_allowed": true,
            "description": "只读严格 PIT 历史相似新闻检索"
        },
        {
            "value": crate::api::open_gateway::SCOPE_AUDIT_LEDGER,
            "mcp_allowed": false,
            "description": "纯内存交割单纪律审计与 HITL 确认教练（严禁授予 dxmcp_ 令牌）"
        }
    ]);
    let env_vars = serde_json::json!([
        { "name": "DX_POLICY_FILE", "layer": "policy", "description": "业务策略配置文件路径（dx-policy.toml）；留空使用内置默认策略" },
        { "name": "DX_DEPLOY_FILE", "layer": "deploy", "description": "部署拓扑与 11 项能力绑定配置文件路径（dx-deploy.toml）" },
        { "name": "DX_DEPLOY_PROFILE", "layer": "deploy", "values": ["L0", "L1", "L2", "custom"], "description": "未传 DX_DEPLOY_FILE 时的快速分级部署档位（默认 L2）" },
        { "name": "DX_MARKET_SQL_PROFILE", "layer": "market", "values": ["ifind_legacy", "dx_contract_v1"], "description": "快捷切换直连行情 SQL 方言（优先级高于 provider）" },
        { "name": "DX_NORMALIZED_BRIEF_STORAGE", "layer": "storage", "values": ["0", "1"], "description": "设为 1 时将 daily_brief 按 boards_by_code 去重归一化格式封存（向后兼容旧格式读取）" },
        { "name": "DX_SOURCE_ENV_FILE", "layer": "market", "description": "只读行情/新闻源数据库连接文件（默认 /run/dx/source.env 或 .env）" },
        { "name": "DX_NEWS_FEED_URL", "layer": "news", "description": "覆盖新闻流服务地址（默认 http://127.0.0.1:18040）" },
        { "name": "DX_KNOWLEDGE_URL", "layer": "rag", "description": "覆盖知识检索与 L2 抽取服务地址（默认 http://127.0.0.1:18090）" },
        { "name": "DX_L2_EXTRACT_ENABLED", "layer": "rag", "values": ["0", "1"], "description": "设为 0/false 显式关闭 L2 抽取（回退 L1 规则打分）" },
        { "name": "DX_OPEN_API_LOCAL_ONLY", "layer": "open_api", "values": ["0", "1"], "description": "默认 1：Bearer 开放 API 仅允许本机/内网来源访问（Gate 1 前置裁决）" },
        { "name": "DX_OPEN_API_TOKENS_FILE", "layer": "open_api", "description": "SHA-256 令牌文件路径（0600 权限，默认 .local/api_tokens.json）" },
        { "name": "DX_NOTIFY_FEISHU_WEBHOOK", "layer": "notify", "description": "飞书群机器人 Webhook 地址（可配 DX_NOTIFY_FEISHU_SECRET 启用签名）" },
        { "name": "DX_NOTIFY_WECOM_WEBHOOK", "layer": "notify", "description": "企业微信群机器人 Webhook 地址" },
        { "name": "DX_AI_BASE_URL", "layer": "ai", "description": "可选 OpenAI 兼容流式接口地址；留空时自动退回离线白盒确定性摘要" },
        { "name": "DX_AI_API_KEY", "layer": "ai", "description": "外部 AI 接口 Bearer 密钥（仅内存读取，日志脱敏）" },
        { "name": "DX_AI_MODEL", "layer": "ai", "description": "外部 AI 模型名（默认 gpt-4o-mini）" },
        { "name": "DX_AI_HEARTBEAT_SECS", "layer": "ai", "description": "NDJSON 流静默保活心跳间隔秒数（1-60，默认 15）" }
    ]);

    serde_json::json!({
        "schema_version": "dx-config-schema-v1",
        "templates": {
            "policy": "config/dx-policy.example.toml",
            "deploy": "config/dx-deploy.example.toml"
        },
        "deploy_profiles": deploy_profiles,
        "capability_modes": capability_modes,
        "capability_providers": capability_providers,
        "capabilities": capabilities,
        "notification_channel_kinds": notification_channel_kinds,
        "open_api_scopes": open_api_scopes,
        "environment_variables": env_vars,
    })
}
