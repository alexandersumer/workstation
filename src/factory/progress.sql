ALTER TABLE runs ADD COLUMN advanced INTEGER;
ALTER TABLE runs ADD COLUMN change_cursor INTEGER NOT NULL DEFAULT 0;
ALTER TABLE work ADD COLUMN gate_since INTEGER;
ALTER TABLE work ADD COLUMN renewed_at INTEGER;
ALTER TABLE work ADD COLUMN renewal_evidence TEXT;
ALTER TABLE work ADD COLUMN original_chat TEXT;
ALTER TABLE work ADD COLUMN replacement TEXT;
ALTER TABLE work ADD COLUMN build_worktree TEXT;
ALTER TABLE work ADD COLUMN build_started_at INTEGER;
ALTER TABLE work ADD COLUMN build_first_action TEXT;

CREATE UNIQUE INDEX unique_open_build_worktree ON work(build_worktree)
    WHERE build_worktree IS NOT NULL AND state IN ('ready','active','waiting','blocked');
ALTER TABLE receipts ADD COLUMN first_action_at INTEGER;
ALTER TABLE receipts ADD COLUMN first_action TEXT;
ALTER TABLE receipts ADD COLUMN factory_run INTEGER;
ALTER TABLE receipts ADD COLUMN work_cursor INTEGER;

UPDATE work SET gate_since=updated WHERE state IN ('waiting','blocked');
UPDATE work SET original_chat=owner WHERE owner GLOB 'chat:*';
UPDATE work SET original_chat=(
    SELECT resource FROM receipts
    WHERE action='dispatch' AND target=work.key AND result='applied' AND resource GLOB 'chat:*'
    ORDER BY id DESC LIMIT 1
) WHERE original_chat IS NULL;

CREATE TABLE work_changes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    key TEXT NOT NULL UNIQUE REFERENCES work(key) ON UPDATE CASCADE
);

CREATE TRIGGER track_new_work AFTER INSERT ON work BEGIN
    INSERT INTO work_changes(key) VALUES (NEW.key);
    UPDATE work SET gate_since=CASE WHEN NEW.state IN ('waiting','blocked') THEN NEW.updated END,
        original_chat=CASE WHEN NEW.owner GLOB 'chat:*' THEN NEW.owner END WHERE key=NEW.key;
END;

CREATE TRIGGER track_work_progress AFTER UPDATE OF state,evidence,next_action ON work
WHEN OLD.state IS NOT NEW.state OR OLD.evidence IS NOT NEW.evidence OR OLD.next_action IS NOT NEW.next_action
BEGIN
    DELETE FROM work_changes WHERE key=NEW.key;
    INSERT INTO work_changes(key) VALUES (NEW.key);
END;

CREATE TRIGGER track_work_gate AFTER UPDATE OF state,owner ON work BEGIN
    UPDATE work SET
        gate_since=CASE WHEN NEW.state IN ('waiting','blocked') THEN coalesce(OLD.gate_since,NEW.updated) END,
        renewed_at=CASE WHEN NEW.state IN ('waiting','blocked') THEN OLD.renewed_at END,
        renewal_evidence=CASE WHEN NEW.state IN ('waiting','blocked') THEN OLD.renewal_evidence END,
        original_chat=coalesce(OLD.original_chat,CASE WHEN NEW.owner GLOB 'chat:*' THEN NEW.owner END)
    WHERE key=NEW.key;
END;

CREATE TABLE advances (
    run INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    key TEXT NOT NULL REFERENCES work(key) ON UPDATE CASCADE,
    kind TEXT NOT NULL,
    evidence TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY(run,key),
    UNIQUE(key,evidence)
);

CREATE TABLE builder_leases (
    slot INTEGER PRIMARY KEY CHECK(slot BETWEEN 1 AND 3),
    repo TEXT NOT NULL UNIQUE,
    work_key TEXT NOT NULL UNIQUE REFERENCES work(key) ON UPDATE CASCADE,
    token TEXT NOT NULL REFERENCES claims(token) ON DELETE CASCADE
);

CREATE TABLE digests (
    day TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    delivered INTEGER,
    evidence TEXT
);

CREATE VIEW factory_queue AS
SELECT work.*, CASE
    WHEN unixepoch()-max(gate_since,coalesce(renewed_at,0))>=7*86400 THEN 'expire'
    WHEN unixepoch()-max(gate_since,coalesce(renewed_at,0))>=3*86400 THEN 'decision'
    WHEN unixepoch()-max(gate_since,coalesce(renewed_at,0))>=2*86400 THEN 'resume'
    WHEN unixepoch()-max(gate_since,coalesce(renewed_at,0))>=86400 THEN 'owner'
END AS gate_stage FROM work;
