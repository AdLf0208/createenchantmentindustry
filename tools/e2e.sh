#!/usr/bin/env bash
# In-game check for the Create: Enchantment Industry Experience Hatch (slice 1).
#
# Layout at y=100 in The End (no ambient spawns):
#   (0,100,0) experience_hatch[facing=north]  -- deposit/withdraw target
#   (2,100,0) stone                           -- vanilla differential control
#
# The player is granted 2 levels by `ctl xp` (16 points total), then:
#   1. /cei hatch reads stored=0 level=2 progress_points=0 total=16
#   2. interacting the STONE control changes nothing
#   3. interacting the hatch (empty hand) deposits everything:
#      stored=16 level=0 progress_points=0 total=0
#   4. depositing again at 0 XP moves nothing
#   5. sneak-interacting withdraws everything: stored=0 level=2 total=16
#   6. withdrawing empty and clicking with a held stick move nothing
# Every readback is the parsed `/cei hatch` reply, quoted verbatim.
#
#   tools/e2e.sh             # GAME=<launcher-built game> CTL=<horizon-ctl>
#   SELFTEST=1 tools/e2e.sh  # inverts the deposit expectation: MUST exit 1
#                            # naming the observed stored=16 reply.
#   EXPECT_MOD=0 tools/e2e.sh  # control leg on the unmodded game: our id must
#                            # be unknown and /cei must not answer.
#
# Screenshots are taken inside this same run (--offscreen), after the parsed
# assertions pass; the caller read-opens them and records verdict + sha256,
# then deletes the PNGs (they never ship).
set -uo pipefail

SELFTEST=${SELFTEST:-0}
EXPECT_MOD=${EXPECT_MOD:-1}

PORT=/home/adlf/Desktop/all_the_mods_10_rust_rewrite/ports/createenchantmentindustry
GAME=${GAME:-$HOME/.cache/horizon-e2e/7ec3f5b/createenchantmentindustry/exports/createenchantmentindustry/horizon-client}
CTL=${CTL:-/home/adlf/Desktop/all_the_mods_10_rust_rewrite/ports/_shared/bin/horizon-7ec3f5b/horizon-ctl}
RES=${RES:-${HORIZON_RES:-/home/adlf/Desktop/horizon/.local/horizon-client/26.3}}
SOCK=${SOCK:-/tmp/opencode/cei-e2e.sock}
SHOT_DIR=${SHOT_DIR:-}

[ -x "$CTL" ] || { echo "missing horizon-ctl: $CTL"; echo "EXIT:1"; exit 1; }
[ -x "$GAME" ] || { echo "missing game: $GAME"; echo "EXIT:1"; exit 1; }
[ -d "$RES/assets" ] || { echo "missing prepared resources: $RES"; echo "EXIT:1"; exit 1; }

SCRATCH=$(mktemp -d /tmp/opencode/cei-home.XXXXXX)
export HORIZON_HOME=$SCRATCH/game
export HORIZON_LAUNCHER_HOME=$SCRATCH/launcher
export XDG_DATA_HOME=$SCRATCH/data
export XDG_CONFIG_HOME=$SCRATCH/config
export HORIZON_NO_AUDIO=1
mkdir -p "$(dirname "$SOCK")"
rm -f "$SOCK"
[ -n "$SHOT_DIR" ] || SHOT_DIR=$SCRATCH/shots
mkdir -p "$SHOT_DIR"

ctl() { "$CTL" --socket "$SOCK" "$@"; }

cleanup() {
    rc=$?
    ctl quit >/dev/null 2>&1 || true
    rm -rf "$SCRATCH"
    echo "EXIT:$rc"
}
trap cleanup EXIT

fail() {
    echo "FAIL: $*" >&2
    ctl logs --lines 40 >&2 2>/dev/null || true
    exit 1
}

block_at() { ctl block "$1" "$2" "$3" | jq -r '.block // empty'; }

setblock() { # args...
    ctl command "execute in minecraft:the_end run setblock $*" >/dev/null
}

