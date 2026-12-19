#!/usr/bin/env bash
# In-game check for Create: Enchantment Industry slice 1 (Experience Hatch)
# + slice 2 (Super Experience pair).
#
# Layout at y=100 in The End (no ambient spawns):
#   (0,100,0) experience_hatch[facing=north]  -- deposit/withdraw target
#   (2,100,0) stone                           -- vanilla differential control
#   (1,100,3) crafting_table                  -- pair crafting station
#   (3,100,1) super_experience_block          -- pair loot-break target
#
# Lantern phase first: near orbs absorbed (stored 100 -> light=1), far orb
# untouched, player drain 16 -> stored=116, break loot == 1. (SELFTEST
# expects light=15 there and MUST fail naming the observed light.)
# Pair phase next: give nugget, shaped 9->1 at the table (output id+count,
# grid consumed), shapeless 1->9, survival-break loot == exactly 1 block.
# Then the player is granted 2 levels by `ctl xp` (16 points total), then:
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
#   SELFTEST=1 tools/e2e.sh  # inverts the cake bites expectation (2 != 1):
#                            # MUST exit 1 at the cake phase naming the
#                            # observed bites state.
#   EXPECT_MOD=0 tools/e2e.sh  # control leg on the unmodded game: our id must
#                            # be unknown and /cei must not answer.
#
# Screenshots are taken inside this same run (--offscreen), after the parsed
# assertions pass; the caller read-opens them and records verdict + sha256,
# then deletes the PNGs (they never ship).
set -uo pipefail

SELFTEST=${SELFTEST:-0}
EXPECT_MOD=${EXPECT_MOD:-1}
# Appended to an inverted SELFTEST assertion's failure message: the hosted
# workflow accepts a non-zero exit as "the inversion ran" only when the log
# carries this marker. Only the assertions that actually flip on SELFTEST=1
# get it, so an early environment failure is still a plain FAIL.
INVERTED_MARKER=""
[ "$SELFTEST" = 1 ] && INVERTED_MARKER=" (selftest, must fail)"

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

selftest_marker() { # suffix for an assertion the SELFTEST leg inverts; the hosted
    # workflow accepts the inverted leg only when its FAIL line carries this marker
    # (a non-zero exit elsewhere is retried, never accepted as the inversion).
    if [ "$SELFTEST" = 1 ]; then printf ' (selftest, must fail)'; fi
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

expect_readout() { # expected-substring label [failure-suffix]
    local reply
    reply=$(hatch_read)
    case "$reply" in
        *"$1"*) echo "OK $2: $1" ;;
        *) fail "expected readout containing '$1' ($2), got: '$reply'${3:-}" ;;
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
    ctl command "execute in minecraft:the_end run fill -12 99 -6 20 99 6 minecraft:stone" >/dev/null
    ctl command "execute in minecraft:the_end run tp @s 0.5 101.0 1.5" >/dev/null
    ctl wait 15 >/dev/null
    py=$(ctl state | jq -r '.player.position[1] // 0')
    echo "stand check $i: player y=$py"
    awk -v y="$py" 'BEGIN { exit !(y > 99.9 && y < 100.1) }' && { standing=1; break; }
done
[ -n "$standing" ] || fail "player never stood on the y=99 floor (last y=$py)"

# The survival loot phases below run in The End; the Ender Dragon slew the
# player mid-phase on run 50262225454 and the pickup read raced it. The End
# only exists once entered, so remove the dragon HERE (an earlier kill at
# launch answered "No entity was found" - measured in run 50264424360) and
# prove it with the Health probe: after the kill it must answer no entity.
dragon_health() { ctl command "execute in minecraft:the_end run data get entity @e[type=minecraft:ender_dragon,limit=1] Health" 2>&1 | tail -1; }
echo "dragon health before: $(dragon_health)"
ctl command "execute in minecraft:the_end run kill @e[type=minecraft:ender_dragon]" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
echo "dragon health after: $(dragon_health)"

