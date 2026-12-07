-- Capacity v2: preserve sealed data and guards; only widen bounded cardinalities.
ALTER TABLE market_discovery_run DROP CONSTRAINT market_discovery_run_edge_count_check;
ALTER TABLE market_discovery_run ADD CONSTRAINT market_discovery_run_edge_count_check
    CHECK (edge_count BETWEEN 0 AND 523776);
ALTER TABLE market_discovery_run DROP CONSTRAINT market_discovery_run_group_count_check;
ALTER TABLE market_discovery_run ADD CONSTRAINT market_discovery_run_group_count_check
    CHECK (group_count BETWEEN 0 AND 1024);
ALTER TABLE candidate_group DROP CONSTRAINT candidate_group_expected_members_check;
ALTER TABLE candidate_group ADD CONSTRAINT candidate_group_expected_members_check
    CHECK (expected_members BETWEEN 3 AND 1024);
