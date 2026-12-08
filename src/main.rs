use clap::{Parser, Subcommand};
use dx::{
    application::{
        datasets::{DatasetRepository, SealRequest},
        ingestion::{ImportPage, ingest_page},
        worker::run_worker,
    },
    infrastructure::{database, facts::PgStore},
};
use tokio::sync::watch;

#[derive(Parser)]
#[command(version, about = "DX 时点数据基础")]
struct Args {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 输出六类独立角色规则，无需数据库连接。
    RoleRules,
    /// 使用指定封存成员运行的原时点生成角色请求。
    RoleRequest {
        #[arg(long)]
        member_run_id: uuid::Uuid,
    },
    /// 只读计算角色证据，不需要来源库凭证。
    Roles {
        file: std::path::PathBuf,
    },
    /// 输出单股多来源解释规则，无需数据库连接。
    ExplanationRules,
    /// 从指定封存报告生成原时点解释请求，不默认选取最新来源。
    ExplanationRequest {
        #[arg(long)]
        report_id: uuid::Uuid,
        #[arg(long)]
        security_id: String,
        #[arg(long, required = true, value_delimiter = ',')]
        evidence_run_ids: Vec<uuid::Uuid>,
        #[arg(long, value_delimiter = ',')]
        member_run_ids: Vec<uuid::Uuid>,
    },
    /// 只读查询单股多来源解释，无需行情或新闻源凭证。
    Explain {
        file: std::path::PathBuf,
    },
    /// 输出盘后片段规则，无需数据库连接。
    EpisodeRules,
    /// 从封存关联运行生成片段请求；前驱必须是前一交易日。
    EpisodeRequest {
        #[arg(long)]
        intent_key: String,
        #[arg(long)]
        evidence_run_id: uuid::Uuid,
        #[arg(long)]
        previous_run_id: Option<uuid::Uuid>,
    },
    /// 创建片段任务，--run 使用本地封存输入执行。
    Episodes {
        file: std::path::PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// 读取指定片段运行摘要。
    EpisodeResult {
        id: uuid::Uuid,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
    },
    /// 按JSON请求读取快照、谱系、缺席或祖先时间轴分页。
    EpisodePage {
        file: std::path::PathBuf,
    },
    /// 输出盘后状态规则、样本要求和未校准限制，无需数据库。
    StateRules {
        #[arg(long, default_value = dx::domain::state_rules::STATE_VERSION)]
        version: String,
    },
    /// 校验来源ID请求并输出含默认规则的完整请求；不创建任务。
    StateRequest {
        file: std::path::PathBuf,
    },
    /// 创建状态任务；--run 仅使用本地封存来源。
    States {
        file: std::path::PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// 读取指定状态运行摘要，必须提供窗口末时点。
    StateResult {
        id: uuid::Uuid,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
    },
    /// 按JSON请求分页读取封存状态和完整证据。
    StatePage {
        file: std::path::PathBuf,
    },
    /// 输出未来结果规则与研究限制，无需数据库。
    OutcomeRules,
    /// 校验封存来源与结果请求，输出含默认规则的请求。
    OutcomeRequest {
        file: std::path::PathBuf,
    },
    /// 创建未来结果任务；--run 使用本地封存来源执行。
    Outcomes {
        file: std::path::PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// 读取显式结果版本及完整连续观察，必须指定读取时点。
    OutcomeResult {
        id: uuid::Uuid,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
    },
    /// 按JSON请求分页读取四个结果窗口及时间、研究资格。
    OutcomePage {
        file: std::path::PathBuf,
    },
    /// 输出区间回放和全部子规则及哈希，无需数据库。
    HistoryRules,
    /// 校验显式封存来源并输出完整区间请求；不创建任务。
    HistoryRequest {
        #[arg(long)]
        file: std::path::PathBuf,
    },
    /// 登记区间回放；--run 驱动父子全链直到终态或停止。
    History {
        #[arg(long)]
        file: std::path::PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// 读取区间任务的持久进度和当前依赖。
    HistoryStatus {
        #[arg(long)]
        id: uuid::Uuid,
    },
    /// 取消区间任务及其专属未完成子任务，保留封存产物。
    HistoryCancel {
        #[arg(long)]
        id: uuid::Uuid,
    },
    /// 根据显式读取时点选择固定的已完成区间前缀。
    HistoryView {
        #[arg(long)]
        file: std::path::PathBuf,
    },
    /// 按固定前缀和读取上下文分页读取日、状态或结果。
    HistoryPage {
        #[arg(long)]
        file: std::path::PathBuf,
    },
    /// 读取固定前缀内某日的来源、计划及完整封存引用。
    HistoryDay {
        #[arg(long)]
        file: std::path::PathBuf,
        #[arg(long)]
        day: usize,
    },
    /// 输出可冻结的成员验证规则和数值环境，无需数据库连接。
    MemberRules,
    /// 由封存报告ID生成成员请求JSON，写入文件后可重复执行。
    MemberRequest {
        #[arg(long)]
        intent_key: String,
        #[arg(long)]
        evidence_run_id: uuid::Uuid,
        #[arg(long)]
        theme_id: String,
        #[arg(long)]
        freeze_report_id: uuid::Uuid,
        #[arg(long)]
        evaluation_report_id: uuid::Uuid,
        #[arg(long)]
        previous_member_run_id: Option<uuid::Uuid>,
    },
    /// 从封存输入创建成员验证任务；--run 执行一次尝试，无需来源库连接。
    Members {
        file: std::path::PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// 读取已封存成员运行，必须携带评估报告的原始上下文。
    MemberResult {
        id: uuid::Uuid,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
        #[arg(long)]
        mode: String,
        #[arg(long)]
        input_manifest_id: uuid::Uuid,
    },
    /// 从封存日报创建关联证据；--run 执行一次尝试，无需来源库连接。
    ThemeLinks {
        file: std::path::PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// 读取已封存关联运行，显式携带原日报上下文。
    ThemeResult {
        id: uuid::Uuid,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
        #[arg(long)]
        mode: String,
        #[arg(long)]
        input_manifest_id: uuid::Uuid,
    },
    /// 创建指定日期的双路径候选日报；--run 执行一次尝试。
    Discover {
        file: std::path::PathBuf,
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// 读取固定报告；必须显式携带原运行上下文。
    Report {
        id: uuid::Uuid,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
        #[arg(long)]
        mode: String,
        #[arg(long)]
        input_manifest_id: uuid::Uuid,
    },
    /// 输出冻结用的市场规则、收益政策与数值环境。
    MarketRules,
    /// 读取封存行情输入并计算市场候选。
    MarketDiscover {
        file: std::path::PathBuf,
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
    },
    MarketResult {
        id: uuid::Uuid,
    },
    /// 导出当前证券名称提示字典；不提供历史名称资格。
    NewsDictionary {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
    },
    /// 输出完整的可冻结新闻基线规则。
    NewsRules,
    /// 根据封存输入清单识别并封存新闻候选。
    NewsDiscover {
        file: std::path::PathBuf,
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
    },
    NewsResult {
        id: uuid::Uuid,
    },
    EventRelation {
        file: std::path::PathBuf,
    },
    EventRelations {
        event: String,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
    },
    /// 持久创建输入引用采集任务；--run 立即执行一次尝试。
    CaptureInputs {
        file: std::path::PathBuf,
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        run: bool,
    },
    /// 执行 M1 队列；来源配置只在本机读取。
    M1Worker {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        once: bool,
        #[arg(long)]
        job: Option<uuid::Uuid>,
    },
    M1Status {
        id: uuid::Uuid,
    },
    M1Cancel {
        id: uuid::Uuid,
    },
    /// 直读稳定终稿新闻；不导入本库。
    ReadNews {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        from: chrono::DateTime<chrono::Utc>,
        #[arg(long)]
        to: chrono::DateTime<chrono::Utc>,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
    },
    /// 直读已结束日线窗口；不导入本库，不需要 DATABASE_URL。
    ReadMarket {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        from: chrono::NaiveDate,
        #[arg(long)]
        to: chrono::NaiveDate,
        #[arg(long)]
        as_of: chrono::DateTime<chrono::Utc>,
        /// 不传表示全市场；多个代码用逗号分隔。
        #[arg(long, value_delimiter = ',')]
        securities: Option<Vec<String>>,
    },
    /// 显式执行数据库迁移；部署时使用独立的迁移账户。
    Migrate,
    /// 导入单个标准化 JSON 页（最多 256 条、8 MiB）。
    Import {
        file: std::path::PathBuf,
        /// 仅接受 TEST.*、synthetic 夹具，允许显式夹具时钟。
        #[arg(long)]
        synthetic: bool,
    },
    /// 按明确政策封存当前已提交输入，输出不可变数据版本。
    Seal {
        file: std::path::PathBuf,
        #[arg(long)]
        synthetic: bool,
    },
    /// 查看持久回放状态及尝试历史。
    Status {
        id: uuid::Uuid,
    },
    /// 取消指定回放，按读取到的当前所有权代次执行并发校验。
    Cancel {
        id: uuid::Uuid,
    },
    /// 只读抓取已确认终稿的新闻页，按发布时间分页；续页或从窗口起点重扫。
    SourceNews {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        from: chrono::DateTime<chrono::Utc>,
        #[arg(long)]
        to: chrono::DateTime<chrono::Utc>,
        #[arg(long, default_value_t = 16)]
        limit: u16,
        #[arg(long)]
        after_batch: Option<uuid::Uuid>,
    },
    /// 导入来源不复权日线；原价原量保存，日期左闭右开。
    SourceMarket {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        from: chrono::NaiveDate,
        #[arg(long)]
        to: chrono::NaiveDate,
        #[arg(long, default_value_t = 16)]
        limit: u16,
        #[arg(long)]
        after_batch: Option<uuid::Uuid>,
    },
    /// 只读抓取证券当前表的一页；状态从本系统首次采集起生效。
    SourceSecurity {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long, default_value_t = 16)]
        limit: u16,
        #[arg(long)]
        after_batch: Option<uuid::Uuid>,
    },
    /// 只读接入沪深北正常交易日历；日期左闭右开，最多 7 天。
    SourceCalendar {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        from: chrono::NaiveDate,
        #[arg(long)]
        to: chrono::NaiveDate,
    },
    /// 执行持久回放队列；once 仅处理一次领取，任务状态需另行查询。
    Worker {
        #[arg(long)]
        once: bool,
    },
    /// 启动本机 HTTP 服务；不自动迁移。
    Serve {
        #[arg(long, env = "BIND_ADDR", default_value = "127.0.0.1:8080")]
        bind: std::net::SocketAddr,
    },
    /// M5: 聚合当日已封存的 M1/M2/M3 产物，发布不可变每日盘后快照并评估研究假设与变化提醒。
    PipelineRunDay {
        #[arg(long)]
        trade_date: chrono::NaiveDate,
        #[arg(long, default_value = "exploratory")]
        mode: String,
        #[arg(long)]
        as_of: Option<chrono::DateTime<chrono::Utc>>,
    },
    /// M5: 补跑指定日期区间内所有已封存但尚未发布快照的交易日。
    PipelineCatchUp {
        #[arg(long)]
        from: chrono::NaiveDate,
        #[arg(long)]
        to: chrono::NaiveDate,
        #[arg(long, default_value = "exploratory")]
        mode: String,
    },
    /// M5: 校验实盘盘后快照与历史回放快照的一致性，写入影子监控记录。
    PipelineVerifyReplay {
        #[arg(long)]
        snapshot_id: uuid::Uuid,
        #[arg(long)]
        replay_snapshot_id: Option<uuid::Uuid>,
        #[arg(long, default_value = "")]
        notes: String,
    },
    /// M5: 从 JSON 文件创建结构化研究假设。
    HypothesisCreate {
        file: std::path::PathBuf,
    },
    /// M5: 列出结构化研究假设。
    HypothesisList {
        #[arg(long)]
        status: Option<String>,
    },
    /// M5: 基于指定每日快照重新评估所有活跃研究假设。
    HypothesisEvaluate {
        #[arg(long)]
        snapshot_id: uuid::Uuid,
    },
    /// M4: 从 JSON 协议与样本文件执行轻量化样本外基线检验并封存结果。
    ResearchRun {
        file: std::path::PathBuf,
    },
    /// M4: 直接核对哈希读取已封存的样本外实验摘要与明细（零重算）。
    ResearchShow {
        id: uuid::Uuid,
    },
    /// M4: 导出已封存样本外实验的 Markdown 研究报告。
    ResearchReport {
        id: uuid::Uuid,
    },
    /// M4-D: 从 JSON 文件执行保守日线成交模拟并封存结果（Decimal 账务）。
    SimulateRun {
        file: std::path::PathBuf,
    },
    /// M4-D: 直接核对哈希读取已封存成交模拟结果。
    SimulateShow {
        id: uuid::Uuid,
    },
    /// 历史新闻×K线事件研究：从只读源库批量拉取区间新闻与日K线，完成时点对齐、M4样本外检验与M5每日快照封存。
    EventStudyRun {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        from: chrono::NaiveDate,
        #[arg(long)]
        to: chrono::NaiveDate,
        #[arg(long, default_value = "2025-full-year")]
        study_key: String,
    },
    /// 两段式「消息→板块/概念→板块内6梯队选股」历史对照研究（双轨：财联社公开概念板块 + 申万31官方行业指数）。
    SectorStudyRun {
        #[arg(long, default_value = ".env")]
        env_file: std::path::PathBuf,
        #[arg(long)]
        from: chrono::NaiveDate,
        #[arg(long)]
        to: chrono::NaiveDate,
        #[arg(long, default_value = "2025-two-stage")]
        study_key: String,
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
    if let Command::HistoryRules = &args.command {
        let rules = dx::domain::history_rules::HistoryRules::baseline();
        let episode = dx::domain::episode_contract::EpisodeRules::baseline();
        let state = dx::domain::state_rules::StateRules::history_compatible();
        let outcome = dx::domain::outcome_rules::OutcomeRules::baseline();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "rule_hashes": {
                    "history": rules.content_hash()?, "episode": episode.content_hash()?,
                    "state": state.content_hash()?, "outcome": outcome.content_hash()?,
                },
                "rules": rules, "episode_rules": episode,
                "state_rules": state, "outcome_rules": outcome,
                "build_fingerprint": dx::BUILD_FINGERPRINT,
            }))?
        );
        return Ok(());
    }
    if let Command::OutcomeRules = &args.command {
        let rules = dx::domain::outcome_rules::OutcomeRules::baseline();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "rule_hash": rules.content_hash()?, "rules": rules,
                "build_fingerprint": dx::BUILD_FINGERPRINT
            }))?
        );
        return Ok(());
    }
    if let Command::StateRules { version } = &args.command {
        let rules = dx::domain::state_rules::StateRules::registered(version)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "rule_hash": rules.content_hash()?,
                "rules": rules,
                "build_fingerprint": dx::BUILD_FINGERPRINT
            }))?
        );
        return Ok(());
    }
    if let Command::EpisodeRules = &args.command {
        let rules = dx::domain::episode_contract::EpisodeRules::baseline();
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"rule_hash":rules.content_hash()?,"rules":rules,"build_fingerprint":dx::BUILD_FINGERPRINT})
            )?
        );
        return Ok(());
    }
    if let Command::RoleRules = &args.command {
        println!(
            "{}",
            serde_json::to_string_pretty(&dx::application::roles::role_rules()?)?
        );
        return Ok(());
    }
    if let Command::ExplanationRules = &args.command {
        println!(
            "{}",
            serde_json::to_string_pretty(&dx::application::explanations::explanation_rules()?)?
        );
        return Ok(());
    }
    if let Command::MemberRules = &args.command {
        let rules = dx::domain::member_rules::MemberRules::baseline();
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"rule_hash":rules.content_hash()?,"rules":rules,"numeric_environment":env!("DX_NUMERIC_ENV"),"build_fingerprint":env!("DX_BUILD_FINGERPRINT")})
            )?
        );
        return Ok(());
    }
    if let Command::MarketRules = &args.command {
        use dx::domain::market_rules::{MarketCapabilities, MarketRules, ReturnPolicy};
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"rules":MarketRules::baseline(),"return_policy":ReturnPolicy::source_verified()?,"numeric_environment":env!("DX_NUMERIC_ENV"),"build_fingerprint":env!("DX_BUILD_FINGERPRINT"),"capabilities":MarketCapabilities::observed_daily(true)})
            )?
        );
        return Ok(());
    }
    if let Command::NewsRules = &args.command {
        println!(
            "{}",
            serde_json::to_string_pretty(&dx::domain::news_rules::NewsRules::baseline())?
        );
        return Ok(());
    }
    if let Command::NewsDictionary { env_file } = &args.command {
        use dx::infrastructure::{security_source, source_database};
        let source =
            source_database::connect_readonly(source_database::market_options(env_file)?).await?;
        let result = security_source::current_dictionary(&source).await;
        source.close().await;
        println!("{}", serde_json::to_string_pretty(&result?)?);
        return Ok(());
    }
    if let Command::ReadNews {
        env_file,
        from,
        to,
        as_of,
    } = &args.command
    {
        use dx::{
            domain::news_input::NewsReadRequest,
            infrastructure::{direct_news, source_database},
        };
        let request = NewsReadRequest {
            from: *from,
            to: *to,
            as_of: *as_of,
        };
        request.validate()?;
        let source =
            source_database::connect_readonly(source_database::news_options(env_file)?).await?;
        let result = direct_news::read_window(&source, &request).await;
        source.close().await;
        let result = result?;
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"summary":result.summary,"rejection_sample":result.rejected.iter().take(8).collect::<Vec<_>>()})
            )?
        );
        return Ok(());
    }
    if let Command::ReadMarket {
        env_file,
        from,
        to,
        as_of,
        securities,
    } = &args.command
    {
        use dx::{
            domain::source_read::DailyReadRequest,
            infrastructure::{direct_market, source_database},
        };
        let request = DailyReadRequest {
            from: *from,
            to: *to,
            as_of: *as_of,
            securities: securities
                .as_ref()
                .map(|codes| codes.iter().cloned().collect()),
        };
        direct_market::validate_request(&request)?;
        let source =
            source_database::connect_readonly(source_database::market_options(env_file)?).await?;
        let result = direct_market::read_window(&source, &request).await;
        source.close().await;
        let result = result?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "summary": result.summary,
                "rejection_sample": result.rejected.iter().take(8).collect::<Vec<_>>(),
                "rejection_sample_limit": 8
            }))?
        );
        return Ok(());
    }
    let database_url = args.database_url.ok_or_else(|| {
        anyhow::anyhow!("DATABASE_URL or --database-url is required for this command")
    })?;
    let pool = database::connect(&database_url).await?;
    match args.command {
        Command::MemberRules
        | Command::ExplanationRules
        | Command::RoleRules
        | Command::EpisodeRules
        | Command::StateRules { .. }
        | Command::OutcomeRules
        | Command::HistoryRules => {
            unreachable!("handled before connecting")
        }
        Command::RoleRequest { member_run_id } => {
            use dx::{
                application::member_runs::MemberRepository,
                domain::role_request::{ROLE_VERSION, RoleRequest},
            };
            let store = PgStore::new(pool);
            let run = store.member_run(member_run_id).await?;
            let request = RoleRequest {
                member_run_id,
                context: run.context,
                rule_version: ROLE_VERSION.into(),
            };
            dx::application::roles::query_roles(&store, &request).await?;
            println!("{}", serde_json::to_string_pretty(&request)?);
        }
        Command::Roles { file } => {
            if std::fs::metadata(&file)?.len() > 8192 {
                anyhow::bail!("role request exceeds 8192 byte budget");
            }
            let request = dx::cli::read_json(&file)?;
            let result = dx::application::roles::query_roles(&PgStore::new(pool), &request).await?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::ExplanationRequest {
            report_id,
            security_id,
            evidence_run_ids,
            member_run_ids,
        } => {
            use dx::{
                application::{
                    daily_report::ReportRepository, explanations::ExplanationRepository,
                },
                domain::{
                    daily_report::ReportReadContext,
                    explanation_request::{ExplanationRequest, ExplanationRules},
                },
            };
            let store = PgStore::new(pool);
            let report = store.sealed_report(report_id).await?;
            let request = ExplanationRequest {
                report_id,
                context: ReportReadContext {
                    as_of: report.as_of,
                    mode: report.mode,
                    input_manifest_id: report.input_manifest_id,
                },
                security_id,
                evidence_run_ids,
                member_run_ids,
                rule_version: ExplanationRules::baseline().version,
            }
            .normalized()?;
            tokio::time::timeout(
                std::time::Duration::from_secs(20),
                store.explanation_inputs(&request),
            )
            .await??;
            println!("{}", serde_json::to_string_pretty(&request)?);
        }
        Command::Explain { file } => {
            let request = dx::cli::read_json(&file)?;
            let result =
                dx::application::explanations::explain_security(&PgStore::new(pool), &request)
                    .await?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::MemberRequest {
            intent_key,
            evidence_run_id,
            theme_id,
            freeze_report_id,
            evaluation_report_id,
            previous_member_run_id,
        } => {
            use dx::application::{
                daily_report::ReportRepository, member_inputs::load_member_inputs,
            };
            let store = PgStore::new(pool);
            let evaluation = store.sealed_report(evaluation_report_id).await?;
            let request: dx::domain::member_request::MemberRunRequest = serde_json::from_value(
                serde_json::json!({
                    "intent_key":intent_key,"evidence_run_id":evidence_run_id,"theme_id":theme_id,"freeze_report_id":freeze_report_id,"evaluation_report_id":evaluation_report_id,
                    "previous_member_run_id":previous_member_run_id,"evaluation_context":{"as_of":evaluation.as_of,"mode":evaluation.mode,"input_manifest_id":evaluation.input_manifest_id},
                    "rules":dx::domain::member_rules::MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV")
                }),
            )?;
            load_member_inputs(&store, &request).await?;
            println!("{}", serde_json::to_string_pretty(&request)?);
        }
        Command::StateRequest { file } => {
            use dx::application::state_inputs::StateSourceRepository;
            let request: dx::domain::state_request::StateRunRequest = dx::cli::read_json(&file)?;
            PgStore::new(pool).freeze_state_input(&request).await?;
            println!("{}", serde_json::to_string_pretty(&request)?);
        }
        Command::OutcomeRequest { file } => {
            use dx::application::outcome_inputs::OutcomeSourceRepository;
            let request: dx::domain::outcome_request::OutcomeRunRequest =
                dx::cli::read_json(&file)?;
            PgStore::new(pool).freeze_outcome_input(&request).await?;
            println!("{}", serde_json::to_string_pretty(&request)?);
        }
        Command::HistoryRequest { file } => {
            use dx::application::history_inputs::HistorySourceRepository;
            let request: dx::domain::history_request::HistoryRunRequest =
                dx::cli::read_json(&file)?;
            PgStore::new(pool).freeze_history_input(&request).await?;
            println!("{}", serde_json::to_string_pretty(&request)?);
        }
        Command::History { file, run } => {
            use dx::application::{
                error::AppError,
                history_driver::drive_history,
                history_queries::{HistoryQueryRepository, HistoryViewRequest},
                history_runs::HistoryRepository,
                theme_runs::FrozenEvidenceOnly,
            };
            let request = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let mut job = store.create_history_job(&request).await?;
            let mut drive_error = None;
            if run {
                match drive_history(&store, &FrozenEvidenceOnly, job.id, shutdown_channel()).await {
                    Ok(current) => job = current,
                    Err(error) => drive_error = Some(error),
                }
            }
            // Even interrupted/failed runs expose the last readable durable
            // progress. An unavailable database is explicit, never a full view.
            let progress = match tokio::time::timeout(
                std::time::Duration::from_secs(10),
                store.history_progress(job.id),
            )
            .await
            .unwrap_or(Err(AppError::WorkTimeout))
            {
                Ok(progress) => {
                    job = progress.job.clone();
                    Some(progress)
                }
                Err(error) => {
                    if drive_error.is_none() {
                        drive_error = Some(error);
                    }
                    None
                }
            };
            let view = if job.state == "succeeded" && progress.is_some() {
                let as_of = request
                    .sources
                    .last()
                    .ok_or_else(|| anyhow::anyhow!("history request has no sources"))?
                    .as_of;
                Some(
                    store
                        .history_view(&HistoryViewRequest {
                            parent_id: job.id,
                            through_day: Some(request.sources.len() - 1),
                            as_of,
                        })
                        .await?,
                )
            } else {
                None
            };
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({
                    "job": job, "progress": progress, "view": view,
                    "error": drive_error.as_ref().map(AppError::code),
                }))?
            );
            if let Some(error) = drive_error {
                return Err(error.into());
            }
            if run && job.state != "succeeded" {
                anyhow::bail!("history_not_complete: inspect persistent task progress");
            }
        }
        Command::HistoryStatus { id } => {
            use dx::application::history_runs::HistoryRepository;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).history_progress(id).await?)?
            );
        }
        Command::HistoryCancel { id } => {
            use dx::application::{history_runs::HistoryRepository, m1_worker::M1JobRepository};
            let store = PgStore::new(pool);
            store.history_progress(id).await?;
            store.cancel_m1(id).await?;
            println!(
                "{}",
                serde_json::to_string(&store.history_progress(id).await?)?
            );
        }
        Command::HistoryView { file } => {
            use dx::application::history_queries::HistoryQueryRepository;
            let request = dx::cli::read_json(&file)?;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).history_view(&request).await?)?
            );
        }
        Command::HistoryPage { file } => {
            use dx::application::history_queries::HistoryQueryRepository;
            let request = dx::cli::read_json(&file)?;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).history_page(&request).await?)?
            );
        }
        Command::HistoryDay { file, day } => {
            use dx::application::history_queries::HistoryQueryRepository;
            let context = dx::cli::read_json(&file)?;
            println!(
                "{}",
                serde_json::to_string(
                    &PgStore::new(pool).history_day_detail(&context, day).await?
                )?
            );
        }
        Command::Outcomes { file, run } => {
            use dx::application::{
                m1_worker::{M1JobRepository, run_m1_worker},
                outcome_runs::OutcomeRepository,
                theme_runs::FrozenEvidenceOnly,
            };
            let request = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let mut job = store.create_outcome_job(&request).await?;
            if run && !["succeeded", "failed", "cancelled"].contains(&job.state.as_str()) {
                run_m1_worker(
                    &store,
                    &FrozenEvidenceOnly,
                    shutdown_channel(),
                    true,
                    Some(job.id),
                )
                .await?;
                job = store.m1_job(job.id).await?;
            }
            let result = if job.state == "succeeded" {
                Some(store.outcome_run(job.id).await?)
            } else {
                None
            };
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({"job":job,"result":result}))?
            );
            if run && job.state != "succeeded" {
                anyhow::bail!("outcomes_not_complete: inspect task status");
            }
        }
        Command::OutcomeResult { id, as_of } => {
            let detail =
                dx::application::outcome_runs::read_outcome_detail(&PgStore::new(pool), id, as_of)
                    .await?;
            println!("{}", serde_json::to_string(&detail)?);
        }
        Command::OutcomePage { file } => {
            use dx::application::outcome_queries::OutcomeQueryRepository;
            let request = dx::cli::read_json(&file)?;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).outcome_page(&request).await?)?
            );
        }
        Command::States { file, run } => {
            use dx::application::{
                m1_worker::{M1JobRepository, run_m1_worker},
                state_runs::StateRepository,
                theme_runs::FrozenEvidenceOnly,
            };
            let request = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let mut job = store.create_state_job(&request).await?;
            if run && !["succeeded", "failed", "cancelled"].contains(&job.state.as_str()) {
                run_m1_worker(
                    &store,
                    &FrozenEvidenceOnly,
                    shutdown_channel(),
                    true,
                    Some(job.id),
                )
                .await?;
                job = store.m1_job(job.id).await?;
            }
            let result = if job.state == "succeeded" {
                Some(store.state_run(job.id).await?)
            } else {
                None
            };
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({"job":job,"result":result}))?
            );
            if run && job.state != "succeeded" {
                anyhow::bail!("states_not_complete: inspect task status");
            }
        }
        Command::StateResult { id, as_of } => {
            let result =
                dx::application::state_runs::read_state(&PgStore::new(pool), id, as_of).await?;
            println!("{}", serde_json::to_string(&result)?);
        }
        Command::StatePage { file } => {
            use dx::application::state_queries::StateQueryRepository;
            let request = dx::cli::read_json(&file)?;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).state_page(&request).await?)?
            );
        }
        Command::EpisodeRequest {
            intent_key,
            evidence_run_id,
            previous_run_id,
        } => {
            use dx::application::theme_runs::ThemeRepository;
            let store = PgStore::new(pool);
            let source = store.theme_run(evidence_run_id).await?;
            source.validate_read(&source.context)?;
            let request: dx::domain::episode_request::EpisodeRunRequest = serde_json::from_value(
                serde_json::json!({"intent_key":intent_key,"evidence_run_id":evidence_run_id,"previous_run_id":previous_run_id,"context":source.context}),
            )?;
            request.validate()?;
            println!("{}", serde_json::to_string_pretty(&request)?);
        }
        Command::Episodes { file, run } => {
            use dx::application::{
                episode_runs::EpisodeRepository,
                m1_worker::{M1JobRepository, run_m1_worker},
                theme_runs::FrozenEvidenceOnly,
            };
            let request = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let mut job = store.create_episode_job(&request).await?;
            if run && !["succeeded", "failed", "cancelled"].contains(&job.state.as_str()) {
                run_m1_worker(
                    &store,
                    &FrozenEvidenceOnly,
                    shutdown_channel(),
                    true,
                    Some(job.id),
                )
                .await?;
                job = store.m1_job(job.id).await?;
            }
            let result = if job.state == "succeeded" {
                Some(store.episode_run(job.id).await?)
            } else {
                None
            };
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({"job":job,"result":result}))?
            );
            if run && job.state != "succeeded" {
                anyhow::bail!("episodes_not_complete: inspect task status");
            }
        }
        Command::EpisodeResult { id, as_of } => {
            let result =
                dx::application::episode_runs::read_episode(&PgStore::new(pool), id, as_of).await?;
            println!("{}", serde_json::to_string(&result)?);
        }
        Command::EpisodePage { file } => {
            use dx::application::episode_queries::EpisodeQueryRepository;
            let request = dx::cli::read_json(&file)?;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).episode_page(&request).await?)?
            );
        }
        Command::Members { file, run } => {
            use dx::application::{
                m1_worker::{M1JobRepository, run_m1_worker},
                member_runs::MemberRepository,
                theme_runs::FrozenEvidenceOnly,
            };
            let request = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let mut job = store.create_member_job(&request).await?;
            if run && !["succeeded", "failed", "cancelled"].contains(&job.state.as_str()) {
                run_m1_worker(
                    &store,
                    &FrozenEvidenceOnly,
                    shutdown_channel(),
                    true,
                    Some(job.id),
                )
                .await?;
                job = store.m1_job(job.id).await?;
            }
            let result = if job.state == "succeeded" {
                Some(store.member_run(job.id).await?)
            } else {
                None
            };
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({"job":job,"result":result}))?
            );
            if run && job.state != "succeeded" {
                anyhow::bail!("members_not_complete: inspect M1 task status");
            }
        }
        Command::MemberResult {
            id,
            as_of,
            mode,
            input_manifest_id,
        } => {
            use dx::application::member_runs::MemberRepository;
            let result = PgStore::new(pool).member_run(id).await?;
            result.validate_read(&dx::domain::daily_report::ReportReadContext {
                as_of,
                mode: serde_json::from_value(serde_json::Value::String(mode))?,
                input_manifest_id,
            })?;
            println!("{}", serde_json::to_string(&result)?);
        }
        Command::ThemeLinks { file, run } => {
            use dx::application::{
                m1_worker::{M1JobRepository, run_m1_worker},
                theme_runs::{FrozenEvidenceOnly, ThemeRepository},
            };
            let request = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let mut job = store.create_theme_job(&request).await?;
            if run && !["succeeded", "failed", "cancelled"].contains(&job.state.as_str()) {
                run_m1_worker(
                    &store,
                    &FrozenEvidenceOnly,
                    shutdown_channel(),
                    true,
                    Some(job.id),
                )
                .await?;
                job = store.m1_job(job.id).await?;
            }
            let result = if job.state == "succeeded" {
                Some(store.theme_run(job.id).await?)
            } else {
                None
            };
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({"job":job,"result":result}))?
            );
            if run && job.state != "succeeded" {
                anyhow::bail!("theme_not_complete: inspect M1 task status");
            }
        }
        Command::ThemeResult {
            id,
            as_of,
            mode,
            input_manifest_id,
        } => {
            use dx::application::theme_runs::ThemeRepository;
            let result = PgStore::new(pool).theme_run(id).await?;
            result.validate_read(&dx::domain::daily_report::ReportReadContext {
                as_of,
                mode: serde_json::from_value(serde_json::Value::String(mode))?,
                input_manifest_id,
            })?;
            println!("{}", serde_json::to_string(&result)?);
        }
        Command::Discover {
            file,
            env_file,
            run,
        } => {
            use dx::{
                application::{
                    daily_report::ReportRepository,
                    m1_worker::{M1JobRepository, run_m1_worker},
                },
                infrastructure::direct_sources::DirectSources,
            };
            let request = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let mut job = store.create_report_job(&request).await?;
            if run && !["succeeded", "failed", "cancelled"].contains(&job.state.as_str()) {
                let sources = DirectSources::connect(&env_file).await?;
                let stop = shutdown_channel();
                let result = run_m1_worker(&store, &sources, stop, true, Some(job.id)).await;
                sources.close().await;
                result?;
                job = store.m1_job(job.id).await?;
            }
            let report = if job.state == "succeeded" {
                Some(store.sealed_report(job.id).await?)
            } else {
                None
            };
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({"job":job,"report":report}))?
            );
            if run && job.state != "succeeded" {
                anyhow::bail!("report_not_complete: inspect M1 task status");
            }
        }
        Command::Report {
            id,
            as_of,
            mode,
            input_manifest_id,
        } => {
            use dx::application::daily_report::ReportRepository;
            let report = PgStore::new(pool).sealed_report(id).await?;
            dx::domain::daily_report::ReportReadContext {
                as_of,
                mode: serde_json::from_value(serde_json::Value::String(mode))?,
                input_manifest_id,
            }
            .validate_report(&report)?;
            println!("{}", serde_json::to_string(&report)?);
        }
        Command::MarketDiscover { file, env_file } => {
            use dx::{
                application::market_discovery::discover_market,
                infrastructure::direct_sources::DirectSources,
            };
            let request = dx::cli::read_json(&file)?;
            let sources = DirectSources::connect(&env_file).await?;
            let result = discover_market(&PgStore::new(pool), &sources, request).await;
            sources.close().await;
            println!("{}", serde_json::to_string(&result?)?);
        }
        Command::MarketResult { id } => {
            use dx::application::market_discovery::MarketRepository;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).market_result(id).await?)?
            );
        }
        Command::MarketRules => unreachable!("source-only command handled"),
        Command::NewsDiscover { file, env_file } => {
            use dx::{
                application::news_discovery::discover_news,
                infrastructure::direct_sources::DirectSources,
            };
            let request = dx::cli::read_json(&file)?;
            let sources = DirectSources::connect(&env_file).await?;
            let result = discover_news(&PgStore::new(pool), &sources, request).await;
            sources.close().await;
            println!("{}", serde_json::to_string(&result?)?);
        }
        Command::NewsResult { id } => {
            use dx::application::news_discovery::NewsRepository;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).news_result(id).await?)?
            );
        }
        Command::EventRelation { file } => {
            use dx::application::news_discovery::NewsRepository;
            let request = dx::cli::read_json(&file)?;
            println!("{}", PgStore::new(pool).append_relation(&request).await?);
        }
        Command::EventRelations { event, as_of } => {
            use dx::application::news_discovery::NewsRepository;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).relations(&event, as_of).await?)?
            );
        }
        Command::NewsRules | Command::NewsDictionary { .. } => {
            unreachable!("source-only command handled")
        }
        Command::CaptureInputs {
            file,
            env_file,
            run,
        } => {
            use dx::{
                application::m1_worker::{M1JobRepository, run_m1_worker},
                domain::m1_job::CaptureJobRequest,
                infrastructure::direct_sources::DirectSources,
            };
            let request: CaptureJobRequest = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let mut job = store.create_capture_job(&request).await?;
            if run && !["succeeded", "failed", "cancelled"].contains(&job.state.as_str()) {
                let sources = DirectSources::connect(&env_file).await?;
                let stop = shutdown_channel();
                let result = run_m1_worker(&store, &sources, stop, true, Some(job.id)).await;
                sources.close().await;
                result?;
                job = store.m1_job(job.id).await?;
            }
            println!("{}", serde_json::to_string(&job)?);
            if run && job.state != "succeeded" {
                anyhow::bail!("capture_not_complete: inspect M1 task status");
            }
        }
        Command::M1Status { id } => {
            use dx::application::m1_worker::M1JobRepository;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).m1_job(id).await?)?
            );
        }
        Command::M1Cancel { id } => {
            use dx::application::m1_worker::M1JobRepository;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).cancel_m1(id).await?)?
            );
        }
        Command::M1Worker {
            env_file,
            once,
            job,
        } => {
            use dx::{
                application::m1_worker::run_m1_worker,
                infrastructure::direct_sources::DirectSources,
            };
            let sources = DirectSources::connect(&env_file).await?;
            let stop = shutdown_channel();
            let result = run_m1_worker(&PgStore::new(pool), &sources, stop, once, job).await;
            sources.close().await;
            result?;
        }
        Command::ReadMarket { .. } | Command::ReadNews { .. } => {
            unreachable!("source-only command already handled")
        }
        Command::Migrate => database::MIGRATOR.run(&pool).await?,
        Command::SourceNews {
            env_file,
            from,
            to,
            limit,
            after_batch,
        } => {
            use dx::infrastructure::{news_source, source_database};
            let store = PgStore::new(pool);
            let mut window = news_source::NewsWindow {
                start: from,
                end: to,
                limit,
                after: None,
            };
            window.validate()?;
            if let Some(batch) = after_batch {
                window.after = news_source::resume_cursor(&store, batch, &window).await?;
                window.validate()?;
            }
            let fetched = async {
                let source =
                    source_database::connect_readonly(source_database::news_options(&env_file)?)
                        .await?;
                let result = news_source::fetch_page(&source, &window).await;
                source.close().await;
                result
            }
            .await;
            finish_source_page(&store, fetched, window.empty_page()).await?;
        }
        Command::SourceCalendar { env_file, from, to } => {
            use dx::infrastructure::{calendar_source, source_database};
            let window = calendar_source::CalendarWindow { from, to };
            window.validate()?;
            let fetched = async {
                let source =
                    source_database::connect_readonly(source_database::market_options(&env_file)?)
                        .await?;
                let result = calendar_source::fetch_page(&source, &window).await;
                source.close().await;
                result
            }
            .await;
            finish_source_page(&PgStore::new(pool), fetched, window.empty_page()).await?;
        }
        Command::SourceMarket {
            env_file,
            from,
            to,
            limit,
            after_batch,
        } => {
            use dx::infrastructure::{
                market_capture::CaptureRequest, market_source, source_database,
            };
            let mut request = CaptureRequest {
                from,
                to,
                limit,
                after: None,
            };
            market_source::empty_page(&request)?;
            if let Some(batch) = after_batch {
                market_source::resume(&pool, batch, &mut request).await?;
            }
            let fetched = async {
                let source =
                    source_database::connect_readonly(source_database::market_options(&env_file)?)
                        .await?;
                let result = market_source::fetch_page(&source, &request).await;
                source.close().await;
                result
            }
            .await;
            finish_source_page(
                &PgStore::new(pool),
                fetched,
                market_source::empty_page(&request)?,
            )
            .await?;
        }
        Command::SourceSecurity {
            env_file,
            limit,
            after_batch,
        } => {
            use dx::infrastructure::{security_source, source_database};
            let captured_at: chrono::DateTime<chrono::Utc> =
                sqlx::query_scalar("SELECT clock_timestamp()")
                    .fetch_one(&pool)
                    .await?;
            let store = PgStore::new(pool);
            let mut request = security_source::SecurityPage {
                limit,
                after: None,
                capture_day: captured_at.date_naive(),
            };
            request.validate()?;
            if let Some(batch) = after_batch {
                security_source::resume(&store, batch, &mut request).await?;
            }
            let fetched = async {
                let source =
                    source_database::connect_readonly(source_database::market_options(&env_file)?)
                        .await?;
                let result = security_source::fetch_page(&source, &request).await;
                source.close().await;
                result
            }
            .await;
            finish_source_page(&store, fetched, request.empty_page()).await?;
        }
        Command::Import { file, synthetic } => {
            let page: ImportPage = dx::cli::read_json(&file)?;
            let store = if synthetic {
                PgStore::for_fixtures(pool)
            } else {
                PgStore::new(pool)
            };
            let result = ingest_page(&store, page).await?;
            println!("{}", serde_json::to_string(&result)?);
            if result.quarantined > 0 || result.status == "failed" {
                anyhow::bail!("import_incomplete: inspect structured result");
            }
        }
        Command::Seal { file, synthetic } => {
            let request: SealRequest = dx::cli::read_json(&file)?;
            let store = if synthetic {
                PgStore::for_fixtures(pool)
            } else {
                PgStore::new(pool)
            };
            let dataset = store.seal(request).await?;
            println!("{}", serde_json::to_string(&dataset)?);
        }
        Command::Status { id } => {
            use dx::application::queries::QueryRepository;
            println!(
                "{}",
                serde_json::to_string(&PgStore::new(pool).job_status(id).await?)?
            );
        }
        Command::Cancel { id } => {
            use dx::application::{
                queries::QueryRepository,
                replay::{ControlRepository, JobRepository},
            };
            let store = PgStore::new(pool);
            let current = store.job(id).await?;
            store.cancel(id, current.generation).await?;
            println!("{}", serde_json::to_string(&store.job_status(id).await?)?);
        }
        Command::Worker { once } => {
            run_worker(&PgStore::new(pool), shutdown_channel(), once).await?
        }
        Command::Serve { bind } => {
            let listener = tokio::net::TcpListener::bind(bind).await?;
            let mut stop = shutdown_channel();
            let worker_stop = stop.clone();
            let store = PgStore::new(pool);
            let worker_store = store.clone();
            let worker =
                tokio::spawn(async move { run_worker(&worker_store, worker_stop, false).await });
            axum::serve(listener, dx::api::router(store))
                .with_graceful_shutdown(async move {
                    while !*stop.borrow() {
                        if stop.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .await?;
            worker.await??;
        }
        Command::PipelineRunDay {
            trade_date,
            mode,
            as_of,
        } => {
            use dx::{
                application::m5_pipeline::M5Repository,
                domain::{m5_snapshot::PublishSnapshotRequest, time::Mode},
            };
            let parsed_mode: Mode = serde_json::from_value(serde_json::Value::String(mode))?;
            let store = PgStore::new(pool);
            let res = store
                .publish_daily_snapshot(&PublishSnapshotRequest {
                    trade_date,
                    mode: parsed_mode,
                    as_of,
                    report_id: None,
                    evidence_run_id: None,
                    episode_run_id: None,
                    state_run_ids: None,
                    outcome_run_ids: None,
                    pipeline_job_id: None,
                })
                .await?;
            println!("{}", serde_json::to_string_pretty(&res)?);
        }
        Command::PipelineCatchUp { from, to, mode } => {
            use dx::{application::m5_pipeline::M5Repository, domain::time::Mode};
            let parsed_mode: Mode = serde_json::from_value(serde_json::Value::String(mode))?;
            let store = PgStore::new(pool);
            let res = store.catch_up_snapshots(from, to, parsed_mode).await?;
            println!("{}", serde_json::to_string_pretty(&res)?);
        }
        Command::PipelineVerifyReplay {
            snapshot_id,
            replay_snapshot_id,
            notes,
        } => {
            use dx::application::m5_pipeline::M5Repository;
            let store = PgStore::new(pool);
            let obs = store
                .verify_replay_parity(snapshot_id, replay_snapshot_id, &notes)
                .await?;
            println!("{}", serde_json::to_string_pretty(&obs)?);
        }
        Command::HypothesisCreate { file } => {
            use dx::{
                application::m5_pipeline::M5Repository,
                domain::m5_hypothesis::CreateHypothesisRequest,
            };
            let req: CreateHypothesisRequest = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let hyp = store.create_hypothesis(&req).await?;
            println!("{}", serde_json::to_string_pretty(&hyp)?);
        }
        Command::HypothesisList { status } => {
            use dx::{
                application::m5_pipeline::M5Repository, domain::m5_hypothesis::HypothesisStatus,
            };
            let st = status.as_deref().map(HypothesisStatus::parse).transpose()?;
            let store = PgStore::new(pool);
            let list = store.list_hypotheses(st, None, None).await?;
            println!("{}", serde_json::to_string_pretty(&list)?);
        }
        Command::HypothesisEvaluate { snapshot_id } => {
            use dx::application::m5_pipeline::M5Repository;
            let store = PgStore::new(pool);
            let (evals, changes) = store.evaluate_hypotheses_for_snapshot(snapshot_id).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "evaluations": evals,
                    "changes": changes,
                }))?
            );
        }
        Command::ResearchRun { file } => {
            use dx::{
                application::m4_research::M4Repository, domain::m4_validation::ExperimentRunRequest,
            };
            let req: ExperimentRunRequest = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let exp = store.run_research_experiment(&req).await?;
            println!("{}", serde_json::to_string_pretty(&exp)?);
        }
        Command::ResearchShow { id } => {
            use dx::application::m4_research::M4Repository;
            let store = PgStore::new(pool);
            let exp = store.get_research_experiment(id).await?;
            println!("{}", serde_json::to_string_pretty(&exp)?);
        }
        Command::ResearchReport { id } => {
            use dx::{
                application::m4_research::M4Repository,
                domain::m4_validation::render_markdown_report,
            };
            let store = PgStore::new(pool);
            let exp = store.get_research_experiment(id).await?;
            print!("{}", render_markdown_report(&exp));
        }
        Command::SimulateRun { file } => {
            use dx::{
                domain::m4_execution::SimulationRequest,
                infrastructure::m4_execution::M4ExecutionRepository,
            };
            let req: SimulationRequest = dx::cli::read_json(&file)?;
            let store = PgStore::new(pool);
            let sim = store.run_simulation(&req).await?;
            println!("{}", serde_json::to_string_pretty(&sim)?);
        }
        Command::SimulateShow { id } => {
            use dx::infrastructure::m4_execution::M4ExecutionRepository;
            let store = PgStore::new(pool);
            let sim = store.get_simulation(id).await?;
            println!("{}", serde_json::to_string_pretty(&sim)?);
        }
        Command::EventStudyRun {
            env_file,
            from,
            to,
            study_key,
        } => {
            let store = PgStore::new(pool);
            let res = store
                .run_historical_event_study(&env_file, &study_key, from, to)
                .await?;
            println!("{}", serde_json::to_string_pretty(&res)?);
        }
        Command::SectorStudyRun {
            env_file,
            from,
            to,
            study_key,
        } => {
            let store = PgStore::new(pool);
            let res = store
                .run_historical_sector_study(&env_file, &study_key, from, to)
                .await?;
            println!("{}", serde_json::to_string_pretty(&res)?);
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

async fn finish_source_page(
    store: &PgStore,
    fetched: dx::application::error::Result<ImportPage>,
    mut empty: ImportPage,
) -> anyhow::Result<()> {
    let page = match fetched {
        Ok(page) => page,
        Err(error) => {
            let code = if error.retryable() {
                "transport"
            } else {
                match error.code() {
                    "capacity_exceeded" => "capacity_exceeded",
                    "invalid_schema" => "invalid_schema",
                    _ => "capability_missing",
                }
            };
            empty.collection_error = Some(code.into());
            empty
        }
    };
    let result = ingest_page(store, page).await?;
    println!("{}", serde_json::to_string(&result)?);
    if result.status == "failed" || result.quarantined > 0 {
        anyhow::bail!("source_import_incomplete: inspect structured batch result");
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
