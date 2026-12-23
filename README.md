# Arthaśāstṛ

A private expense tracker for one person. It runs on a Raspberry Pi (or any
Linux box with Docker), and you use it from a native Android app or the
website. Tailscale keeps it private: nothing is exposed to the internet.

Read how I built it: [Self-Hosted Expense Tracker on a Raspberry Pi with Plaid and Rust](https://chaitalks.tech/posts/self-hosted-expense-tracker-raspberry-pi-plaid-rust/).

- Pulls transactions from your banks through Plaid six times a day.
- After each sync that finds something new, sends one push notification
  listing the new transactions by account.
- Net worth, spending by category, income against spending, salary deposits,
  and recurring bills and subscriptions.
- Monthly budgets per category, with optional rollover, a pace check
  ("spending faster than the month allows") and alerts at 80% and over.
- Showing someone the app? Tap net worth, spent, income or left over and the
  amounts on Home, Accounts and Budgets turn into `***` until you tap again.
- Recategorise transactions, add rules and notes, track manual accounts
  (a house, a car, cash).
- Paid for everyone? Upload the bill, pick who had what, and only your share
  counts toward spending and budgets. You get each person's amount to copy
  into Splitwise.
- Trends: spending against last month, income against spending by month,
  categories against your usual, and net worth over time. In the Android app
  each chart is also a home-screen widget.
- Android app with home-screen widgets; the website works on any device.
- Everything is stored in one encrypted SQLite file, backed up nightly.

## Screenshots

All figures are fake demo data.

### Android

<table>
  <tr>
    <td width="25%"><img src="docs/screenshots/android-home.png" alt="Home"></td>
    <td width="25%"><img src="docs/screenshots/android-activity.png" alt="Activity"></td>
    <td width="25%"><img src="docs/screenshots/android-transaction.png" alt="Editing a transaction"></td>
    <td width="25%"><img src="docs/screenshots/android-accounts.png" alt="Accounts"></td>
  </tr>
  <tr>
    <td align="center">Home</td>
    <td align="center">Activity</td>
    <td align="center">A transaction</td>
    <td align="center">Accounts</td>
  </tr>
  <tr>
    <td width="25%"><img src="docs/screenshots/android-update.png" alt="An update"></td>
    <td width="25%"><img src="docs/screenshots/android-home-dark.png" alt="Home in dark mode"></td>
    <td width="25%"><img src="docs/screenshots/android-settings.png" alt="Settings"></td>
    <td width="25%"><img src="docs/screenshots/android-setup.png" alt="First-run setup"></td>
  </tr>
  <tr>
    <td align="center">An update</td>
    <td align="center">Dark mode</td>
    <td align="center">Settings</td>
    <td align="center">First run</td>
  </tr>
  <tr>
    <td width="25%"><img src="docs/screenshots/android-trends.png" alt="Trends"></td>
    <td width="25%"><img src="docs/screenshots/android-widgets.png" alt="Chart widgets"></td>
    <td width="25%"></td>
    <td width="25%"></td>
  </tr>
  <tr>
    <td align="center">Trends</td>
    <td align="center">Chart widgets</td>
    <td></td>
    <td></td>
  </tr>
</table>

### Web

![Home on desktop](docs/screenshots/desktop-home.png)

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/desktop-activity.png" alt="Activity"></td>
    <td width="50%"><img src="docs/screenshots/desktop-accounts.png" alt="Accounts"></td>
  </tr>
</table>

## How it works

One Rust service (`arthasastr`) with an encrypted SQLite database, plus a
self-hosted [ntfy](https://ntfy.sh) server for push notifications. Both run
in Docker Compose. The Android app and the website talk to the same server.

| Piece | What it does |
| --- | --- |
| Sync | At 12, 4 and 8 AM and PM local time, calls Plaid `/transactions/sync` for each bank login, restarting cleanly if Plaid reports data changing mid-pull. Each bank's changes and its new cursor are written in one database transaction. |
| Updates | Transactions dated within the last 7 days that were not seen before become one update. The first two-year backfill after linking, and late-arriving old transactions, are filed silently. A pending charge that later posts is not reported twice, and keeps your category and note. |
| Numbers | Spending = expense categories (refunds net against them). Income = income categories. Transfers and credit-card payments count as neither. Net worth = everything you own minus everything you owe (cards, loans), across linked and manual accounts. |
| First link | The app asks Plaid for 730 days (about two years, Plaid's maximum). Plaid delivers it in stages, so the app checks that bank every 5 minutes until the full history is in (giving up after 6 hours). None of this history triggers notifications. |
| Budgets | A limit per expense category repeats monthly; changing it applies from the current month on, so past months keep theirs. Spending counts the same way as the home page. Each budget is compared with an even pace through the month (amber once it runs 10 points ahead, red when over). Rollover is opt-in per category: from the month it is turned on, what's left carries forward and overspending comes out of it. Crossing 80% or going over is added to that sync's notification, once per category per month. |
| Bill splitting | Upload a photo or PDF of a bill to any charge. It's read into lines (items, tax, tip, fees, discounts) on the Pi with Tesseract, or by Claude if you choose. If the card was charged more than the bill and the bill has no tip, the difference is added as the tip. You add people by name: everyone you've split with before comes up as you type (most used first), and the Android app also suggests names from your phone's contacts. You pick who had what in a grid: items down the side, people across the top, each share 1×, 2×, ½× or any ratio. Tax, tip and fees follow what each person's items came to; shares are rounded so they add up to the cent. Saving makes only your share count toward spending and budgets, and lists everyone's amount with a Copy button for entering in Splitwise (as an expense split by exact amounts), a tick to mark who's done, and Copy all / Share for the whole list. Nothing talks to Splitwise directly, so no Splitwise account features are needed. A split made while a charge is pending moves to the posted charge, which is flagged if its amount no longer matches. |
| Recurring | Detected locally: same merchant, regular interval, stable amount. Groceries, restaurants, shopping, gas and personal care are left out, since a weekly grocery run is a habit, not a bill. |
| Trends | Spending pace compares the running total with the month before, day by day. "Against your usual" compares each category so far with its average by the same day of the last three months, so a half-finished month is judged fairly. A bank's first month is left out of averages if its history starts partway through. Net worth is saved once a day (the day's last reading); banks only report today's balances, so its history starts when you install this version, and linking or hiding an account shows as a step. |
| Alerts | A bank that needs a fresh login is paused and alerted once. Three failed syncs in a row trigger one alert. A failed backup triggers an alert. |

## Set up

### 1. The server

You need Docker with the compose plugin and a free [Plaid](https://dashboard.plaid.com) account.

```sh
git clone https://github.com/chaitupendyala/Arthasastra arthasastra && cd arthasastra
cp .env.example .env
openssl rand -base64 32          # paste as ARTHA_DB_KEY, and keep it in your password manager
nano .env                        # fill in the rest (see Configuration)
mkdir -p data backups ntfy-cache ntfy-lib  # so Docker does not create them as root
docker compose up -d --build     # the first build takes 10-15 minutes on a Pi 5
```

The website is now at `http://<pi>:8090` on your home network.

### 2. Tailscale

[Tailscale](https://tailscale.com) puts your server and your phone on a
private network, so you can reach the app from anywhere without opening
anything to the internet. HTTPS ends on your server, so nobody in between
can read your data.

1. Create a Tailscale account and install Tailscale on the server:

   ```sh
   curl -fsSL https://tailscale.com/install.sh | sh
   sudo tailscale up
   ```

2. In the [Tailscale admin console](https://login.tailscale.com/admin/dns),
   turn on **MagicDNS** and **HTTPS Certificates**.
3. Share the website and ntfy over HTTPS:

   ```sh
   sudo tailscale serve --bg --https=443  http://127.0.0.1:8090   # the app
   sudo tailscale serve --bg --https=8443 http://127.0.0.1:8091   # notifications
   ```

   `tailscale status` shows your server's name; its address is
   `https://<pi-name>.<your-tailnet>.ts.net`.
4. In `.env`, set `ARTHA_PUBLIC_URL` to that address and `NTFY_PUBLIC_URL`
   to the same address with `:8443` on the end. Then `docker compose up -d`.
5. Install Tailscale on your phone and sign in to the same account. On
   Android, make it the **Always-on VPN** (Settings → Network → VPN) so
   notifications keep arriving. Only traffic to your own devices goes
   through Tailscale; everything else on the phone is unaffected.

Optional but recommended: turn on
[Tailnet Lock](https://tailscale.com/kb/1226/tailnet-lock) and two-factor
sign-in on your Tailscale account.

### 3. The Android app

Download `arthasastra-<version>.apk` from the
[latest release](https://github.com/chaitupendyala/Arthasastra/releases/latest)
on your phone and open it to install (allow installs from your browser when
asked).

The first time it opens, you land on **Settings**:

- **Server address**: `https://<pi-name>.<your-tailnet>.ts.net`
- **Username** and **Password**: your Arthaśāstṛ account. On a new server
  with no account yet, the app asks you to confirm the password and creates
  the account.

Add the widgets from your home screen: long-press → **Widgets** →
**Arthaśāstṛ** (net worth and this month, budgets, recent transactions, or
one of the four charts).

Prefer the website? Open the server address in your phone's browser and
choose **Add to Home Screen**.

### 4. Plaid

1. Sign up at [dashboard.plaid.com](https://dashboard.plaid.com). New US/Canada
   accounts get the free Trial plan: real bank data, up to 10 bank logins in
   total. Removing a bank does **not** give its slot back, so test in Sandbox
   first and link each real bank once.
2. Copy the client ID and the Sandbox secret into `.env` with `PLAID_ENV=sandbox`.
3. Prove the keys work:

   ```sh
   docker compose run --rm app sandbox-link
   ```

   It links Plaid's test bank and syncs. Then open the app and check the data.
   Remove that test bank afterwards (Sandbox items do not use Trial slots).
4. Try linking on the website in Sandbox: **Settings → Banks → Link a bank**,
   pick any bank, sign in with `user_good` / `pass_good`.
5. When happy, put the Production secret in `.env`, set `PLAID_ENV=production`,
   `docker compose up -d`, and link your real banks.

**OAuth banks** (Chase, Capital One, Wells Fargo and others) send you to
their own site and back. Set `PLAID_REDIRECT_URI` to
`https://<pi-name>.<your-tailnet>.ts.net/oauth-return`, add that exact address in
Plaid under **Developers → API → Allowed redirect URIs**, and restart.

Linking and fixing banks happens on the website; the Android app links to it.

### 5. Notifications

ntfy runs next to the app and only your account can read it.

1. Create a user, give it your topic, and make a token for the server:

   ```sh
   docker compose exec ntfy ntfy user add me               # asks for a password
   docker compose exec ntfy ntfy access me <NTFY_TOPIC> rw
   docker compose exec ntfy ntfy token add me              # prints tk_...
   ```

   Put the `tk_...` value in `.env` as `NTFY_TOKEN`, then `docker compose up -d`.
2. Install the ntfy app on your phone. In **Settings → Manage users → Add
   user**, add `NTFY_PUBLIC_URL` with that username and password, then
   subscribe to `NTFY_TOPIC` on that server.
3. To make tapping a notification open the Android app instead of the
   website, set `ARTHA_NOTIFY_OPENS=app` in `.env`.
4. Send a test from the website: **Settings → Send a test notification**.

### 6. Reading bills (optional)

Splitting bills works out of the box. Bills are read on the Pi by default, so they never leave your network. A
crumpled or handwritten bill reads far better with Claude: set
`ARTHA_RECEIPT_PARSER=claude` and `ANTHROPIC_API_KEY` (from
[console.anthropic.com](https://console.anthropic.com)). The bill image is
then sent to Anthropic's API. Either way you can fix every line before saving.

Uploaded bills are stored inside the encrypted database, so they're in the
backups too.

### Updating

Pull the new code, then rebuild:

```sh
git pull
docker compose up -d --build
```

Installs from before usernames existed sign in as **admin**; change it under
**Settings → Username** on the website.

## Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `ARTHA_DB_KEY` | required | Database encryption passphrase, 16+ characters. Without it the data and every backup are unreadable. |
| `ARTHA_PUBLIC_URL` | `http://localhost:8080` | Address devices use to open the website; used in notification links. |
| `ARTHA_NOTIFY_OPENS` | `web` | What tapping a notification opens: `web` or `app` (the Android app). |
| `ARTHA_TIMEZONE` | `America/Chicago` | Time zone for the sync schedule and "today". |
| `ARTHA_SYNC_HOURS` | `0,4,8,12,16,20` | Local hours to sync. |
| `PLAID_CLIENT_ID`, `PLAID_SECRET` | unset | Plaid keys. Without them the app runs with manual accounts only. |
| `PLAID_ENV` | `sandbox` | `sandbox` or `production`. |
| `PLAID_REDIRECT_URI` | unset | `https://…/oauth-return`, needed for OAuth banks. |
| `NTFY_TOPIC` | unset | Turns on push notifications. |
| `NTFY_PUBLIC_URL` | `http://localhost:8091` | ntfy as your phone reaches it. |
| `NTFY_URL` | `http://ntfy` | ntfy as the server reaches it (set by compose). |
| `NTFY_TOKEN` | unset | Access token for publishing. |
| `ARTHA_RECEIPT_PARSER` | `local` | How bills are read: `local` (Tesseract and pdftotext on the server) or `claude` (Anthropic's API; the bill leaves your network). |
| `ANTHROPIC_API_KEY` | unset | Needed for `ARTHA_RECEIPT_PARSER=claude`. |
| `ARTHA_RECEIPT_MODEL` | `claude-haiku-5-5` | Claude model that reads bills. |
| `ARTHA_BACKUP_DIR` | `/backups` in Docker | Where nightly backups go. |
| `ARTHA_BACKUP_HOUR` | `3` | Local hour for the backup. |
| `ARTHA_BACKUP_KEEP` | `14` | Backups to keep. |
| `ARTHA_FAILURE_ALERT_AFTER` | `3` | Failed syncs in a row before an alert. |
| `ARTHA_HISTORY_POLL_SECS` | `300` | How often a newly linked bank is checked until its history is complete. |
| `ARTHA_BIND` | `0.0.0.0:8080` | Listen address inside the container. |

## Releases

Every push runs the server tests and builds the Android app
(`.github/workflows/ci.yml`). When a merge to `main` carries a new
`versionName` in `android/app/build.gradle.kts`, the same workflow publishes
a GitHub release `v<version>` with the APK attached. To release, bump
`versionName` and `versionCode` and merge.

**Signing.** Android only installs an update over the previous version if
both are signed with the same key. Create one key, once, and store it as
repository secrets:

```sh
keytool -genkeypair -v -keystore arthasastra.jks -alias arthasastra \
  -keyalg RSA -keysize 4096 -validity 10000
base64 -i arthasastra.jks | gh secret set ANDROID_KEYSTORE_BASE64
gh secret set ANDROID_KEYSTORE_PASSWORD     # the keystore password
gh secret set ANDROID_KEY_ALIAS --body arthasastra
gh secret set ANDROID_KEY_PASSWORD          # the key password
```

Keep `arthasastra.jks` and its passwords in your password manager. Without
these secrets, releases are signed with a temporary key and each one has to
be installed fresh.

Commit with `[screenshots]` in the message to retake the Android
screenshots above on an emulator (`.github/workflows/screenshots.yml`).

## JSON API

`/api/v1/*`, used by the Android app. `POST /api/v1/login` with
`{"username": …, "password": …}` returns `{"token": …}` (valid for a year);
send it as `Authorization: Bearer <token>`. A password change signs every app
out; `POST /api/v1/logout` revokes one token. Amounts are cents with Plaid's
sign (positive = money out).

| Endpoint | |
| --- | --- |
| `GET status` | `{setup_required}`, no sign-in needed |
| `POST setup` | First run only: create the account, returns a token |
| `GET me` | The signed-in username |
| `GET summary?month=YYYY-MM` | Everything on the home page |
| `GET trends` | Everything the charts draw |
| `GET widget` | Net worth, this month, budgets, last 5 transactions, trends |
| `GET budgets?month=YYYY-MM` | Every spending category with its limit, spent, left, pace and status |
| `POST budgets/{category_id}` | Save `{limit: "400" or null, rollover}`; applies from this month on |
| `GET transactions?q&account&category&from&to&min&max&page` | 50 per page |
| `GET`/`POST transactions/{id}` | Read; save `{category_id, note, hidden, make_rule}` |
| `GET categories`, `GET rules`, `DELETE rules/{id}` | |
| `GET`/`POST accounts`, `GET`/`POST`/`DELETE accounts/{id}` | Manual accounts: create, rename, set balance, delete; any account: hide |
| `GET digests`, `GET digests/{id}` | Updates |
| `GET transactions/{id}/split` | The bill as a sheet (lines, people, weights) and everyone's shares |
| `POST transactions/{id}/receipt` | Upload a bill as the raw body (`image/jpeg`, `image/png`, `image/webp` or `application/pdf`, up to 15 MB); it's read into lines. `GET` returns it |
| `POST transactions/{id}/split/draft` | Keep `{sheet}` as a draft; returns the new shares |
| `POST`/`DELETE transactions/{id}/split` | Save `{sheet}`: only your share counts; returns each person's amount and the text to share. Delete undoes it |
| `POST transactions/{id}/split/done` | `{person, done}`: tick someone off as entered in Splitwise |
| `GET people?q=&limit=`, `DELETE people/{id}` | People you've split with, best match and most used first; forget one |
| `POST sync` | Sync now |

240:## Backups and restore
241-
242-Every night the app copies the database into `./backups`, re-opens the copy
243-with your key, runs an integrity check, compares row counts, and only then
244-keeps it. Backups are encrypted with the same key. Copy `./backups` off the
245-Pi now and then (a USB stick, or `rclone` to cloud storage); they are safe to
246-store anywhere because they are encrypted.
247-
248-To take one right now: `docker compose run --rm app backup`.
249-
250-To restore:
251-
252-```sh
253-docker compose stop app
254-cp data/arthasastr.db data/arthasastr.db.broken
255-cp backups/arthasastr-YYYYMMDD-HHMMSS.db data/arthasastr.db
256-rm -f data/arthasastr.db-wal data/arthasastr.db-shm
257-docker compose start app
258-```
259-
260-## Development
261-
262-```sh
263-cargo test                                    # unit + end-to-end tests (fake Plaid and ntfy)
264-cargo test --test demo_server -- --ignored --nocapture
265-                                              # demo app with 3 months of fake data;
266-                                              # password "a long passphrase"
267-ARTHA_DB_KEY=dev-key-0123456789 cargo run     # empty local instance on :8080
268-```
269-
270-The end-to-end test drives the real server over HTTP: setup and sign-in,
271-linking, the silent first backfill, a mid-pagination restart, the digest push,
272-pending-to-posted carry-over, category rules, manual accounts and net worth,
273-a bank needing re-login, repeated-failure alerts, and removal.
274-
275-Layout:
276-
277-```
278-src/
279-  sync.rs        Plaid sync, digests, alerts