# Killing the dragon can open the end-credits win screen, which blocks every
# later interact ("the win screen is open; close it first" - measured in run
# 50293339941 where the cake phase could not cut). Close whatever the kill
# left open and prove no screen survives before the phases start (the screen
# command names the in-world state "playing"; run 50295639454 measured it).
screen_name() { ctl screen 2>/dev/null | jq -r '.screen // "none"' 2>/dev/null || echo unknown; }
for _ in 1 2 3 4 5; do
    scr=$(screen_name)
    case "$scr" in playing|none) break ;; esac
    ctl close >/dev/null 2>&1 || true
    ctl wait 5 >/dev/null
done
echo "screen after dragon kill: $(screen_name)"
case "$(screen_name)" in
    playing|none) ;;
    *) fail "a screen stayed open after the dragon kill: $(screen_name)" ;;
esac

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

echo "== Experience Cake: knife cut slices, bites advance, last cut removes =="
setblock "9 100 0 createenchantmentindustry:experience_cake[bites=0]"
ctl wait 15 >/dev/null
cstate=$(ctl block 9 100 0 | jq -r '.state // empty')
echo "cake state at 9,100,0: '$cstate'"
case "$cstate" in
    *experience_cake*bites=0*) echo "OK cake placed whole" ;;
    *) fail "cake did not bind at 9,100,0, got: '$cstate'" ;;
esac
ctl command "clear @s" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl give createenchantmentindustry:experience_cake_base 1 >/dev/null 2>&1 || true
ctl give createenchantmentindustry:experience_cake_slice 1 >/dev/null 2>&1 || true
ctl wait 10 >/dev/null
echo "base=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake_base"] // 0') slice=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake_slice"] // 0')"
[ "$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake_base"] // 0')" = "1" ] || fail "experience_cake_base give/readback failed"
[ "$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake_slice"] // 0')" = "1" ] || fail "experience_cake_slice give/readback failed"
ctl command "clear @s" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl command "execute in minecraft:the_end run tp @s 9.5 101.0 1.5" >/dev/null
ctl wait 10 >/dev/null

echo "-- no-knife differential: stick cannot cut --"
ctl give minecraft:stick 1 >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl select minecraft:stick >/dev/null 2>&1 || true
ctl wait 3 >/dev/null
click_block 9 100 0
cstate=$(ctl block 9 100 0 | jq -r '.state // empty')
slice_n=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake_slice"] // 0')
echo "after stick click: state='$cstate' slices=$slice_n"
case "$cstate" in
    *bites=0*) ;;
    *) fail "stick cut the cake (state '$cstate')" ;;
esac
[ "$slice_n" = "0" ] || fail "stick produced a slice (slices=$slice_n)"

echo "-- stone differential: sword on stone cuts nothing --"
ctl give minecraft:iron_sword 1 >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl select minecraft:iron_sword >/dev/null 2>&1 || true
ctl wait 3 >/dev/null
click_block 2 100 0
slice_n=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake_slice"] // 0')
echo "after sword-on-stone: slices=$slice_n stone=$(block_at 2 100 0)"
[ "$slice_n" = "0" ] || fail "sword on stone produced a slice (slices=$slice_n)"
[ "$(block_at 2 100 0)" = "minecraft:stone" ] || fail "stone control was damaged"

echo "-- knife cuts: first cut -> slice + bites=1 --"
click_block 9 100 0
ctl wait 15 >/dev/null
slice_n=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake_slice"] // 0')
cstate=$(ctl block 9 100 0 | jq -r '.state // empty')
if [ "$SELFTEST" = 1 ]; then
    want_bites="bites=2"
else
    want_bites="bites=1"
fi
echo "after first knife cut: slices=$slice_n state='$cstate' (want $want_bites)"
[ "$slice_n" = "1" ] || fail "first knife cut gave $slice_n slices, expected 1: '$cstate'"
case "$cstate" in
    *"$want_bites"*) echo "OK first cut: 1 slice, $want_bites" ;;
    *) fail "expected cake state containing '$want_bites' after first cut, got: '$cstate'$INVERTED_MARKER" ;;
esac

echo "-- cut to the end: bites 2..6, seventh cut removes the block --"
for i in 1 2 3 4 5 6; do
    click_block 9 100 0
