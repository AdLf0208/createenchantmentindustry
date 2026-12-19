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
//! | [`Hooks::block_changed`] | a block state was committed | tracks lanterns; forgets a removed hatch's/lantern's stored points (recorded deviations) |
//! | [`Hooks::level_tick_post`] | after a level's tick pass | lantern pull (every tick) and drain (every 10th tick): players, then orbs, then the `light` write |
//! | [`Hooks::server_tick`] | start of a running server tick | drops all stored points when the world epoch changes |
//! | [`Hooks::player_command`] | a player typed `/cei hatch …` or `/cei lantern …` | replies the exact stored points and the acting player's level/progress/total |
//!
//! Slice-1 storage deviation (see `notes.md`): upstream points live in the
//! fluid tank *behind* the hatch; `create_reborn:fluid_tank` does not exist
//! yet, so slice 1 keeps them in memory here. The lantern (slice 3) likewise
//! keeps its absorbed points in memory in place of its own fluid tank.
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use mod_api::{
    self, BlockChangedEvent, Command, Flow, GameMode, Hooks, HostSide, InteractionResult,
    LevelHost, LevelKey, LevelTickPostEvent, PlayerCommandEvent, RegisterCommandsEvent, Registrar,
    RegistrationContext, RightClickBlockEvent, ServerHost, ServerTickEvent, ServerTickPhase, Text,
    WorldEpoch,
};

pub mod runtime;

const HATCH: &str = "createenchantmentindustry:experience_hatch";
const LANTERN: &str = "createenchantmentindustry:experience_lantern";
const BAG: &str = "createenchantmentindustry:ender_woven_bag";
const CAKE: &str = "createenchantmentindustry:experience_cake";
const SLICE_ITEM: &str = "createenchantmentindustry:experience_cake_slice";
/// Boss kinds the upstream boss-tag exclusion denies by default (recorded
/// approximation: full tag membership has no pin surface).
const BAG_BOSS_KINDS: [&str; 2] = ["minecraft:wither", "minecraft:ender_dragon"];
/// Captured entities per bag: `(dimension, pos) -> [(kind, saved NBT)]`.
type BagStore = HashMap<(LevelKey, [i32; 3]), Vec<(String, mod_api::Compound)>>;
/// Absorb box half-width from the block centre (upstream AABB inflated 0.5).
const ABSORB_HALF: f64 = 1.0;

#[derive(Default)]
struct Core {
    epoch: Option<WorldEpoch>,
    /// Stored experience points per `(dimension id, pos)` — slice 1 stands
    /// in for the tank behind the hatch (see module docs).
    stored: HashMap<(LevelKey, [i32; 3]), i64>,
    /// Lanterns by `(dimension, pos)`; their stored points stand in for
    /// each lantern's own fluid tank (slice 3 deviation, see notes.md).
    lanterns: HashSet<(LevelKey, [i32; 3])>,
    lantern_stored: HashMap<(LevelKey, [i32; 3]), i64>,
    lantern_light: HashMap<(LevelKey, [i32; 3]), i32>,
    /// Per-dimension level-tick counters; drain runs every 10th tick.
    ticks: HashMap<LevelKey, u64>,
    /// Ender Woven Bags by `(dimension, pos)`; their stored entities stand
    /// in for the upstream stored_entities component (slice 4 deviation).
    bags: HashSet<(LevelKey, [i32; 3])>,
    bag_stored: BagStore,
    bag_powered: HashMap<(LevelKey, [i32; 3]), bool>,
    bag_releasing: HashMap<(LevelKey, [i32; 3]), bool>,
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

    fn lantern_points(&self, dimension: LevelKey, pos: [i32; 3]) -> i64 {
        self.core()
            .lantern_stored
            .get(&(dimension, pos))
            .copied()
            .unwrap_or(0)
    }

    fn set_lantern_points(&self, dimension: LevelKey, pos: [i32; 3], points: i64) {
        let mut core = self.core();
        if points <= 0 {
            core.lantern_stored.remove(&(dimension, pos));
        } else {
            core.lantern_stored.insert((dimension, pos), points);
        }
    }
}

