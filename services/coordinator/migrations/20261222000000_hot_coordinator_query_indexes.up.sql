-- Hot audit-log filters and result ordering.
CREATE INDEX IF NOT EXISTS idx_audit_logs_requester_timestamp
    ON audit_logs (requester_address, timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_audit_logs_action_timestamp
    ON audit_logs (action, timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_audit_logs_table_timestamp
    ON audit_logs (table_id, timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_audit_logs_timestamp_id
    ON audit_logs (timestamp DESC, id DESC);

-- Hot rate-limit lookup and enabled-config scans.
CREATE INDEX IF NOT EXISTS idx_rate_limit_configs_lookup
    ON rate_limit_configs (config_type, endpoint, wallet_address, enabled);
CREATE INDEX IF NOT EXISTS idx_rate_limit_configs_enabled_type
    ON rate_limit_configs (enabled, config_type);

-- Session and API-key primary lookup paths.
CREATE INDEX IF NOT EXISTS idx_sessions_table_phase
    ON sessions (table_id, phase);
CREATE INDEX IF NOT EXISTS idx_api_keys_key_hash_active
    ON api_keys (key_hash, is_active);
CREATE INDEX IF NOT EXISTS idx_api_keys_lookup
    ON api_keys (key_hash, is_active, expires_at);
