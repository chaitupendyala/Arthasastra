-- Monthly spending limits per expense category.
--
-- A row sets a category's limit from `month` (YYYY-MM) onward, until a later
-- row replaces it. Changing a limit therefore never rewrites past months.
-- A NULL limit means "no budget from this month on".
CREATE TABLE budgets (
    category_id INTEGER NOT NULL REFERENCES categories(id) ON DELETE CASCADE,
    month       TEXT NOT NULL,
    limit_cents INTEGER CHECK (limit_cents IS NULL OR limit_cents >= 0),
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (category_id, month)
);

-- When set (YYYY-MM), what a category leaves unspent each month from then on
-- carries into the next month, and overspending comes out of it.
ALTER TABLE categories ADD COLUMN rollover_since TEXT;

-- Which "80% used" / "over budget" alerts were already sent, so each one is
-- pushed once per category per month.
CREATE TABLE budget_alerts (
    category_id INTEGER NOT NULL REFERENCES categories(id) ON DELETE CASCADE,
    month       TEXT NOT NULL,
    level       INTEGER NOT NULL,
    sent_at     TEXT NOT NULL,
    PRIMARY KEY (category_id, month, level)
);