# Chat sequence marker: a reply is read only from events after the command.
SEQ_FILE=$SCRATCH/chat.seq
chat_seq() { local n; n=$(cat "$SEQ_FILE" 2>/dev/null || true); printf '%s' "${n:-0}"; }
note_seq() {
    ctl events 2>/dev/null | jq -r '.seq // .events[-1].seq // 0' >"$SEQ_FILE" 2>/dev/null || echo 0 >"$SEQ_FILE"
}
ask() { # ask NEEDLE COMMAND... -> chat text after the marker, polled
    local needle=$1; shift
    local before got i
    before=$(chat_seq)
    ctl chat "/$*" >/dev/null 2>&1 || true
    got=""
    for i in $(seq 1 20); do
        ctl wait 3 >/dev/null 2>&1 || true
        got=$(ctl events --since "$before" 2>/dev/null | jq -r '[.events[]? | select(.event == "chat") | .text] | join(" / ")' 2>/dev/null || true)
        case "$got" in
            *"$needle"*) break ;;
        esac
    done
    printf '%s' "$got"
}

hatch_read() { # -> exact cei_hatch reply (or FAIL inside)
    local reply
    reply=$(ask "cei_hatch" "cei hatch 0 100 0")
    echo "cei hatch reply: '$reply'"
    case "$reply" in
        *cei_hatch*) ;;
        *) fail "no cei_hatch reply, got: '$reply'" ;;
    esac
    printf '%s' "$reply"
}

expect_readout() { # expected-substring label
    local reply
    reply=$(hatch_read)
    case "$reply" in
        *"$1"*) echo "OK $2: $1" ;;
        *) fail "expected readout containing '$1' ($2), got: '$reply'" ;;
    esac
}


click_block() { # X Y Z [--sneak] : aim first (the AA-proven route to the hooks), then interact
    local x=$1 y=$2 z=$3; shift 3
    echo "look-at $x $y $z: $(ctl look-at-block "$x" "$y" "$z" up 2>&1)"
    ctl wait 2 >/dev/null
    echo "interact $x $y $z $*: $(ctl interact "$x" "$y" "$z" "$@" 2>&1)"
    ctl wait 15 >/dev/null
}

cd "$SCRATCH"

echo "== launch (world CeiE2E, expect_mod=$EXPECT_MOD selftest=$SELFTEST) =="
ctl launch --game "$GAME" --world CeiE2E --seed 20261216 --creative --offscreen --wait \
    --resources "$RES" >/dev/null || fail "launch failed"
ctl wait-ready 120 >/dev/null || fail "world never became ready"
note_seq

# Stand the player on the floor first (measured: a tp into an unloaded End
# chunk leaves the player falling past y=99, and interact then answers
# "out of reach" — fill, re-tp, and re-check position until standing).
ctl command "execute in minecraft:the_end run tp @s 0.5 101.0 1.5" >/dev/null
standing=""
for i in 1 2 3 4 5 6; do
    ctl command "execute in minecraft:the_end run fill -12 99 -6 14 99 6 minecraft:stone" >/dev/null
    ctl command "execute in minecraft:the_end run tp @s 0.5 101.0 1.5" >/dev/null
    ctl wait 15 >/dev/null
    py=$(ctl state | jq -r '.player.position[1] // 0')
    echo "stand check $i: player y=$py"
    awk -v y="$py" 'BEGIN { exit !(y > 99.9 && y < 100.1) }' && { standing=1; break; }
done
[ -n "$standing" ] || fail "player never stood on the y=99 floor (last y=$py)"

if [ "$EXPECT_MOD" = 0 ]; then
    # Control leg on the unmodded game: our id must not exist.
    setblock "0 100 0 createenchantmentindustry:experience_hatch[facing=north]"
    ctl wait 10 >/dev/null
    got_block=$(block_at 0 100 0)
    echo "control block at 0,100,0: '$got_block'"
    case "$got_block" in
        createenchantmentindustry:*) fail "control game unexpectedly knows createenchantmentindustry ids" ;;
    esac
    reply=$(ask "cei_hatch" "cei hatch 0 100 0")
    echo "control /cei reply: '$reply'"
    case "$reply" in
        *cei_hatch*) fail "control game answered /cei hatch" ;;
    esac
    echo "PASS (control): createenchantmentindustry ids unknown, /cei silent"
    exit 0
fi

# Unknown-id refusal inside the modded game (a typo id must not silently land).
setblock "0 100 5 createenchantmentindustry:nope[facing=north]"
ctl wait 5 >/dev/null
got_block=$(block_at 0 100 5)
echo "unknown-id block at 0,100,5: '$got_block'"
case "$got_block" in
    createenchantmentindustry:nope*) fail "unknown id createenchantmentindustry:nope was accepted" ;;
esac