/// Whether `item` is in the server's merged item tag `tag` (bibliocraft pattern).
fn item_in_tag(host: &dyn mod_api::Host, item: mod_api::ItemKey, tag: &str) -> bool {
    let Ok(tag_id) = mod_api::Identifier::parse(tag) else {
        return false;
    };
    let Some(key) = host.tags().key(&tag_id) else {
        return false;
    };
    host.tags().is_in_tag(item, key).unwrap_or(false)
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
        event.commands.push(Command::new(
            "cei lantern <x:integer> <y:integer> <z:integer>",
        ));
        event
            .commands
            .push(Command::new("cei bag <x:integer> <y:integer> <z:integer>"));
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
        // Cake cut (slice 5): a knife-kind held item cuts one slice.
        // Every other cake click is consumed too: the cake template's own
        // eat behaviour must not advance bites without a slice (upstream
        // cake is not edible at all — recorded deviation in notes.md).
        if kind == CAKE {
            let Some(stack) = click.stack.filter(|s| s.count() > 0) else {
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            };
            if !item_in_tag(&*host, stack.item(), "c:tools/knife") {
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            }
            let state_text = level
                .block_state(&*host, click.pos)
                .and_then(|s| host.block_state_string(s))
                .unwrap_or_default();
            let bites: i32 = state_text
                .split("bites=")
                .nth(1)
                .and_then(|rest| rest.split([']', ',']).next())
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            if !runtime::cut_allowed(bites) {
                return Flow::Continue;
            }
            // Give one slice at the player's feet (picked up on the spot).
            if let Ok(id) = mod_api::Identifier::parse(SLICE_ITEM)
                && let Some(key) = host.item_key(&id)
            {
                let _ =
                    player
                        .entity()
                        .spawn_at_location(&mut *host, mod_api::ItemStack::of(key), 0.0);
            }
            match runtime::next_bites(bites) {
                Some(next) => {
                    host.set_block_property(click.pos, "bites", &next.to_string());
                }
                None => {
                    let _ = level.destroy_block(&mut *host, click.pos, false, None, false);
                }
            }
            *event.cancellation_result = InteractionResult::Success;
            return Flow::Cancel;
        }
        // Upstream hatch is useWithoutItem: a held stack never reaches this far.
        if click.stack.map(|s| s.count()).unwrap_or(0) > 0 {
            return Flow::Continue;
        }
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
    /// (recorded deviation — upstream's tank behind keeps the fluid);
    /// lanterns are tracked per dimension and forgotten when removed.
    fn block_changed(&self, level: &dyn LevelHost, event: &mut BlockChangedEvent) {
        let new_name = level.state_block(event.new).unwrap_or_default();
        let old_name = level.state_block(event.old).unwrap_or_default();
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let dimension = event.dimension.key();
        let mut core = self.core();
        if old_name == HATCH && new_name != HATCH {
            core.stored.remove(&(dimension, pos));
        }
        if new_name == LANTERN {
            core.lanterns.insert((dimension, pos));
        }
        if old_name == LANTERN && new_name != LANTERN {
            core.lanterns.remove(&(dimension, pos));
            core.lantern_stored.remove(&(dimension, pos));
            core.lantern_light.remove(&(dimension, pos));
        }
        if new_name == BAG {
            core.bags.insert((dimension, pos));
        }
        if old_name == BAG && new_name != BAG {
            core.bags.remove(&(dimension, pos));
            core.bag_stored.remove(&(dimension, pos));
            core.bag_powered.remove(&(dimension, pos));
            core.bag_releasing.remove(&(dimension, pos));
        }
    }

    /// After this level's tick pass: pull orbs toward each lantern every
    /// tick; every 10th tick drain players then orbs and rewrite `light`
    /// when the stored fraction's glow level changes.
    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        let HostSide::Server(host) = host else {
            return;
        };
        let Some(dimension_id) = event.level.dimension().id(&*host) else {
            return;
        };
        let Ok(dimension) = LevelKey::parse(&dimension_id) else {
            return;
        };
        let (lanterns, bags): (Vec<[i32; 3]>, Vec<[i32; 3]>) = {
            let mut core = self.core();
            let tick = core.ticks.entry(dimension).or_insert(0);
            *tick += 1;
            (
                core.lanterns
                    .iter()
                    .filter(|(dim, _)| *dim == dimension)
                    .map(|(_, pos)| *pos)
                    .collect(),
                core.bags
                    .iter()
                    .filter(|(dim, _)| *dim == dimension)
                    .map(|(_, pos)| *pos)
                    .collect(),
            )
        };
        if lanterns.is_empty() && bags.is_empty() {
            return;
        }
        let drain_now = {
            let core = self.core();
            core.ticks.get(&dimension).copied().unwrap_or(0) % runtime::LANTERN_DRAIN_INTERVAL_TICKS
                == 0
        };
        for pos in lanterns {
            let centre = [
                f64::from(pos[0]) + 0.5,
                f64::from(pos[1]) + 0.5,
                f64::from(pos[2]) + 0.5,
            ];
            // Pull: every tick, orbs in the pull box drift toward the lantern.
            let pull_half = ABSORB_HALF + runtime::LANTERN_PULL_RADIUS;
            let pull_min = [
                centre[0] - pull_half,
                centre[1] - pull_half,
                centre[2] - pull_half,
            ];
            let pull_max = [
                centre[0] + pull_half,
                centre[1] + pull_half,
                centre[2] + pull_half,
            ];
            for orb in host.experience_orbs(&dimension_id, pull_min, pull_max) {
                if !runtime::in_box(centre, orb.position, pull_half) {
                    continue;
                }
                let Some(entity) = host.entity(orb.id) else {
                    continue;
                };
                let vel = entity.velocity(&*host).unwrap_or([0.0; 3]);
                let next = runtime::pull_velocity(centre, orb.position, vel);
                if next != vel {
                    entity.set_velocity(&mut *host, next);
                }
            }
            if !drain_now {
                continue;
            }
            let mut stored = self.lantern_points(dimension, pos);
            // Drain players in the box first (charge only what fits).
            for player in host.players().server_players() {
                let Some(player_level) = player.level(&*host) else {
                    continue;
                };
                if player_level.dimension().id(&*host).as_deref() != Some(dimension_id.as_str()) {
                    continue;
                }
                if player.game_mode(&*host) == Some(GameMode::Spectator) {
                    continue;
                }
                let Some(feet) = player.entity().position(&*host) else {
                    continue;
                };
                if !runtime::in_box(centre, feet, ABSORB_HALF) {
                    continue;
                }
                let Some((level_no, _pp, total)) = player_balance(&*host, player) else {
                    continue;
                };
                let moved = runtime::player_charge(total, stored);
                if moved <= 0 {
                    continue;
                }
                let Some(new_total) = runtime::drain(total, moved) else {
                    continue;
                };
                let (new_level, new_progress) = runtime::split_total(new_total);
                if new_level != level_no {
                    player.set_experience_levels(&mut *host, new_level);
                }
                player.set_experience_points(&mut *host, new_progress);
                stored += moved;
            }
            // Then orbs in the absorb box; a partial orb keeps its remainder
            // (unmerged to one orb of the leftover total) and stops the drain.
            let orb_min = [
                centre[0] - ABSORB_HALF,
                centre[1] - ABSORB_HALF,
                centre[2] - ABSORB_HALF,
            ];
            let orb_max = [
                centre[0] + ABSORB_HALF,
                centre[1] + ABSORB_HALF,
                centre[2] + ABSORB_HALF,
            ];
            for orb in host.experience_orbs(&dimension_id, orb_min, orb_max) {
                if !runtime::in_box(centre, orb.position, ABSORB_HALF) {
                    continue;
                }
                let total = i64::from(orb.value) * i64::from(orb.count);
                let (inserted, remaining) = runtime::absorb_orb(stored, total);
                if inserted <= 0 {
                    break;
                }
                stored += inserted;
                if remaining <= 0 {
                    if let Some(entity) = host.entity(orb.id) {
                        entity.discard(&mut *host);
                    }
                } else {
                    host.set_experience_orb(
                        &dimension_id,
                        orb.id,
                        Some(i32::try_from(remaining).unwrap_or(i32::MAX)),
                        Some(1),
                        None,
                    );
                    break;
                }
            }
            self.set_lantern_points(dimension, pos, stored);
            let light = runtime::light_for(stored);
            let changed = {
                let mut core = self.core();
                let last = core.lantern_light.get(&(dimension, pos)).copied();
                if last == Some(light) {
                    false
                } else {
                    core.lantern_light.insert((dimension, pos), light);
                    true
                }
            };
            if changed {
                host.set_block_property(pos, "light", &light.to_string());
            }
        }

        // Ender Woven Bags: redstone edge mirrors `powered` and arms
        // release; capture/pull run while not releasing.
        for pos in bags {
            let centre = [
                f64::from(pos[0]) + 0.5,
                f64::from(pos[1]) + 0.5,
                f64::from(pos[2]) + 0.5,
            ];
            let has_signal = host
                .level(&dimension_id)
                .is_some_and(|level| level.has_neighbor_signal(&*host, pos));
            let (was_powered, releasing) = {
                let core = self.core();
                let was = core
                    .bag_powered
                    .get(&(dimension, pos))
                    .copied()
                    .unwrap_or(false);
                let rel = core
                    .bag_releasing
                    .get(&(dimension, pos))
                    .copied()
                    .unwrap_or(false);
                (was, rel)
            };
            if has_signal != was_powered {
                {
                    let mut core = self.core();
                    core.bag_powered.insert((dimension, pos), has_signal);
                    core.bag_releasing.insert((dimension, pos), has_signal);
                }
                host.set_block_property(pos, "powered", if has_signal { "true" } else { "false" });
            }
            let stored_count = {
                let core = self.core();
                core.bag_stored.get(&(dimension, pos)).map_or(0, Vec::len)
            };
            if releasing && has_signal {
                // Release one per tick, LIFO, in the facing neighbour cell.
                let popped = {
                    let mut core = self.core();
                    core.bag_stored
                        .get_mut(&(dimension, pos))
                        .and_then(runtime::bag_release_pop)
                };
                if let Some((kind, nbt)) = popped {
                    let facing = {
                        let state = event
                            .level
                            .block_state(&*host, pos)
                            .and_then(|s| host.block_state_string(s))
                            .unwrap_or_default();
                        state
                            .split(',')
                            .find_map(|pair| {
                                pair.trim().strip_prefix("facing=").map(|v| v.to_string())
                            })
                            .unwrap_or_else(|| "north".to_string())
                    };
                    let step: [i32; 3] = match facing.as_str() {
                        "east" => [1, 0, 0],
                        "south" => [0, 0, 1],
                        "west" => [-1, 0, 0],
                        _ => [0, 0, -1],
                    };
                    let at = [
                        f64::from(pos[0] + step[0]) + 0.5,
                        f64::from(pos[1]) + 0.5,
                        f64::from(pos[2] + step[2]) + 0.5,
                    ];
                    host.summon(&dimension_id, &kind, at, nbt);
                }
                continue;
            }
            if runtime::bag_free_slots(stored_count) == 0 {
                continue;
            }
            // Capture mobs in the absorb box (discard + store their NBT).
            let cap_min = [
                centre[0] - runtime::BAG_CAPTURE_HALF,
                centre[1] - runtime::BAG_CAPTURE_HALF,
                centre[2] - runtime::BAG_CAPTURE_HALF,
            ];
            let cap_max = [
                centre[0] + runtime::BAG_CAPTURE_HALF,
                centre[1] + runtime::BAG_CAPTURE_HALF,
                centre[2] + runtime::BAG_CAPTURE_HALF,
            ];
            let mut captured = 0usize;
            if let Some(entities) = event.level.entities_in(&*host, cap_min, cap_max) {
                for entity in entities {
                    if stored_count + captured >= runtime::BAG_CAPACITY {
                        break;
                    }
                    if host.mob(entity).is_none() {
                        continue;
                    }
                    let Some(nbt) = entity.nbt(&mut *host) else {
                        continue;
                    };
                    let kind = entity
                        .kind(&*host)
                        .map(|k| k.id(&*host))
                        .unwrap_or_default();
                    if kind.is_empty() || BAG_BOSS_KINDS.contains(&kind.as_str()) {
                        continue;
                    }
                    if entity.discard(&mut *host) {
                        let mut core = self.core();
                        core.bag_stored
                            .entry((dimension, pos))
                            .or_default()
                            .push((kind, nbt));
                        captured += 1;
                    }
                }
            }
            // Pull mobs within pull reach toward the bag.
            if stored_count + captured < runtime::BAG_CAPACITY {
                let pull_half = runtime::BAG_CAPTURE_HALF + runtime::BAG_PULL_RADIUS;
                let pull_min = [
                    centre[0] - pull_half,
                    centre[1] - pull_half,
                    centre[2] - pull_half,
                ];
                let pull_max = [
                    centre[0] + pull_half,
                    centre[1] + pull_half,
                    centre[2] + pull_half,
                ];
                if let Some(entities) = event.level.entities_in(&*host, pull_min, pull_max) {
                    for entity in entities {
                        if host.mob(entity).is_none() {
                            continue;
                        }
                        let Some(ep) = entity.position(&*host) else {
                            continue;
                        };
                        if !runtime::in_box(centre, ep, pull_half) {
                            continue;
                        }
                        let vel = entity.velocity(&*host).unwrap_or([0.0; 3]);
                        let next = runtime::pull_velocity_at(
                            centre,
                            ep,
                            vel,
                            runtime::BAG_PULL_FORCE_MULTIPLIER,
                        );
                        if next != vel {
                            entity.set_velocity(&mut *host, next);
                        }
                    }
                }
            }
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
            core.lanterns.clear();
            core.lantern_stored.clear();
            core.lantern_light.clear();
            core.ticks.clear();
            core.bags.clear();
            core.bag_stored.clear();
            core.bag_powered.clear();
            core.bag_releasing.clear();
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
        if words.get(1) == Some(&"bag") {
            let ["cei", "bag", x, y, z] = words.as_slice() else {
                return Flow::Continue;
            };
            let (Ok(x), Ok(y), Ok(z)) = (x.parse::<i32>(), y.parse::<i32>(), z.parse::<i32>())
            else {
                event.replies.push(Text::literal("cei bag needs x y z"));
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
            if kind != BAG {
                event.replies.push(Text::literal(format!(
                    "cei_bag refused: no ender woven bag at {x} {y} {z}"
                )));
                return Flow::Cancel;
            }
            let Some(dimension_id) = level.dimension().id(&*host) else {
                return Flow::Cancel;
            };
            let Ok(dimension) = LevelKey::parse(&dimension_id) else {
                return Flow::Cancel;
            };
            let (stored_kinds, powered) = {
                let core = self.core();
                let kinds: Vec<String> = core
                    .bag_stored
                    .get(&(dimension, pos))
                    .map(|v| v.iter().map(|(k, _)| k.clone()).collect())
                    .unwrap_or_default();
                let powered = core
                    .bag_powered
                    .get(&(dimension, pos))
                    .copied()
                    .unwrap_or(false);
                (kinds, powered)
            };
            let signal_diag = host
                .level(&dimension_id)
                .and_then(|lvl| lvl.best_neighbor_signal(&*host, pos))
                .unwrap_or(-1);
            event.replies.push(Text::literal(format!(
                "cei_bag stored={} kinds=[{}] powered={} signal={}",
                stored_kinds.len(),
                stored_kinds.join(","),
                powered,
                signal_diag
            )));
            return Flow::Cancel;
        }
        if words.get(1) == Some(&"lantern") {
            let ["cei", "lantern", x, y, z] = words.as_slice() else {
                return Flow::Continue;
            };
            let (Ok(x), Ok(y), Ok(z)) = (x.parse::<i32>(), y.parse::<i32>(), z.parse::<i32>())
            else {
                event.replies.push(Text::literal("cei lantern needs x y z"));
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
            if kind != LANTERN {
                event.replies.push(Text::literal(format!(
                    "cei_lantern refused: no experience lantern at {x} {y} {z}"
                )));
                return Flow::Cancel;
            }
            let Some(dimension_id) = level.dimension().id(&*host) else {
                return Flow::Cancel;
            };
            let Ok(dimension) = LevelKey::parse(&dimension_id) else {
                return Flow::Cancel;
            };
            let stored = self.lantern_points(dimension, pos);
            let light = runtime::light_for(stored);
            let (level_no, progress_points, total) =
                player_balance(&*host, player).unwrap_or((0, 0, 0));
            event.replies.push(Text::literal(format!(
                "cei_lantern stored={stored} light={light} level={level_no} progress_points={progress_points} total={total}"
            )));
            return Flow::Cancel;
        }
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
