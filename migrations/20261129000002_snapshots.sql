-- P3-02. Counters per scope, kept by the sequencer in each commit's transaction. They hold no content,
-- so the snapshot scheduler (which has no tenant context yet) may read them across tenants, and nothing else.
CREATE TABLE scope_heads (
  tenant_id uuid NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
  scope_id uuid PRIMARY KEY REFERENCES scopes(id) ON DELETE CASCADE,
  head_seq bigint NOT NULL,
  -- When the oldest delta not yet in a snapshot arrived (null when the last snapshot covers the head).
  pending_since timestamptz,
  snapshot_seq bigint NOT NULL DEFAULT 0,
  FOREIGN KEY (tenant_id, scope_id) REFERENCES scopes (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX scope_heads_tenant_idx ON scope_heads (tenant_id);
ALTER TABLE scope_heads ENABLE ROW LEVEL SECURITY;
ALTER TABLE scope_heads FORCE ROW LEVEL SECURITY;
CREATE POLICY isolation ON scope_heads USING (tenant_id = app_tenant() AND scope_id = ANY (app_scope_ids())) WITH CHECK (tenant_id = app_tenant() AND scope_id = ANY (app_scope_ids()));
CREATE POLICY sequencer_scan ON scope_heads FOR SELECT TO app_sequencer USING (true);
GRANT SELECT ON scope_heads TO app_rw;
GRANT SELECT, INSERT, UPDATE ON scope_heads TO app_sequencer;
-- A snapshot is checked by its content hash before a replica loads it.
ALTER TABLE snapshots ADD COLUMN content_hash bytea NOT NULL DEFAULT '\x'::bytea;
ALTER TABLE snapshots ADD COLUMN size_bytes bigint NOT NULL DEFAULT 0;
