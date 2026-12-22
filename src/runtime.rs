//! Pure Experience Hatch rules (slice 1): vanilla experience-point maths and
//! the deposit/withdraw plans. No game types here — the glue in `lib.rs`
//! reads the player's level/progress, calls these, and writes the level and
//! in-level points back through the pin's level-wise XP setters.
//!
//! The curve constants are vanilla's experience table (points needed to
//! leave a level), re-derived here from the thresholds the test pins.

/// Points needed to go from `level` to `level + 1` (vanilla curve).
#[must_use]
pub const fn points_for_next_level(level: i32) -> i32 {
    if level >= 31 {
        9 * level - 158
    } else if level >= 16 {
        5 * level - 38
    } else {
        2 * level + 7
    }
}

/// Total points needed to reach `level` from level 0 with an empty bar
/// (closed-form sums of [`points_for_next_level`]).
#[must_use]
pub const fn total_to_reach(level: i32) -> i64 {
    let level = level as i64;
    if level <= 16 {
        level * level + 6 * level
    } else if level <= 31 {
        352 + 5 * ((level + 15) * (level - 16) / 2) - 38 * (level - 16)
    } else {
        1507 + 9 * ((level + 30) * (level - 31) / 2) - 158 * (level - 31)
    }
}

/// A player's whole balance: `total_to_reach(level) + progress_points`.
#[must_use]
pub const fn total_points(level: i32, progress_points: i32) -> i64 {
    total_to_reach(level) + progress_points as i64
}

/// Splits a point total back into `(level, progress_points)`.
#[must_use]
pub fn split_total(mut total: i64) -> (i32, i32) {
    let mut level: i32 = 0;
    loop {
        let needed = points_for_next_level(level) as i64;
        if total < needed {
            return (level, total as i32);
        }
        total -= needed;
        level += 1;
    }
}

/// Drains `amount` from a balance of `total`; `None` when the balance cannot
/// pay. Returns the new total.
#[must_use]
pub fn drain(total: i64, amount: i64) -> Option<i64> {
    if amount < 0 || amount > total {
        None
    } else {
        Some(total - amount)
    }
}

/// Deposit plan (scroll = ALL, the upstream default): every point the player
/// carries moves into the hatch. Returns `(moved, new_stored)`.
#[must_use]
pub fn plan_deposit(stored: i64, player_total: i64) -> (i64, i64) {
    let moved = player_total.max(0);
    (moved, stored.saturating_add(moved))
}

/// Withdraw plan: every stored point moves to the player, capped at what one
/// grant call accepts (`i32::MAX` points). Returns `(moved, new_stored)`.
#[must_use]
pub fn plan_withdraw(stored: i64) -> (i64, i64) {
    let moved = stored.clamp(0, i64::from(i32::MAX));
    (moved, stored - moved)
}

/// Nuggets packed into one Block of Super Experience (jar census: 3x3).
pub const NUGGETS_PER_BLOCK: u32 = 9;

/// Packs nuggets into whole blocks: `(blocks, leftover_nuggets)`.
#[must_use]
pub const fn pack_nuggets(nuggets: u32) -> (u32, u32) {
    (nuggets / NUGGETS_PER_BLOCK, nuggets % NUGGETS_PER_BLOCK)
}

/// Unpacks blocks into nuggets (saturating; counts never approach the cap).
#[must_use]
pub fn unpack_blocks(blocks: u32) -> u32 {
    blocks.saturating_mul(NUGGETS_PER_BLOCK)
}

/// Experience Lantern defaults (upstream config values, jar-verified at gate).
pub const LANTERN_CAPACITY_POINTS: i64 = 1000;
/// Points drained from one player per drain tick.
pub const LANTERN_DRAIN_RATE: i64 = 50;
/// Drain runs every this many level ticks.
pub const LANTERN_DRAIN_INTERVAL_TICKS: u64 = 10;
/// Pull reach beyond the absorb box, in blocks (upstream pullRadius).
pub const LANTERN_PULL_RADIUS: f64 = 10.0;
/// Pull force multiplier (upstream pullForceMultiplier).
pub const LANTERN_PULL_FORCE_MULTIPLIER: f64 = 0.075;

