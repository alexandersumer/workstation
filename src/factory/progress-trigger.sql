-- A state, evidence or next-action change, or a repair's first recorded action, is progress.
DROP TRIGGER IF EXISTS track_work_progress;
CREATE TRIGGER track_work_progress AFTER UPDATE OF state,evidence,next_action,repair_started_at ON work
WHEN OLD.state IS NOT NEW.state OR OLD.evidence IS NOT NEW.evidence OR OLD.next_action IS NOT NEW.next_action
    OR (OLD.repair_started_at IS NULL AND NEW.repair_started_at IS NOT NULL)
BEGIN
    DELETE FROM work_changes WHERE key=NEW.key;
    INSERT INTO work_changes(key) VALUES (NEW.key);
END;
