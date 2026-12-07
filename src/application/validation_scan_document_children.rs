use super::*;

pub(super) fn verify_prior(
    content: &Value,
    context: &ValidationScanDocumentContext<'_>,
    counts: [usize; 3],
    cutoff: DateTime<Utc>,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let prior = array(&content["prior_ledgers"])?;
    if prior.len() != counts[2] || prior.len() != context.prior.len() {
        return Err(conflict("validation_scan_document_prior").into());
    }
    let sources = array(&context.ledger.content()["sources"])?;
    for (n, (saved, old)) in prior.iter().zip(context.prior).enumerate() {
        tick(visits, 1, check)?;
        keys(saved, &["source_index", "job_id", "content_hash"])?;
        let flat = counts[0] + counts[1] + n;
        let body = old.ledger.content();
        if number(&saved["source_index"])? != flat
            || saved["job_id"] != sources[flat]["job_id"]
            || saved["job_id"] != body["identity"]["protocol_id"]
            || saved["content_hash"] != body["content_hash"]
            || id(&saved["job_id"])? == context.children.protocol_id()
            || old.first_evaluation_at > cutoff
            || time(&sources[flat]["registered_at"])? > old.first_evaluation_at
        {
            return Err(conflict("validation_scan_document_prior").into());
        }
    }
    Ok(())
}

pub(super) fn verify_relations(
    content: &Value,
    context: &ValidationScanDocumentContext<'_>,
    sources_by_id: &BTreeMap<Uuid, usize>,
    cutoff: DateTime<Utc>,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let relations = array(&content["child_relations"])?;
    let mut expected = context.children.reservations().len();
    for prior in context.prior {
        expected = budget(
            ValidationRules::baseline().maximum_total_samples,
            &[expected, array(&prior.ledger.content()["children"])?.len()],
        )?;
    }
    if expected != relations.len() {
        return Err(conflict("validation_scan_document_relations").into());
    }
    let mut cursor = 0;
    for old in context.prior {
        let body = old.ledger.content();
        let parent = id(&body["identity"]["protocol_id"])?;
        for child in array(&body["children"])? {
            relation(
                &relations[cursor],
                ExpectedChild {
                    parent,
                    index: number(&child["source_ordinal"])?,
                    kind: string(&child["kind"])?,
                    intent: string(&child["intent_key"])?,
                    reserved: time(&child["original_reserved_at"])?,
                    holdout: Some(old.first_evaluation_at),
                },
                context,
                sources_by_id,
                cutoff,
                visits,
                check,
            )?;
            cursor += 1;
        }
    }
    for child in context.children.reservations() {
        relation(
            &relations[cursor],
            ExpectedChild {
                parent: context.children.protocol_id(),
                index: child.source_ordinal(),
                kind: child.kind(),
                intent: child.intent_key(),
                reserved: child.reserved_at(),
                holdout: None,
            },
            context,
            sources_by_id,
            cutoff,
            visits,
            check,
        )?;
        cursor += 1;
    }
    Ok(())
}
// Complete original declaration coordinate. Current state and later publications are absent.
struct ExpectedChild<'a> {
    parent: Uuid,
    index: usize,
    kind: &'a str,
    intent: &'a str,
    reserved: DateTime<Utc>,
    holdout: Option<DateTime<Utc>>,
}
fn relation(
    value: &Value,
    expected: ExpectedChild<'_>,
    context: &ValidationScanDocumentContext<'_>,
    sources_by_id: &BTreeMap<Uuid, usize>,
    cutoff: DateTime<Utc>,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let ExpectedChild {
        parent,
        index,
        kind,
        intent,
        reserved,
        holdout,
    } = expected;
    tick(
        visits,
        1 + sources_by_id.len().checked_ilog2().unwrap_or(0) as usize,
        check,
    )?;
    keys(
        value,
        &[
            "protocol_id",
            "source_index",
            "kind",
            "intent_key",
            "original_reserved_at",
            "holdout_reserved_at",
            "job_id",
            "registered_at",
            "first_result_at",
            "issues",
            "execution_ownership_attested",
        ],
    )?;
    if id(&value["protocol_id"])? != parent
        || number(&value["source_index"])? != index
        || value["kind"] != kind
        || value["intent_key"] != intent
        || time(&value["original_reserved_at"])? != reserved
        || optional_time(&value["holdout_reserved_at"])? != holdout
        || reserved > cutoff
        || value["execution_ownership_attested"] != false
    {
        return Err(conflict("validation_scan_document_relation").into());
    }
    let issues = array(&value["issues"])?;
    if issues.len() > 9 {
        return Err(conflict("validation_scan_document_issues").into());
    }
    let mut seen = 0u16;
    let names = [
        "not_registered",
        "build_mismatch",
        "request_mismatch",
        "source_mismatch",
        "original_research_mismatch",
        "before_child_reservation",
        "before_holdout_reservation",
        "holdout_not_reserved",
        "first_result_unavailable",
    ];
    for issue in issues {
        tick(visits, 1, check)?;
        let n = names
            .iter()
            .position(|s| Some(*s) == issue.as_str())
            .ok_or_else(|| conflict("validation_scan_document_issues"))?;
        if seen & (1 << n) != 0 {
            return Err(conflict("validation_scan_document_issues").into());
        }
        seen |= 1 << n;
    }
    let has = |n: usize| seen & (1 << n) != 0;
    if has(7) != holdout.is_none() {
        return Err(conflict("validation_scan_document_issues").into());
    }
    if value["job_id"].is_null() {
        if !value["registered_at"].is_null()
            || !value["first_result_at"].is_null()
            || !has(0)
            || seen & !((1 << 0) | (1 << 7)) != 0
        {
            return Err(conflict("validation_scan_document_missing_child").into());
        }
    } else {
        let source_index = sources_by_id
            .get(&id(&value["job_id"])?)
            .ok_or_else(|| conflict("validation_scan_document_child_source"))?;
        let source = &array(&context.ledger.content()["sources"])?[*source_index];
        let at = time(&value["registered_at"])?;
        let first = optional_time(&value["first_result_at"])?;
        let original_first = array(&source["publications"])?
            .first()
            .map(|r| time(&r["committed_at"]))
            .transpose()?;
        if source["job_kind"] != kind
            || at != time(&source["registered_at"])?
            || first != original_first
            || at > cutoff
            || first.is_some_and(|t| t < at || t > cutoff)
            || has(0)
            || has(8) != first.is_none()
            || has(5) != (at < reserved)
            || has(6) != holdout.is_some_and(|h| at < h)
        {
            return Err(conflict("validation_scan_document_child_source").into());
        }
    }
    Ok(())
}