/// Lantern glow: `floor(amount / capacity * 15)` clamped to 0..=15.
#[must_use]
pub fn light_for(amount_points: i64) -> i32 {
    let scaled = amount_points * 15 / LANTERN_CAPACITY_POINTS;
    scaled.clamp(0, 15) as i32
}

/// Absorbs one orb worth `orb_total` points into a store at `stored`:
/// returns `(inserted, orb_remaining)`.
#[must_use]
pub fn absorb_orb(stored: i64, orb_total: i64) -> (i64, i64) {
    let space = (LANTERN_CAPACITY_POINTS - stored).max(0);
    let want = orb_total.max(0);
    let inserted = space.min(want);
    (inserted, want - inserted)
}

/// Points charged to one player in a drain: rate-capped, balance-capped,
/// and capped by the store's free space (charge only what fits).
#[must_use]
pub fn player_charge(player_total: i64, stored: i64) -> i64 {
    let space = (LANTERN_CAPACITY_POINTS - stored).max(0);
    player_total.clamp(0, LANTERN_DRAIN_RATE).min(space)
}

/// Whether `pos` is inside the axis-aligned box of half-width `half` around
/// `centre` (inclusive edges).
#[must_use]
pub fn in_box(centre: [f64; 3], pos: [f64; 3], half: f64) -> bool {
    (0..3).all(|i| (pos[i] - centre[i]).abs() <= half)
}

/// Pull velocity for one orb: unchanged when it already moves fast
/// (upstream gate 0.5) or sits on the centre; otherwise the current
/// velocity plus a push toward the centre scaled by force/dist.
#[must_use]
pub fn pull_velocity(centre: [f64; 3], orb_pos: [f64; 3], vel: [f64; 3]) -> [f64; 3] {
    let speed = (vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]).sqrt();
    let delta = [
        centre[0] - orb_pos[0],
        centre[1] - orb_pos[1],
        centre[2] - orb_pos[2],
    ];
    let dist = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
    if speed > 0.5 || dist == 0.0 {
        return vel;
    }
    let push = LANTERN_PULL_FORCE_MULTIPLIER / dist;
    [
        vel[0] + delta[0] / dist * push,
        vel[1] + delta[1] / dist * push,
        vel[2] + delta[2] / dist * push,
    ]
}

/// Ender Woven Bag defaults (upstream config values, jar-verified at gate).
pub const BAG_CAPACITY: usize = 6;
/// Capture box half-width from the block centre (upstream AABB inflated 1).
pub const BAG_CAPTURE_HALF: f64 = 1.5;
/// Pull reach beyond the capture box, in blocks (upstream pullRadius).
pub const BAG_PULL_RADIUS: f64 = 5.0;
/// Pull force multiplier (upstream pullForceMultiplier).
pub const BAG_PULL_FORCE_MULTIPLIER: f64 = 0.1;

/// Free capture slots left in a bag holding `stored` entities.
#[must_use]
pub fn bag_free_slots(stored: usize) -> usize {
    BAG_CAPACITY.saturating_sub(stored)
}

/// How many of the `candidates` in the box are actually captured now:
/// bounded by the free slots (upstream stops capturing when full).
#[must_use]
pub fn bag_capture_count(stored: usize, candidates: usize) -> usize {
    bag_free_slots(stored).min(candidates)
}

/// Pops the most recently captured entity kind (LIFO release order).
#[must_use]
pub fn bag_release_pop<T>(stored: &mut Vec<T>) -> Option<T> {
    stored.pop()
}

/// Pull velocity with an explicit force multiplier (lantern and bag share
/// the shape; their multipliers differ).
#[must_use]
pub fn pull_velocity_at(
    centre: [f64; 3],
    orb_pos: [f64; 3],
    vel: [f64; 3],
    force: f64,
) -> [f64; 3] {
    let speed = (vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]).sqrt();
    let delta = [
        centre[0] - orb_pos[0],
        centre[1] - orb_pos[1],
        centre[2] - orb_pos[2],
    ];
    let dist = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
    if speed > 0.5 || dist == 0.0 {
        return vel;
    }
    let push = force / dist;
    [
        vel[0] + delta[0] / dist * push,
        vel[1] + delta[1] / dist * push,
        vel[2] + delta[2] / dist * push,
    ]
}

