-- A project survives chat replacement. Keep the concrete work owner for legacy
-- callers and for gates temporarily routed to a person or another lane.
CREATE TABLE projects (
    project TEXT PRIMARY KEY NOT NULL,
    owner TEXT UNIQUE NOT NULL,
    reference TEXT
);
ALTER TABLE work ADD COLUMN project TEXT REFERENCES projects(project);
CREATE INDEX work_by_project ON work(project, state);

CREATE TRIGGER bind_new_criterion AFTER INSERT ON work
WHEN NEW.owner GLOB 'chat:*' AND NEW.project IS NULL
BEGIN
    UPDATE work SET project=(SELECT project FROM projects WHERE owner=NEW.owner)
        WHERE key=NEW.key;
END;

CREATE TRIGGER bind_routed_criterion AFTER UPDATE OF owner ON work
WHEN NEW.owner GLOB 'chat:*' AND NEW.project IS NULL
BEGIN
    UPDATE work SET project=(SELECT project FROM projects WHERE owner=NEW.owner)
        WHERE key=NEW.key;
END;

CREATE TRIGGER preserve_project_route BEFORE UPDATE OF owner,state ON work
WHEN NEW.project IS NOT NULL AND NEW.owner GLOB 'chat:*'
    AND NEW.state NOT IN ('verified','canceled')
    AND NEW.owner<>(SELECT owner FROM projects WHERE project=NEW.project)
BEGIN
    SELECT RAISE(ABORT,'project driver changed; check brief or use handoff-project');
END;

-- Returning a legacy gate to a registered driver replaces any predecessor route.
DROP TRIGGER IF EXISTS track_work_gate;
CREATE TRIGGER track_work_gate AFTER UPDATE OF state,owner ON work BEGIN
    UPDATE work SET
        gate_since=CASE WHEN NEW.state IN ('waiting','blocked') THEN coalesce(OLD.gate_since,NEW.updated) END,
        renewed_at=CASE WHEN NEW.state IN ('waiting','blocked') THEN OLD.renewed_at END,
        renewal_evidence=CASE WHEN NEW.state IN ('waiting','blocked') THEN OLD.renewal_evidence END,
        original_chat=coalesce((SELECT owner FROM projects WHERE owner=NEW.owner),
            OLD.original_chat,CASE WHEN NEW.owner GLOB 'chat:*' THEN NEW.owner END)
    WHERE key=NEW.key;
END;
