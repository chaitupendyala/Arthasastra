-- Net worth at the end of each day (the last reading that day), for the
-- net worth chart. Banks only report today's balances, so history starts
-- the day this is installed.
CREATE TABLE net_worth_history (
    date              TEXT PRIMARY KEY,
    assets_cents      INTEGER NOT NULL,
    liabilities_cents INTEGER NOT NULL
);
