-- Bill splitting: a receipt attached to a transaction, broken into lines and
-- shared between you and Splitwise friends.
--
-- `sheet` is the editable split (JSON: lines, people, weights) and is kept as
-- a draft while you work on it. Once saved, `my_share_cents` is what counts
-- toward spending and budgets in place of the full charge.
CREATE TABLE splits (
    transaction_id       INTEGER PRIMARY KEY REFERENCES transactions(id) ON DELETE CASCADE,
    -- The uploaded bill (stays inside the encrypted database and its backups).
    receipt              BLOB,
    receipt_type         TEXT,
    -- What the parser read, for checking its work.
    receipt_text         TEXT,
    parser               TEXT,
    sheet                TEXT NOT NULL,
    -- Set on save; NULL while it is only a draft.
    my_share_cents       INTEGER,
    total_cents          INTEGER,
    splitwise_expense_id INTEGER,
    saved_at             TEXT,
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL
);
