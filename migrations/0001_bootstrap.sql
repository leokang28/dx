-- Migrations use a separate owner connection; the service is never a superuser.
CREATE TABLE schema_identity (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    application text NOT NULL CHECK (application = 'dx-m0')
);
INSERT INTO schema_identity(application) VALUES ('dx-m0');

CREATE FUNCTION reject_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'immutable record: %', TG_TABLE_NAME USING ERRCODE = '55000';
END;
$$;
