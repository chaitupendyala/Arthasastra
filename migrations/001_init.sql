-- Arthaśāstṛ schema v1. Amounts are integer cents. Dates are YYYY-MM-DD,
-- timestamps are RFC 3339 UTC. Plaid sign convention is kept for
-- transactions: a positive amount is money leaving the account.

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE sessions (
    token_hash TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

-- One row per bank login (a Plaid "Item").
CREATE TABLE items (
    id               INTEGER PRIMARY KEY,
    plaid_item_id    TEXT NOT NULL UNIQUE,
    access_token     TEXT NOT NULL,
    institution_name TEXT NOT NULL,
    cursor           TEXT,
    status           TEXT NOT NULL DEFAULT 'healthy'
                     CHECK (status IN ('healthy', 'login_required', 'error')),
    status_detail    TEXT,
    last_synced_at   TEXT,
    created_at       TEXT NOT NULL
);

CREATE TABLE accounts (
    id                 INTEGER PRIMARY KEY,
    item_id            INTEGER REFERENCES items(id) ON DELETE CASCADE,
    plaid_account_id   TEXT UNIQUE,
    name               TEXT NOT NULL,
    official_name      TEXT,
    type               TEXT NOT NULL,
    subtype            TEXT,
    mask               TEXT,
    current_cents      INTEGER,
    available_cents    INTEGER,
    currency           TEXT NOT NULL DEFAULT 'USD',
    is_manual          INTEGER NOT NULL DEFAULT 0,
    balance_updated_at TEXT,
    hidden             INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE categories (
    id    INTEGER PRIMARY KEY,
    name  TEXT NOT NULL UNIQUE,
    kind  TEXT NOT NULL CHECK (kind IN ('expense', 'income', 'transfer')),
    color TEXT NOT NULL
);

-- Plaid personal_finance_category code (detailed or primary) -> our category.
CREATE TABLE category_map (
    plaid_code  TEXT PRIMARY KEY,
    category_id INTEGER NOT NULL REFERENCES categories(id)
);

-- "Always put this merchant in this category."
CREATE TABLE rules (
    id           INTEGER PRIMARY KEY,
    merchant_key TEXT NOT NULL UNIQUE,
    category_id  INTEGER NOT NULL REFERENCES categories(id),
    created_at   TEXT NOT NULL
);

CREATE TABLE transactions (
    id                      INTEGER PRIMARY KEY,
    plaid_transaction_id    TEXT UNIQUE,
    account_id              INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    date                    TEXT NOT NULL,
    authorized_date         TEXT,
    name                    TEXT NOT NULL,
    merchant_name           TEXT,
    merchant_key            TEXT NOT NULL,
    amount_cents            INTEGER NOT NULL,
    currency                TEXT NOT NULL DEFAULT 'USD',
    pending                 INTEGER NOT NULL DEFAULT 0,
    pending_transaction_id  TEXT,
    plaid_category_primary  TEXT,
    plaid_category_detailed TEXT,
    category_id             INTEGER NOT NULL REFERENCES categories(id),
    category_source         TEXT NOT NULL CHECK (category_source IN ('plaid', 'rule', 'user')),
    note                    TEXT,
    hidden                  INTEGER NOT NULL DEFAULT 0,
    created_at              TEXT NOT NULL,
    updated_at              TEXT NOT NULL
);
CREATE INDEX transactions_date     ON transactions(date);
CREATE INDEX transactions_account  ON transactions(account_id, date);
CREATE INDEX transactions_merchant ON transactions(merchant_key);

CREATE TABLE sync_runs (
    id          INTEGER PRIMARY KEY,
    trigger     TEXT NOT NULL,
    started_at  TEXT NOT NULL,
    finished_at TEXT,
    status      TEXT NOT NULL DEFAULT 'running'
                CHECK (status IN ('running', 'ok', 'partial', 'failed')),
    added       INTEGER NOT NULL DEFAULT 0,
    modified    INTEGER NOT NULL DEFAULT 0,
    removed     INTEGER NOT NULL DEFAULT 0,
    error       TEXT
);

-- A digest is a snapshot of what one sync run found, so it stays readable
-- even after a pending transaction is replaced by its posted version.
CREATE TABLE digests (
    id             INTEGER PRIMARY KEY,
    sync_run_id    INTEGER REFERENCES sync_runs(id),
    created_at     TEXT NOT NULL,
    txn_count      INTEGER NOT NULL,
    out_cents      INTEGER NOT NULL,
    in_cents       INTEGER NOT NULL,
    pushed         INTEGER NOT NULL DEFAULT 0,
    push_error     TEXT
);

CREATE TABLE digest_items (
    id             INTEGER PRIMARY KEY,
    digest_id      INTEGER NOT NULL REFERENCES digests(id) ON DELETE CASCADE,
    transaction_id INTEGER REFERENCES transactions(id) ON DELETE SET NULL,
    account_id     INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    account_label  TEXT NOT NULL,
    date           TEXT NOT NULL,
    name           TEXT NOT NULL,
    amount_cents   INTEGER NOT NULL,
    pending        INTEGER NOT NULL,
    category_name  TEXT NOT NULL
);
CREATE INDEX digest_items_digest ON digest_items(digest_id);

-- ---------------------------------------------------------------- seed data
INSERT INTO categories (name, kind, color) VALUES
    ('Paycheck',               'income',   '#2e7d32'),
    ('Other income',           'income',   '#66bb6a'),
    ('Transfers',              'transfer', '#90a4ae'),
    ('Credit card payment',    'transfer', '#b0bec5'),
    ('Rent & utilities',       'expense',  '#5c6bc0'),
    ('Groceries',              'expense',  '#43a047'),
    ('Restaurants & coffee',   'expense',  '#ef6c00'),
    ('Shopping',               'expense',  '#d81b60'),
    ('Transportation',         'expense',  '#1e88e5'),
    ('Travel',                 'expense',  '#00897b'),
    ('Entertainment',          'expense',  '#8e24aa'),
    ('Medical',                'expense',  '#e53935'),
    ('Personal care',          'expense',  '#f06292'),
    ('Services',               'expense',  '#6d4c41'),
    ('Home',                   'expense',  '#795548'),
    ('Loan payments',          'expense',  '#3949ab'),
    ('Government & donations', 'expense',  '#546e7a'),
    ('Bank fees',              'expense',  '#c62828'),
    ('Other',                  'expense',  '#9e9e9e');

INSERT INTO category_map (plaid_code, category_id)
SELECT code, (SELECT id FROM categories WHERE name = cat) FROM (
    SELECT 'INCOME_WAGES' AS code, 'Paycheck' AS cat
    UNION ALL SELECT 'INCOME', 'Other income'
    UNION ALL SELECT 'TRANSFER_IN', 'Transfers'
    UNION ALL SELECT 'TRANSFER_OUT', 'Transfers'
    UNION ALL SELECT 'LOAN_PAYMENTS_CREDIT_CARD_PAYMENT', 'Credit card payment'
    UNION ALL SELECT 'LOAN_PAYMENTS', 'Loan payments'
    UNION ALL SELECT 'RENT_AND_UTILITIES', 'Rent & utilities'
    UNION ALL SELECT 'FOOD_AND_DRINK_GROCERIES', 'Groceries'
    UNION ALL SELECT 'FOOD_AND_DRINK', 'Restaurants & coffee'
    UNION ALL SELECT 'GENERAL_MERCHANDISE', 'Shopping'
    UNION ALL SELECT 'TRANSPORTATION', 'Transportation'
    UNION ALL SELECT 'TRAVEL', 'Travel'
    UNION ALL SELECT 'ENTERTAINMENT', 'Entertainment'
    UNION ALL SELECT 'MEDICAL', 'Medical'
    UNION ALL SELECT 'PERSONAL_CARE', 'Personal care'
    UNION ALL SELECT 'GENERAL_SERVICES', 'Services'
    UNION ALL SELECT 'HOME_IMPROVEMENT', 'Home'
    UNION ALL SELECT 'GOVERNMENT_AND_NON_PROFIT', 'Government & donations'
    UNION ALL SELECT 'BANK_FEES', 'Bank fees'
);