done
cstate=$(ctl block 9 100 0 | jq -r '.state // empty')
slice_n=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake_slice"] // 0')
echo "after seventh cut: state='$cstate' slices=$slice_n"
[ "$slice_n" = "7" ] || fail "expected 7 slices after cutting the whole cake, got $slice_n"
got_block=$(block_at 9 100 0)
case "$got_block" in
    minecraft:air) echo "OK last cut removed the cake block, 7 slices total" ;;
    *) fail "cake block still present after last cut: '$got_block' ('$cstate')" ;;
esac

echo "-- cake loot: fresh cake broken in survival drops exactly 1 cake --"
setblock "9 100 0 createenchantmentindustry:experience_cake[bites=0]"
ctl wait 10 >/dev/null
ctl command "clear @s createenchantmentindustry:experience_cake" >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run tp @s 9.5 101.0 0.5" >/dev/null
ctl command "gamemode survival" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl break 9 100 0 --timeout 60 >/dev/null 2>&1 || true
ctl wait 30 >/dev/null
cake_inv=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_cake"] // 0')
echo "cake items after survival break: $cake_inv"
[ "$cake_inv" = "1" ] || fail "expected exactly 1 experience_cake from its loot table, inventory has $cake_inv"
ctl command "gamemode creative" >/dev/null 2>&1 || true

echo "== Ender Woven Bag: capture, readout, redstone release, loot =="
setblock "7 100 0 createenchantmentindustry:ender_woven_bag[facing=north,powered=false]"
ctl wait 15 >/dev/null
bstate=$(ctl block 7 100 0 | jq -r '.state // empty')
echo "bag state at 7,100,0: '$bstate'"
case "$bstate" in
    *ender_woven_bag*facing=north*powered=false*) echo "OK bag placed unpowered" ;;
    *) fail "bag did not bind at 7,100,0, got: '$bstate'" ;;
esac
ctl command "execute in minecraft:the_end run kill @e[type=minecraft:cow]" >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run tp @s 7.5 101.0 6.5" >/dev/null
ctl wait 10 >/dev/null
ctl command "execute in minecraft:the_end run summon minecraft:cow 7.5 101 0.5" >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run summon minecraft:cow 17.5 101 0" >/dev/null 2>&1 || true
ctl wait 30 >/dev/null
near_cows=$(ctl entities 25 cow 2>/dev/null | jq '[.entities[]? | select((.pos[0]-7.5|fabs) <= 2.0 and (.pos[2]-0.5|fabs) <= 2.0)] | length')
far_cows=$(ctl entities 30 cow 2>/dev/null | jq '[.entities[]? | select(.pos[0] > 16)] | length')
echo "cows after capture window: near=$near_cows far=$far_cows"
[ "$near_cows" = "0" ] || fail "near cow was not captured (near=$near_cows)"
[ "$far_cows" = "1" ] || fail "far cow differential was touched (far=$far_cows)"
note_seq
breply=$(ask "cei_bag" "cei bag 7 100 0")
echo "cei bag reply: '$breply'"
# SELFTEST inverts at the cake phase (first phase); bag expectation stays exact.
want_bag="cei_bag stored=1 kinds=[minecraft:cow] powered=false"
case "$breply" in
    *"$want_bag"*) echo "OK bag captured the cow: $want_bag" ;;
    *) fail "expected readout containing '$want_bag' (bag capture), got: '$breply'" ;;
esac

echo "-- release: powered lever neighbour powers the bag, cow returns --"
# Measured: a redstone_block neighbour reads no signal on this surface
# (has_neighbor_signal false in preflight); a powered lever is the proven source.
setblock "7 100 1 minecraft:lever[face=floor,facing=north,powered=true]"
ctl wait 30 >/dev/null
bstate=$(ctl block 7 100 0 | jq -r '.state // empty')
echo "bag state while powered: '$bstate'"
case "$bstate" in
    *powered=true*) echo "OK bag powered by redstone neighbour" ;;
    *) fail "bag did not read powered=true from the redstone neighbour, got: '$bstate'" ;;
