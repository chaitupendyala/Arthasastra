# Arthaśāstṛ

A private expense tracker for one person, running on a Raspberry Pi and
reachable on your home network and, through your Cloudflare Tunnel, from anywhere.

Read how I built it: [Self-Hosted Expense Tracker on a Raspberry Pi with Plaid and Rust](https://chaitalks.tech/posts/self-hosted-expense-tracker-raspberry-pi-plaid-rust/).

- Pulls transactions from your banks through Plaid six times a day.
- After each sync that finds something new, sends one push notification to
  every device you own, listing the new transactions by account. Tapping it
  opens that update.
- Home page: net worth (top right on every page), spending by category,
  income against spending, salary deposits, and recurring bills and
  subscriptions.
- Everything is stored in one encrypted SQLite file, backed up nightly.

## Screenshots

All figures below are fake demo data from `tests/demo_server.rs`.

**Home** (desktop): this month's spending, income and what's left, spending by category, salary, and net worth.

![Home on desktop](docs/screenshots/desktop-home.png)

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/phone-home.png" alt="Home on a phone"></td>
    <td width="33%"><img src="docs/screenshots/phone-home-dark.png" alt="Home on a phone, dark mode"></td>
    <td width="33%"><img src="docs/screenshots/phone-digest.png" alt="An update opened from a push notification"></td>
  </tr>
  <tr>
    <td align="center">Phone</td>
    <td align="center">Phone, dark mode</td>
    <td align="center">An update, opened from a notification</td>
  </tr>
</table>

**Activity**: every transaction, grouped by day, with search and filters.

![Activity](docs/screenshots/desktop-activity.png)

**Accounts**: what you own and owe, linked banks and manual accounts.

![Accounts](docs/screenshots/desktop-accounts.png)

**Dark mode** follows your system setting.

![Home in dark mode](docs/screenshots/desktop-home-dark.png)

## How it works

One Rust service (`arthasastr`) with an encrypted SQLite database, plus a
self-hosted [ntfy](https://ntfy.sh) server for push. Both run in Docker
Compose on the Pi.

| Piece | What it does |
| --- | --- |
| Sync | At 12, 4 and 8 AM and PM local time, calls Plaid `/transactions/sync` for each bank login, restarting cleanly if Plaid reports data changing mid-pull. Each bank's changes and its new cursor are written in one database transaction. |
| Updates | Transactions dated within the last 7 days that were not seen before become one update. The first two-year backfill after linking, and late-arriving old transactions, are filed silently. A pending charge that later posts is not reported twice, and keeps your category and note. |
| Numbers | Spending = expense categories (refunds net against them). Income = income categories. Transfers and credit-card payments count as neither. Net worth = everything you own minus everything you owe (cards, loans), across linked and manual accounts. |
| First link | The app asks Plaid for 730 days (about two years, Plaid's maximum). Plaid delivers it in stages over minutes to hours, so the app checks that bank every 5 minutes until Plaid reports the full history is in (giving up after 6 hours), then leaves it to the normal schedule. The Banks page shows "Importing history" meanwhile. None of this history triggers notifications. |
| Recurring | Detected locally: same merchant, regular interval, stable amount. Groceries, restaurants, shopping, gas and personal care are left out, since a weekly grocery run is a habit, not a bill. |
| Alerts | A bank that needs a fresh login is paused and alerted once. Three failed syncs in a row trigger one alert. A failed backup triggers an alert. |

## Set up on the Pi

You need Docker with the compose plugin, a free Plaid account, and a Cloudflare
Tunnel if you want access away from home.

```sh
git clone <this repo> arthasastr && cd arthasastr
cp .env.example .env
openssl rand -base64 32          # paste as ARTHA_DB_KEY, and store it in your password manager
nano .env                        # fill in the rest (see below)
mkdir -p data backups ntfy-cache ntfy-lib  # so Docker does not create them as root
docker compose up -d --build     # first build takes 10-15 minutes on a Pi 5
```

Open `http://<pi>:8080`, choose a password, then go to **Settings → Banks →
Link a bank**.

### 1. Plaid

1. Sign up at [dashboard.plaid.com](https://dashboard.plaid.com). New US/Canada
   accounts get the free Trial plan: real bank data, up to 10 bank logins in
   total. Removing a bank does **not** give its slot back, so test in Sandbox
   first and link each real bank once.
2. Copy the client ID and the Sandbox secret into `.env` with `PLAID_ENV=sandbox`.
3. Prove the keys work without the browser:

   ```sh
   docker compose run --rm app sandbox-link
   ```

   It links Plaid's test bank and syncs. Then open the app and check the data.
   Remove that test bank afterwards (Sandbox items do not use Trial slots).
4. Try the browser flow in Sandbox: **Link a bank**, pick any bank, sign in
   with `user_good` / `pass_good`.
5. When happy, put the Production secret in `.env`, set `PLAID_ENV=production`,
   `docker compose up -d`, and link your real banks.

**OAuth banks** (Chase, Capital One, Wells Fargo and others) send you to
their own site and back. Plaid only accepts an `https://` return address, so
set up "Away from home" below first, then set
`PLAID_REDIRECT_URI=https://artha.<your-domain>/oauth-return`, add that exact
address in Plaid under **Developers → API → Allowed redirect URIs**, and
restart.

### 2. Away from home: Cloudflare Tunnel

The dashboard and ntfy each get a hostname on your existing tunnel. Nothing
is opened on your router.

**This app's own tunnel**

Arthaśāstṛ runs its own `cloudflared` (the `cloudflared` service in
`docker-compose.yml`), separate from any other app's tunnel.

1. In Cloudflare **Networking → Tunnels**, create a tunnel (type
   Cloudflared) for this app. On the install-connector screen, copy the token:
   the long value after `--token`.
2. In `.env`, add `COMPOSE_PROFILES=tunnel` and
   `CLOUDFLARE_TUNNEL_TOKEN=<that token>`, then `docker compose up -d`.
   The tunnel shows **Healthy** in the dashboard within a minute.

**Dashboard, behind Cloudflare Access**

1. In **Zero Trust → Access controls → Applications**, create a self-hosted
   application for `artha.<your-domain>` with a policy that allows only your
   email, and a 1-month session so notification taps rarely ask you to log
   in. Do this before step 2, or the route is briefly open to anyone.
2. On this app's tunnel, **Routes → Add route → Published application**:
   `artha.<your-domain>` → `http://app:8080`.
3. In `.env`: `ARTHA_PUBLIC_URL=https://artha.<your-domain>`.

With an `https` public address, sign-in cookies become https-only, so use
the `artha.<your-domain>` address at home too; the plain `http://<pi>:8080`
address will no longer keep you signed in.

**Notifications through ntfy**

The ntfy phone app cannot log in through Cloudflare Access, so ntfy gets its
own login instead (compose already sets it to deny everyone by default).

1. On the same tunnel, add a second published application:
   `ntfy.<your-domain>` → `http://ntfy:80`. Do **not** put an Access
   application on it.
2. In `.env`: `NTFY_PUBLIC_URL=https://ntfy.<your-domain>`, then
   `mkdir -p ntfy-lib && docker compose up -d`.
3. Create your user, give it the topic, and make a token for the app:

   ```sh
   docker compose exec ntfy ntfy user add chai              # asks for a password
   docker compose exec ntfy ntfy access chai <NTFY_TOPIC> rw
   docker compose exec ntfy ntfy token add chai             # prints tk_...
   ```

   Put the `tk_...` value in `.env` as `NTFY_TOKEN`, then `docker compose up -d`.
4. In the ntfy app on each device: **Settings → Manage users → Add user** for
   `https://ntfy.<your-domain>` with that username and password, then
   subscribe to `NTFY_TOPIC` on that server. Remove any old subscription that
   used the `http://` LAN address.
5. In Arthaśāstṛ: **Settings → Send a test notification**, on mobile data, to
   prove it works off your Wi-Fi.

On iPhone, ntfy.sh relays only a content-free wake-up ping through Apple; the
message itself is fetched from your Pi. Remove `NTFY_UPSTREAM_BASE_URL` in
`docker-compose.yml` if you only use Android.

### 3. On your phone

Open `ARTHA_PUBLIC_URL` in Safari or Chrome and choose **Add to Home Screen**.
It opens full-screen like an app.

## Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `ARTHA_DB_KEY` | required | Database encryption passphrase, 16+ characters. Without it the data and every backup are unreadable. |
| `ARTHA_PUBLIC_URL` | `http://localhost:8080` | Address devices use to open the app; used in notification links. |
| `ARTHA_TIMEZONE` | `America/Chicago` | Time zone for the sync schedule and "today". |
| `ARTHA_SYNC_HOURS` | `0,4,8,12,16,20` | Local hours to sync. |
| `PLAID_CLIENT_ID`, `PLAID_SECRET` | unset | Plaid keys. Without them the app runs with manual accounts only. |
| `PLAID_ENV` | `sandbox` | `sandbox` or `production`. |
| `PLAID_REDIRECT_URI` | unset | `https://…/oauth-return`, needed for OAuth banks. |
| `NTFY_TOPIC` | unset | Turns on push notifications. |
| `NTFY_URL` | `http://ntfy` | ntfy server as the app reaches it (set by compose). |
| `NTFY_TOKEN` | unset | Access token, if your ntfy requires one. |
| `ARTHA_BACKUP_DIR` | `/backups` in Docker | Where nightly backups go. |
| `ARTHA_BACKUP_HOUR` | `3` | Local hour for the backup. |
| `ARTHA_BACKUP_KEEP` | `14` | Backups to keep. |
| `ARTHA_FAILURE_ALERT_AFTER` | `3` | Failed syncs in a row before an alert. |
| `ARTHA_HISTORY_POLL_SECS` | `300` | How often a newly linked bank is checked until its history is complete. |
| `ARTHA_BIND` | `0.0.0.0:8080` | Listen address. |

## Backups and restore

Every night the app copies the database into `./backups`, re-opens the copy
with your key, runs an integrity check, compares row counts, and only then
keeps it. Backups are encrypted with the same key. Copy `./backups` off the
Pi now and then (a USB stick, or `rclone` to cloud storage); they are safe to
store anywhere because they are encrypted.

To take one right now: `docker compose run --rm app backup`.

To restore:

```sh
docker compose stop app
cp data/arthasastr.db data/arthasastr.db.broken
cp backups/arthasastr-YYYYMMDD-HHMMSS.db data/arthasastr.db
rm -f data/arthasastr.db-wal data/arthasastr.db-shm
docker compose start app
```

## Development

```sh
cargo test                                    # unit + end-to-end tests (fake Plaid and ntfy)
cargo test --test demo_server -- --ignored --nocapture
                                              # demo app with 3 months of fake data;
                                              # password "a long passphrase"
ARTHA_DB_KEY=dev-key-0123456789 cargo run     # empty local instance on :8080
```

The end-to-end test drives the real server over HTTP: setup and sign-in,
linking, the silent first backfill, a mid-pagination restart, the digest push,
pending-to-posted carry-over, category rules, manual accounts and net worth,
a bank needing re-login, repeated-failure alerts, and removal.

Layout:

```
src/
  sync.rs        Plaid sync, digests, alerts
  plaid.rs       Plaid API client
  recurring.rs   recurring and salary detection
  reports.rs     net worth, month summary, account queries
  categorize.rs  category mapping and rules
  scheduler.rs   sync and backup timing (DST-safe)
  backup.rs      verified encrypted backups
  auth.rs        password, sessions, brute-force guard
  web/           routes and page handlers
templates/       HTML (Askama)
static/          CSS, Plaid Link script, icon
migrations/      database schema
```
