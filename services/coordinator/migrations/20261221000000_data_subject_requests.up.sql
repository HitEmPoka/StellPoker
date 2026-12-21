CREATE TABLE IF NOT EXISTS data_subject_requests (
    request_id UUID PRIMARY KEY,
    wallet_address TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('export', 'erasure')),
    status TEXT NOT NULL CHECK (status IN ('received', 'processing', 'completed', 'failed')),
    requested_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_data_subject_requests_wallet
    ON data_subject_requests (wallet_address);
