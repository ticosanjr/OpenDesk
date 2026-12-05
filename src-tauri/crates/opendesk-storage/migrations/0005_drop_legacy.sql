-- Remove legacy domain state. Migrations 0001-0004 stay immutable.
DROP TABLE IF EXISTS agent_delegations;

-- Existing V1 tasks were allowed to carry BACKLOG. The v2-only API rejects it
-- on input; this one-time migration keeps old rows loadable.
UPDATE tasks SET status = 'TODO' WHERE status = 'BACKLOG';
