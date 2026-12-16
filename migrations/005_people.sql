-- Splitting without the Splitwise API: the people you split with are kept
-- here so their names come up as you type, most-used first.
CREATE TABLE people (
    id           INTEGER PRIMARY KEY,
    name         TEXT NOT NULL,
    -- Lowercased name, so "ravi" and "Ravi" are one person.
    name_key     TEXT NOT NULL UNIQUE,
    uses         INTEGER NOT NULL DEFAULT 0,
    last_used_at TEXT,
    created_at   TEXT NOT NULL
);

-- Who owes what as of the last save (JSON list of {id, name, cents, done}),
-- where `done` marks amounts you've already entered in Splitwise.
ALTER TABLE splits ADD COLUMN breakdown TEXT;
ALTER TABLE splits DROP COLUMN splitwise_expense_id;
