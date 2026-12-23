# Arthaśāstṛ for Android

A native app for the Arthaśāstṛ server, in Kotlin and Jetpack Compose. It
follows your phone's light or dark setting and has seven home-screen widgets.

- **Home**: net worth, this month's spent / income / left, spending by
  category (tap one to see its transactions), budgets with what's left,
  bills coming up, paychecks, and earlier months.
- **Hide amounts**: tap net worth, spent, income or left to show `***` on Home,
  Accounts, Budgets and their widgets; tap again to bring them back. Single
  transactions (Activity) stay visible.
- **Trends** (from Home or Settings): spending pace, income and spending by
  month, categories against your usual, and net worth over time.
- **Budgets** (from Home or Settings): set, change or remove a monthly limit
  per category, start from the 3-month average, and turn on rollover.
- **Activity**: every transaction grouped by day, with search; pull to
  refresh, and more load as you scroll.
- **Transaction**: change the category (optionally as a rule for that
  merchant), add a note, hide it from totals.
- **Split bill** (from a transaction): take a photo of the bill or pick a
  photo or PDF, fix the lines it reads, add people (names you've used before
  and, if you allow it, your contacts come up as you type), and tap the grid
  to say who had what (tap again for 2× or 3×, hold for other shares). Saving
  counts only your share; the transaction then lists everyone's amount with
  Copy buttons and ticks for entering them in Splitwise, plus Share and Open
  Splitwise.
- **Accounts**: net worth by group; hide accounts; add, edit and delete
  manual accounts.
- **Updates**: each sync's new transactions, grouped by account.
- **Settings**: who you're signed in as, Sync now, category rules, sign out
  or switch servers. Linking banks opens the website.

## Install

Get the APK from the repository's
[latest release](https://github.com/chaitupendyala/Arthasastra/releases/latest).
On first launch, enter your server address
(`https://<pi-name>.<your-tailnet>.ts.net`), username and password. On a new
server, the app creates the account. The phone needs Tailscale connected
(see the main README).

## Build it yourself

Open this `android` folder in Android Studio (**File → Open**) and press
**Run**, or from a terminal:

```sh
./gradlew assembleDebug        # app/build/outputs/apk/debug/app-debug.apk
```

The toolchain is AGP 9, Kotlin 2.3 and Gradle 9.1, with JDK 17 or newer.
Release builds are signed with the key in the `ARTHA_KEYSTORE*` environment
variables (see `app/build.gradle.kts`), or the debug key without them.

## Widgets

Long-press the home screen → **Widgets** → **Arthaśāstṛ**:

- **Net worth and this month**: net worth, spent, income, left.
- **Budgets**: what's left in total and in each budget, most used first, with
  bars that turn amber when spending runs ahead of the month and red when
  over. Make it taller to see more budgets; tap it to edit them.
- **Recent transactions**: the latest five; tap one to open it.
- **Spending pace**, **Income and spending**, **Against your usual** and **Net
  worth over time**: one chart each. Resize them and the chart redraws to fit;
  tap to open Trends.

They refresh about every 30 minutes, whenever you open the app, and after
any change you make in it. If the server can't be reached they keep the last
numbers and say when those are from.

## Notifications

Notifications come from the ntfy app. With `ARTHA_NOTIFY_OPENS=app` on the
server, their links are `arthasastra://open/digests/<id>` and tapping one
opens this app on that update.

## Sign-in

`POST /api/v1/login` returns a token that lasts a year. The app keeps it
encrypted with an Android Keystore key and sends it as
`Authorization: Bearer …`. Changing your password on the website signs the
app out. App backups are off (`allowBackup="false"`), so the token never
leaves the phone. Release builds only talk HTTPS.
