use super::*;
use crate::infrastructure::ports::{CapabilityId, CapabilityProvider};

#[test]
fn l0_profile_disables_all_optional_news_rag_and_notify_capabilities() {
    let cfg = DxDeployConfig::from_profile(DeployProfile::L0);
    assert!(cfg.smoke_validate().is_ok());
    assert_eq!(
        cfg.binding(CapabilityId::MarketDaily).mode,
        CapabilityMode::External
    );
    assert_eq!(
        cfg.binding(CapabilityId::ConceptCatalog).mode,
        CapabilityMode::Managed
    );
    for opt in [
        CapabilityId::PostCloseMinute,
        CapabilityId::AuxShortTerm,
        CapabilityId::ConceptKpMirror,
        CapabilityId::NewsFeedWindow,
        CapabilityId::NewsCdcStream,
        CapabilityId::RagThemeMemberSearch,
        CapabilityId::RagSimilarNews,
        CapabilityId::LlmL2Extract,
        CapabilityId::NotifyDispatch,
    ] {
        assert_eq!(
            cfg.binding(opt).mode,
            CapabilityMode::Disabled,
            "expected {:?} disabled in L0",
            opt
        );
    }
}

#[test]
fn deploy_smoke_validation_rejects_bad_url_unknown_capability_and_mismatched_provider() {
    let mut cfg = DxDeployConfig::from_profile(DeployProfile::L1);
    cfg.capabilities.insert(
        "invalid_cap".into(),
        CapabilityBinding {
            url: Some("ftp://bad.host".into()),
            timeout_secs: 0,
            ..CapabilityBinding::default()
        },
    );
    // MarketDaily MUST reject a news-only provider (`news_feed_v1`)!
    cfg.capabilities.insert(
        CapabilityId::MarketDaily.as_str().into(),
        CapabilityBinding {
            mode: CapabilityMode::External,
            provider: CapabilityProvider::NewsFeedV1,
            ..CapabilityBinding::default()
        },
    );
    let errs = cfg.smoke_validate().unwrap_err();
    assert!(errs.len() >= 4, "got {errs:?}");
    assert!(
        errs.iter().any(|e| e.contains("not allowed")),
        "expected mismatched provider error, got {errs:?}"
    );

    // Unknown provider string in TOML MUST fail deserialization (no silent fallback!).
    let bad_toml = r#"
deploy_profile = "L0"
[capabilities.market_daily]
mode = "external"
provider = "dx_contract_v2_typo"
"#;
    assert!(toml::from_str::<DxDeployConfig>(bad_toml).is_err());

    // Centralized catalog lists all 9 providers, 11 capabilities, 4 profiles, 3 modes, 3 notify kinds.
    let catalog = build_config_enum_catalog();
    assert_eq!(catalog["capabilities"].as_array().unwrap().len(), 11);
    assert_eq!(catalog["capability_providers"].as_array().unwrap().len(), 9);
    assert_eq!(catalog["deploy_profiles"].as_array().unwrap().len(), 4);
    assert_eq!(catalog["capability_modes"].as_array().unwrap().len(), 3);
    assert_eq!(
        catalog["notification_channel_kinds"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn no_scattered_env_var_reads_outside_config_layer() {
    let allowed_files = [
        "src/domain/policy_config.rs",
        "src/infrastructure/source_database.rs",
    ];
    fn walk_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for ent in entries.flatten() {
            let p = ent.path();
            if p.is_dir() {
                walk_rs(&p, out);
            } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk_rs(std::path::Path::new("src"), &mut files);
    let mut violations = Vec::new();
    for f in files {
        let norm = f.to_string_lossy().replace('\\', "/");
        if norm.contains("src/infrastructure/deploy_config/")
            || allowed_files.iter().any(|a| norm.ends_with(a))
        {
            continue;
        }
        let raw = std::fs::read_to_string(&f).unwrap_or_default();
        for (idx, line) in raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if trimmed.contains("std::env::var") || trimmed.contains("env::var(") {
                violations.push(format!("{}:{}: {}", norm, idx + 1, trimmed));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "All runtime env vars MUST be resolved centrally inside deploy_config.rs, policy_config.rs, or source_database.rs; found scattered env reads:\n{}",
        violations.join("\n")
    );
}
