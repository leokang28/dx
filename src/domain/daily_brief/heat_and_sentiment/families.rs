//! Overlapping mainline family grouping and publication trading-day distance helpers.
use crate::domain::{
    daily_brief::{BoardLinkageSnapshot, MainlineFamily, round6},
    news_scoring::POLICY_BACKING_LOOKBACK_DAYS,
};
use chrono::{DateTime, NaiveDate, Timelike, Utc};
use std::collections::BTreeSet;

/// Group overlapping top-hot CLS concept boards into independent mainline families
/// by shared limit-up leaders / top-gainer overlap (removes sub-concept double-counting).
pub(in crate::domain::daily_brief) fn build_mainline_families(
    top_hot: &[BoardLinkageSnapshot],
) -> Vec<MainlineFamily> {
    struct Acc {
        family_name: String,
        anchor_board_code: String,
        anchor_heat: f64,
        anchor_amount_yi: f64,
        lu_codes: BTreeSet<String>,
        lead_codes: BTreeSet<String>,
        top_streak_codes: BTreeSet<String>,
        max_streak: usize,
        member_boards: Vec<String>,
        member_board_codes: Vec<String>,
        leader_labels: Vec<(usize, f64, String)>,
    }

    let mut families: Vec<Acc> = Vec::new();
    for b in top_hot.iter().take(18) {
        let lu_set: BTreeSet<String> = b
            .top_stocks
            .iter()
            .filter(|s| s.is_limit_up_approx)
            .map(|s| s.security_id.clone())
            .collect();
        let lead_set: BTreeSet<String> = b
            .top_stocks
            .iter()
            .take(5)
            .map(|s| s.security_id.clone())
            .collect();
        let streak_set: BTreeSet<String> = b
            .top_stocks
            .iter()
            .filter(|s| s.streak_days.is_some_and(|st| st >= 2))
            .map(|s| s.security_id.clone())
            .collect();
        let b_max_streak = b
            .top_stocks
            .iter()
            .filter_map(|s| s.streak_days)
            .max()
            .unwrap_or(usize::from(b.limit_up_count > 0));

        let mut best_match: Option<usize> = None;
        for (fi, fam) in families.iter().enumerate() {
            let shared_streak = streak_set.intersection(&fam.top_streak_codes).count();
            let shared_lu = lu_set.intersection(&fam.lu_codes).count();
            let shared_lead = lead_set.intersection(&fam.lead_codes).count();
            let union_lead = lead_set.union(&fam.lead_codes).count().max(1);
            let jaccard = (shared_lead as f64) / (union_lead as f64);
            if shared_streak >= 2 || shared_lu >= 2 || shared_lead >= 2 || jaccard >= 0.35 {
                best_match = Some(fi);
                break;
            }
        }

        if let Some(fi) = best_match {
            let fam = &mut families[fi];
            fam.lu_codes.extend(lu_set);
            fam.lead_codes.extend(lead_set);
            fam.top_streak_codes.extend(streak_set);
            if b_max_streak > fam.max_streak {
                fam.max_streak = b_max_streak;
            }
            fam.member_boards.push(b.board_name.clone());
            fam.member_board_codes.push(b.board_code.clone());
            for s in b.top_stocks.iter().take(4) {
                let st = s.streak_days.unwrap_or(usize::from(s.is_limit_up_approx));
                let lbl = if let Some(sd) = s.streak_days {
                    format!("{}({sd}板)", s.security_name)
                } else {
                    s.security_name.clone()
                };
                if !fam.leader_labels.iter().any(|(_, _, x)| x == &lbl) {
                    fam.leader_labels.push((st, s.amount_billion_cny, lbl));
                }
            }
        } else {
            let mut leader_labels = Vec::new();
            for s in b.top_stocks.iter().take(4) {
                let st = s.streak_days.unwrap_or(usize::from(s.is_limit_up_approx));
                let lbl = if let Some(sd) = s.streak_days {
                    format!("{}({sd}板)", s.security_name)
                } else {
                    s.security_name.clone()
                };
                leader_labels.push((st, s.amount_billion_cny, lbl));
            }
            families.push(Acc {
                family_name: b.board_name.clone(),
                anchor_board_code: b.board_code.clone(),
                anchor_heat: b.heat.as_ref().map(|h| h.composite_score).unwrap_or(0.0),
                anchor_amount_yi: b.board_amount_billion_cny,
                lu_codes: lu_set,
                lead_codes: lead_set,
                top_streak_codes: streak_set,
                max_streak: b_max_streak,
                member_boards: vec![b.board_name.clone()],
                member_board_codes: vec![b.board_code.clone()],
                leader_labels,
            });
        }
    }

    families
        .into_iter()
        .take(6)
        .map(|mut f| {
            f.leader_labels
                .sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
            MainlineFamily {
                family_name: f.family_name,
                anchor_board_code: f.anchor_board_code,
                anchor_heat: round6(f.anchor_heat),
                anchor_amount_yi: round6(f.anchor_amount_yi),
                unique_limit_up_count: f.lu_codes.len(),
                max_streak: f.max_streak,
                member_boards: f.member_boards,
                member_board_codes: f.member_board_codes,
                top_leaders: f
                    .leader_labels
                    .into_iter()
                    .take(4)
                    .map(|(_, _, l)| l)
                    .collect(),
            }
        })
        .collect()
}

/// Trading-day distance (`1..=POLICY_BACKING_LOOKBACK_DAYS`) between a historical news timestamp
/// (strictly before current session's `prev_close_start`) and `open_days[t0_pos]`.
pub(in crate::domain::daily_brief) fn trading_days_since_publication(
    published_at: DateTime<Utc>,
    open_days: &[NaiveDate],
    t0_pos: usize,
) -> Option<usize> {
    let sh = published_at.with_timezone(&chrono_tz::Asia::Shanghai);
    let pub_date = sh.date_naive();
    let eff_pos = if sh.hour() >= 15 {
        open_days.iter().position(|&d| d > pub_date)?
    } else {
        open_days.iter().position(|&d| d >= pub_date)?
    };
    if eff_pos >= t0_pos {
        return None;
    }
    let delta = t0_pos - eff_pos;
    (1..=POLICY_BACKING_LOOKBACK_DAYS)
        .contains(&delta)
        .then_some(delta)
}