esac
rel_cows=$(ctl entities 10 cow 2>/dev/null | jq '[.entities[]? | select((.pos[0]-7.5|fabs) <= 3.0 and (.pos[2]-0.5|fabs) <= 3.0)] | length')
echo "cows near bag after release: $rel_cows"
[ "$rel_cows" = "1" ] || fail "captured cow was not released by the bag (near=$rel_cows)"
note_seq
breply=$(ask "cei_bag" "cei bag 7 100 0")
echo "cei bag reply after release: '$breply'"
case "$breply" in
    *"cei_bag stored=0 kinds=[] powered=true"*) echo "OK bag empty after release" ;;
    *) fail "expected empty bag readout after release, got: '$breply'" ;;
esac
setblock "7 100 1 minecraft:air"
ctl wait 20 >/dev/null
bstate=$(ctl block 7 100 0 | jq -r '.state // empty')
echo "bag state after redstone removal: '$bstate'"
case "$bstate" in
    *powered=false*) echo "OK bag unpowered again" ;;
    *) fail "bag did not return to powered=false, got: '$bstate'" ;;
esac

echo "-- bag loot: survival pickaxe break drops exactly 1 bag --"
ctl command "clear @s createenchantmentindustry:ender_woven_bag" >/dev/null 2>&1 || true
ctl give minecraft:iron_pickaxe 1 >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl select minecraft:iron_pickaxe >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run tp @s 7.5 101.0 0.5" >/dev/null
ctl command "gamemode survival" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl break 7 100 0 --timeout 60 >/dev/null 2>&1 || true
ctl wait 30 >/dev/null
bag_inv=$(ctl inventory | jq -r '.counts["createenchantmentindustry:ender_woven_bag"] // 0')
echo "bag items after survival break: $bag_inv"
[ "$bag_inv" = "1" ] || fail "expected exactly 1 ender_woven_bag from its loot table, inventory has $bag_inv"
ctl command "gamemode creative" >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run kill @e[type=minecraft:cow]" >/dev/null 2>&1 || true

echo "== Experience Lantern: orb absorb + light, far differential, player drain, loot =="
setblock "5 100 0 createenchantmentindustry:experience_lantern[facing=north,light=0]"
ctl wait 15 >/dev/null
lstate=$(ctl block 5 100 0 | jq -r '.state // empty')
echo "lantern state at 5,100,0: '$lstate'"
case "$lstate" in
    *experience_lantern*light=0*) echo "OK lantern placed dark" ;;
    *) fail "lantern did not bind at 5,100,0, got: '$lstate'" ;;
esac
ctl command "kill @e[type=minecraft:experience_orb]" >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run tp @s 5.5 101.0 6.5" >/dev/null
ctl wait 10 >/dev/null
ctl command "execute in minecraft:the_end run summon minecraft:experience_orb 5.5 101 0.5 {Value:50}" >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run summon minecraft:experience_orb 6.0 101 0.5 {Value:50}" >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run summon minecraft:experience_orb 17.5 101 0 {Value:7}" >/dev/null 2>&1 || true
ctl wait 3 >/dev/null
near_before=$(ctl entities 20 experience_orb 2>/dev/null | jq '[.entities[]? | select((.pos[0]-5.5|fabs) <= 1.5 and (.pos[2]-0.5|fabs) <= 1.5)] | length')
far_before=$(ctl entities 25 experience_orb 2>/dev/null | jq '[.entities[]? | select(.pos[0] > 16)] | length')
echo "orbs before drain: near=$near_before far=$far_before"
# A drain tick can fire inside the count window (phase luck, measured
# hosted): then the orbs are already absorbed and light is already > 0.
pre_light=$(ctl block 5 100 0 | jq -r '.state // empty')
echo "lantern state at count time: '$pre_light'"
if [ "$near_before" -lt 1 ]; then
    case "$pre_light" in
        *light=0*) fail "near orbs did not spawn by the lantern (near=$near_before, light still 0)" ;;
        *) echo "OK near orbs already absorbed before count (light already > 0)" ;;
    esac
