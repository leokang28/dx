use clap::{Parser, Subcommand};
use dx::infrastructure::{database, store::PgStore};
use tokio::sync::watch;

#[derive(Parser)]
#[command(version, about = "DX 短线复盘与主线追踪终端")]
struct Args {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 执行数据库迁移（需 owner 权限）。
    Migrate,
    /// 启动本地 Web 复盘终端与 HTTP API 服务。
    Serve {
        #[arg(long, default_value = "127.0.0.1:18080")]
        bind: std::net::SocketAddr,
    },
    /// 每日盘后个股·板块·消息联动复盘（默认生成当日最新复盘并封存入库，可导出 Markdown）。
    DailyBriefRun {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        date: Option<chrono::NaiveDate>,
        #[arg(long)]
        out_dir: Option<std::path::PathBuf>,
        #[arg(long)]
        markdown: bool,
    },
    /// 批量分块回填历史交易日盘后联动复盘（复用行情/新闻分块连接，避免逐日重复全表拉取）。
    DailyBriefBackfill {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        from: chrono::NaiveDate,
        #[arg(long)]
        to: chrono::NaiveDate,
        #[arg(long)]
        skip_existing: bool,
        #[arg(long)]
        out_dir: Option<std::path::PathBuf>,
    },
    /// 常驻定时任务：每天北京时间 21:00 自动执行盘后个股·板块·消息联动复盘。
    DailyBriefDaemon {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long, default_value_t = 21)]
        hour: u32,
        #[arg(long, default_value_t = 0)]
        minute: u32,
        #[arg(long)]
        run_on_start: bool,
        #[arg(long)]
        out_dir: Option<std::path::PathBuf>,
    },
    /// 查看已封存的每日盘后联动复盘（支持 JSON 或 Markdown 渲染）。
    DailyBriefShow {
        #[arg(long)]
        date: Option<chrono::NaiveDate>,
        #[arg(long)]
        markdown: bool,
    },
    /// 异步新闻富化（单次消费 news-feed-service CDC Outbox，经由 knowledge-platform 18090 公共契约写入关联事实）。
    NewsEnrichmentSync {
        #[arg(
            long,
            env = "DX_NEWS_FEED_URL",
            default_value = dx::infrastructure::knowledge_gateway::DEFAULT_NEWS_FEED_URL
        )]
        news_feed_url: String,
        #[arg(
            long,
            env = "DX_KNOWLEDGE_URL",
            default_value = dx::infrastructure::knowledge_gateway::DEFAULT_KNOWLEDGE_URL
        )]
        knowledge_url: String,
        #[arg(
            long,
            default_value = dx::infrastructure::news_enrichment::DEFAULT_CDC_CONSUMER_ID
        )]
        consumer_id: String,
        #[arg(long, default_value_t = 300)]
        max_items: usize,
        #[arg(long, default_value_t = 48)]
        semantic_lookback_hours: i64,
        #[arg(long, default_value_t = 80)]
        max_semantic_calls: usize,
    },
    /// 常驻 CDC 新闻富化消费者：实时拉取 news-feed-service 增量新闻并通过 knowledge-platform (18090) 异步落盘概念与标的关联。
    NewsEnrichmentDaemon {
        #[arg(
            long,
            env = "DX_NEWS_FEED_URL",
            default_value = dx::infrastructure::knowledge_gateway::DEFAULT_NEWS_FEED_URL
        )]
        news_feed_url: String,
        #[arg(
            long,
            env = "DX_KNOWLEDGE_URL",
            default_value = dx::infrastructure::knowledge_gateway::DEFAULT_KNOWLEDGE_URL
        )]
        knowledge_url: String,
        #[arg(
            long,
            default_value = dx::infrastructure::news_enrichment::DEFAULT_CDC_CONSUMER_ID
        )]
        consumer_id: String,
        #[arg(long, default_value_t = 15)]
        poll_interval_secs: u64,
        #[arg(long, default_value_t = 48)]
        semantic_lookback_hours: i64,
    },
    /// 运行时 PIT 因果自审计（通过未来截断 + 未来扰动 + 重复性对照验证盘后复盘零未来函数泄漏）。
    AuditPit {
        /// 截断点数量（默认 3）。
        #[arg(long, default_value_t = 3)]
        cutoffs: usize,
        /// 使用内置自包含多日基准集执行离线审计（默认 true，无需外部数据库）。
        #[arg(long, default_value_t = true)]
        synthetic: bool,
    },
    /// 离线静态校验业务策略配置 (dx-policy.toml) 与部署拓扑配置 (dx-deploy.toml)；加 `--describe` 输出全部可枚举配置项及中文说明。
    PolicyCheck {
        #[arg(long)]
        policy_file: Option<std::path::PathBuf>,
        #[arg(long)]
        deploy_file: Option<std::path::PathBuf>,
        /// 打印所有集中声明的可枚举配置项、合法取值及功能说明。
        #[arg(long)]
        describe: bool,
    },
    /// 按标准概念目录契约 (dx-concept-contract-v1, JSON / JSONL) 幂等导入概念成分并维护双时态生命周期。
    ConceptsImport {
        #[arg(long)]
        file: std::path::PathBuf,
    },
    /// 无副作用外部数据与服务契约一致性验收（含外部 RAG PIT `before` 防泄漏阻断探针）。
    VerifyDeps {
        #[arg(long)]
        deploy_file: Option<std::path::PathBuf>,
        #[arg(long)]
        env_file: Option<std::path::PathBuf>,
        #[arg(long)]
        skip_db: bool,
    },
    /// 测试多渠道推送通道（默认 `--dry-run` 渲染脱敏载荷，加 `--send` 实际发送测试卡片）。
    NotifyTest {
        #[arg(long)]
        deploy_file: Option<std::path::PathBuf>,
        #[arg(long)]
        send: bool,
    },
    /// 创建带作用域的 Open API (`dx_`) 或本机 MCP (`dxmcp_`) 令牌（仅落盘 SHA-256 哈希，0600 权限）。
    TokenCreate {
        #[arg(long)]
        name: String,
        /// 创建本机直连专用 MCP 令牌 (`dxmcp_`，严禁授予 `audit:ledger`)。
        #[arg(long)]
        mcp: bool,
        /// 逗号分隔作用域，如 `read:brief,read:market,read:rag`。
        #[arg(long, default_value = "read:brief,read:market,read:rag")]
        scopes: String,
        #[arg(long, default_value = ".local/api_tokens.json")]
        tokens_file: std::path::PathBuf,
        #[arg(long)]
        rate_limit_per_min: Option<u32>,
    },
    /// 启动纯 Rust 本机 stdio MCP (Model Context Protocol, JSON-RPC 2.0) 协议桥（8 个紧凑只读工具）。
    McpServe {
        #[arg(
            long,
            env = "DX_BASE",
            default_value = dx::infrastructure::mcp_server::DEFAULT_MCP_BASE_URL
        )]
        base_url: String,
        #[arg(long, env = "DX_TOKEN", hide_env_values = true)]
        token: Option<String>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "dx=info".into()),
        )
        .init();
    let args = Args::parse();
    if let Command::AuditPit { cutoffs, synthetic } = args.command {
        let _ = synthetic;
        let report = dx::domain::pit_audit::run_synthetic_pit_audit(cutoffs)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if report.verdict != dx::domain::pit_audit::PitAuditVerdict::Clean {
            anyhow::bail!("{}", report.summary);
        }
        return Ok(());
    }
    if let Command::PolicyCheck {
        policy_file,
        deploy_file,
        describe,
    } = args.command
    {
        if describe {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &dx::infrastructure::deploy_config::build_config_enum_catalog()
                )?
            );
            return Ok(());
        }
        let policy = dx::domain::policy_config::LoadedPolicy::load(policy_file.as_deref())?;
        let deploy =
            dx::infrastructure::deploy_config::DxDeployConfig::load(deploy_file.as_deref())?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "status": "ok",
                "policy_source": policy.source,
                "policy_version": policy.policy_version,
                "policy_hash": policy.policy_hash,
                "deploy_profile": deploy.deploy_profile.as_str(),
                "capabilities_configured": deploy.capabilities.len(),
                "open_api_local_only": deploy.open_api.local_only,
                "notification_channels": deploy.notifications.len(),
            }))?
        );
        return Ok(());
    }
    if let Command::VerifyDeps {
        deploy_file,
        env_file,
        skip_db,
    } = args.command
    {
        let deploy =
            dx::infrastructure::deploy_config::DxDeployConfig::load(deploy_file.as_deref())?;
        let pool = if !skip_db {
            match args.database_url.as_deref() {
                Some(url) if !url.trim().is_empty() => Some(database::connect(url).await?),
                _ => None,
            }
        } else {
            None
        };
        let report = dx::infrastructure::verify_deps::run_verify_deps(
            pool.as_ref(),
            &deploy,
            env_file.as_deref(),
        )
        .await;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if report.overall == dx::infrastructure::verify_deps::VerifyCheckStatus::Fail {
            anyhow::bail!(
                "verify-deps failed ({} failed, {} warned, {} passed)",
                report.failed,
                report.warned,
                report.passed
            );
        }
        return Ok(());
    }
    if let Command::NotifyTest { deploy_file, send } = args.command {
        let deploy =
            dx::infrastructure::deploy_config::DxDeployConfig::load(deploy_file.as_deref())?;
        let today = chrono::Utc::now()
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let sample = dx::domain::notify::NotificationEvent::DailyBriefReady {
            report_date: today,
            brief_version: dx::domain::daily_brief::DAILY_BRIEF_VERSION.into(),
            as_of_shanghai: format!("{today} 21:00:00"),
            market_summary: "连通性测试 · 涨3100/跌1800 · 涨停68/跌停5 · 成交1500亿".into(),
            macro_lights_line: "量能:常态 · 情绪:中位·转强↑ · 主线:有真主线".into(),
            charter_tier: "进攻档".into(),
            position_cap_pct: 30,
            top_mainlines: vec!["#1 连通性示例主线（热度 88.0｜+3.80%｜7涨停｜干净）".into()],
            watchlist_lines: vec!["[主力盯盘] 000001.SZ 示例标的（2板 · 首封09:38）".into()],
            redline_alerts: vec![],
            emerging_clues: vec![],
        };
        if !send {
            let now_ts = chrono::Utc::now().timestamp();
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "mode": "dry_run",
                    "configured_channels": deploy.notifications.iter().filter(|n| n.enabled).count(),
                    "feishu_preview": dx::domain::notify::format_feishu_card(&sample, now_ts, None),
                    "wecom_preview": dx::domain::notify::format_wecom_markdown(&sample),
                }))?
            );
            return Ok(());
        }
        let disp = dx::infrastructure::notify::NotificationDispatcher::from_deploy_config(&deploy);
        let report = disp.dispatch_sync(&sample, true).await;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if let Command::TokenCreate {
        name,
        mcp,
        scopes,
        tokens_file,
        rate_limit_per_min,
    } = args.command
    {
        use dx::api::open_gateway::{TokenKind, generate_api_token, save_token_to_file};
        let kind = if mcp { TokenKind::Mcp } else { TokenKind::Api };
        let parsed_scopes: Vec<String> = scopes
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        let (plaintext, stored) =
            generate_api_token(kind, &name, parsed_scopes, rate_limit_per_min)?;
        save_token_to_file(&tokens_file, stored.clone())?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "id": stored.id,
                "name": stored.name,
                "prefix": stored.prefix,
                "scopes": stored.scopes,
                "tokens_file": tokens_file,
                "token_once": plaintext,
                "notice": "明文令牌仅显示这一次，磁盘仅保存 SHA-256 哈希（0600 权限）。"
            }))?
        );
        return Ok(());
    }
    if let Command::McpServe { base_url, token } = args.command {
        dx::infrastructure::mcp_server::run_mcp_stdio(&base_url, token.as_deref()).await?;
        return Ok(());
    }
    let database_url = args.database_url.ok_or_else(|| {
        anyhow::anyhow!("DATABASE_URL or --database-url is required for this command")
    })?;
    let pool = database::connect(&database_url).await?;
    match args.command {
        Command::AuditPit { .. }
        | Command::PolicyCheck { .. }
        | Command::VerifyDeps { .. }
        | Command::NotifyTest { .. }
        | Command::TokenCreate { .. }
        | Command::McpServe { .. } => {
            unreachable!()
        }
        Command::ConceptsImport { file } => {
            let store = PgStore::new(pool);
            let report = store.import_concepts_file(&file).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Migrate => database::MIGRATOR.run(&pool).await?,
        Command::Serve { bind } => {
            let listener = tokio::net::TcpListener::bind(bind).await?;
            let mut stop = shutdown_channel();
            let store = PgStore::new(pool);
            dx::api::spawn_startup_warmup(store.clone());
            axum::serve(
                listener,
                dx::api::router(store)
                    .into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .with_graceful_shutdown(async move {
                while !*stop.borrow() {
                    if stop.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await?;
        }
        Command::DailyBriefRun {
            env_file,
            date,
            out_dir,
            markdown,
        } => {
            let store = PgStore::new(pool);
            let brief = store
                .run_daily_linkage_brief(&env_file, date, out_dir.as_deref())
                .await?;
            if markdown {
                print!(
                    "{}",
                    dx::domain::daily_brief::render_daily_brief_markdown(&brief)
                );
            } else {
                println!("{}", serde_json::to_string_pretty(&brief)?);
            }
        }
        Command::DailyBriefBackfill {
            env_file,
            from,
            to,
            skip_existing,
            out_dir,
        } => {
            let store = PgStore::new(pool);
            let report = store
                .run_daily_brief_backfill(&env_file, from, to, skip_existing, out_dir.as_deref())
                .await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::DailyBriefDaemon {
            env_file,
            hour,
            minute,
            run_on_start,
            out_dir,
        } => {
            let store = PgStore::new(pool);
            store
                .run_daily_brief_daemon(
                    &env_file,
                    hour,
                    minute,
                    run_on_start,
                    out_dir.as_deref(),
                    shutdown_channel(),
                )
                .await?;
        }
        Command::DailyBriefShow { date, markdown } => {
            let store = PgStore::new(pool);
            let brief = store.get_daily_brief(date).await?;
            if markdown {
                print!(
                    "{}",
                    dx::domain::daily_brief::render_daily_brief_markdown(&brief)
                );
            } else {
                println!("{}", serde_json::to_string_pretty(&brief)?);
            }
        }
        Command::NewsEnrichmentSync {
            news_feed_url,
            knowledge_url,
            consumer_id,
            max_items,
            semantic_lookback_hours,
            max_semantic_calls,
        } => {
            let store = PgStore::new(pool);
            let stats = store
                .sync_news_enrichment_once(
                    &news_feed_url,
                    &knowledge_url,
                    &consumer_id,
                    max_items,
                    semantic_lookback_hours,
                    max_semantic_calls,
                )
                .await?;
            println!("{}", serde_json::to_string_pretty(&stats)?);
        }
        Command::NewsEnrichmentDaemon {
            news_feed_url,
            knowledge_url,
            consumer_id,
            poll_interval_secs,
            semantic_lookback_hours,
        } => {
            let store = PgStore::new(pool);
            store
                .run_news_enrichment_daemon(
                    &news_feed_url,
                    &knowledge_url,
                    &consumer_id,
                    poll_interval_secs,
                    semantic_lookback_hours,
                    shutdown_channel(),
                )
                .await?;
        }
    }
    Ok(())
}

async fn shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("install SIGTERM handler");
    tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
}

fn shutdown_channel() -> watch::Receiver<bool> {
    let (send, receive) = watch::channel(false);
    tokio::spawn(async move {
        shutdown().await;
        let _ = send.send(true);
    });
    receive
}
