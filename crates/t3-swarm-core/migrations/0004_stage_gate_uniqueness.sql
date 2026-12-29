-- Preserve original rows before repairing legacy duplicate/blank stage keys.
-- Reset reconciled gates to pending; approval must be recorded again.
CREATE TABLE stage_gate_reconciliation_archive AS
SELECT * FROM stage_gates
WHERE length(trim(stage)) = 0
   OR (swarm_id, trim(stage)) IN (
       SELECT swarm_id, trim(stage) FROM stage_gates
       GROUP BY swarm_id, trim(stage) HAVING count(*) > 1
   );

CREATE TEMP TABLE reconciled_gate_groups AS
SELECT swarm_id, trim(stage) AS stage, min(gate_id) AS survivor,
       max(requires_human_approval) AS needs_human
FROM stage_gates
GROUP BY swarm_id, trim(stage)
HAVING count(*) > 1;

UPDATE stage_gates
SET status = 'pending', approved_by_human = 0,
    requires_human_approval = (
        SELECT needs_human FROM reconciled_gate_groups WHERE survivor = stage_gates.gate_id
    ),
    evidence_artifact_id = NULL, checked_by_member_id = NULL,
    notes = 'Duplicate stage records reconciled. Review and approve this gate again; originals are in stage_gate_reconciliation_archive.'
WHERE gate_id IN (SELECT survivor FROM reconciled_gate_groups);

DELETE FROM stage_gates
WHERE EXISTS (
    SELECT 1 FROM reconciled_gate_groups g
    WHERE g.swarm_id = stage_gates.swarm_id AND g.stage = trim(stage_gates.stage)
      AND g.survivor != stage_gates.gate_id
);

-- Hex-encoded IDs and a delimited integer make generated names injective.
-- Advance the suffix while it conflicts with an existing (trimmed) custom key.
CREATE TEMP TABLE repaired_unnamed_gate_keys AS
WITH RECURSIVE candidates(gate_id, swarm_id, suffix, stage_key) AS (
    SELECT gate_id, swarm_id, 0, 'legacy_unnamed_' || hex(gate_id) || '_0'
    FROM stage_gates WHERE length(trim(stage)) = 0
    UNION ALL
    SELECT c.gate_id, c.swarm_id, c.suffix + 1,
           'legacy_unnamed_' || hex(c.gate_id) || '_' || (c.suffix + 1)
    FROM candidates c
    WHERE EXISTS (SELECT 1 FROM stage_gates g
                  WHERE g.swarm_id = c.swarm_id AND trim(g.stage) = c.stage_key)
)
SELECT gate_id, stage_key FROM candidates c
WHERE NOT EXISTS (SELECT 1 FROM stage_gates g
                  WHERE g.swarm_id = c.swarm_id AND trim(g.stage) = c.stage_key);

UPDATE stage_gates
SET stage = (SELECT stage_key FROM repaired_unnamed_gate_keys WHERE gate_id = stage_gates.gate_id),
    status = 'pending', approved_by_human = 0,
    evidence_artifact_id = NULL, checked_by_member_id = NULL,
    notes = 'Unnamed legacy stage repaired. Review this gate again; the original is in stage_gate_reconciliation_archive.'
WHERE length(trim(stage)) = 0;
UPDATE stage_gates SET stage = trim(stage);
DROP TABLE reconciled_gate_groups;
DROP TABLE repaired_unnamed_gate_keys;
CREATE UNIQUE INDEX idx_stage_gates_unique_swarm_stage ON stage_gates(swarm_id, stage);
CREATE TRIGGER stage_gate_key_insert BEFORE INSERT ON stage_gates
WHEN length(trim(NEW.stage)) = 0 OR NEW.stage != trim(NEW.stage)
BEGIN SELECT RAISE(ABORT, 'stage key must be nonempty and trimmed'); END;
CREATE TRIGGER stage_gate_key_update BEFORE UPDATE OF stage ON stage_gates
WHEN length(trim(NEW.stage)) = 0 OR NEW.stage != trim(NEW.stage)
BEGIN SELECT RAISE(ABORT, 'stage key must be nonempty and trimmed'); END;
