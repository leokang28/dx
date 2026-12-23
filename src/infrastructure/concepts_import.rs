//! Standard concept catalog importer (`dx-concept-contract-v1`, RFC-0008 §2.2).
//!
//! Supports both single UTF-8 JSON contract envelopes and newline-delimited JSON Lines (JSONL),
//! validates board codes, names, and A-share security code suffixes (`SH`/`SZ`/`BJ`), deduplicates
//! repeated constituents per board, and performs idempotent bi-temporal merge-upserts into
//! `cls_concept_board`.
use crate::{
    application::error::Result,
    domain::{
        error::DomainError,
        market_catalog::{ConceptMemberInfo, exchange_for_code},
    },
    infrastructure::store::PgStore,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

pub const CONCEPT_CONTRACT_VERSION: &str = "dx-concept-contract-v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConceptBoardImportItem {
    pub board_code: String,
    pub board_name: String,
    #[serde(default = "default_true")]
    pub is_thematic_concept: bool,
    #[serde(default)]
    pub members: Vec<ConceptMemberInfo>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
struct ConceptContractEnvelope {
    #[serde(default)]
    contract_version: Option<String>,
    #[serde(default)]
    captured_at: Option<DateTime<Utc>>,
    boards: Vec<ConceptBoardImportItem>,
}

#[derive(Clone, Debug)]
pub struct ParsedConceptContract {
    pub captured_at: DateTime<Utc>,
    pub boards: Vec<ConceptBoardImportItem>,
    pub duplicate_members_deduped: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConceptsImportReport {
    pub contract_version: String,
    pub captured_at: DateTime<Utc>,
    pub boards_processed: usize,
    pub total_active_members: usize,
    pub total_core_members: usize,
    pub duplicate_members_deduped: usize,
}

fn validate_and_normalize_board(
    mut board: ConceptBoardImportItem,
    dedup_counter: &mut usize,
) -> Result<ConceptBoardImportItem> {
    board.board_code = board.board_code.trim().to_string();
    board.board_name = board.board_name.trim().to_string();
    if board.board_code.is_empty() {
        return Err(DomainError::invalid("board_code", "board_code must not be empty").into());
    }
    if board.board_name.is_empty() {
        return Err(DomainError::invalid(
            "board_name",
            &format!("board {} has empty board_name", board.board_code),
        )
        .into());
    }

    let mut dedup: BTreeMap<String, ConceptMemberInfo> = BTreeMap::new();
    for raw_member in board.members {
        let norm_code = raw_member.code.trim().to_ascii_uppercase();
        exchange_for_code(&norm_code).map_err(|_| {
            DomainError::invalid(
                "member.code",
                &format!(
                    "board {} contains invalid A-share security code '{}'",
                    board.board_code, raw_member.code
                ),
            )
        })?;
        let clean = ConceptMemberInfo {
            code: norm_code.clone(),
            name: raw_member.name.trim().to_string(),
            is_core: raw_member.is_core,
            weight: raw_member.weight,
            assoc_desc: raw_member.assoc_desc.trim().to_string(),
        };
        if let Some(existing) = dedup.get_mut(&norm_code) {
            *dedup_counter += 1;
            existing.is_core |= clean.is_core;
            if clean.weight > existing.weight {
                existing.weight = clean.weight;
            }
            if existing.name.is_empty() && !clean.name.is_empty() {
                existing.name = clean.name;
            }
            if existing.assoc_desc.is_empty() && !clean.assoc_desc.is_empty() {
                existing.assoc_desc = clean.assoc_desc;
            }
        } else {
            dedup.insert(norm_code, clean);
        }
    }
    board.members = dedup.into_values().collect();
    Ok(board)
}

/// Parse and strictly validate a `dx-concept-contract-v1` document (JSON object, JSON array,
/// or JSON Lines where each line is a board item or contract envelope).
pub fn parse_concept_contract_str(
    raw: &str,
    default_captured_at: DateTime<Utc>,
) -> Result<ParsedConceptContract> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DomainError::invalid("concepts_file", "input file is empty").into());
    }

    let mut captured_at = default_captured_at;
    let mut raw_boards: Vec<ConceptBoardImportItem> = Vec::new();

    if let Ok(env) = serde_json::from_str::<ConceptContractEnvelope>(trimmed) {
        if let Some(ver) = env.contract_version.as_deref()
            && ver != CONCEPT_CONTRACT_VERSION
        {
            return Err(DomainError::invalid(
                "contract_version",
                &format!("expected '{CONCEPT_CONTRACT_VERSION}', got '{ver}'"),
            )
            .into());
        }
        if let Some(ts) = env.captured_at {
            captured_at = ts;
        }
        raw_boards = env.boards;
    } else if let Ok(items) = serde_json::from_str::<Vec<ConceptBoardImportItem>>(trimmed) {
        raw_boards = items;
    } else {
        // Fallback to JSON Lines (JSONL): each non-empty line is either a board object
        // or a mini contract envelope.
        for (idx, line) in trimmed.lines().enumerate() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            if let Ok(env) = serde_json::from_str::<ConceptContractEnvelope>(l) {
                if let Some(ver) = env.contract_version.as_deref()
                    && ver != CONCEPT_CONTRACT_VERSION
                {
                    return Err(DomainError::invalid(
                        "contract_version",
                        &format!(
                            "line {}: expected '{CONCEPT_CONTRACT_VERSION}', got '{ver}'",
                            idx + 1
                        ),
                    )
                    .into());
                }
                if let Some(ts) = env.captured_at {
                    captured_at = ts;
                }
                raw_boards.extend(env.boards);
            } else if let Ok(item) = serde_json::from_str::<ConceptBoardImportItem>(l) {
                raw_boards.push(item);
            } else {
                return Err(DomainError::invalid(
                    "concepts_file",
                    &format!("line {}: invalid JSON board or contract envelope", idx + 1),
                )
                .into());
            }
        }
    }

    if raw_boards.is_empty() {
        return Err(DomainError::invalid("boards", "contract contains zero concept boards").into());
    }

    let mut dedup_counter = 0usize;
    let mut merged_boards: BTreeMap<String, ConceptBoardImportItem> = BTreeMap::new();
    for board in raw_boards {
        let normalized = validate_and_normalize_board(board, &mut dedup_counter)?;
        if let Some(existing) = merged_boards.get_mut(&normalized.board_code) {
            existing.board_name = normalized.board_name;
            existing.is_thematic_concept = normalized.is_thematic_concept;
            let mut combined = std::mem::take(&mut existing.members);
            combined.extend(normalized.members);
            let re_norm = validate_and_normalize_board(
                ConceptBoardImportItem {
                    board_code: existing.board_code.clone(),
                    board_name: existing.board_name.clone(),
                    is_thematic_concept: existing.is_thematic_concept,
                    members: combined,
                },
                &mut dedup_counter,
            )?;
            *existing = re_norm;
        } else {
            merged_boards.insert(normalized.board_code.clone(), normalized);
        }
    }

    Ok(ParsedConceptContract {
        captured_at,
        boards: merged_boards.into_values().collect(),
        duplicate_members_deduped: dedup_counter,
    })
}