/// Vanilla cake bites range is 0..=6; cutting at 6 removes the block.
pub const MAX_BITES: i32 = 6;

/// Whether a cut is possible at `bites` (valid cake state range).
#[must_use]
pub const fn cut_allowed(bites: i32) -> bool {
    bites >= 0 && bites <= MAX_BITES
}

/// Bites after one cut: `Some(bites + 1)` while the cake remains,
/// `None` when the last cut removes the block.
#[must_use]
pub const fn next_bites(bites: i32) -> Option<i32> {
    if bites < MAX_BITES {
        Some(bites + 1)
    } else {
        None
    }
}

/// Total slices one whole cake yields (one per bite state, last included).
#[must_use]
pub const fn slices_per_cake() -> i32 {
    MAX_BITES + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_curve_matches_known_thresholds() {
        // Points to leave levels 0, 1, 15, 16, 30, 31 (vanilla table).
        assert_eq!(points_for_next_level(0), 7);
        assert_eq!(points_for_next_level(1), 9);
        assert_eq!(points_for_next_level(15), 37);
        assert_eq!(points_for_next_level(16), 42);
        assert_eq!(points_for_next_level(30), 112);
        assert_eq!(points_for_next_level(31), 121);
    }

    #[test]
    fn total_to_reach_matches_known_totals() {
        assert_eq!(total_to_reach(0), 0);
        assert_eq!(total_to_reach(1), 7);
        assert_eq!(total_to_reach(2), 16);
        assert_eq!(total_to_reach(3), 27);
        assert_eq!(total_to_reach(16), 352);
        assert_eq!(total_to_reach(31), 1507);
    }

    #[test]
    fn split_total_round_trips() {
        for total in [0_i64, 1, 6, 7, 16, 27, 351, 352, 1507, 1508, 100_000] {
            let (level, progress) = split_total(total);
            assert_eq!(total_points(level, progress), total, "total {total}");
            assert!(progress >= 0 && progress < points_for_next_level(level));
        }
        assert_eq!(split_total(16), (2, 0));
    }

    #[test]
    fn drain_refuses_more_than_the_balance() {
        assert_eq!(drain(16, 16), Some(0));
        assert_eq!(drain(16, 17), None);
        assert_eq!(drain(16, 0), Some(16));
        assert_eq!(drain(0, 1), None);
        assert_eq!(drain(27, 10), Some(17));
    }

    #[test]
    fn deposit_moves_the_whole_balance() {
        assert_eq!(plan_deposit(0, 16), (16, 16));
        assert_eq!(plan_deposit(5, 0), (0, 5));
        assert_eq!(plan_deposit(5, -3), (0, 5));
    }

    #[test]
    fn withdraw_moves_everything_up_to_one_grant() {
        assert_eq!(plan_withdraw(0), (0, 0));
        assert_eq!(plan_withdraw(16), (16, 0));
        let cap = i64::from(i32::MAX);
        assert_eq!(plan_withdraw(cap + 5), (cap, 5));
    }
    #[test]
    fn nine_nuggets_pack_into_one_block() {
        assert_eq!(NUGGETS_PER_BLOCK, 9);
        assert_eq!(pack_nuggets(9), (1, 0));
        assert_eq!(pack_nuggets(0), (0, 0));
        assert_eq!(pack_nuggets(8), (0, 8));
        assert_eq!(pack_nuggets(19), (2, 1));
    }

    #[test]
    fn one_block_unpacks_to_nine_nuggets() {
        assert_eq!(unpack_blocks(1), 9);
        assert_eq!(unpack_blocks(0), 0);
        assert_eq!(unpack_blocks(3), 27);
    }

    #[test]
    fn pack_unpack_round_trips() {
        for blocks in [0_u32, 1, 2, 7] {
            assert_eq!(pack_nuggets(unpack_blocks(blocks)), (blocks, 0));
        }
    }
    #[test]
    fn light_follows_stored_fraction() {
        assert_eq!(light_for(0), 0);
        assert_eq!(light_for(66), 0);
        assert_eq!(light_for(67), 1);
        assert_eq!(light_for(100), 1);
        assert_eq!(light_for(116), 1);
        assert_eq!(light_for(500), 7);
        assert_eq!(light_for(1000), 15);
        assert_eq!(light_for(5000), 15);
        assert_eq!(light_for(-5), 0);
    }

    #[test]
    fn absorb_fills_then_leaves_the_remainder_in_the_orb() {
        assert_eq!(absorb_orb(0, 50), (50, 0));
        assert_eq!(absorb_orb(980, 50), (20, 30));
        assert_eq!(absorb_orb(1000, 50), (0, 50));
        assert_eq!(absorb_orb(0, 0), (0, 0));
    }

    #[test]
    fn player_charge_is_rate_balance_and_space_capped() {
        assert_eq!(player_charge(16, 100), 16);
        assert_eq!(player_charge(500, 100), 50);
        assert_eq!(player_charge(500, 990), 10);
        assert_eq!(player_charge(0, 0), 0);
    }

    #[test]
    fn absorb_box_edges_are_inclusive() {
        let c = [5.5, 100.5, 0.5];
        assert!(in_box(c, [5.5, 101.0, 0.5], 1.0));
        assert!(in_box(c, [6.5, 100.5, 0.5], 1.0));
        assert!(!in_box(c, [6.51, 100.5, 0.5], 1.0));
        assert!(!in_box(c, [5.5, 102.6, 0.5], 1.0));
    }

    #[test]
    fn pull_pushes_toward_centre_and_respects_speed_gate() {
        let c = [5.5, 100.5, 0.5];
        let v = pull_velocity(c, [5.5, 100.5, 2.5], [0.0, 0.0, 0.0]);
        // distance 2.0 south of centre: push -z by 0.075/2 = 0.0375.
        assert!(v[2] < -0.03 && v[2] > -0.045, "vel {v:?}");
        assert_eq!(
            pull_velocity(c, [5.5, 100.5, 2.5], [0.6, 0.0, 0.0]),
            [0.6, 0.0, 0.0]
        );
        assert_eq!(pull_velocity(c, c, [0.1, 0.0, 0.0]), [0.1, 0.0, 0.0]);
    }
    #[test]
    fn bag_capacity_is_six_and_slots_shrink() {
        assert_eq!(BAG_CAPACITY, 6);
        assert_eq!(bag_free_slots(0), 6);
        assert_eq!(bag_free_slots(5), 1);
        assert_eq!(bag_free_slots(6), 0);
        assert_eq!(bag_free_slots(9), 0);
    }

    #[test]
    fn capture_takes_only_what_fits() {
        assert_eq!(bag_capture_count(0, 2), 2);
        assert_eq!(bag_capture_count(5, 3), 1);
        assert_eq!(bag_capture_count(6, 3), 0);
        assert_eq!(bag_capture_count(0, 0), 0);
    }

    #[test]
    fn release_pops_last_captured_first() {
        let mut stored = vec!["minecraft:cow".to_string(), "minecraft:pig".to_string()];
        assert_eq!(
            bag_release_pop(&mut stored).as_deref(),
            Some("minecraft:pig")
        );
        assert_eq!(
            bag_release_pop(&mut stored).as_deref(),
            Some("minecraft:cow")
        );
        assert_eq!(bag_release_pop(&mut stored), None);
    }

    #[test]
    fn bag_pull_uses_its_own_force() {
        let c = [7.5, 100.5, 0.5];
        let v = pull_velocity_at(
            c,
            [7.5, 100.5, 3.5],
            [0.0, 0.0, 0.0],
            BAG_PULL_FORCE_MULTIPLIER,
        );
        // distance 3.0 south of centre: push -z by 0.1/3 = 0.0333.
        assert!(v[2] < -0.028 && v[2] > -0.038, "vel {v:?}");
    }
    #[test]
    fn cake_cuts_advance_bites_until_removal() {
        assert!(cut_allowed(0));
        assert!(cut_allowed(6));
        assert!(!cut_allowed(7));
        assert!(!cut_allowed(-1));
        assert_eq!(next_bites(0), Some(1));
        assert_eq!(next_bites(5), Some(6));
        assert_eq!(next_bites(6), None);
        assert_eq!(slices_per_cake(), 7);
    }
}
