-- Whether Plaid has finished delivering a bank's full transaction history.
-- Until it has, the app polls that bank every few minutes.
ALTER TABLE items ADD COLUMN history_complete INTEGER NOT NULL DEFAULT 0;
-- Banks synced before this migration already have their history.
UPDATE items SET history_complete = 1 WHERE cursor IS NOT NULL AND cursor != '';
