-- P3-01: a merged entity points at the one it was merged into, so its id keeps resolving.
ALTER TABLE entities ADD COLUMN merged_into uuid REFERENCES entities(id);
-- Readers ask for "deltas after n" per scope; the primary key (scope_id, seq) already serves that.
-- A scope belongs to exactly one tenant. Row-level security checks the tenant and the scope separately,
-- so without this a context naming tenant B and one of tenant A's scopes could write a row into A's scope
-- (found by the sequencer tests). Every table with a scope_id now references (tenant_id, id) of scopes.
ALTER TABLE scopes ADD CONSTRAINT scopes_tenant_id_id_key UNIQUE (tenant_id, id);
DO $$
DECLARE t text;
BEGIN
  FOR t IN
    SELECT c.table_name FROM information_schema.columns c
    JOIN information_schema.columns k ON k.table_schema = c.table_schema AND k.table_name = c.table_name AND k.column_name = 'tenant_id'
    WHERE c.table_schema = 'public' AND c.column_name = 'scope_id' AND c.table_name <> 'scopes'
  LOOP
    EXECUTE format('ALTER TABLE %I ADD CONSTRAINT %I FOREIGN KEY (tenant_id, scope_id) REFERENCES scopes (tenant_id, id) ON DELETE CASCADE', t, t || '_scope_tenant_fk');
  END LOOP;
END
$$;
