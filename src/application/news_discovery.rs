//! News discovery keeps source reads outside target transactions.
use super::{
    direct_inputs::*,
    error::{AppError, Result},
};
use crate::domain::{
    direct_inputs::{InputKey, InputScope},
    error::DomainError,
    news_events::discover,
    news_result::*,
    news_similarity::{SimilarityResult, map_candidates, suggestions},
    news_text::ArticleObservation,
    time::Mode,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

pub trait NewsRepository: DirectInputRepository {
    fn create_news_run(
        &self,
        request: &NewsRunRequest,
    ) -> impl Future<Output = Result<NewsRun>> + Send;
    fn stage_articles(
        &self,
        run: Uuid,
        articles: &[ArticleObservation],
    ) -> impl Future<Output = Result<()>> + Send;
    fn stage_candidate(
        &self,
        run: Uuid,
        stage: CandidateStage<'_>,
    ) -> impl Future<Output = Result<String>> + Send;
    fn seal_news_run(
        &self,
        run: Uuid,
        similarity: &SimilarityResult,
    ) -> impl Future<Output = Result<NewsRunResult>> + Send;
    fn news_result(&self, run: Uuid) -> impl Future<Output = Result<NewsRunResult>> + Send;
    fn append_relation(
        &self,
        relation: &EventRelationRequest,
    ) -> impl Future<Output = Result<Uuid>> + Send;
    fn relations(
        &self,
        event: &str,
        as_of: DateTime<Utc>,
    ) -> impl Future<Output = Result<Vec<EventRelationRequest>>> + Send;
}

pub async fn read_news_input(
    store: &impl DirectInputRepository,
    sources: &impl DirectSource,
    request: &NewsRunRequest,
) -> Result<Vec<ArticleObservation>> {
    let manifest = store.manifest(request.input_manifest_id).await?;
    if !manifest.sealed
        || manifest.plan.as_of != request.as_of
        || manifest.plan.mode != request.mode
    {
        return Err(DomainError::new(
            "context_conflict",
            "input",
            "sealed matching news context required",
        )
        .into());
    }
    let mut input = Vec::new();
    let mut bytes = 0usize;
    for (ordinal, scope) in manifest.plan.units.iter().enumerate() {
        if !matches!(scope, InputScope::News(_)) {
            continue;
        }
        let unit = store
            .sealed_unit(manifest.id, ordinal)
            .await?
            .ok_or(AppError::NotFound)?;
        let SourceValues::News(articles) = sources.reread(&unit).await? else {
            return Err(DomainError::invalid("source", "unexpected source type").into());
        };
        let ordinals = unit
            .capture
            .members
            .iter()
            .enumerate()
            .filter_map(|(i, m)| match &m.key {
                InputKey::News(k) if m.rejection.is_none() => Some((k.clone(), i)),
                _ => None,
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        for article in articles {
            bytes = bytes
                .checked_add(
                    article.article.title.as_ref().map_or(0, String::len)
                        + article.article.content.as_ref().map_or(0, String::len),
                )
                .ok_or_else(|| DomainError::invalid("input", "size overflow"))?;
            if bytes > 128 * 1024 * 1024 || input.len() >= 700_000 {
                return Err(DomainError::new(
                    "capacity_exceeded",
                    "news",
                    "run input exceeds 128 MiB or 700000 articles",
                )
                .into());
            }
            let first_read_at = unit.capture.metadata.first_read_at;
            let eligible_at = if request.mode == Mode::StrictLive {
                first_read_at.max(article.article.published_at)
            } else {
                article.article.published_at
            };
            if eligible_at > request.as_of {
                return Err(DomainError::invalid("as_of", "future article evidence").into());
            }
            input.push(ArticleObservation {
                input_unit_id: unit.id,
                member_ordinal: *ordinals
                    .get(&article.reference.key)
                    .ok_or_else(|| DomainError::invalid("source", "unlisted article"))?,
                first_read_at,
                eligible_at,
                reference: article.reference,
                article: article.article,
            });
        }
    }
    Ok(input)
}

pub async fn prepare_news(
    store: &impl NewsRepository,
    sources: &impl DirectSource,
    request: NewsRunRequest,
) -> Result<(NewsRun, SimilarityResult)> {
    let run = store.create_news_run(&request).await?;
    if run.sealed {
        let saved = store.news_result(run.id).await?;
        return Ok((saved.run, saved.similarities));
    }
    let input = read_news_input(store, sources, &request).await?;
    let (input, candidates, mut similarity) = tokio::task::spawn_blocking(move || {
        let candidates = map_candidates(
            &input,
            discover(&input, &request.rules)?,
            &request.dictionary,
            request.mode,
            request.as_of,
        )?;
        let similarity = suggestions(&input, &candidates, &request.rules)?;
        Ok::<_, DomainError>((input, candidates, similarity))
    })
    .await
    .map_err(|_| {
        DomainError::new(
            "computation_failed",
            "news",
            "news computation did not finish",
        )
    })??;
    for page in input.chunks(1024) {
        store.stage_articles(run.id, page).await?;
    }
    let mut ids = std::collections::BTreeMap::new();
    for (ordinal, candidate) in candidates.iter().enumerate() {
        let content = CandidateContent::from_candidate(candidate, &input)?;
        let id = store
            .stage_candidate(
                run.id,
                CandidateStage {
                    ordinal,
                    candidate: &candidate.candidate,
                    content: &content,
                    observations: &input,
                },
            )
            .await?;
        ids.insert(candidate.candidate.proposed_event_id.clone(), id);
    }
    for s in &mut similarity.suggestions {
        s.left = ids
            .get(&s.left)
            .ok_or_else(|| DomainError::invalid("similarity", "unknown left event"))?
            .clone();
        s.right = ids
            .get(&s.right)
            .ok_or_else(|| DomainError::invalid("similarity", "unknown right event"))?
            .clone();
    }
    similarity
        .suggestions
        .sort_by(|a, b| (&a.left, &a.right).cmp(&(&b.left, &b.right)));
    Ok((run, similarity))
}

pub async fn discover_news(
    store: &impl NewsRepository,
    sources: &impl DirectSource,
    request: NewsRunRequest,
) -> Result<NewsRunResult> {
    let (run, similarity) = prepare_news(store, sources, request).await?;
    store.seal_news_run(run.id, &similarity).await
}
