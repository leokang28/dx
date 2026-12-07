//! Independently re-read the business window and verify saved excerpt offsets.
use dx::{
    domain::{news_input::NewsReadRequest, news_result::NewsRunResult},
    infrastructure::{direct_news, source_database},
};
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    anyhow::ensure!(args.len() == 2, "usage: m1_news_evidence <result.json>");
    let result: NewsRunResult = dx::cli::read_json(std::path::Path::new(&args[1]))?;
    let request = NewsReadRequest {
        from: "2026-11-15T16:00:00Z".parse()?,
        to: "2026-11-16T16:00:00Z".parse()?,
        as_of: result.run.as_of,
    };
    let pool = source_database::connect_readonly(source_database::news_options(
        std::path::Path::new(".env"),
    )?)
    .await?;
    let read = direct_news::read_window(&pool, &request).await?;
    pool.close().await;
    let articles = read
        .accepted
        .into_iter()
        .map(|a| (a.article.public_id.clone(), a))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut snippets = 0;
    for candidate in &result.candidates {
        let a = &articles[&candidate.anchor.public_id];
        anyhow::ensure!(
            a.reference.source_content_hash == candidate.anchor.source_content_hash,
            "source business content changed"
        );
        for fact in &candidate.content.facts {
            anyhow::ensure!(
                fact.quote_span.text(&a.article)? == fact.quote,
                "saved excerpt differs from source span"
            );
            snippets += 1;
        }
    }
    println!(
        "{}",
        serde_json::json!({"anchors_checked":result.candidates.len(),"snippets_checked":snippets,"source_hashes_verified":true})
    );
    Ok(())
}
