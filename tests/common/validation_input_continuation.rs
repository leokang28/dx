//! Resume original published input progress across real, independent read sessions.
use dx::{
    application::{
        error::{AppError, Result},
        validation_dependencies::ValidationDependencySource,
        validation_input_restoration::{ValidationSavedInputPage, ValidationSavedInputReader},
        validation_published_inputs::{
            RestoredValidationPublicationPrefix, ValidationInputPublicationRestoration,
            ValidationPublishedInputContinuation, ValidationPublishedInputReader,
            ValidationPublishedInputRepository,
        },
        validation_statistics_encoding::ValidationStatisticsEncoding,
    },
    infrastructure::facts::PgStore,
};
use uuid::Uuid;

pub(crate) async fn verify(
    store: &PgStore,
    id: Uuid,
    source_index: usize,
    encoding: &ValidationStatisticsEncoding,
    pages: usize,
    reserved: usize,
) -> Result<()> {
    let mut continuation: Option<ValidationPublishedInputContinuation> = None;
    let mut stale: Option<ValidationSavedInputPage> = None;
    let mut previous_bytes = 17;
    let mut previous_visits = encoding.reference_visits();
    // Detach before the first page, after each original page, and finish in a new
    // session. Even zero pages must resume the actual, already published scan.
    for step in 0..pages + 2 {
        let owned = continuation
            .as_ref()
            .map_or(Ok(0), |c| c.retained_bytes())?;
        let stale_bytes = stale.as_ref().map_or(0, |p| p.retained_bytes());
        let held = reserved + owned + stale_bytes;
        let mut query = super::query(id, source_index, encoding);
        query.statistics.reserved_bytes = held;
        query.statistics.previous_source_bytes = previous_bytes;
        query.statistics.previous_visits = previous_visits;
        let reader = store.published_validation_inputs(query, &|| Ok(())).await?;
        {
            let check = || reader.check();
            let inputs = reader.inputs();
            let source = inputs.source(encoding.retained_bytes() + held, &check)?;
            let deps =
                ValidationDependencySource::bind(&source, inputs.original().research(), 0, &check)?;
            let mut restore = if let Some(cursor) = continuation.take() {
                assert_eq!(cursor.accepted_pages(), step - 1);
                cursor.resume(&reader, &source, &deps, 0, &check)?
            } else {
                assert_eq!(step, 0);
                ValidationInputPublicationRestoration::new(
                    inputs,
                    reader.saved(),
                    reader.publication(),
                    &source,
                    &deps,
                    0,
                    &check,
                )?
            };
            if let Some(old_page) = stale.take() {
                assert_eq!(restore.accepted_pages(), 1);
                let error = restore.accept(&old_page, 0, &check).unwrap_err();
                assert!(matches!(error, AppError::Domain(ref d)
                    if d.field == "validation_saved_input_session"));
                assert_eq!(restore.accepted_pages(), 1);
            }
            let workspace =
                source.retained_bytes() + deps.retained_bytes() + restore.retained_bytes();
            if step == pages + 1 {
                let raw = reader.scan(workspace).await?;
                let RestoredValidationPublicationPrefix::Complete(scan) =
                    restore.finish(raw.as_ref(), 0, &check)?
                else {
                    panic!("a resumed complete original directory must restore its actual scan");
                };
                assert_eq!(scan.prepared().scan().pages(), pages);
                assert_eq!(
                    scan.prepared().scan().original_counts(),
                    &inputs.original().origin().view().original.counts
                );
                assert_eq!(
                    Some(scan.recorded_at()),
                    reader.publication().scan_recorded_at()
                );
            } else {
                if step > 0 {
                    let ordinal = step - 1;
                    assert_eq!(restore.accepted_pages(), ordinal);
                    let raw = reader.page(ordinal, workspace).await?;
                    let page = restore.accept(&raw, 0, &check)?;
                    let receipt = &reader.statistics().receipts()[page.unit_ordinal().unwrap()];
                    assert!(page.published());
                    assert_eq!(page.prepared().evaluation().ordinal(), ordinal);
                    assert_eq!(page.prepared().content_hash(), receipt.result_hash());
                    assert_eq!(page.generation(), Some(receipt.generation()));
                    assert!(page.recorded_at().unwrap() <= reader.saved().read_at());
                }
                // The four-row second page of the existing 132-row fixture has
                // the correct next ordinal but belongs to the old read session.
                if step == 1 && pages == 2 {
                    stale = Some(reader.page(1, workspace).await?);
                }
                let cursor = restore
                    .into_continuation(stale.as_ref().map_or(0, |p| p.retained_bytes()), &check)?;
                assert_eq!(cursor.accepted_pages(), step);
                continuation = Some(cursor);
            }
        }
        let usage = reader.close().await?;
        assert!(usage.source_bytes > previous_bytes);
        assert!(usage.reference_visits > previous_visits);
        previous_bytes = usage.source_bytes;
        previous_visits = usage.reference_visits;
    }
    assert!(continuation.is_none());
    assert!(stale.is_none());
    eprintln!(
        "published input continuation: {pages} original pages, separate sessions, complete original counts/body/clock and cumulative reads retained"
    );
    Ok(())
}
