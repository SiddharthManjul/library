-- What ingest keeps between runs for sources it has to ask: webhook subscriptions to renew, polls with a
-- cursor, and diffs against a remembered snapshot. Times are Unix seconds so tests can drive the clock.
CREATE TABLE event_subscriptions (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  tenant_id uuid NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
  scope_id uuid NOT NULL REFERENCES scopes(id) ON DELETE CASCADE,
  connection_id uuid NOT NULL REFERENCES connections(id) ON DELETE CASCADE,
  mode text NOT NULL CHECK (mode IN ('webhook','poll','push','diff')),
  name text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
  arguments jsonb NOT NULL DEFAULT '{}'::jsonb,
  arguments_key text NOT NULL,
  -- webhook: the route key of this subscription's endpoint. diff: how to list and fingerprint (see ingest).
  callback_key text,
  config jsonb NOT NULL DEFAULT '{}'::jsonb,
  remote_id text,
  cursor text,
  -- diff: item id to fingerprint, as of the last run.
  state jsonb NOT NULL DEFAULT '{}'::jsonb,
  seq bigint NOT NULL DEFAULT 0,
  next_run_at bigint NOT NULL DEFAULT 0,
  status text NOT NULL DEFAULT 'active' CHECK (status IN ('active','terminated','failed')),
  failures integer NOT NULL DEFAULT 0,
  last_error text,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (connection_id, mode, name, arguments_key)
);
CREATE INDEX event_subscriptions_tenant_idx ON event_subscriptions (tenant_id);
CREATE INDEX event_subscriptions_due_idx ON event_subscriptions (next_run_at) WHERE status = 'active';
ALTER TABLE event_subscriptions ENABLE ROW LEVEL SECURITY;
ALTER TABLE event_subscriptions FORCE ROW LEVEL SECURITY;
CREATE POLICY isolation ON event_subscriptions USING (tenant_id = app_tenant() AND scope_id = ANY (app_scope_ids())) WITH CHECK (tenant_id = app_tenant() AND scope_id = ANY (app_scope_ids()));
-- The scheduler has no tenant yet: it may list which subscriptions are due, and nothing more.
CREATE POLICY ingest_select ON event_subscriptions FOR SELECT TO app_ingest USING (true);
GRANT SELECT, INSERT, UPDATE, DELETE ON event_subscriptions TO app_rw;
GRANT SELECT ON event_subscriptions TO app_sequencer;
GRANT SELECT ON event_subscriptions TO app_ingest;
