-- Rollback: drop sessions table (safe for ephemeral sessions)
DROP TABLE IF EXISTS sessions CASCADE;
