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
}
