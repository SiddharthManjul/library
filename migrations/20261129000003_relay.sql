-- P3-06, P3-10, P3-11: relay jobs, who may take them, company model keys, and member settings.
-- app_relay routes jobs: within one tenant it reads device public keys and scope membership, and the relay
-- tables. It reads no secrets and no other user data.
ALTER TABLE relay_jobs ADD COLUMN idempotency_key text NOT NULL DEFAULT gen_random_uuid()::text;
ALTER TABLE relay_jobs ADD COLUMN lease_until timestamptz;
ALTER TABLE relay_jobs ADD COLUMN provider text;
ALTER TABLE relay_jobs ADD COLUMN sample_of uuid REFERENCES relay_jobs(id);
ALTER TABLE relay_jobs ADD COLUMN output jsonb;
ALTER TABLE relay_jobs ADD COLUMN needs_review boolean NOT NULL DEFAULT false;
ALTER TABLE relay_jobs ADD COLUMN completed_at timestamptz;
ALTER TABLE relay_jobs ADD COLUMN fail_reason text;
ALTER TABLE relay_jobs ADD CONSTRAINT relay_jobs_kind_check CHECK (kind IN ('extraction','community_summary','brief','gods_eye_answer','ambient_proposal'));
ALTER TABLE relay_jobs ADD CONSTRAINT relay_jobs_idem UNIQUE (tenant_id, idempotency_key);
CREATE INDEX relay_jobs_open_idx ON relay_jobs (tenant_id, scope_id) WHERE state IN ('queued','offered','claimed');
ALTER TABLE devices ADD COLUMN relay_paused_at timestamptz;

CREATE TABLE relay_settings (
  tenant_id uuid NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
  user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  enabled boolean NOT NULL DEFAULT false,
  share_percent integer NOT NULL DEFAULT 20 CHECK (share_percent BETWEEN 0 AND 100),
  hours jsonb NOT NULL DEFAULT '{}',
  providers text[] NOT NULL DEFAULT '{}',
  PRIMARY KEY (tenant_id, user_id)
);
ALTER TABLE relay_settings ENABLE ROW LEVEL SECURITY;
ALTER TABLE relay_settings FORCE ROW LEVEL SECURITY;
CREATE POLICY isolation ON relay_settings USING (tenant_id = app_tenant() AND user_id = app_user()) WITH CHECK (tenant_id = app_tenant() AND user_id = app_user());
CREATE POLICY relay_read ON relay_settings FOR SELECT TO app_relay USING (tenant_id = app_tenant());
GRANT SELECT, INSERT, UPDATE ON relay_settings TO app_rw;
GRANT SELECT ON relay_settings TO app_relay;

CREATE TABLE scope_relay_providers (
  tenant_id uuid NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
  scope_id uuid PRIMARY KEY REFERENCES scopes(id) ON DELETE CASCADE,
  providers text[] NOT NULL DEFAULT '{}',
  require_company_key boolean NOT NULL DEFAULT false,
  FOREIGN KEY (tenant_id, scope_id) REFERENCES scopes (tenant_id, id) ON DELETE CASCADE
);
ALTER TABLE scope_relay_providers ENABLE ROW LEVEL SECURITY;
ALTER TABLE scope_relay_providers FORCE ROW LEVEL SECURITY;
CREATE POLICY isolation ON scope_relay_providers USING (tenant_id = app_tenant() AND scope_id = ANY (app_scope_ids())) WITH CHECK (tenant_id = app_tenant() AND scope_id = ANY (app_scope_ids()));
GRANT SELECT, INSERT, UPDATE ON scope_relay_providers TO app_rw;
GRANT SELECT ON scope_relay_providers TO app_relay;

CREATE TABLE tenant_model_keys (
  tenant_id uuid NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
  provider text NOT NULL CHECK (provider IN ('anthropic','openai','xai')),
  model text NOT NULL,
  secret_id uuid NOT NULL REFERENCES secrets(id),
  PRIMARY KEY (tenant_id, provider)
);
ALTER TABLE tenant_model_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE tenant_model_keys FORCE ROW LEVEL SECURITY;
CREATE POLICY isolation ON tenant_model_keys USING (tenant_id = app_tenant()) WITH CHECK (tenant_id = app_tenant());
GRANT SELECT, INSERT, UPDATE, DELETE ON tenant_model_keys TO app_rw;
GRANT SELECT ON tenant_model_keys TO app_relay;

-- Device public keys within the tenant; only the pause flag is writable.
CREATE POLICY relay_read ON devices FOR SELECT TO app_relay USING (tenant_id = app_tenant());
CREATE POLICY relay_pause ON devices FOR UPDATE TO app_relay USING (tenant_id = app_tenant()) WITH CHECK (tenant_id = app_tenant());
GRANT SELECT (id, tenant_id, user_id, public_key, signing_public_key, revoked_at, relay_paused_at) ON devices TO app_relay;
GRANT UPDATE (relay_paused_at) ON devices TO app_relay;
GRANT SELECT ON scope_members, scopes TO app_relay;
GRANT SELECT, INSERT, UPDATE ON relay_jobs TO app_relay;
GRANT SELECT ON events TO app_relay;
-- Usage is reported by members (app_rw, own rows) and summed by role.
ALTER TABLE usage_meter ADD COLUMN cost_usd_ticks bigint NOT NULL DEFAULT 0;
ALTER TABLE usage_meter ADD COLUMN credits_micro bigint NOT NULL DEFAULT 0;
