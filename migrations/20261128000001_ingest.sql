-- Where a delivery from outside belongs. A webhook arrives before any tenant context exists, so the ingest
-- role may look up one endpoint by (source, route_key) and nothing else. Everything it learns there
-- (tenant, scope, connection, vault secret reference) comes from this table, never from the delivery.
CREATE TABLE webhook_endpoints (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  tenant_id uuid NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
  scope_id uuid NOT NULL REFERENCES scopes(id) ON DELETE CASCADE,
  connection_id uuid REFERENCES connections(id),
  source text NOT NULL CHECK (source IN ('github','slack','generic','sep3415')),
  route_key text NOT NULL CHECK (length(route_key) BETWEEN 1 AND 256),
  -- The signing secret in the vault. Null only for GitHub, whose one app-level secret is deployment config.
  secret_id uuid REFERENCES secrets(id),
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (source, route_key),
  CHECK (source = 'github' OR secret_id IS NOT NULL)
);
CREATE INDEX webhook_endpoints_tenant_idx ON webhook_endpoints (tenant_id);
ALTER TABLE webhook_endpoints ENABLE ROW LEVEL SECURITY;
ALTER TABLE webhook_endpoints FORCE ROW LEVEL SECURITY;
CREATE POLICY isolation ON webhook_endpoints USING (tenant_id = app_tenant() AND scope_id = ANY (app_scope_ids())) WITH CHECK (tenant_id = app_tenant() AND scope_id = ANY (app_scope_ids()));
CREATE POLICY ingest_select ON webhook_endpoints FOR SELECT TO app_ingest USING (true);
GRANT SELECT, INSERT, UPDATE, DELETE ON webhook_endpoints TO app_rw;
GRANT SELECT ON webhook_endpoints TO app_sequencer;
GRANT SELECT ON webhook_endpoints TO app_ingest;