fi
[ "$far_before" = "1" ] || fail "far orb did not spawn (far=$far_before)"
ctl wait 60 >/dev/null
near_after=$(ctl entities 20 experience_orb 2>/dev/null | jq '[.entities[]? | select((.pos[0]-5.5|fabs) <= 1.5 and (.pos[2]-0.5|fabs) <= 1.5)] | length')
far_after=$(ctl entities 25 experience_orb 2>/dev/null | jq '[.entities[]? | select(.pos[0] > 16)] | length')
echo "orbs after drain: near=$near_after far=$far_after"
[ "$near_after" = "0" ] || fail "near orbs were not absorbed (near=$near_after)"
[ "$far_after" = "1" ] || fail "far orb differential was touched (far=$far_after)"
lstate=$(ctl block 5 100 0 | jq -r '.state // empty')
if [ "$SELFTEST" = 1 ]; then
    want_light="light=15"
else
    want_light="light=1"
fi
echo "lantern state after absorb: '$lstate' (want $want_light)"
case "$lstate" in
    *"$want_light"*) echo "OK lantern light ${want_light#light=} after absorbing 100 points" ;;
    *) fail "expected lantern state containing '$want_light' after absorb, got: '$lstate'$INVERTED_MARKER" ;;
esac

echo "-- player drain: stand in the box with 16 points, lantern takes them --"
ctl command "execute in minecraft:the_end run tp @s 5.5 101.0 0.5" >/dev/null
ctl wait 10 >/dev/null
ctl xp 2 >/dev/null 2>&1 || fail "ctl xp 2 (lantern leg) failed"
ctl wait 40 >/dev/null
note_seq
lreply=$(ask "cei_lantern" "cei lantern 5 100 0")
echo "cei lantern reply: '$lreply'"
case "$lreply" in
    *"cei_lantern stored=116 light=1 level=0"*) echo "OK player drained 16 into lantern (stored=116)" ;;
    *) fail "expected cei_lantern stored=116 light=1 level=0, got: '$lreply'" ;;
esac
ctl command "execute in minecraft:the_end run tp @s 5.5 101.0 3.5" >/dev/null
ctl wait 10 >/dev/null

echo "-- lantern loot: survival pickaxe break drops exactly 1 lantern --"
ctl command "clear @s createenchantmentindustry:experience_lantern" >/dev/null 2>&1 || true
ctl give minecraft:iron_pickaxe 1 >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl select minecraft:iron_pickaxe >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run tp @s 5.5 101.0 0.5" >/dev/null
ctl command "gamemode survival" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl break 5 100 0 --timeout 60 >/dev/null 2>&1 || true
ctl wait 30 >/dev/null
lant_inv=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_lantern"] // 0')
echo "lantern items after survival break: $lant_inv"
[ "$lant_inv" = "1" ] || fail "expected exactly 1 experience_lantern from its loot table, inventory has $lant_inv"
ctl command "gamemode creative" >/dev/null 2>&1 || true
ctl command "kill @e[type=minecraft:experience_orb]" >/dev/null 2>&1 || true
setblock "5 100 0 createenchantmentindustry:experience_lantern[facing=north,light=0]"
ctl wait 10 >/dev/null

