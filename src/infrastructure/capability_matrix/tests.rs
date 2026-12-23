use super::*;
use crate::infrastructure::deploy_config::DeployProfile;

#[test]
fn matrix_always_emits_all_11_capabilities_and_enforces_tombstone() {
    let mut cfg = DxDeployConfig::from_profile(DeployProfile::L0);
    cfg.capabilities.insert(
        CapabilityId::RagSimilarNews.as_str().into(),
        CapabilityBinding {
            mode: CapabilityMode::External,
            provider: crate::infrastructure::ports::CapabilityProvider::WireV1,
            url: Some("https://rag.example.com".into()),
            token_env: Some("DX_MISSING_TEST_TOKEN_XYZ".into()),
            ..CapabilityBinding::default()
        },
    );
    let m = build_capability_matrix(
        &cfg,
        &CapabilityProbeSnapshot {
            market_configured: true,
            concept_count: 400,
            concept_updated_at: Some(Utc::now()),
            ..CapabilityProbeSnapshot::default()
        },
    );
    assert_eq!(m.capabilities.len(), 11);
    assert_eq!(
        m.summary.usable + m.summary.fallback + m.summary.degraded + m.summary.disabled,
        11
    );
    let rag = m
        .capabilities
        .iter()
        .find(|c| c.id == "rag_similar_news")
        .unwrap();
    assert_eq!(rag.status, CapabilityStatus::Degraded);
    assert!(!rag.usable);
    assert!(
        rag.reason
            .as_deref()
            .unwrap()
            .contains("DX_MISSING_TEST_TOKEN_XYZ")
    );
}

#[test]
fn news_window_explicitly_marks_fallback_when_feed_down_and_news_db_available() {
    let cfg = DxDeployConfig::from_profile(DeployProfile::L1);
    let m = build_capability_matrix(
        &cfg,
        &CapabilityProbeSnapshot {
            market_configured: true,
            concept_count: 400,
            concept_updated_at: Some(Utc::now()),
            news_db_configured: true,
            ..CapabilityProbeSnapshot::default()
        },
    );
    let nw = m
        .capabilities
        .iter()
        .find(|c| c.id == "news_feed_window")
        .unwrap();
    assert_eq!(nw.status, CapabilityStatus::Fallback);
    assert!(nw.usable);
}
