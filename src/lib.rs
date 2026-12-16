//! Create: Enchantment Industry — the one `impl Hooks` at the crate root.
//!
//! Slice 1: the Experience Hatch core. Right-clicking the hatch with an
//! empty hand deposits the player's whole experience balance (upstream's
//! scroll default of ALL); sneak-right-clicking withdraws everything stored.
//! The rules live in [`runtime`] (pure, unit-tested); this module is only
//! the glue:
//!
//! | Hook | When it runs | What the glue does |
//! |---|---|---|
//! | [`Hooks::right_click_block`] | a player right-clicks a block | on our hatch, empty-handed: deposit (or withdraw when sneaking) through the pin's XP reads/writes |
//! | [`Hooks::block_changed`] | a block state was committed | forgets a removed hatch's stored points (recorded slice-1 deviation) |
//! | [`Hooks::server_tick`] | start of a running server tick | drops all stored points when the world epoch changes |
//! | [`Hooks::player_command`] | a player typed `/cei hatch …` | replies the exact stored points and the acting player's level/progress/total |
//!
//! Slice-1 storage deviation (see `notes.md`): upstream points live in the
//! fluid tank *behind* the hatch; `create_reborn:fluid_tank` does not exist
//! yet, so slice 1 keeps them in memory here.
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use mod_api::{
    self, BlockChangedEvent, Command, Flow, Hooks, HostSide, InteractionResult, LevelHost,
    LevelKey, PlayerCommandEvent, RegisterCommandsEvent, Registrar, RegistrationContext,
    RightClickBlockEvent, ServerHost, ServerTickEvent, ServerTickPhase, Text, WorldEpoch,
};

pub mod runtime;

const HATCH: &str = "createenchantmentindustry:experience_hatch";

#[derive(Default)]
struct Core {
    epoch: Option<WorldEpoch>,
    /// Stored experience points per `(dimension id, pos)` — slice 1 stands
    /// in for the tank behind the hatch (see module docs).
    stored: HashMap<(LevelKey, [i32; 3]), i64>,
}

#[derive(Default)]
struct Mod {
    core: Mutex<Core>,
}

impl Mod {
    fn core(&self) -> MutexGuard<'_, Core> {
        self.core
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn stored_points(&self, dimension: LevelKey, pos: [i32; 3]) -> i64 {
        self.core()
            .stored
            .get(&(dimension, pos))
            .copied()
            .unwrap_or(0)
    }

    fn set_stored_points(&self, dimension: LevelKey, pos: [i32; 3], points: i64) {
        let mut core = self.core();
        if points <= 0 {
            core.stored.remove(&(dimension, pos));
        } else {
            core.stored.insert((dimension, pos), points);
        }
    }
}

