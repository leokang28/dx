use super::*;
use crate::domain::{
    explanation_inputs::tests::{fixture, member},
    explanation_score::tests::state,
    member_pools::{Confirmation, ConfirmationBasis},
    member_state::MemberRole,
    theme_evidence::{ThemeEvidenceRef, ThemeOrigin},
    theme_result::{ThemeLinkRow, ThemeObservation, ThemeObservationRow},
};
fn report_summary(result: &ExplanationResult) -> String {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut child = Command::new("jq")
        .args(["-r", "-f", "scripts/explanation-summary.jq"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(result).unwrap())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
#[test]
fn ten_competing_sources_keep_ties_and_overlaps_without_forced_attribution() {
    let (mut request, mut input) = fixture();
    let mut source = input.sources[0].clone();
    source.links.clear();
    source.observations.clear();
    source.discovery.clear();
    for i in 0..10 {
        let mut o = input.sources[0].observations[0].content.clone();
        if let ThemeObservation::News { observation, .. } = &mut o {
            observation.origin = ThemeOrigin::NewsEvent {
                event_id: format!("{i:064x}"),
            };
            observation.candidate_ordinal = i;
        }
        let o = ThemeObservationRow::new(o).unwrap();
        let mut e = input.sources[0].links[0].evidence.clone();
        e.origin = o.content.origin().clone();
        if let ThemeEvidenceRef::News {
            candidate_ordinal, ..
        } = &mut e.evidence
        {
            *candidate_ordinal = i;
        }
        let l = ThemeLinkRow::new(&o, e).unwrap();
        source.discovery.insert(
            o.theme_id.clone(),
            ["000001.SZ", "000002.SZ", "000003.SZ", "000004.SZ"]
                .map(str::to_owned)
                .into_iter()
                .collect(),
        );
        source.observations.push(o);
        source.links.push(l);
    }
    input.sources = vec![source];
    let unknown = explain(&request, &input, "synthetic-build").unwrap();
    assert_eq!(unknown.explanations.len(), 10);
    assert_eq!(unknown.overlaps.len(), 45);
    assert_eq!(unknown.status, "unknown");
    assert!(unknown.explanations.iter().all(|e| e.rank == 1));
    for i in 0..2 {
        let mut m = member(&request, &input);
        m.run_id = Uuid::from_u128(40 + i as u128);
        m.theme_id = input.sources[0].observations[i].theme_id.clone();
        let mut s = state(&request);
        s.membership = MemberRole::Responsive;
        s.valid_from = Some(request.context.as_of);
        s.confirmations = vec![Confirmation {
            confirmed_at: request.context.as_of,
            basis: ConfirmationBasis::Responsive {
                validation_hash: "a".repeat(64),
                session_date: input.report.session_date,
            },
        }];
        m.member = Some(s);
        request.member_run_ids.push(m.run_id);
        input.members.push(m);
    }
    let output = explain(&request, &input, "synthetic-build").unwrap();
    assert_eq!(output.status, "unresolved_overlap");
    assert_eq!(output.causal_status, "unidentified");
    assert_eq!(output.explanations[0].rank, output.explanations[1].rank);
    let summary = report_summary(&output);
    assert!(summary.contains("受支持来源高度重叠，目前无法区分其作用"));
    assert_eq!(
        summary
            .lines()
            .filter(|line| line.starts_with("| 1 |"))
            .count(),
        2
    );
    assert_eq!(
        summary
            .lines()
            .filter(|line| line.starts_with("### "))
            .count(),
        10
    );
    assert!(summary.contains("正式相对强度：unknown"));
    input.sources[0].links.reverse();
    input.sources[0].observations.reverse();
    input.members.reverse();
    request.member_run_ids.reverse();
    assert_eq!(
        output.content_hash,
        explain(&request, &input, "synthetic-build")
            .unwrap()
            .content_hash
    );
    let keep = output.explanations[0].theme_id.clone();
    input.sources[0]
        .discovery
        .get_mut(&keep)
        .unwrap()
        .retain(|c| c == "000001.SZ");
    let multiple = explain(&request, &input, "synthetic-build").unwrap();
    assert_eq!(multiple.status, "multiple_candidates");
    assert!(report_summary(&multiple).contains("有多个受支持候选，保留并列解释"));
    input.members.pop();
    request.member_run_ids.pop();
    let single = explain(&request, &input, "synthetic-build").unwrap();
    assert_eq!(single.status, "single_candidate");
    assert!(report_summary(&single).contains("所选来源中有一个受支持候选，仍未证明因果"));
}
#[test]
fn market_anomaly_without_news_is_unknown_and_numeric_strings_remain_exact() {
    let (request, mut input) = fixture();
    input.sources[0].links.clear();
    input.sources[0].observations.clear();
    input.sources[0].discovery.clear();
    input.feature=Some(serde_json::from_value(serde_json::json!({"security_id":request.security_id,"session_date":input.report.session_date,"source_status":"accepted","source_error":null,"activity":{"status":"qualified","current_amount":"9007199254740993.0001","historical_count":20,"median_amount":"1","ratio":"3","anomaly":true,"history_hash":"a".repeat(64)},"price_return":{"status":"qualified","adjusted_change":"0.010000000001","raw_close_change":"0.01","previous_reference":null,"current_reference":null},"price_context":{"current":null,"previous_trading_day":null},"residuals":[],"graph_qualified":false,"candidate":true})).unwrap());
    let out = explain(&request, &input, "synthetic-build").unwrap();
    assert_eq!(out.status, "unknown");
    assert!(out.explanations.is_empty());
    assert!(
        out.reasons
            .iter()
            .any(|r| r == "market_anomaly_without_selected_theme_evidence")
    );
    assert_eq!(
        out.market.amount_cny.as_deref(),
        Some("9007199254740993.0001")
    );
    assert_eq!(
        out.market.adjusted_change.as_deref(),
        Some("0.010000000001")
    );
    assert_eq!(out.fingerprint().unwrap(), out.content_hash);
    let summary = report_summary(&out);
    assert!(summary.contains("有行情异动，但所选来源没有解释证据"));
    assert!(summary.contains("9007199254740993.0001"));
    assert!(summary.contains("0.010000000001"));
}
