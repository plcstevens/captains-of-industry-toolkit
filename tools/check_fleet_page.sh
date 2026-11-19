#!/usr/bin/env bash
# Scratch check for the Fleet page (dynamic fleet stage (a), SPEC
# Addendum XXXII). Serves the companion against the stub game in a
# mktemp dir, three passes:
#   1. v065 synthetic capture: tower 9001's excavator has dwelt in
#      WaitingForTruck for 3,600 steps with pool and sink headroom,
#      so the page must recommend +1 TruckT2 WITH its evidence;
#      tower 9020 is calm and must show an explicit "No move".
#      The page must carry NO form (Stage A prepares/applies
#      nothing).
#   2. Same capture minus bridge-fleet.json (an older CoiBridge):
#      the page must degrade to the CoiBridge 0.6.7+ remedy, with
#      no recommendation rendered.
#   3. Same capture with simPaused flipped true: observe-only —
#      the paused banner shows and no recommendation is made.
# Pass 1 also asserts the Stage A.5 activity section (SPEC
# Addendum XXXIII): job detail from the 0.6.8 fixture renders
# (class + the game's JobInfo sentence), the first-poll activity
# classes appear (working-moving, job-stationary, refuel,
# unspawned, vehicle-paused, excavator state), and the
# per-vehicle detail view renders. Idle convictions need
# repeated polls — those live in the fleet.rs unit tests.
# No real game: everything lives in a mktemp dir.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
COI="${1:-$HERE/../coi/target/debug/superintendent}"
PORT="${PORT:-8493}"
STUB_PORT="${STUB_PORT:-3995}"
WORK="$(mktemp -d)"
trap 'kill ${SRV:-} ${STUB:-} 2>/dev/null || true; rm -rf "$WORK"' EXIT
mkdir -p "$WORK/appdata"
CAP="$HERE/../dev/captures/live-synthetic-v065"

fail() {
  echo "FAIL: $1"
  for log in "$WORK/serve.log" "$WORK/stub.log"; do
    if [ -f "$log" ]; then
      echo "--- tail of $log ---"
      tail -n 50 "$log" || true
    fi
  done
  exit 1
}

start_stack() {
  # $1 = capture dir, $2 = serve port, $3 = stub port (each pass
  # gets its own pair so a slow-dying stack can never serve the
  # next pass the wrong capture)
  local sport="$2" stubport="$3"
  python3 "$HERE/stub_game_server.py" --port "$stubport" \
    --capture "$1" >"$WORK/stub.log" 2>&1 &
  STUB=$!
  for _ in $(seq 1 50); do
    if curl -s -o /dev/null "http://127.0.0.1:$stubport/api/v1/game-info"; then break; fi
    sleep 0.2
  done
  APPDATA="$WORK/appdata" "$COI" --db "$WORK/coi.db" \
    --game-url "http://127.0.0.1:$stubport" serve --port "$sport" \
    >"$WORK/serve.log" 2>&1 &
  SRV=$!
  for _ in $(seq 1 50); do
    if curl -s -o /dev/null "http://127.0.0.1:$sport/"; then break; fi
    sleep 0.2
  done
  PORT="$sport"
}

stop_stack() {
  kill "${SRV:-}" "${STUB:-}" 2>/dev/null || true
  wait "${SRV:-}" "${STUB:-}" 2>/dev/null || true
  SRV=""; STUB=""
}

get() { curl -s "http://127.0.0.1:$PORT$1"; }

