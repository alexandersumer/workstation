CREATE TABLE run_open_asks (
    run INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    key TEXT NOT NULL REFERENCES work(key) ON UPDATE CASCADE ON DELETE CASCADE,
    PRIMARY KEY(run,key)
);
INSERT INTO run_open_asks(run,key)
    SELECT r.id,w.key FROM runs r, work w
    WHERE r.ended IS NULL AND w.owner='alexander' AND w.state IN ('ready','active','waiting','blocked');