echo "== place the hatch and the stone control =="
setblock "0 100 0 createenchantmentindustry:experience_hatch[facing=north]"
setblock "2 100 0 minecraft:stone"
ctl wait 20 >/dev/null
state0=$(ctl block 0 100 0 | jq -r '.state // empty')
echo "hatch state at 0,100,0: '$state0'"
case "$state0" in
    createenchantmentindustry:experience_hatch*) echo "OK hatch placed" ;;
    *) fail "hatch did not bind at 0,100,0, got: '$state0'" ;;
esac

# Clear the click box: End-spawn debris (a wall torch at 0,101,1 in this
# seed) can block the hatch face and make interact answer "no face visible".
ctl command "execute in minecraft:the_end run fill -1 101 -1 3 102 3 minecraft:air" >/dev/null
ctl command "execute in minecraft:the_end run tp @s 0.5 101.0 1.5" >/dev/null
ctl wait 15 >/dev/null

echo "== grant 2 levels (16 points): baseline readout =="
ctl xp 2 >/dev/null 2>&1 || fail "ctl xp 2 failed"
ctl wait 10 >/dev/null
expect_readout "cei_hatch stored=0 level=2 progress_points=0 total=16" "baseline after xp grant"

echo "== differential: interacting the stone control changes nothing =="
click_block 2 100 0
expect_readout "cei_hatch stored=0 level=2 progress_points=0 total=16" "stone control inert"

echo "== deposit: empty-hand interact stores the whole balance =="
click_block 0 100 0
if [ "$SELFTEST" = 1 ]; then
    expect_readout "cei_hatch stored=999 level=0 progress_points=0 total=0" "SELFTEST inverted deposit (must fail)"
else
    expect_readout "cei_hatch stored=16 level=0 progress_points=0 total=0" "deposit moved all 16 points"
fi

echo "== deposit at 0 XP moves nothing =="
click_block 0 100 0
expect_readout "cei_hatch stored=16 level=0 progress_points=0 total=0" "second deposit at zero is a no-op"

echo "== withdraw: sneak interact retrieves everything =="
click_block 0 100 0 --sneak
expect_readout "cei_hatch stored=0 level=2 progress_points=0 total=16" "withdraw restored 16 points"

echo "== withdraw empty is a no-op; held item never deposits =="
click_block 0 100 0 --sneak
expect_readout "cei_hatch stored=0 level=2 progress_points=0 total=16" "empty withdraw no-op"
ctl give minecraft:stick 1 >/dev/null 2>&1 || true
ctl wait 10 >/dev/null
ctl select minecraft:stick >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
click_block 0 100 0
expect_readout "cei_hatch stored=0 level=2 progress_points=0 total=16" "held stick did not deposit"
ctl close >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl command "clear @s minecraft:stick" >/dev/null 2>&1 || true

echo "== refused readout: air position answers by name =="
note_seq
reply=$(ask "cei_hatch refused" "cei hatch 0 100 5")
echo "cei refused reply: '$reply'"
case "$reply" in
    *"cei_hatch refused: no experience hatch at 0 100 5"*) echo "OK readout refused" ;;
    *) fail "expected exact refusal, got: '$reply'" ;;
esac

echo "== screenshot (same run, offscreen) =="
ctl command "execute in minecraft:the_end run tp @s 0.5 101.0 2.5" >/dev/null
ctl look-at-block 0 100 0 up >/dev/null 2>&1 || true
ctl wait 10 >/dev/null
ctl screenshot "$SHOT_DIR/hatch.png" >/dev/null 2>&1 || echo "screenshot command failed (parsed readouts above remain primary)"
if [ -f "$SHOT_DIR/hatch.png" ]; then
    sha256sum "$SHOT_DIR/hatch.png"
    echo "SHOT:$SHOT_DIR/hatch.png"
fi

echo "== loot: break the hatch in survival, its item lands =="
ctl close >/dev/null 2>&1 || true
ctl give minecraft:iron_pickaxe 1 >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl select minecraft:iron_pickaxe >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run tp @s 0.5 101.0 0.5" >/dev/null
ctl command "gamemode survival" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl break 0 100 0 --timeout 60 >/dev/null 2>&1 || true
ctl wait 60 >/dev/null
inv=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_hatch"] // 0')
echo "hatch items after survival break: $inv"
[ "$inv" = "1" ] || fail "expected exactly 1 hatch from its loot table, inventory has $inv"
ctl command "gamemode creative" >/dev/null 2>&1 || true

echo "PASS: experience hatch deposit/withdraw core (16 points stored and restored, controls inert)"
exit 0
