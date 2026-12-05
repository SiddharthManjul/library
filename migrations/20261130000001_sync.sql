-- P4: a scope key is a vault secret; scope_keys records which secret is which version.
ALTER TABLE scope_keys ADD COLUMN secret_id uuid REFERENCES secrets(id);
