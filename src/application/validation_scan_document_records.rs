use super::*;

pub(super) fn verify(
    content: &Value,
    context: &ValidationScanDocumentContext<'_>,
    source_counts: [usize; 3],
    use_counts: [usize; 4],
    cutoff: DateTime<Utc>,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let records = array(&content["records"])?;
    let ledger = context.ledger.content();
    let uses = array(&ledger["uses"])?;
    let sources = array(&ledger["sources"])?;
    if use_counts.iter().sum::<usize>() != records.len() || records.len() != uses.len() {
        return Err(conflict("validation_scan_document_records").into());
    }
    for (n, (record, saved)) in records.iter().zip(uses).enumerate() {
        tick(visits, 1, check)?;
        keys(
            record,
            &[
                "origin",
                "job_id",
                "evidence_unit",
                "certainty",
                "facts",
                "physical_rows",
                "label_counts",
                "eligible_rows",
                "scope_rows",
                "used_rows",
                "overlap_physical_rows",
                "observations",
                "unknown_reason",
            ],
        )?;
        let section = if n < use_counts[0] {
            0
        } else if n < use_counts[0] + use_counts[1] {
            1
        } else if n < use_counts[0] + use_counts[1] + use_counts[2] {
            2
        } else {
            3
        };
        let (source_section, source_index) = origin(
            &record["origin"],
            section,
            n - use_counts[..section].iter().sum::<usize>(),
            context,
        )?;
        if source_index >= source_counts[source_section] {
            return Err(conflict("validation_scan_document_coordinate").into());
        }
        let flat = source_counts[..source_section].iter().sum::<usize>() + source_index;
        if number(&saved["source_index"])? != flat
            || record["job_id"] != sources[flat]["job_id"]
            || record["evidence_unit"] != saved["evidence_unit"]
            || record["facts"] != saved["facts"]
            || record["unknown_reason"] != saved["unknown_reason"]
            || (section == 2) != !saved["reservation_job_id"].is_null()
        {
            return Err(conflict("validation_scan_document_record_ledger").into());
        }
        let overlap = array(&record["observations"])?;
        let old_overlap = array(&saved["observations"])?;
        if overlap.len() != old_overlap.len() {
            return Err(conflict("validation_scan_document_overlap").into());
        }
        for (a, b) in overlap.iter().zip(old_overlap) {
            tick(visits, 1, check)?;
            if a != b {
                return Err(conflict("validation_scan_document_overlap").into());
            }
        }
        for field in [
            "physical_rows",
            "eligible_rows",
            "scope_rows",
            "used_rows",
            "overlap_physical_rows",
        ] {
            optional_count(&record[field])?;
        }
        if !record["label_counts"].is_null() {
            let labels = array(&record["label_counts"])?;
            if labels.len() != 3 {
                return Err(conflict("validation_scan_document_labels").into());
            }
            for value in labels {
                number(value)?;
            }
        }
        let certainty = string(&record["certainty"])?;
        let used = optional_time(&record["facts"]["used_at"])?;
        let kind = string(&record["facts"]["kind"])?;
        if !matches!(
            certainty,
            "confirmed" | "not_executed" | "possible" | "unknown"
        ) || (certainty == "confirmed" && (used.is_none() || kind == "unknown_use"))
            || (certainty == "not_executed"
                && (!overlap.is_empty() || optional_count(&record["used_rows"])? != Some(0)))
            || (matches!(certainty, "possible" | "unknown")
                && (used.is_some() || kind != "unknown_use" || !record["facts"]["owner"].is_null()))
            || used.is_some_and(|at| at > cutoff)
        {
            return Err(conflict("validation_scan_document_certainty").into());
        }
    }
    Ok(())
}
fn origin(
    v: &Value,
    section: usize,
    position: usize,
    context: &ValidationScanDocumentContext<'_>,
) -> Result<(usize, usize)> {
    match string(&v["kind"])? {
        "research" | "comparison" => {
            keys(v, &["kind", "source_index", "use_index"])?;
            let s = if v["kind"] == "research" { 0 } else { 1 };
            if section != s || number(&v["use_index"])? != position {
                return Err(conflict("validation_scan_document_coordinate").into());
            }
            Ok((s, number(&v["source_index"])?))
        }
        "reservation" => {
            keys(v, &["kind", "source_index"])?;
            if section != 2 {
                return Err(conflict("validation_scan_document_coordinate").into());
            }
            Ok((2, number(&v["source_index"])?))
        }
        "gap" => {
            keys(v, &["kind", "origin"])?;
            if section != 3 {
                return Err(conflict("validation_scan_document_coordinate").into());
            }
            let g = &v["origin"];
            match string(&g["kind"])? {
                "research_execution_or_read" | "comparison_execution_or_read" => {
                    keys(g, &["kind", "source_index"])?;
                    Ok((
                        if g["kind"] == "research_execution_or_read" {
                            0
                        } else {
                            1
                        },
                        number(&g["source_index"])?,
                    ))
                }
                "unverified_recorded_use" | "recorded_incomplete_reason" => {
                    let field = if g["kind"] == "unverified_recorded_use" {
                        "use_index"
                    } else {
                        "reason_index"
                    };
                    keys(g, &["kind", "reservation_index", field])?;
                    let n = number(&g["reservation_index"])?;
                    let old = context
                        .prior
                        .get(n)
                        .ok_or_else(|| conflict("validation_scan_document_prior"))?
                        .ledger
                        .content();
                    let values = array(
                        &old[if field == "use_index" {
                            "uses"
                        } else {
                            "incomplete_reasons"
                        }],
                    )?;
                    if number(&g[field])? >= values.len() {
                        return Err(conflict("validation_scan_document_coordinate").into());
                    }
                    Ok((2, n))
                }
                _ => Err(conflict("validation_scan_document_origin").into()),
            }
        }
        _ => Err(conflict("validation_scan_document_origin").into()),
    }
}