echo "== Super Experience pair: give, craft 9->1, unpack 1->9, break loot =="
# Crafting helpers (crystalix-proven route): grid slots 100..108, result 200;
# pick a hotbar stack onto the cursor, then place it into the grid slot.
TABLE_X=1; TABLE_Y=100; TABLE_Z=3
screen_name() { ctl screen | jq -r 'if type=="array" then .[0].screen else .screen end' 2>/dev/null; }
count_item() { ctl inventory | jq -r --arg i "$1" '.counts[$i] // 0'; }
result_of() { ctl ui | jq -r '[.widgets[] | select(.id=="slot-200") | .stack.item][0] // "empty"'; }
result_count() { ctl ui | jq -r '[.widgets[] | select(.id=="slot-200") | .stack.count][0] // 0'; }
grid_nonempty() { ctl ui | jq -r '[.widgets[] | select(.id|test("^slot-10[0-8]$")) | .stack.item // empty] | length'; }
open_table() {
    local face i reply
    for face in south north up east west down; do
        for i in 1 2; do
            ctl look-at-block "$TABLE_X" "$TABLE_Y" "$TABLE_Z" "$face" >/dev/null 2>&1 || true
            ctl wait 1 >/dev/null || true
            reply=$(ctl interact "$TABLE_X" "$TABLE_Y" "$TABLE_Z" "$face" 2>&1) || true
            ctl wait 2 >/dev/null || true
            if [ "$(screen_name)" = "inventory" ]; then
                echo "  opened crafting table (face $face): $reply"
                return 0
            fi
        done
    done
    echo "  interact replies (last): $reply; screen=$(screen_name)" >&2
    return 1
}
setblock "$TABLE_X $TABLE_Y $TABLE_Z minecraft:crafting_table"
ctl command "execute in minecraft:the_end run tp @s 1.5 101.0 5.5" >/dev/null
ctl wait 15 >/dev/null
ctl command "clear @s" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl give createenchantmentindustry:super_experience_nugget 1 >/dev/null 2>&1 || true
ctl wait 10 >/dev/null
nugget_given=$(count_item createenchantmentindustry:super_experience_nugget)
echo "nugget give readback: $nugget_given"
[ "$nugget_given" = "1" ] || fail "super_experience_nugget give/readback failed (count=$nugget_given)"
ctl command "clear @s" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null

echo "-- shaped: 9 nuggets in slots 100..108 -> 1 block, grid consumed --"
for hb in 0 1 2 3 4 5 6 7 8; do
    ctl command "item replace entity @s hotbar.$hb with createenchantmentindustry:super_experience_nugget 1" >/dev/null 2>&1 || true
    ctl wait 2 >/dev/null
done
open_table || fail "shaped: could not open crafting table"
for hb in 0 1 2 3 4 5 6 7 8; do
    ctl click-slot "$hb" >/dev/null 2>&1; ctl wait 1 >/dev/null
    ctl click-slot "$((100 + hb))" >/dev/null 2>&1; ctl wait 1 >/dev/null
done
ctl wait 3 >/dev/null
shaped_result=$(result_of); shaped_count=$(result_count)
echo "shaped grid result = $shaped_result x$shaped_count"
[ "$shaped_result" = "createenchantmentindustry:super_experience_block" ] || fail "shaped produced '$shaped_result', expected createenchantmentindustry:super_experience_block"
[ "$shaped_count" = "1" ] || fail "shaped produced $shaped_count blocks, expected 1"
ctl click-slot 200 >/dev/null 2>&1; ctl wait 3 >/dev/null
left=$(grid_nonempty)
echo "shaped ingredient cells left = $left; block items = $(count_item createenchantmentindustry:super_experience_block)"
[ "$left" = "0" ] || fail "shaped did not consume its 9 nuggets ($left cells left)"
[ "$(count_item createenchantmentindustry:super_experience_block)" = "1" ] || fail "crafted block did not reach inventory"
ctl close >/dev/null 2>&1 || true; ctl wait 3 >/dev/null

echo "-- shapeless: 1 block in slot 100 -> 9 nuggets, grid consumed --"
ctl command "clear @s" >/dev/null 2>&1 || true; ctl wait 3 >/dev/null
ctl command "item replace entity @s hotbar.0 with createenchantmentindustry:super_experience_block 1" >/dev/null 2>&1 || true
ctl wait 3 >/dev/null
open_table || fail "unpack: could not open crafting table"
ctl click-slot 0 >/dev/null 2>&1; ctl wait 1 >/dev/null
ctl click-slot 100 >/dev/null 2>&1; ctl wait 1 >/dev/null
ctl wait 3 >/dev/null
unpack_result=$(result_of); unpack_count=$(result_count)
echo "unpack grid result = $unpack_result x$unpack_count"
if [ "$SELFTEST" = 1 ]; then
    want_count=8
else
    want_count=9