/// The acting player's balance as `(level, progress_points, computed_total)`.
/// The computed total (level + in-level points by the curve) is authoritative:
/// the pin's level/points setters keep the stored total field, so reading it
/// back after a drain would disagree with the bar (elevatorid's finding).
fn player_balance(host: &dyn mod_api::Host, player: mod_api::PlayerRef) -> Option<(i32, i32, i64)> {
    let exp = player.experience(host)?;
    let needed = player
        .xp_needed_for_next_level(host)
        .filter(|n| *n > 0)
        .unwrap_or_else(|| runtime::points_for_next_level(exp.level));
    let progress_points = (exp.progress * needed as f32).round() as i32;
    let progress_points = progress_points.clamp(0, needed - 1).max(0);
    let total = runtime::total_points(exp.level, progress_points);
    Some((exp.level, progress_points, total))
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, _r: &mut dyn Registrar, _context: &RegistrationContext) {}

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::new(
            "cei hatch <x:integer> <y:integer> <z:integer>",
        ));
    }

    /// An empty-handed right-click on the hatch: deposit everything, or —
    /// sneaking — withdraw everything stored.
    fn right_click_block(&self, host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
        if event.cancelled {
            return Flow::Continue;
        }
        let HostSide::Server(host) = host else {
            return Flow::Continue;
        };
        let click = event.click;
        // Upstream is useWithoutItem: a held stack never reaches this far.
        if click.stack.map(|s| s.count()).unwrap_or(0) > 0 {
            return Flow::Continue;
        }
        let Some(player) = host.player(click.player) else {
            return Flow::Continue;
        };
        let Some(level) = player.level(&*host) else {
            return Flow::Continue;
        };
        let kind = level
            .block(&*host, click.pos)
            .map(|key| key.id(&*host))
            .unwrap_or_default();
        if kind != HATCH {
            return Flow::Continue;
        }
        let Some(dimension_id) = level.dimension().id(&*host) else {
            return Flow::Continue;
        };
        let Ok(dimension) = LevelKey::parse(&dimension_id) else {
            return Flow::Continue;
        };
        let Some((level_no, _progress_points, total)) = player_balance(&*host, player) else {
            return Flow::Continue;
        };
        let sneaking = player.entity().is_shift_key_down(&*host).unwrap_or(false);
        let stored = self.stored_points(dimension, click.pos);
        // Every empty-handed click on the hatch is consumed, even a no-op:
        // falling through would open the dispenser template's container
        // menu, which upstream's hatch (useWithoutItem) never does.
        if sneaking {
            let (moved, remaining) = runtime::plan_withdraw(stored);
            if moved > 0 && player.give_experience_points(&mut *host, moved as u32) {
                self.set_stored_points(dimension, click.pos, remaining);
                let _ = player.action_bar(
                    &mut *host,
                    Text::literal(format!("Retrieved {moved} experience")),
                );
            }
        } else {
            let (moved, new_stored) = runtime::plan_deposit(stored, total);
            if moved > 0
                && let Some(new_total) = runtime::drain(total, moved)
            {
                let (new_level, new_progress) = runtime::split_total(new_total);
                if new_level != level_no {
                    player.set_experience_levels(&mut *host, new_level);
                }
                player.set_experience_points(&mut *host, new_progress);
                self.set_stored_points(dimension, click.pos, new_stored);
                let _ = player.action_bar(
                    &mut *host,
                    Text::literal(format!("Stored {moved} experience")),
                );
            }
        }
        *event.cancellation_result = InteractionResult::Success;
        Flow::Cancel
    }

    /// A committed block change: a removed hatch forgets its points
    /// (recorded deviation — upstream's tank behind keeps the fluid).
    fn block_changed(&self, level: &dyn LevelHost, event: &mut BlockChangedEvent) {
        let new_name = level.state_block(event.new).unwrap_or_default();
        let old_name = level.state_block(event.old).unwrap_or_default();
        if old_name == HATCH && new_name != HATCH {
            let pos = [event.pos.x, event.pos.y, event.pos.z];
            let dimension = event.dimension.key();
            self.core().stored.remove(&(dimension, pos));
        }
    }

    /// Start of a running server tick: a new world epoch drops every stored
    /// balance from the closed world.
    fn server_tick(&self, _host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        let ServerTickPhase::ServerTickStart {
            world_running: true,
        } = event.phase
        else {
            return;
        };
        let epoch = event.context.epoch;
        let mut core = self.core();
        if core.epoch != Some(epoch) {
            core.epoch = Some(epoch);
            core.stored.clear();
        }
    }

    /// `/cei hatch <x> <y> <z>`: the exact stored points at one hatch plus
    /// the acting player's balance. A position without our hatch is refused
    /// by name, never answered with a guessed balance.
    fn player_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerCommandEvent<'_>,
    ) -> Flow {
        let words: Vec<&str> = event.command.split_whitespace().collect();
        let ["cei", "hatch", x, y, z] = words.as_slice() else {
            return Flow::Continue;
        };
        let (Ok(x), Ok(y), Ok(z)) = (x.parse::<i32>(), y.parse::<i32>(), z.parse::<i32>()) else {
            event.replies.push(Text::literal("cei hatch needs x y z"));
            return Flow::Cancel;
        };
        let pos = [x, y, z];
        let Some(player) = host.player(event.player) else {
            return Flow::Cancel;
        };
        let Some(level) = player.level(&*host) else {
            return Flow::Cancel;
        };
        let kind = level
            .block(&*host, pos)
            .map(|key| key.id(&*host))
            .unwrap_or_default();
        if kind != HATCH {
            event.replies.push(Text::literal(format!(
                "cei_hatch refused: no experience hatch at {x} {y} {z}"
            )));
            return Flow::Cancel;
        }
        let Some(dimension_id) = level.dimension().id(&*host) else {
            return Flow::Cancel;
        };
        let Ok(dimension) = LevelKey::parse(&dimension_id) else {
            return Flow::Cancel;
        };
        let stored = self.stored_points(dimension, pos);
        let (level_no, progress_points, total) =
            player_balance(&*host, player).unwrap_or((0, 0, 0));
        event.replies.push(Text::literal(format!(
            "cei_hatch stored={stored} level={level_no} progress_points={progress_points} total={total}"
        )));
        Flow::Cancel
    }
}