impl PgStore {
    /// Validate and idempotently import a `dx-concept-contract-v1` JSON or JSONL file into
    /// `cls_concept_board` using bi-temporal member lifecycle merge.
    pub async fn import_concepts_file(&self, path: &Path) -> Result<ConceptsImportReport> {
        let raw = tokio::fs::read_to_string(path).await.map_err(|e| {
            DomainError::invalid(
                "concepts_file",
                &format!("failed to read {}: {e}", path.display()),
            )
        })?;
        let parsed = parse_concept_contract_str(&raw, Utc::now())?;

        let mut total_active_members = 0usize;
        let mut total_core_members = 0usize;
        for board in &parsed.boards {
            self.upsert_cls_concept_board(
                &board.board_code,
                &board.board_name,
                board.is_thematic_concept,
                &board.members,
                parsed.captured_at,
            )
            .await?;
            total_active_members += board.members.len();
            total_core_members += board.members.iter().filter(|m| m.is_core).count();
        }

        Ok(ConceptsImportReport {
            contract_version: CONCEPT_CONTRACT_VERSION.to_string(),
            captured_at: parsed.captured_at,
            boards_processed: parsed.boards.len(),
            total_active_members,
            total_core_members,
            duplicate_members_deduped: parsed.duplicate_members_deduped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_json_envelope_and_deduplicates_members() {
        let payload = r#"{
            "contract_version": "dx-concept-contract-v1",
            "captured_at": "2026-12-23T13:00:00Z",
            "boards": [
                {
                    "board_code": "cls82534",
                    "board_name": "示例算力概念",
                    "is_thematic_concept": true,
                    "members": [
                        {"code": "000001.sz", "name": "示例证券", "is_core": false, "weight": 80, "assoc_desc": ""},
                        {"code": "000001.SZ", "name": "示例证券", "is_core": true, "weight": 95, "assoc_desc": "核心算力"},
                        {"code": "688981.SH", "name": "中芯国际", "is_core": true, "weight": 90, "assoc_desc": "晶圆制造"}
                    ]
                }
            ]
        }"#;
        let parsed = parse_concept_contract_str(payload, Utc::now()).unwrap();
        assert_eq!(parsed.boards.len(), 1);
        assert_eq!(parsed.duplicate_members_deduped, 1);
        assert_eq!(parsed.boards[0].members.len(), 2);
        let m0 = parsed.boards[0]
            .members
            .iter()
            .find(|m| m.code == "000001.SZ")
            .unwrap();
        assert!(m0.is_core);
        assert_eq!(m0.weight, 95);
        assert_eq!(m0.assoc_desc, "核心算力");
    }

    #[test]
    fn parses_jsonl_board_lines() {
        let payload = concat!(
            r#"{"board_code":"cls001","board_name":"低空经济","members":[{"code":"002085.SZ","name":"万丰奥威","is_core":true,"weight":90}]}"#,
            "\n",
            r#"{"board_code":"cls002","board_name":"北交所算力","members":[{"code":"835185.BJ","name":"贝特瑞","is_core":false,"weight":70}]}"#,
            "\n"
        );
        let parsed = parse_concept_contract_str(payload, Utc::now()).unwrap();
        assert_eq!(parsed.boards.len(), 2);
        assert_eq!(parsed.boards[1].members[0].code, "835185.BJ");
    }

    #[test]
    fn rejects_invalid_code_suffix_and_wrong_contract_version() {
        let bad_code = r#"{
            "contract_version": "dx-concept-contract-v1",
            "boards": [{"board_code":"cls1","board_name":"坏代码","members":[{"code":"000001.HK","name":"港股"}]}]
        }"#;
        assert!(parse_concept_contract_str(bad_code, Utc::now()).is_err());

        let bad_ver = r#"{
            "contract_version": "dx-concept-contract-v99",
            "boards": [{"board_code":"cls1","board_name":"坏版本","members":[{"code":"000001.SZ","name":"平安银行"}]}]
        }"#;
        assert!(parse_concept_contract_str(bad_ver, Utc::now()).is_err());
    }
}