fi
[ "$unpack_result" = "createenchantmentindustry:super_experience_nugget" ] || fail "unpack produced '$unpack_result', expected createenchantmentindustry:super_experience_nugget"
[ "$unpack_count" = "$want_count" ] || fail "unpack produced $unpack_count nuggets, expected $want_count (observed result count $unpack_count)$INVERTED_MARKER"
ctl click-slot 200 >/dev/null 2>&1; ctl wait 3 >/dev/null
left=$(grid_nonempty)
echo "unpack ingredient cells left = $left; nugget items = $(count_item createenchantmentindustry:super_experience_nugget)"
[ "$left" = "0" ] || fail "unpack did not consume its block ($left cells left)"
[ "$(count_item createenchantmentindustry:super_experience_nugget)" = "9" ] || fail "unpacked nuggets did not reach inventory (count=$(count_item createenchantmentindustry:super_experience_nugget))"
ctl close >/dev/null 2>&1 || true; ctl wait 3 >/dev/null

echo "-- pair loot: survival pickaxe break drops exactly 1 block --"
ctl command "clear @s createenchantmentindustry:super_experience_block" >/dev/null 2>&1 || true
setblock "3 100 1 createenchantmentindustry:super_experience_block"
ctl wait 10 >/dev/null
sstate=$(ctl block 3 100 1 | jq -r '.state // empty')
echo "super block state at 3,100,1: '$sstate'"
case "$sstate" in
    createenchantmentindustry:super_experience_block*) echo "OK super block placed" ;;
    *) fail "super block did not bind at 3,100,1, got: '$sstate'" ;;
esac
ctl give minecraft:iron_pickaxe 1 >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl select minecraft:iron_pickaxe >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run tp @s 3.5 101.0 1.5" >/dev/null
ctl command "gamemode survival" >/dev/null 2>&1 || true
ctl wait 5 >/dev/null
ctl break 3 100 1 --timeout 60 >/dev/null 2>&1 || true
ctl wait 30 >/dev/null
super_inv=$(count_item createenchantmentindustry:super_experience_block)
echo "super block items after survival break: $super_inv"
[ "$super_inv" = "1" ] || fail "expected exactly 1 super_experience_block from its loot table, inventory has $super_inv"
ctl command "gamemode creative" >/dev/null 2>&1 || true
ctl command "execute in minecraft:the_end run tp @s 0.5 101.0 1.5" >/dev/null
ctl wait 10 >/dev/null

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
    expect_readout "cei_hatch stored=999 level=0 progress_points=0 total=0" "SELFTEST inverted deposit (must fail)" "$INVERTED_MARKER"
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
# The dragon kill drops its egg near the fight centre; run 50305481336 measured
# it sitting at [0,101,0] directly on the hatch and the break answered "no face
# of block [0, 100, 0] is visible from here: minecraft:dragon_egg ... in the
# way". Read it, clear the volume above the hatch, then aim down and break.
obstacle=$(ctl block 0 101 0 | jq -r '.state // empty')
echo "block above the hatch before the loot break: '$obstacle'"
ctl command "execute in minecraft:the_end run fill -2 101 -2 2 104 2 minecraft:air" >/dev/null
ctl wait 5 >/dev/null
echo "block above the hatch after the clear: '$(ctl block 0 101 0 | jq -r '.state // empty')'"
# Aim down: the player stands on the hatch, so its top face is under the feet
# and `ctl break` may find no visible face from a level view.
ctl look-at-block 0 100 0 down >/dev/null 2>&1 || true
break_reply=$(ctl break 0 100 0 --timeout 60 2>&1) || true
echo "break reply: $break_reply"
ctl wait 20 >/dev/null
after=$(ctl block 0 100 0 | jq -r '.state // empty')
echo "hatch block after survival break: '$after'"
[ "$after" = "minecraft:air" ] || fail "the hatch did not break in survival (state '$after')"
inv=0
for _ in 1 2 3 4 5; do
    inv=$(ctl inventory | jq -r '.counts["createenchantmentindustry:experience_hatch"] // 0')
    [ "$inv" = "1" ] && break
    ctl wait 20 >/dev/null
done
echo "hatch items after survival break: $inv"
[ "$inv" = "1" ] || fail "expected exactly 1 hatch from its loot table, inventory has $inv"
ctl command "gamemode creative" >/dev/null 2>&1 || true

echo "PASS: hatch + pair + lantern + bag + cake cutting (all mechanics green)"
exit 0
