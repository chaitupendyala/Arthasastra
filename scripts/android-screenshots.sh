#!/usr/bin/env bash
# Run inside a booted emulator (see .github/workflows/screenshots.yml).
# Starts the demo server, signs the debug app in, and screenshots each screen.
set -euo pipefail

OUT=docs/screenshots
PKG=tech.chaitalks.arthasastra
APK=android/app/build/outputs/apk/debug/app-debug.apk
PASSWORD="a long passphrase"
mkdir -p "$OUT"

cargo test --test demo_server -- --ignored --nocapture > /tmp/demo.log 2>&1 &
for _ in $(seq 1 150); do grep -q DEMO_URL /tmp/demo.log && break; sleep 2; done
BASE=$(grep -o 'DEMO_URL=http://[0-9.:]*' /tmp/demo.log | cut -d= -f2)
PORT=${BASE##*:}
echo "demo server at $BASE"

# Ids for the detail screens.
TOKEN=$(curl -sf -H 'content-type: application/json' -d "{\"username\":\"admin\",\"password\":\"$PASSWORD\"}" "$BASE/api/v1/login" | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
api() { curl -sf -H "authorization: Bearer $TOKEN" "$BASE$1"; }
TXN=$(api /api/v1/transactions | python3 -c 'import json,sys; print(json.load(sys.stdin)["items"][0]["id"])')
DIGEST=$(api /api/v1/digests | python3 -c 'import json,sys; d=json.load(sys.stdin)["digests"]; print(d[0]["id"] if d else "")')

adb reverse tcp:8080 "tcp:$PORT"
adb install -r "$APK"

# A tidy status bar.
adb shell settings put global sysui_demo_allowed 1
demo() { adb shell am broadcast -a com.android.systemui.demo -e command "$@" > /dev/null; }
demo enter
demo clock -e hhmm 0941
demo battery -e level 100 -e plugged false
demo network -e wifi show -e level 4 -e fully true
demo network -e mobile hide
demo notifications -e visible false

shot() { sleep "${2:-4}"; adb exec-out screencap -p > "$OUT/android-$1.png"; echo "shot $1"; }
open() { adb shell am start -W -a android.intent.action.VIEW -d "arthasastra://open/$1" "$PKG" > /dev/null; }

adb shell cmd uimode night no
adb shell am start -W -n "$PKG/.ui.MainActivity" > /dev/null
shot setup 5

adb shell am start -W -n "$PKG/.ui.MainActivity" --es server "http://localhost:8080" --es username admin --es password "'$PASSWORD'" > /dev/null
sleep 8
open home; shot home 6
open transactions; shot activity
open "transactions/$TXN"; shot transaction
open accounts; shot accounts
if [ -n "$DIGEST" ]; then open "digests/$DIGEST"; shot update; fi
open settings; shot settings
open trends; shot trends 6
open widget-preview; shot widgets 6
adb shell input swipe 500 1900 500 500 300; shot widgets-small 3

adb shell cmd uimode night yes
sleep 3
open home; shot home-dark 6
adb shell cmd uimode night no

# Half size keeps the repository small.
python3 -m pip install --quiet pillow
python3 - "$OUT" <<'PY'
import glob, sys
from PIL import Image
for f in glob.glob(sys.argv[1] + "/android-*.png"):
    im = Image.open(f)
    im.resize((im.width // 2, im.height // 2), Image.LANCZOS).save(f)
PY
