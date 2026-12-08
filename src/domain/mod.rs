//! Pure contracts and policy. No I/O, environment access, or system clock.
pub mod daily_brief;
pub mod daily_report;
pub mod direct_inputs;
pub mod episode_contract;
pub mod episode_inputs;
pub mod episode_match;
pub mod episode_projection;
pub mod episode_request;
pub mod episode_tracking;
pub mod error;
pub mod event_study;
pub mod history_outcome_plan;
pub mod history_request;
pub mod history_rules;
pub mod history_state_plan;
pub mod history_work;
pub mod m1_job;
pub mod m4_execution;
pub mod m4_models;
pub mod m4_splits;
pub mod m4_validation;
pub mod m5_changes;
pub mod m5_hypothesis;
pub mod m5_snapshot;
pub mod market_correlation;
pub mod market_features;
pub mod market_graph;
pub mod market_numeric;
pub mod market_result;
pub mod market_rules;
pub mod market_series;
pub mod member_core;
pub mod member_null;
pub mod member_pools;
pub mod member_reference;
pub mod member_request;
pub mod member_response;
pub mod member_result;
pub mod member_rules;
pub mod member_state;
pub mod member_window;
pub mod news_enrichment;
pub mod news_entities;
pub mod news_events;
pub mod news_input;
pub mod news_numbers;
pub mod news_result;
pub mod news_rules;
pub mod news_similarity;
pub mod news_text;
pub mod outcome_access;
pub mod outcome_clock;
pub mod outcome_context;
#[cfg(test)]
mod outcome_context_tests;
pub mod outcome_holdings;
#[cfg(test)]
mod outcome_input_tests;
pub mod outcome_inputs;
#[cfg(test)]
mod outcome_label_tests;
pub mod outcome_labels;
pub mod outcome_measure;
pub mod outcome_observations;
pub mod outcome_path;
pub mod outcome_plan;
pub mod outcome_request;
pub mod outcome_result;
#[cfg(test)]
mod outcome_result_tests;
#[cfg(test)]
mod outcome_return_tests;
pub mod outcome_returns;
pub mod outcome_rules;
mod outcome_valuation;
pub mod outcome_version;
pub mod policy;
pub mod quality;
pub mod record;
pub mod replay;
pub mod selection;
pub mod snapshot;
pub mod source_read;
pub mod state_features;
pub mod state_inputs;
mod state_numeric;
pub mod state_projection;
pub mod state_request;
pub mod state_rules;
pub mod state_tracking;
pub mod theme_business;
pub mod theme_evidence;
pub mod theme_market;
pub mod theme_news;
pub mod theme_result;
pub mod time;
pub mod value;

pub mod explanation_request;

pub mod explanation_inputs;

pub mod explanation_score;

pub mod explanation_overlap;

pub mod explanation_result;
pub mod role_evidence;
pub mod role_inputs;
pub mod role_lead;
pub mod role_request;
pub mod role_resilience;
pub mod role_result;
pub mod role_simple;
pub mod sector_study;
