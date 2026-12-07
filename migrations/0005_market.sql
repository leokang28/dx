CREATE TABLE security_identity (security_id text PRIMARY KEY CHECK (length(btrim(security_id)) > 0));
CREATE TRIGGER security_identity_immutable BEFORE UPDATE OR DELETE ON security_identity FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- Unconstrained NUMERIC avoids typmod rounding before CHECK executes.
CREATE FUNCTION exact_m0(v numeric) RETURNS boolean LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT v::text ~ '^-?[0-9]+([.][0-9]{1,10})?$'
       AND length(ltrim(replace(abs(v)::text,'.',''),'0')) <= 28;
$$;
CREATE TABLE market_bar_version (
    revision_id uuid PRIMARY KEY REFERENCES fact_revision(id),
    security_id text NOT NULL REFERENCES security_identity(security_id),
    exchange text NOT NULL,
    session_date date NOT NULL,
    interval_kind text NOT NULL CHECK (interval_kind IN ('daily','minute')),
    interval_start timestamptz NOT NULL,
    interval_end timestamptz NOT NULL CHECK (interval_end > interval_start),
    price_basis text NOT NULL CHECK (price_basis IN ('raw','adjusted')),
    factor_version text,
    open numeric NOT NULL CHECK (exact_m0(open) AND open >= 0),
    high numeric NOT NULL CHECK (exact_m0(high) AND high >= 0),
    low numeric NOT NULL CHECK (exact_m0(low) AND low >= 0),
    close numeric NOT NULL CHECK (exact_m0(close) AND close >= 0),
    volume numeric NOT NULL CHECK (exact_m0(volume) AND volume >= 0),
    volume_unit text NOT NULL CHECK (volume_unit IN ('share','lot','contract','index_unit')),
    amount numeric NOT NULL CHECK (exact_m0(amount) AND amount >= 0),
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    amount_multiplier numeric NOT NULL CHECK (exact_m0(amount_multiplier) AND amount_multiplier > 0),
    CHECK (low <= open AND open <= high AND low <= close AND close <= high),
    CHECK (price_basis <> 'adjusted' OR (factor_version IS NOT NULL AND length(factor_version) > 0))
);
CREATE TRIGGER market_bar_immutable BEFORE UPDATE OR DELETE ON market_bar_version FOR EACH ROW EXECUTE FUNCTION reject_mutation();