# ---- pass 1: sensing + a scored recommendation ----
start_stack "$CAP" 8493 3995
FLEET="$(get '/fleet')"
grep -q 'Mine-tower truck dispatch' <<<"$FLEET" || fail 'fleet page head missing'
grep -q 'Informs only — Stage A recommends type+count moves' <<<"$FLEET" || fail 'page contract missing its informs-only balance'
grep -q 'Free pool' <<<"$FLEET" || fail 'free pool panel missing'
grep -q 'Recommend: add 1 TruckT2' <<<"$FLEET" || fail 'starving tower 9001 did not get its +1 TruckT2 recommendation'
grep -q 'WaitingForTruck for 360 game-seconds' <<<"$FLEET" || fail 'recommendation carries no dwell evidence'
grep -q 'Starvation score 1.0' <<<"$FLEET" || fail 'starvation score evidence missing'
grep -q 'No move' <<<"$FLEET" || fail 'calm tower 9020 does not show an explicit no-move'
grep -q 'Fuel station' <<<"$FLEET" || fail 'competing owners table missing the fuel station'
grep -q '≈22,900' <<<"$FLEET" || fail 'attributed remaining-work estimate missing'
if grep -qi 'method="post"' <<<"$FLEET"; then
  fail 'Stage A fleet page carries a POST form — it must prepare/apply nothing (the chrome GET search form is fine)'
fi
if grep -q '/fleet/prepare\|/actions/prepare' <<<"$FLEET"; then
  fail 'Stage A fleet page links a prepare endpoint'
fi
# Stage A.5: activity section + job detail (first-poll classes).
grep -q 'Vehicle activity' <<<"$FLEET" || fail 'activity section missing'
grep -q 'CargoDeliveryJob' <<<"$FLEET" || fail 'current-job detail (0.6.8) not rendered'
grep -q 'Delivering 40 Iron ore to Loose storage' <<<"$FLEET" || fail 'job info sentence not rendered'
grep -q 'Working — moving' <<<"$FLEET" || fail 'working-moving class missing (truck 9011)'
grep -q 'Has job — not moving' <<<"$FLEET" || fail 'job-stationary class missing (truck 9010)'
grep -q 'Needs refuelling' <<<"$FLEET" || fail 'refuel class missing (truck 9012)'
grep -q 'Not spawned' <<<"$FLEET" || fail 'unspawned class missing (truck 9013)'
grep -q 'Vehicle paused' <<<"$FLEET" || fail 'vehicle-paused class missing (truck 9014)'
grep -q 'Excavator: WaitingForTruck' <<<"$FLEET" || fail 'excavator-state class missing (excavator 9002)'
grep -q 'Not enough evidence' <<<"$FLEET" || fail 'single-poll vehicles must not be convicted idle'
DETAIL="$(get '/fleet?vehicle=9010')"
grep -q 'activity detail' <<<"$DETAIL" || fail 'per-vehicle detail view missing'
grep -q 'CargoDeliveryJob' <<<"$DETAIL" || fail 'detail view lacks the job evidence'
grep -q 'No transitions observed yet' <<<"$DETAIL" || fail 'detail view lacks the empty-timeline note'
stop_stack

# ---- pass 2: route absent (older CoiBridge) degrades ----
mkdir -p "$WORK/cap-nofleet"
cp "$CAP"/*.json "$WORK/cap-nofleet/"
rm "$WORK/cap-nofleet/bridge-fleet.json"
start_stack "$WORK/cap-nofleet" 8494 3994
FLEET="$(get '/fleet')"
grep -q 'CoiBridge 0.6.7+' <<<"$FLEET" || fail 'absent route does not degrade to the 0.6.7 remedy'
if grep -q 'Recommend: add' <<<"$FLEET"; then
  fail 'a recommendation rendered without the fleet route'
fi
stop_stack

# ---- pass 3: paused game is observe-only ----
mkdir -p "$WORK/cap-paused"
cp "$CAP"/*.json "$WORK/cap-paused/"
python3 - "$WORK/cap-paused/bridge-fleet.json" <<'PYEOF'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
d["simPaused"] = True
json.dump(d, open(p, "w"))
PYEOF
start_stack "$WORK/cap-paused" 8495 3993
FLEET="$(get '/fleet')"
grep -q 'Game paused' <<<"$FLEET" || fail 'paused pass lacks the paused banner'
grep -q 'activity is frozen' <<<"$FLEET" || fail 'paused pass does not freeze the activity section'
grep -q 'Observe only' <<<"$FLEET" || fail 'paused pass does not render observe-only verdicts'
if grep -q 'Recommend: add' <<<"$FLEET"; then
  fail 'a recommendation rendered while the game is paused'
fi
stop_stack

echo "FLEET PAGE CHECK PASS"
