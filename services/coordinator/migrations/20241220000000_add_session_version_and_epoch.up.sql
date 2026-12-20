-- Migration for issues #946 and #947
-- #946: Advisory-lock session ownership with epoch fencing
-- #947: Optimistic concurrency control via version column
--
-- Creates sessions table with version (CAS) and owner_epoch (fencing) columns.
-- Existing in-memory sessions will be persisted with version=0, owner_epoch=0.

CREATE TABLE IF NOT EXISTS sessions (
    id                    BIGSERIAL    PRIMARY KEY,
    table_id              INTEGER      UNIQUE NOT NULL,
    phase                 TEXT         NOT NULL DEFAULT 'waiting'
                                       CHECK (phase IN ('waiting', 'dealing', 'reveal_flop', 'reveal_turn', 'reveal_river', 'showdown', 'complete')),
    deck_root             TEXT,
    hand_commitments      TEXT[]       NOT NULL DEFAULT '{}',
    player_order          TEXT[]       NOT NULL DEFAULT '{}',
    dealt_indices         INTEGER[]    NOT NULL DEFAULT '{}',
    board_indices         INTEGER[]    NOT NULL DEFAULT '{}',
    deal_session_id       TEXT,
    proof_nonce           BIGINT       NOT NULL DEFAULT 0,
    -- Issue #947: Optimistic concurrency control
    -- Incremented by 1 on each successful state transition via CAS.
    -- Every read-modify-write of session state must include WHERE version = $expected_version.
    version               BIGINT       NOT NULL DEFAULT 0,
    -- Issue #946: Session ownership tracking via advisory lock
    -- Incremented by 1 each time a new coordinator instance acquires the session.
    -- Every proof submission and MPC message send must include WHERE owner_epoch = $mine.
    owner_epoch           BIGINT       NOT NULL DEFAULT 0,
    created_at            TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    updated_at            TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_sessions_table_id ON sessions (table_id);
CREATE INDEX idx_sessions_phase ON sessions (phase);

-- Automatically update updated_at on modification
CREATE TRIGGER trg_sessions_updated_at
    BEFORE UPDATE ON sessions
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();
