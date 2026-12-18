//! Owner requests run during a level tick, outside command actor swaps.
mod tools;
use crate::server::{hostile, near, squared_distance};
use mod_api::*;
use std::collections::BTreeMap;

type Pos = [i32; 3];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CombatMode {
    SelfDefense,
    Defend,
    Attack,
    Hunt,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChestMode {
    Store,
    Take,
}

pub enum Job {
    Tool(tools::ToolJob),
    Menu,
    Drops {
        start: Option<u32>,
        remaining: u8,
    },
    List,
    Status,
    Transfer {
        item: Option<String>,
        limit: u32,
        deposit: bool,
    },
    Mine(Mining),
    Place(Placing),
    Craft {
        item: String,
        count: u16,
        age: u16,
    },
    Activate {
        block: Option<String>,
        age: u16,
    },
    Explore {
        distance: u16,
        target: Option<Pos>,
        age: u16,
    },
    Smelt(Smelting),
    Chest(ChestOp),
    Combat(CombatJob),
    Eat {
        age: u16,
        slot: Option<usize>,
        start_food: Option<i32>,
    },
    Equip {
        item: Option<String>,
    },
    GoTo {
        pos: Pos,
        age: u16,
    },
    Sleep {
        age: u16,
    },
    MoveAway {
        distance: u16,
        target: Option<Pos>,
        age: u16,
    },
    Discard {
        item: String,
        count: u16,
    },
    DigDown {
        depth: u16,
        start_y: Option<i32>,
        age: u16,
    },
    GoToSurface {
        age: u16,
    },
    ViewChest,
    NearbyBlocks,
    Entities,
    Craftable,
    LookAt {
        target: String,
    },
}

pub enum Step {
    Control(String),
    Done(String),
}

fn material(id: &str) -> Option<(f32, &str)> {
    Some(match id {
        "dirt" | "sand" | "red_sand" | "coarse_dirt" | "rooted_dirt" | "mud" => (0.5, id),
        "grass_block" => (0.6, "dirt"),
        "gravel" | "clay" | "snow_block" => (0.6, id),
        "stone" => (1.5, "cobblestone"),
        "deepslate" => (3.0, "cobbled_deepslate"),
        "cobblestone" | "cobbled_deepslate" | "andesite" | "diorite" | "granite" | "tuff"
        | "calcite" | "basalt" | "blackstone" | "end_stone" | "sandstone" => (1.8, id),
        "netherrack" => (0.4, id),
        "coal_ore" | "deepslate_coal_ore" => (3.0, "coal"),
        "copper_ore" | "deepslate_copper_ore" => (3.0, "raw_copper"),
        "iron_ore" | "deepslate_iron_ore" => (3.0, "raw_iron"),
        "gold_ore" | "deepslate_gold_ore" => (3.0, "raw_gold"),
        "redstone_ore" | "deepslate_redstone_ore" => (3.0, "redstone"),
        "lapis_ore" | "deepslate_lapis_ore" => (3.0, "lapis_lazuli"),
        "diamond_ore" | "deepslate_diamond_ore" => (3.0, "diamond"),
        "emerald_ore" | "deepslate_emerald_ore" => (3.0, "emerald"),
        "nether_quartz_ore" => (3.0, "quartz"),
        "nether_gold_ore" => (3.0, "gold_nugget"),
        "obsidian" | "crying_obsidian" => (50.0, id),
        "ancient_debris" => (30.0, id),
        "glowstone" => (0.3, "glowstone_dust"),
        "sea_lantern" => (0.3, "prismarine_crystals"),
        "prismarine"
        | "terracotta"
        | "white_terracotta"
        | "mossy_cobblestone"
        | "cracked_stone_bricks" => (1.5, id),
        "magma_block" | "soul_sand" | "soul_soil" => (0.5, id),
        "oak_leaves" | "spruce_leaves" | "birch_leaves" | "jungle_leaves" | "acacia_leaves"
        | "dark_oak_leaves" | "cherry_leaves" => (0.2, id),
        "oak_log" | "birch_log" | "spruce_log" | "jungle_log" | "acacia_log" | "dark_oak_log"
        | "cherry_log" | "mangrove_log" | "pale_oak_log" | "bamboo_block" | "crimson_stem"
        | "warped_stem" | "oak_planks" | "spruce_planks" | "birch_planks" | "jungle_planks"
        | "acacia_planks" | "dark_oak_planks" | "cherry_planks" | "mangrove_planks" => (2.0, id),
        "glass" | "tinted_glass" => (0.3, id),
        "bricks" | "stone_bricks" | "deepslate_bricks" | "nether_bricks" => (2.0, id),
        "sugar_cane" | "cactus" | "pumpkin" | "hay_block" => (0.8, id),
        "melon" => (1.0, "melon_slice"),
        "torch" => (0.1, "torch"),
        _ => return None,
    })
}

fn item_id(raw: &str) -> String {
    format!(
        "minecraft:{}",
        raw.trim()
            .to_ascii_lowercase()
            .trim_start_matches("minecraft:")
    )
}

fn resolve_craft_item(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let short = trimmed.trim_start_matches("minecraft:");
    match short {
        "planks" | "wood" | "wood_planks" => "minecraft:oak_planks".into(),
        "pick" | "pickaxe" => "minecraft:wooden_pickaxe".into(),
        "sword" => "minecraft:wooden_sword".into(),
        "axe" => "minecraft:wooden_axe".into(),
        "shovel" | "spade" => "minecraft:wooden_shovel".into(),
        "hoe" => "minecraft:wooden_hoe".into(),
        "bed" => "minecraft:white_bed".into(),
        "door" => "minecraft:oak_door".into(),
        "table" | "workbench" => "minecraft:crafting_table".into(),
        _ => item_id(&trimmed),
    }
}

fn clean_name(id: &str) -> String {
    id.trim_start_matches("minecraft:").replace('_', " ")
}

fn new_mining(kind: &str, count: u32) -> Result<Job, &'static str> {
    let raw = kind.trim_start_matches("minecraft:");
    let resolved = match raw {
        "wood" | "log" | "logs" | "tree" | "oak" => "oak_log",
        "cobble" => "cobblestone",
        "coal" => "coal_ore",
        "iron" => "iron_ore",
        "gold" => "gold_ore",
        "diamond" => "diamond_ore",
        "copper" => "copper_ore",
        "redstone" => "redstone_ore",
        "lapis" => "lapis_ore",
        "emerald" => "emerald_ore",
        "quartz" => "nether_quartz_ore",
        "debris" => "ancient_debris",
        _ => raw,
    };
    let Some((hardness, drop)) = material(resolved) else {
        return Err("Try mine dirt 2, mine oak_log 3 or mine stone 3. Use 1–16 blocks.");
    };
    Ok(Job::Mine(Mining {
        block: item_id(resolved),
        drop: item_id(drop),
        hardness,
        count,
        done: 0,
        target: None,
        last_pos: None,
        age: 0,
        breaking: None,
        collecting: false,
        before: 0,
        received: 0,
    }))
}

impl Job {
    pub fn from_mine(block: &str, count: u16) -> Result<Self, &'static str> {
        if !(1..=32).contains(&count) {
            return Err("Mine between 1 and 32 blocks at a time.");
        }
        new_mining(block, u32::from(count))
    }

    pub fn place(block: &str, count: u16) -> Self {
        Self::Place(Placing {
            block: Some(item_id(block)),
            custom_material: None,
            anchor: None,
            targets: Vec::new(),
            explicit_line: count.clamp(1, 32),
            done: 0,
            stall: 0,
            last_target: None,
            target_attempts: 0,
            age: 0,
            label: format!("placing {}", clean_name(block)),
        })
    }

    pub fn build(structure: &str, material: &str) -> Self {
        let custom_material = normalize_build_material(material);
        Self::Place(Placing {
            block: None,
            custom_material,
            anchor: None,
            targets: Vec::new(),
            explicit_line: 0,
            done: 0,
            stall: 0,
            last_target: None,
            target_attempts: 0,
            age: 0,
            label: structure.trim().to_ascii_lowercase(),
        })
    }

    pub fn activate(block: &str) -> Self {
        Self::Activate {
            block: (!block.trim().is_empty()).then(|| item_id(block)),
            age: 0,
        }
    }

    pub fn explore(distance: u16) -> Self {
        Self::Explore {
            distance: distance.clamp(4, 32),
            target: None,
            age: 0,
        }
    }

    pub fn craft(item: &str, count: u16) -> Self {
        Self::Craft {
            item: resolve_craft_item(item),
            count: count.clamp(1, 64),
            age: 0,
        }
    }

    pub fn smelt(item: &str, count: u16) -> Self {
        Self::Smelt(Smelting {
            item: item_id(item),
            count: count.clamp(1, 64),
            age: 0,
            furnace: None,
            loaded: false,
            collected: 0,
        })
    }

    pub fn chest(mode: &str, item: &str, count: u16) -> Self {
        let mode = if mode == "take" {
            ChestMode::Take
        } else {
            ChestMode::Store
        };
        Self::Chest(ChestOp {
            mode,
            item: (!item.trim().is_empty()).then(|| item_id(item)),
            limit: u32::from(count.max(1)),
            age: 0,
        })
    }

    pub fn combat_defend() -> Self {
        Self::Combat(CombatJob {
            mode: CombatMode::Defend,
            target_kind: None,
            kills: 0,
            age: 0,
            cooldown: 0,
        })
    }

    pub fn combat_attack(mob: String) -> Self {
        Self::Combat(CombatJob {
            mode: CombatMode::Attack,
            target_kind: (!mob.trim().is_empty()).then(|| item_id(&mob)),
            kills: 0,
            age: 0,
            cooldown: 0,
        })
    }

    pub fn combat_self_defense() -> Self {
        Self::Combat(CombatJob {
            mode: CombatMode::SelfDefense,
            target_kind: None,
            kills: 0,
            age: 0,
            cooldown: 0,
        })
    }

    pub fn combat_hunt(mob: String) -> Self {
        Self::Combat(CombatJob {
            mode: CombatMode::Hunt,
            target_kind: (!mob.trim().is_empty()).then(|| item_id(&mob)),
            kills: 0,
            age: 0,
            cooldown: 0,
        })
    }

    pub fn eat() -> Self {
        Self::Eat {
            age: 0,
            slot: None,
            start_food: None,
        }
    }

    pub fn equip(item: &str) -> Self {
        Self::Equip {
            item: (!item.trim().is_empty()).then(|| item_id(item)),
        }
    }

    pub fn goto(pos: Pos) -> Self {
        Self::GoTo { pos, age: 0 }
    }

    pub fn sleep() -> Self {
        Self::Sleep { age: 0 }
    }

    pub fn move_away(distance: u16) -> Self {
        Self::MoveAway {
            distance: distance.clamp(1, 32),
            target: None,
            age: 0,
        }
    }

    pub fn discard(item: &str, count: u16) -> Self {
        Self::Discard {
            item: item.to_string(),
            count: count.clamp(1, 64),
        }
    }

    pub fn dig_down(depth: u16) -> Self {
        Self::DigDown {
            depth: depth.clamp(1, 16),
            start_y: None,
            age: 0,
        }
    }

    pub fn go_to_surface() -> Self {
        Self::GoToSurface { age: 0 }
    }

    pub fn view_chest() -> Self {
        Self::ViewChest
    }

    pub fn nearby_blocks() -> Self {
        Self::NearbyBlocks
    }

    pub fn entities() -> Self {
        Self::Entities
    }

    pub fn craftable() -> Self {
        Self::Craftable
    }

    pub fn look_at(target: &str) -> Self {
        Self::LookAt {
            target: target.trim().to_string(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Tool(t) => t.label(),
            Self::Menu => "showing inventory".into(),
            Self::Drops { .. } => "collecting drops".into(),
            Self::List => "listing inventory".into(),
            Self::Status => "checking status".into(),
            Self::Transfer { deposit: true, .. } => "receiving items".into(),
            Self::Transfer { deposit: false, .. } => "giving items".into(),
            Self::Mine(m) => format!("mining {}", clean_name(&m.block)),
            Self::Place(p) => format!("building {}", clean_name(&p.label)),
            Self::Craft { item, .. } => format!("crafting {}", clean_name(item)),
            Self::Activate { .. } => "activating block".into(),
            Self::Explore { .. } => "exploring nearby".into(),
            Self::Smelt(s) => format!("smelting {}", clean_name(&s.item)),
            Self::Chest(c) => match c.mode {
                ChestMode::Store => "storing items in chest".into(),
                ChestMode::Take => "taking items from chest".into(),
            },
            Self::Combat(c) => match c.mode {
                CombatMode::SelfDefense => "defending self".into(),
                CombatMode::Defend => "defending you".into(),
                CombatMode::Attack => "attacking hostiles".into(),
                CombatMode::Hunt => "hunting food".into(),
            },
            Self::Eat { .. } => "eating".into(),
            Self::Equip { .. } => "equipping gear".into(),
            Self::GoTo { pos, .. } => format!("going to {} {} {}", pos[0], pos[1], pos[2]),
            Self::Sleep { .. } => "finding a bed".into(),
            Self::MoveAway { .. } => "moving away".into(),
            Self::Discard { item, .. } => format!("discarding {}", clean_name(item)),
            Self::DigDown { .. } => "digging down".into(),
            Self::GoToSurface { .. } => "heading to surface".into(),
            Self::ViewChest => "checking chest".into(),
            Self::NearbyBlocks => "scanning nearby blocks".into(),
            Self::Entities => "scanning nearby entities".into(),
            Self::Craftable => "checking craftable items".into(),
            Self::LookAt { .. } => "looking at target".into(),
        }
    }

    fn max_owner_distance(&self) -> f64 {
        match self {
            Self::Menu | Self::Transfer { .. } => 8.0,
            Self::GoTo { .. } | Self::Combat(_) | Self::Mine(_) | Self::Place(_) => 48.0,
            _ => 24.0,
        }
    }

    pub fn parse(text: &str) -> Option<Result<Self, &'static str>> {
        let text = text
            .trim()
            .trim_end_matches(['.', '!'])
            .to_ascii_lowercase();
        let words = text.split_whitespace().collect::<Vec<_>>();
        let amount = |n: &str, max: u32| n.parse::<u32>().ok().filter(|x| (1..=max).contains(x));
        Some(match words.as_slice() {
            ["view", "chest"] | ["check", "chest"] => Ok(Self::view_chest()),
            ["nearby", "blocks"] | ["blocks"] => Ok(Self::nearby_blocks()),
            ["entities"] | ["nearby", "mobs"] | ["mobs"] => Ok(Self::entities()),
            ["craftable"] => Ok(Self::craftable()),
            ["move", "away"] | ["step", "back"] => Ok(Self::move_away(6)),
            ["dig", "down"] => Ok(Self::dig_down(3)),
            ["surface"] | ["go", "to", "surface"] => Ok(Self::go_to_surface()),
            ["collect", "drops"] | ["pick", "up", "items"] => Ok(Self::Drops {
                start: None,
                remaining: 100,
            }),
            ["inventory"] | ["show", "inventory"] => Ok(Self::List),
            ["status"] => Ok(Self::Status),
            ["eat"] | ["eat", "food"] => Ok(Self::eat()),
            ["sleep"] | ["go", "to", "sleep"] => Ok(Self::sleep()),
            ["defend"] | ["defend", "me"] | ["guard"] => Ok(Self::combat_defend()),
            ["equip"] => Ok(Self::equip("")),
            ["equip", item] => Ok(Self::equip(item)),
            ["hunt"] => Ok(Self::combat_hunt(String::new())),
            ["hunt", mob] => Ok(Self::combat_hunt((*mob).into())),
            ["attack"] => Ok(Self::combat_attack(String::new())),
            ["attack", mob] => Ok(Self::combat_attack((*mob).into())),
            ["give", "all"] | ["give", "me", "everything"] => Ok(Self::Transfer {
                item: None,
                limit: u32::MAX,
                deposit: false,
            }),
            [verb @ ("deposit" | "give"), item, count] if amount(count, 2304).is_some() => {
                Ok(Self::Transfer {
                    item: Some(item_id(item)),
                    limit: amount(count, 2304).unwrap(),
                    deposit: *verb == "deposit",
                })
            }
            ["place", block] => Ok(Self::place(block, 1)),
            ["place", block, count] if amount(count, 32).is_some() => {
                Ok(Self::place(block, amount(count, 32).unwrap() as u16))
            }
            [
                "build",
                structure @ ("shelter" | "hut" | "house" | "tower" | "farm" | "pillar" | "bridge"
                | "wall" | "platform" | "staircase" | "torch"),
            ] => Ok(Self::build(structure, "")),
            [
                "build",
                structure @ ("shelter" | "hut" | "house" | "tower" | "farm" | "pillar" | "bridge"
                | "wall" | "platform" | "staircase" | "torch"),
                mat,
            ] => Ok(Self::build(structure, mat)),
            ["activate"] => Ok(Self::activate("")),
            ["activate", block] => Ok(Self::activate(block)),
            ["explore"] | ["scout"] => Ok(Self::explore(12)),
            ["explore", dist] if amount(dist, 32).is_some() => {
                Ok(Self::explore(amount(dist, 32).unwrap() as u16))
            }
            ["craft", item] => Ok(Self::craft(item, 1)),
            ["craft", item, count] if amount(count, 64).is_some() => {
                Ok(Self::craft(item, amount(count, 64).unwrap() as u16))
            }
            ["smelt", item] => Ok(Self::smelt(item, 1)),
            ["smelt", item, count] if amount(count, 64).is_some() => {
                Ok(Self::smelt(item, amount(count, 64).unwrap() as u16))
            }
            ["goto" | "go", x, y, z] => {
                if let (Ok(x), Ok(y), Ok(z)) = (x.parse(), y.parse(), z.parse()) {
                    Ok(Self::goto([x, y, z]))
                } else {
                    Err("Use coordinates like: goto 10 64 -20")
                }
            }
            ["mine" | "collect" | "break", tail @ ..] => {
                let (kind, n) = match tail {
                    [kind] => (*kind, Some(1)),
                    [n, kind] if amount(n, 16).is_some() => (*kind, amount(n, 16)),
                    [kind, n] => (*kind, amount(n, 16)),
                    _ => ("", None),
                };
                match n {
                    Some(count) => new_mining(kind, count),
                    None => {
                        Err("Try mine dirt 2, mine oak_log 1 or mine stone 3. Use 1–16 blocks.")
                    }
                }
            }
            _ => return None,
        })
    }

    pub fn tick(
        &mut self,
        host: &mut dyn ServerHost,
        owner: PlayerRef,
        bot: PlayerRef,
        level: LevelRef,
    ) -> Step {
        if !near(host, owner, bot.entity(), self.max_owner_distance()) {
            return Step::Done("Task stopped. You are too far away.".into());
        }
        let result = match self {
            Self::Tool(t) => return t.tick(host, owner, bot, level),
            Self::Drops { start, remaining } => {
                let Some(feet) = bot.entity().position(host) else {
                    return Step::Done("Missing position.".into());
                };
                let count = bot
                    .inventory_slots(host)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|(i, _)| *i < 36)
                    .map(|(_, s)| s.count())
                    .sum::<u32>();
                let gained = count.saturating_sub(*start.get_or_insert(count));
                let closest = level
                    .entities_in(host, feet.map(|n| n - 8.), feet.map(|n| n + 8.))
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|entity| {
                        let item = host.item_entity(entity)?;
                        if item
                            .owner(host)
                            .is_some_and(|p| p != owner.entity() && p != bot.entity())
                        {
                            return None;
                        }
                        let pos = entity.position(host)?;
                        (squared_distance(pos, feet) <= 64.).then_some(pos)
                    })
                    .min_by_key(|pos| (squared_distance(*pos, feet) * 100.) as u32);
                if let Some([x, y, z]) = closest
                    && *remaining > 0
                {
                    *remaining -= 1;
                    return Step::Control(format!("pickup true {x} {y} {z}"));
                }
                let note = if closest.is_some() {
                    " Check access and inventory space."
                } else {
                    ""
                };
                return Step::Done(format!("Collected {gained} item(s).{note}"));
            }
            Self::Mine(m) => return m.tick(host, level, bot),
            Self::Place(p) => return p.tick(host, owner, level, bot),
            Self::Craft { item, count, age } => {
                return tick_craft(host, level, bot, item, *count, age);
            }
            Self::Activate { block, age } => {
                return tick_activate(host, level, bot, block.as_deref(), age);
            }
            Self::Explore {
                distance,
                target,
                age,
            } => return tick_explore(host, level, bot, *distance, target, age),
            Self::Smelt(s) => return s.tick(host, level, bot),
            Self::Chest(c) => return c.tick(host, level, bot),
            Self::Combat(c) => return c.tick(host, owner, level, bot),
            Self::Eat {
                age,
                slot,
                start_food,
            } => return tick_eat(host, bot, age, slot, start_food),
            Self::Equip { item } => Ok(run_equip(host, bot, item.as_deref())),
            Self::GoTo { pos, age } => return tick_goto(host, owner, bot, *pos, age),
            Self::Sleep { age } => return tick_sleep(host, level, bot, age),
            Self::MoveAway {
                distance,
                target,
                age,
            } => return tick_move_away(host, level, owner, bot, *distance, target, age),
            Self::Discard { item, count } => Ok(run_discard(host, bot, item, *count)),
            Self::DigDown {
                depth,
                start_y,
                age,
            } => return tick_dig_down(host, level, bot, *depth, start_y, age),
            Self::GoToSurface { age } => return tick_go_to_surface(host, level, bot, age),
            Self::ViewChest => Ok(run_view_chest(host, level, bot)),
            Self::NearbyBlocks => Ok(run_nearby_blocks(host, level, bot)),
            Self::Entities => Ok(run_entities(host, level, owner, bot)),
            Self::Craftable => Ok(run_craftable(host, bot)),
            Self::LookAt { target } => return tick_look_at(host, level, owner, bot, target),
            Self::Menu => open(host, owner, bot),
            Self::List => Ok(summary(host, bot)),
            Self::Status => Ok(status_report(host, owner, bot)),
            Self::Transfer {
                item,
                limit,
                deposit,
            } => {
                let (from, to) = if *deposit { (owner, bot) } else { (bot, owner) };
                transfer(host, from, to, item.as_deref(), *limit).map(|n| {
                    format!(
                        "Moved {n} item(s) {}.",
                        if *deposit { "to PlayerTwo" } else { "to you" }
                    )
                })
            }
        };
        Step::Done(result.unwrap_or_else(str::to_owned))
    }
}

fn summary(host: &dyn ServerHost, bot: PlayerRef) -> String {
    let mut totals = BTreeMap::new();
    let Some(stacks) = bot.inventory_slots(host) else {
        return "Inventory unavailable.".into();
    };
    for (slot, s) in stacks {
        if slot < 36 {
            *totals.entry(s.item().id(host)).or_insert(0u32) += s.count();
        }
    }
    if totals.is_empty() {
        return "PlayerTwo's inventory is empty.".into();
    }
    let mut parts = totals
        .iter()
        .take(12)
        .map(|(k, v)| format!("{v} {}", clean_name(k)))
        .collect::<Vec<_>>();
    if totals.len() > 12 {
        parts.push("…".into());
    }
    format!("Carrying {}", parts.join(", "))
}

fn status_report(host: &dyn ServerHost, owner: PlayerRef, bot: PlayerRef) -> String {
    let hp = host
        .living(bot.entity())
        .and_then(|l| Some((l.health(host)?, l.max_health(host)?)))
        .map(|(h, m)| format!("{:.1}/{:.0} HP", h, m))
        .unwrap_or_else(|| "unknown HP".into());
    let food = bot
        .food(host)
        .map(|f| format!("{}/20 food", f.level))
        .unwrap_or_else(|| "unknown food".into());
    let pos = bot
        .entity()
        .position(host)
        .map(|p| {
            format!(
                "{}, {}, {}",
                p[0].floor() as i32,
                p[1].floor() as i32,
                p[2].floor() as i32
            )
        })
        .unwrap_or_else(|| "unknown pos".into());
    let gm = if bot.is_creative(host) == Some(true) {
        "creative"
    } else {
        "survival"
    };
    let mode = crate::player_bot::mode_label(owner.uuid());
    format!(
        "Status: {hp}, {food}, mode {mode} ({gm}), at ({pos}). {}",
        summary(host, bot)
    )
}

fn open(
    host: &mut dyn ServerHost,
    owner: PlayerRef,
    bot: PlayerRef,
) -> Result<String, &'static str> {
    if !near(host, owner, bot.entity(), 8.) {
        return Err("Move within eight blocks of PlayerTwo.");
    }
    let window = host
        .open_menu(
            owner.uuid(),
            4,
            Text::literal("PlayerTwo inventory"),
            Vec::new(),
            MenuReplace::CloseFirst,
        )
        .ok()
        .flatten()
        .ok_or("Close your current menu and retry.")?;
    let places = (0..36)
        .map(|slot| MenuSlotPlace::EntityItems {
            entity: bot.entity(),
            slot,
        })
        .collect();
    if owner.back_mod_menu_slots(host, window, places).is_err() {
        host.close_menu(owner.uuid());
        return Ok(summary(host, bot));
    }
    Ok("Opened PlayerTwo's inventory. The first row is the hotbar.".into())
}

fn transfer(
    host: &mut dyn ServerHost,
    from: PlayerRef,
    to: PlayerRef,
    item: Option<&str>,
    limit: u32,
) -> Result<u32, &'static str> {
    if !near(host, from, to.entity(), 8.) {
        return Err("Move within eight blocks of PlayerTwo.");
    }
    let src = from
        .entity()
        .capability(host, &ENTITY_ITEMS, ())
        .ok_or("Source unavailable.")?;
    let dst = to
        .entity()
        .capability(host, &ENTITY_ITEMS, ())
        .ok_or("Destination unavailable.")?;
    host.transaction(|host, tx| {
        let mut sent = 0;
        for slot in 0..36 {
            let Some(r) = src.resource(host, slot) else {
                continue;
            };
            if item.is_some_and(|i| r.item().id(host) != i) {
                continue;
            }
            let count = src.amount(host, slot).min(limit - sent);
            let moved = dst.insert_any(host, tx, &r, count);
            if moved > 0 && src.extract(host, tx, slot, &r, moved) != moved {
                return Err("Inventory changed. Transfer rolled back.");
            }
            sent += moved;
            if sent == limit {
                break;
            }
        }
        Ok(sent)
    })
}

/// Ensures `src_slot` (0..36) is moved to hotbar slot `0..9` and selected.
fn select_slot_to_hotbar(
    host: &mut dyn ServerHost,
    bot: PlayerRef,
    src_slot: u32,
) -> Option<usize> {
    if src_slot < 9 {
        let s = src_slot as usize;
        bot.set_selected_slot(host, s);
        return Some(s);
    }
    let slots = bot.inventory_slots(host)?;
    let dst_slot = (0u32..9)
        .find(|i| !slots.iter().any(|(s, _)| s == i))
        .unwrap_or(8);
    let player = bot.uuid();
    let swapped = host
        .transaction(|host, tx| {
            let src = ItemPlace::PlayerSlot {
                player,
                slot: src_slot as i32,
            };
            let dst = ItemPlace::PlayerSlot {
                player,
                slot: dst_slot as i32,
            };
            let src_res = src.resource(host).ok_or(())?;
            let src_amt = src.amount(host);
            let dst_old = dst.resource(host).map(|r| (r, dst.amount(host)));
            if let Some((ref dr, da)) = dst_old {
                if dst.extract(host, tx, dr, da) != da {
                    return Err(());
                }
            }
            if src.extract(host, tx, &src_res, src_amt) != src_amt {
                return Err(());
            }
            if dst.insert(host, tx, &src_res, src_amt) != src_amt {
                return Err(());
            }
            if let Some((dr, da)) = dst_old {
                if src.insert(host, tx, &dr, da) != da {
                    return Err(());
                }
            }
            Ok::<_, ()>(())
        })
        .is_ok();
    if swapped {
        let s = dst_slot as usize;
        bot.set_selected_slot(host, s);
        Some(s)
    } else {
        None
    }
}

fn ensure_creative_hotbar(
    host: &mut dyn ServerHost,
    owner: PlayerRef,
    bot: PlayerRef,
    id: &str,
) -> Option<usize> {
    let slots = bot.inventory_slots(host)?;
    if let Some((slot, _)) = slots.iter().find(|(_, s)| s.item().id(host) == id) {
        return select_slot_to_hotbar(host, bot, *slot);
    }
    let creative = bot.is_creative(host) == Some(true) || owner.is_creative(host) == Some(true);
    if !creative {
        return None;
    }
    let key = Identifier::parse(id)
        .ok()
        .and_then(|k| host.item_key(&k))
        .or_else(|| {
            Identifier::parse("minecraft:oak_planks")
                .ok()
                .and_then(|k| host.item_key(&k))
        })?;
    let resource = ItemResource::of(&ItemStack::of(key));
    let dst_slot = (0u32..9)
        .find(|i| !slots.iter().any(|(s, _)| s == i))
        .unwrap_or(8);
    let place = ItemPlace::PlayerSlot {
        player: bot.uuid(),
        slot: dst_slot as i32,
    };
    let ok = host
        .transaction(|host, tx| {
            if let Some(old) = place.resource(host) {
                let amt = place.amount(host);
                if place.extract(host, tx, &old, amt) != amt {
                    return Err(());
                }
            }
            if place.insert(host, tx, &resource, 64) == 0 {
                return Err(());
            }
            Ok::<_, ()>(())
        })
        .is_ok();
    if ok {
        let s = dst_slot as usize;
        bot.set_selected_slot(host, s);
        Some(s)
    } else {
        None
    }
}

fn nearest_block<F>(
    host: &dyn ServerHost,
    level: LevelRef,
    center_pos: [f64; 3],
    radius: i32,
    dy_range: std::ops::RangeInclusive<i32>,
    mut predicate: F,
) -> Option<(Pos, String)>
where
    F: FnMut(&str) -> bool,
{
    let [cx, cy, cz] = center_pos.map(|v| v.floor() as i32);
    let mut candidates = Vec::new();
    for dy in dy_range {
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx * dx + dz * dz > radius * radius {
                    continue;
                }
                let p = [cx + dx, cy + dy, cz + dz];
                let Some(state) = level.block_state(host, p) else {
                    continue;
                };
                let id = state.block().id(host);
                if predicate(&id) {
                    candidates.push((p, id));
                }
            }
        }
    }
    candidates.sort_by_key(|(p, _)| (squared_distance(center_pos, center(*p)) * 100.0) as u32);
    candidates.into_iter().next()
}

pub struct Mining {
    block: String,
    drop: String,
    hardness: f32,
    count: u32,
    done: u32,
    target: Option<Pos>,
    last_pos: Option<Pos>,
    age: u16,
    breaking: Option<(u8, u16)>,
    collecting: bool,
    before: u32,
    received: u32,
}

fn center(p: Pos) -> [f64; 3] {
    p.map(|v| v as f64 + 0.5)
}

fn visible(host: &dyn ServerHost, level: LevelRef, eye: [f64; 3], pos: Pos) -> Option<u8> {
    let hit = level.clip(host, eye, center(pos), ClipBlock::Collider, ClipFluid::None)?;
    (!hit.miss && !hit.inside && !hit.world_border && hit.block == pos).then_some(hit.face as u8)
}

fn is_exposed(host: &dyn ServerHost, level: LevelRef, pos: Pos) -> bool {
    const DIRS: [Pos; 6] = [
        [0, 1, 0],
        [0, -1, 0],
        [0, 0, 1],
        [0, 0, -1],
        [1, 0, 0],
        [-1, 0, 0],
    ];
    DIRS.into_iter().any(|[dx, dy, dz]| {
        level
            .block_state(host, [pos[0] + dx, pos[1] + dy, pos[2] + dz])
            .is_some_and(|s| {
                let id = s.block().id(host);
                id.ends_with(":air") || id == "minecraft:water" || id == "minecraft:short_grass"
            })
    })
}

fn mining_block_matches(wanted: &str, actual: &str) -> bool {
    if wanted == actual {
        return true;
    }
    if wanted == "minecraft:oak_log" && actual.ends_with("_log") {
        return true;
    }
    if let Some(short) = wanted.strip_prefix("minecraft:")
        && short.ends_with("_ore")
        && actual == format!("minecraft:deepslate_{short}")
    {
        return true;
    }
    false
}

impl Mining {
    fn find(
        &self,
        host: &dyn ServerHost,
        level: LevelRef,
        feet: [f64; 3],
        eye: [f64; 3],
    ) -> Option<Pos> {
        // Mindcraft vein/tree continuity: check neighbors of the last broken block first.
        if let Some([lx, ly, lz]) = self.last_pos {
            let mut adj = vec![];
            for dy in -1..=2 {
                for dx in -2..=2 {
                    for dz in -2..=2 {
                        let p = [lx + dx, ly + dy, lz + dz];
                        if squared_distance(feet, center(p)) <= 8.0 * 8.0
                            && level.block_state(host, p).is_some_and(|s| {
                                mining_block_matches(&self.block, &s.block().id(host))
                            })
                        {
                            adj.push(p);
                        }
                    }
                }
            }
            adj.sort_by_key(|&p| (squared_distance(feet, center(p)) * 100.) as u32);
            if let Some(hit) = adj
                .iter()
                .copied()
                .find(|&p| visible(host, level, eye, p).is_some())
                .or_else(|| adj.into_iter().find(|&p| is_exposed(host, level, p)))
            {
                return Some(hit);
            }
        }
        let [x, y, z] = feet.map(|v| v.floor() as i32);
        let mut candidates = vec![];
        for dy in -2..=6 {
            for dx in -12..=12 {
                for dz in -12..=12 {
                    let p = [x + dx, y + dy, z + dz];
                    if dx * dx + dz * dz <= 144
                        && level
                            .block_state(host, p)
                            .is_some_and(|s| mining_block_matches(&self.block, &s.block().id(host)))
                    {
                        candidates.push(p);
                    }
                }
            }
        }
        candidates.sort_by_key(|&p| (squared_distance(feet, center(p)) * 100.) as u32);
        candidates
            .iter()
            .copied()
            .find(|&p| visible(host, level, eye, p).is_some())
            .or_else(|| candidates.into_iter().find(|&p| is_exposed(host, level, p)))
    }

    fn total(&self, host: &dyn ServerHost, bot: PlayerRef) -> u32 {
        bot.inventory_slots(host)
            .unwrap_or_default()
            .into_iter()
            .filter(|(slot, s)| *slot < 36 && s.item().id(host) == self.drop)
            .map(|(_, s)| s.count())
            .sum()
    }

    fn finish(&self, reason: &str) -> Step {
        Step::Done(format!(
            "Broke {} of {}. Collected {} {}. {}",
            self.done,
            self.count,
            self.received,
            clean_name(&self.drop),
            reason
        ))
    }

    fn tick(&mut self, host: &mut dyn ServerHost, level: LevelRef, bot: PlayerRef) -> Step {
        let Some((feet, eye)) = bot
            .entity()
            .position(host)
            .zip(bot.entity().eye_position(host))
        else {
            return self.finish("PlayerTwo unavailable.");
        };
        self.age += 1;
        if self.age > 180 {
            return self.finish("Timed out or blocked.");
        }
        if self.target.is_none() {
            self.target = self.find(host, level, feet, eye);
            self.before = self.total(host, bot);
        }
        let Some(pos) = self.target else {
            return self.finish("No more exposed matching blocks nearby.");
        };
        let creative = bot.is_creative(host) == Some(true);
        let [x, y, z] = pos;
        if !self.collecting {
            let Some(state) = level.block_state(host, pos) else {
                return self.finish("Chunk unavailable.");
            };
            if !mining_block_matches(&self.block, &state.block().id(host)) {
                if self.breaking.is_none() || !state.block().id(host).ends_with(":air") {
                    return self.finish("Target changed.");
                }
                self.done += 1;
                self.last_pos = Some(pos);
                if creative {
                    if self.done >= self.count {
                        return Step::Done(format!(
                            "Broke {} {} in creative mode.",
                            self.done,
                            clean_name(&self.block)
                        ));
                    }
                    self.target = None;
                    self.breaking = None;
                    self.age = 0;
                    return Step::Control("false 0 0 0".into());
                }
                self.collecting = true;
                self.age = 0;
            } else {
                if squared_distance(eye, center(pos)) > 4.3 * 4.3 {
                    if self.breaking.is_some() {
                        return self.finish("Out of reach.");
                    }
                    return Step::Control(format!(
                        "true {} {} {}",
                        x as f64 + 0.5,
                        y as f64,
                        z as f64 + 0.5
                    ));
                }
                let face = visible(host, level, eye, pos).unwrap_or(1);
                if self.breaking.is_none() {
                    let Some(slots) = bot.inventory_slots(host) else {
                        return self.finish("Inventory unavailable.");
                    };
                    if !creative
                        && slots.iter().filter(|(i, _)| *i < 36).count() >= 36
                        && !slots.iter().any(|(i, s)| {
                            *i < 36 && s.item().id(host) == self.drop && s.count() < 64
                        })
                    {
                        return self.finish("Inventory full.");
                    }
                    let free = (0..9).find(|slot| !slots.iter().any(|(i, _)| *i == *slot));
                    let mut best = (1., free);
                    for (i, s) in slots.iter().filter(|(i, _)| *i < 9) {
                        let speed = level.block_break_speed(host, pos, Some(s)).unwrap_or(1.);
                        if speed > best.0 {
                            best = (speed, Some(*i));
                        }
                    }
                    if let Some(i) = best.1 {
                        bot.set_selected_slot(host, i as usize);
                    }
                    if !creative && bot.has_correct_tool_for_drops(host, state) != Some(true) {
                        return self.finish("Put a suitable tool in PlayerTwo's hotbar.");
                    }
                    let ticks = if creative {
                        1
                    } else {
                        (self.hardness * 30. / best.0).ceil() as u16 + 2
                    };
                    self.breaking = Some((face, ticks));
                    self.age = 0;
                }
                if self.age.is_multiple_of(4)
                    && let Some(living) = host.living(bot.entity())
                {
                    living.swing(host, Hand::Main, true);
                }
                let (face, ticks) = self.breaking.unwrap();
                return Step::Control(format!("dig {x} {y} {z} {face} {ticks}"));
            }
        }
        let gained = self.total(host, bot).saturating_sub(self.before);
        if gained > 0 {
            self.received += gained;
            if self.done >= self.count {
                return self.finish("Done.");
            }
            self.target = None;
            self.breaking = None;
            self.age = 0;
            self.collecting = false;
            return Step::Control("false 0 0 0".into());
        }
        if self.age > 50 {
            return self.finish("Drop not received. Check space and footing.");
        }
        Step::Control(format!(
            "pickup true {} {} {}",
            x as f64 + 0.5,
            feet[1],
            z as f64 + 0.5
        ))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BuildRole {
    Foundation,
    Wall,
    Corner,
    Window,
    Door,
    Roof,
    Light,
}

impl BuildRole {
    fn is_optional_detail(self) -> bool {
        matches!(self, Self::Window | Self::Door | Self::Light)
    }
}

pub struct Placing {
    block: Option<String>,
    custom_material: Option<String>,
    anchor: Option<Pos>,
    targets: Vec<(Pos, BuildRole, &'static str)>,
    explicit_line: u16,
    done: u16,
    stall: u16,
    last_target: Option<Pos>,
    target_attempts: u8,
    age: u16,
    label: String,
}

fn normalize_build_material(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    let short = trimmed.trim_start_matches("minecraft:");
    Some(match short {
        "wood" | "oak" | "planks" | "wood_planks" => "minecraft:oak_planks".to_string(),
        "log" | "logs" | "wood_log" => "minecraft:oak_log".to_string(),
        "spruce" => "minecraft:spruce_planks".to_string(),
        "birch" => "minecraft:birch_planks".to_string(),
        "jungle" => "minecraft:jungle_planks".to_string(),
        "acacia" => "minecraft:acacia_planks".to_string(),
        "dark_oak" => "minecraft:dark_oak_planks".to_string(),
        "cherry" => "minecraft:cherry_planks".to_string(),
        "cobble" | "stone" => "minecraft:cobblestone".to_string(),
        _ => item_id(short),
    })
}

fn replaceable_block(id: &str) -> bool {
    matches!(
        id,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:short_grass"
            | "minecraft:tall_grass"
            | "minecraft:fern"
            | "minecraft:dead_bush"
            | "minecraft:snow"
    )
}

fn find_support(host: &dyn ServerHost, level: LevelRef, pos: Pos) -> Option<(Pos, i32)> {
    // Support neighbor offset -> Minecraft Direction face index on that support block.
    const FACES: [(Pos, i32); 6] = [
        ([0, -1, 0], 1), // click Top (+Y) of block below
        ([0, 0, 1], 2),  // click North (-Z) of block south
        ([0, 0, -1], 3), // click South (+Z) of block north
        ([1, 0, 0], 4),  // click West (-X) of block east
        ([-1, 0, 0], 5), // click East (+X) of block west
        ([0, 1, 0], 0),  // click Bottom (-Y) of block above
    ];
    for ([dx, dy, dz], face) in FACES {
        let support = [pos[0] + dx, pos[1] + dy, pos[2] + dz];
        let Some(state) = level.block_state(host, support) else {
            continue;
        };
        if !replaceable_block(&state.block().id(host)) {
            return Some((support, face));
        }
    }
    None
}

fn resolve_build_material<'a>(
    role: BuildRole,
    default_id: &'static str,
    custom: Option<&'a str>,
) -> &'a str {
    let Some(mat) = custom else {
        return default_id;
    };
    match role {
        BuildRole::Wall => mat,
        BuildRole::Foundation => {
            if matches!(mat, "minecraft:stone_bricks" | "minecraft:deepslate_bricks") {
                mat
            } else {
                default_id
            }
        }
        BuildRole::Corner => match mat {
            "minecraft:spruce_planks" => "minecraft:spruce_log",
            "minecraft:birch_planks" => "minecraft:birch_log",
            "minecraft:jungle_planks" => "minecraft:jungle_log",
            "minecraft:acacia_planks" => "minecraft:acacia_log",
            "minecraft:dark_oak_planks" => "minecraft:dark_oak_log",
            "minecraft:cherry_planks" => "minecraft:cherry_log",
            "minecraft:oak_planks" => "minecraft:oak_log",
            _ => default_id,
        },
        BuildRole::Roof => match mat {
            "minecraft:spruce_planks" => "minecraft:dark_oak_planks",
            "minecraft:dark_oak_planks" => "minecraft:spruce_planks",
            _ => default_id,
        },
        BuildRole::Door => match mat {
            "minecraft:spruce_planks" => "minecraft:spruce_door",
            "minecraft:birch_planks" => "minecraft:birch_door",
            "minecraft:jungle_planks" => "minecraft:jungle_door",
            "minecraft:acacia_planks" => "minecraft:acacia_door",
            "minecraft:dark_oak_planks" => "minecraft:dark_oak_door",
            "minecraft:cherry_planks" => "minecraft:cherry_door",
            _ => default_id,
        },
        BuildRole::Window | BuildRole::Light => default_id,
    }
}

fn blueprint_roles(origin: Pos, structure: &str) -> Vec<(Pos, BuildRole, &'static str)> {
    let [ox, oy, oz] = origin;
    let mut plan = Vec::new();
    match structure {
        "torch" => plan.push(([ox, oy, oz], BuildRole::Light, "minecraft:torch")),
        "pillar" => {
            for dy in 0..4 {
                plan.push(([ox, oy + dy, oz], BuildRole::Wall, "minecraft:cobblestone"));
            }
        }
        "wall" => {
            for dy in 0..3 {
                for dx in -2..=2 {
                    plan.push((
                        [ox + dx, oy + dy, oz],
                        BuildRole::Wall,
                        "minecraft:cobblestone",
                    ));
                }
            }
        }
        "platform" => {
            for dx in -1..=1 {
                for dz in -1..=1 {
                    plan.push((
                        [ox + dx, oy, oz + dz],
                        BuildRole::Wall,
                        "minecraft:oak_planks",
                    ));
                }
            }
        }
        "bridge" => {
            for step in 0..6 {
                plan.push(([ox + step, oy, oz], BuildRole::Wall, "minecraft:oak_planks"));
            }
        }
        "staircase" => {
            for step in 0..4 {
                for y in 0..=step {
                    plan.push((
                        [ox + step, oy + y, oz],
                        BuildRole::Wall,
                        "minecraft:cobblestone",
                    ));
                }
            }
        }
        "house" | "hut" | "shelter" => {
            // Stone foundation sill under perimeter walls + plank interior floor.
            for dx in -2i32..=2 {
                for dz in -2i32..=2 {
                    let edge = dx.abs() == 2 || dz.abs() == 2;
                    let (role, block) = if edge {
                        (BuildRole::Foundation, "minecraft:cobblestone")
                    } else {
                        (BuildRole::Wall, "minecraft:oak_planks")
                    };
                    plan.push(([ox + dx, oy - 1, oz + dz], role, block));
                }
            }
            // Walls and corner log pillars (dy = 0..3), leaving doorway & windows for their own pass.
            for dy in 0..3 {
                let mut windows = Vec::new();
                for dx in -2i32..=2 {
                    for dz in -2i32..=2 {
                        let edge = dx.abs() == 2 || dz.abs() == 2;
                        if !edge {
                            continue;
                        }
                        let door = dz == -2 && dx == 0 && dy < 2;
                        if door {
                            continue;
                        }
                        let window =
                            dy == 1 && ((dx.abs() == 2 && dz == 0) || (dz == 2 && dx == 0));
                        if window {
                            windows.push((
                                [ox + dx, oy + dy, oz + dz],
                                BuildRole::Window,
                                "minecraft:glass",
                            ));
                        } else if dx.abs() == 2 && dz.abs() == 2 {
                            plan.push((
                                [ox + dx, oy + dy, oz + dz],
                                BuildRole::Corner,
                                "minecraft:oak_log",
                            ));
                        } else {
                            plan.push((
                                [ox + dx, oy + dy, oz + dz],
                                BuildRole::Wall,
                                "minecraft:oak_planks",
                            ));
                        }
                    }
                }
                plan.extend(windows);
            }
            // Contrasting two-tier gabled roof ordered outer-to-inner for solid neighbor support.
            for ring in [2i32, 1, 0] {
                for dx in -ring..=ring {
                    for dz in -ring..=ring {
                        if dx.abs().max(dz.abs()) == ring {
                            plan.push((
                                [ox + dx, oy + 3, oz + dz],
                                BuildRole::Roof,
                                "minecraft:spruce_planks",
                            ));
                        }
                    }
                }
            }
            for ring in [1i32, 0] {
                for dx in -ring..=ring {
                    for dz in -ring..=ring {
                        if dx.abs().max(dz.abs()) == ring {
                            plan.push((
                                [ox + dx, oy + 4, oz + dz],
                                BuildRole::Roof,
                                "minecraft:spruce_planks",
                            ));
                        }
                    }
                }
            }
            // Front door (lower block only; oy+1 stays clear so both door halves place cleanly) and interior torch.
            plan.push(([ox, oy, oz - 2], BuildRole::Door, "minecraft:oak_door"));
            plan.push(([ox + 1, oy, oz + 1], BuildRole::Light, "minecraft:torch"));
        }
        "tower" => {
            for dx in -1i32..=1 {
                for dz in -1i32..=1 {
                    plan.push((
                        [ox + dx, oy - 1, oz + dz],
                        BuildRole::Foundation,
                        "minecraft:cobblestone",
                    ));
                }
            }
            for dy in 0..6 {
                let mut windows = Vec::new();
                for dx in -1i32..=1 {
                    for dz in -1i32..=1 {
                        let edge = dx.abs() == 1 || dz.abs() == 1;
                        let door = dz == -1 && dx == 0 && dy < 2;
                        if !edge || door {
                            continue;
                        }
                        if (dy == 3 || dy == 4) && dz == 1 && dx == 0 {
                            windows.push((
                                [ox + dx, oy + dy, oz + dz],
                                BuildRole::Window,
                                "minecraft:glass",
                            ));
                        } else {
                            plan.push((
                                [ox + dx, oy + dy, oz + dz],
                                BuildRole::Wall,
                                "minecraft:cobblestone",
                            ));
                        }
                    }
                }
                plan.extend(windows);
            }
            plan.push(([ox, oy, oz - 1], BuildRole::Door, "minecraft:oak_door"));
            plan.push(([ox, oy, oz], BuildRole::Light, "minecraft:torch"));
        }
        "farm" => {
            for dx in -1i32..=1 {
                for dz in -1i32..=1 {
                    plan.push((
                        [ox + dx, oy - 1, oz + dz],
                        BuildRole::Wall,
                        "minecraft:dirt",
                    ));
                }
            }
            plan.push(([ox + 2, oy, oz + 2], BuildRole::Light, "minecraft:torch"));
        }
        _ => {}
    }
    plan
}

#[cfg(test)]
fn blueprint(origin: Pos, structure: &str) -> Vec<(Pos, &'static str)> {
    blueprint_roles(origin, structure)
        .into_iter()
        .map(|(pos, _, block)| (pos, block))
        .collect()
}

fn pick_building_block(
    host: &mut dyn ServerHost,
    owner: PlayerRef,
    bot: PlayerRef,
    preferred: &str,
) -> Option<usize> {
    if let Some(slot) = ensure_creative_hotbar(host, owner, bot, preferred) {
        return Some(slot);
    }
    const FALLBACKS: [&str; 6] = [
        "minecraft:oak_planks",
        "minecraft:cobblestone",
        "minecraft:spruce_planks",
        "minecraft:birch_planks",
        "minecraft:dirt",
        "minecraft:stone",
    ];
    let slots = bot.inventory_slots(host)?;
    for id in FALLBACKS {
        if let Some((slot, _)) = slots.iter().find(|(_, s)| s.item().id(host) == id) {
            return select_slot_to_hotbar(host, bot, *slot);
        }
    }
    None
}

fn ground_surface_y(host: &dyn ServerHost, level: LevelRef, x: i32, near_y: i32, z: i32) -> i32 {
    for y in (near_y - 2..=near_y + 2).rev() {
        let below = level.block_state(host, [x, y - 1, z]);
        let at = level.block_state(host, [x, y, z]);
        if below.is_some_and(|s| !replaceable_block(&s.block().id(host)))
            && at.is_some_and(|s| replaceable_block(&s.block().id(host)))
        {
            return y;
        }
    }
    near_y
}

fn pick_optional_detail_block(
    host: &mut dyn ServerHost,
    owner: PlayerRef,
    bot: PlayerRef,
    role: BuildRole,
    preferred: &str,
) -> Option<usize> {
    if let Some(slot) = ensure_creative_hotbar(host, owner, bot, preferred) {
        return Some(slot);
    }
    let slots = bot.inventory_slots(host)?;
    let matches_role = |id: &str| match role {
        BuildRole::Window => id == "minecraft:glass" || id.ends_with("glass_pane"),
        BuildRole::Door => id.ends_with("_door") && id != "minecraft:iron_door",
        BuildRole::Light => id == "minecraft:torch" || id == "minecraft:lantern",
        _ => false,
    };
    slots
        .iter()
        .find(|(_, s)| matches_role(&s.item().id(host)))
        .and_then(|(slot, _)| select_slot_to_hotbar(host, bot, *slot))
}

impl Placing {
    fn init_targets(
        &mut self,
        host: &dyn ServerHost,
        owner: PlayerRef,
        level: LevelRef,
        bot: PlayerRef,
    ) {
        if !self.targets.is_empty() {
            return;
        }
        let base = bot
            .entity()
            .position(host)
            .or_else(|| owner.entity().position(host))
            .unwrap_or([0.0, 64.0, 0.0]);
        if self.block.as_deref() == Some("minecraft:torch") && self.explicit_line == 1 {
            let [fx, fy, fz] = base.map(|v| v.floor() as i32);
            for (dx, dz) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                let p = [
                    fx + dx,
                    ground_surface_y(host, level, fx + dx, fy, fz + dz),
                    fz + dz,
                ];
                if level
                    .block_state(host, p)
                    .is_some_and(|s| replaceable_block(&s.block().id(host)))
                    && level
                        .block_state(host, [p[0], p[1] - 1, p[2]])
                        .is_some_and(|s| !replaceable_block(&s.block().id(host)))
                {
                    self.anchor = Some(p);
                    self.targets.push((p, BuildRole::Light, "minecraft:torch"));
                    return;
                }
            }
        }
        let ax = base[0].floor() as i32 + 3;
        let az = base[2].floor() as i32 + 3;
        let ay = ground_surface_y(host, level, ax, base[1].floor() as i32, az);
        let anchor = [ax, ay, az];
        self.anchor = Some(anchor);
        if self.block.is_some() {
            for i in 0..i32::from(self.explicit_line) {
                self.targets
                    .push(([anchor[0] + i, anchor[1], anchor[2]], BuildRole::Wall, ""));
            }
        } else {
            self.targets = blueprint_roles(anchor, &self.label);
        }
    }

    fn record_completion(&self, owner: PlayerRef) {
        if self.block.is_none()
            && self.done > 0
            && matches!(
                self.label.as_str(),
                "house" | "hut" | "shelter" | "tower" | "farm"
            )
            && let Some(anchor) = self.anchor
        {
            let _ = crate::server::save_named_place(owner.uuid(), &self.label, anchor);
        }
    }

    fn tick(
        &mut self,
        host: &mut dyn ServerHost,
        owner: PlayerRef,
        level: LevelRef,
        bot: PlayerRef,
    ) -> Step {
        self.init_targets(host, owner, level, bot);
        if self.targets.is_empty() {
            return Step::Done(format!("Unknown build structure '{}'.", self.label));
        }
        self.age += 1;
        if self.age > 1500 || self.stall > 60 {
            self.record_completion(owner);
            return Step::Done(format!("Placed {} block(s) for {}.", self.done, self.label));
        }
        let Some((feet, eye)) = bot
            .entity()
            .position(host)
            .zip(bot.entity().eye_position(host))
        else {
            return Step::Done("PlayerTwo unavailable.".into());
        };
        let before_len = self.targets.len();
        self.targets.retain(|&(pos, _, _)| {
            level
                .block_state(host, pos)
                .is_none_or(|state| replaceable_block(&state.block().id(host)))
        });
        let completed_now = before_len.saturating_sub(self.targets.len()) as u16;
        if completed_now > 0 {
            self.done += completed_now;
            self.stall = 0;
            self.target_attempts = 0;
        } else {
            self.stall += 1;
        }
        if self.targets.is_empty() {
            self.record_completion(owner);
            return Step::Done(format!(
                "Finished {} ({} blocks placed).",
                self.label, self.done
            ));
        }
        let (chosen_idx, pos, support, face, slot) = loop {
            let mut chosen = None;
            for (idx, &(pos, role, default_mat)) in self.targets.iter().enumerate() {
                if let Some((support, face)) = find_support(host, level, pos) {
                    chosen = Some((idx, pos, role, default_mat, support, face));
                    break;
                }
            }
            let Some((chosen_idx, pos, role, default_mat, support, face)) = chosen else {
                self.record_completion(owner);
                return Step::Done(format!(
                    "Placed {} block(s) for {} (remaining targets need support).",
                    self.done, self.label
                ));
            };
            let picked = if let Some(explicit) = self.block.as_deref() {
                ensure_creative_hotbar(host, owner, bot, explicit).map(|s| (s, explicit))
            } else {
                let desired =
                    resolve_build_material(role, default_mat, self.custom_material.as_deref());
                let slot = if role.is_optional_detail() {
                    pick_optional_detail_block(host, owner, bot, role, desired)
                } else {
                    pick_building_block(host, owner, bot, desired)
                };
                slot.map(|s| (s, desired))
            };
            match picked {
                Some((slot, _)) => break (chosen_idx, pos, support, face, slot),
                None if role.is_optional_detail() && self.block.is_none() => {
                    // Survival builds continue gracefully when glass/door/torch aren't carried.
                    self.targets.remove(chosen_idx);
                    if self.targets.is_empty() {
                        self.record_completion(owner);
                        return Step::Done(format!(
                            "Finished {} ({} blocks placed).",
                            self.label, self.done
                        ));
                    }
                }
                None => {
                    self.record_completion(owner);
                    let desired = self.block.as_deref().unwrap_or_else(|| {
                        resolve_build_material(role, default_mat, self.custom_material.as_deref())
                    });
                    return Step::Done(format!(
                        "Placed {} block(s); out of {}.",
                        self.done,
                        clean_name(desired)
                    ));
                }
            }
        };
        let bot_block = feet.map(|v| v.floor() as i32);
        if pos == bot_block || pos == [bot_block[0], bot_block[1] + 1, bot_block[2]] {
            return Step::Control(format!(
                "true {} {} {}",
                pos[0] as f64 + 2.5,
                feet[1],
                pos[2] as f64 + 2.5
            ));
        }
        if squared_distance(eye, center(support)) > 4.2 * 4.2 {
            return Step::Control(format!(
                "true {} {} {}",
                pos[0] as f64 + 0.5,
                feet[1],
                pos[2] as f64 + 0.5
            ));
        }
        if self.last_target == Some(pos) {
            self.target_attempts = self.target_attempts.saturating_add(1);
            if self.target_attempts > 10 {
                self.targets.remove(chosen_idx);
                self.last_target = None;
                self.target_attempts = 0;
                return Step::Control(format!(
                    "look {} {} {}",
                    support[0] as f64 + 0.5,
                    support[1] as f64 + 0.5,
                    support[2] as f64 + 0.5
                ));
            }
        } else {
            self.last_target = Some(pos);
            self.target_attempts = 1;
        }
        if let Some(living) = host.living(bot.entity()) {
            living.swing(host, Hand::Main, true);
        }
        Step::Control(format!(
            "place {} {} {} {} {}",
            slot, support[0], support[1], support[2], face
        ))
    }
}

fn crafting_requires_table(recipe: &Recipe) -> bool {
    if let Some(pattern) = recipe.json.get("pattern").and_then(|v| v.as_array()) {
        let height = pattern.len();
        let width = pattern
            .iter()
            .filter_map(|r| r.as_str())
            .map(|r| r.chars().count())
            .max()
            .unwrap_or(0);
        width > 2 || height > 2
    } else {
        recipe.ingredients.len() > 4
    }
}

fn find_craftable_recipe(
    host: &dyn ServerHost,
    bot: PlayerRef,
    recipes: &[Recipe],
    item: &str,
) -> Option<Recipe> {
    let slots = bot.inventory_slots(host)?;
    for recipe in recipes {
        if !recipe
            .results
            .first()
            .is_some_and(|res| res.item().id(host) == item)
            || recipe.ingredients.is_empty()
        {
            continue;
        }
        let mut available: Vec<(u32, ItemStack, u32)> = slots
            .iter()
            .filter(|(s, _)| *s < 36)
            .map(|(s, st)| (*s, st.clone(), st.count()))
            .collect();
        let mut fits = true;
        for ing in &recipe.ingredients {
            if let Some((_, _, rem)) = available
                .iter_mut()
                .find(|(_, st, rem)| *rem > 0 && ing.test(host, st))
            {
                *rem -= 1;
            } else {
                fits = false;
                break;
            }
        }
        if fits {
            return Some(recipe.clone());
        }
    }
    None
}

fn execute_craft_once(
    host: &mut dyn ServerHost,
    bot: PlayerRef,
    recipe: &Recipe,
    desired_crafts: u32,
) -> Result<u32, &'static str> {
    let result_stack = &recipe.results[0];
    let per_craft = result_stack.count().max(1);
    let result_res = ItemResource::of(result_stack);
    let inv = bot
        .entity()
        .capability(host, &ENTITY_ITEMS, ())
        .ok_or("Inventory unavailable.")?;
    host.transaction(|host, tx| {
        let mut crafted_total = 0u32;
        for _ in 0..desired_crafts {
            let mut picks = Vec::new();
            let mut reserved: [u32; 36] = [0; 36];
            let mut ok = true;
            for ing in &recipe.ingredients {
                let mut found = None;
                for slot in 0..36 {
                    let Some(r) = inv.resource(host, slot) else {
                        continue;
                    };
                    let amt = inv.amount(host, slot);
                    if amt <= reserved[slot] {
                        continue;
                    }
                    if let Some(st) = r.to_stack(1)
                        && ing.test(host, &st)
                    {
                        reserved[slot] += 1;
                        found = Some((slot, r));
                        break;
                    }
                }
                if let Some(p) = found {
                    picks.push(p);
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok {
                break;
            }
            for (slot, r) in picks {
                if inv.extract(host, tx, slot, &r, 1) != 1 {
                    return Err("Inventory changed during crafting.");
                }
            }
            let inserted = inv.insert_any(host, tx, &result_res, per_craft);
            if inserted < per_craft {
                return Err("Inventory full.");
            }
            crafted_total += inserted;
        }
        Ok(crafted_total)
    })
}

fn tick_craft(
    host: &mut dyn ServerHost,
    level: LevelRef,
    bot: PlayerRef,
    item: &str,
    count: u16,
    age: &mut u16,
) -> Step {
    *age += 1;
    if *age > 80 {
        return Step::Done("Timed out trying to reach crafting table.".into());
    }
    let recipes = host.recipes_of_type("minecraft:crafting");
    let has_recipe = recipes.iter().any(|r| {
        r.results
            .first()
            .is_some_and(|res| res.item().id(host) == item)
            && !r.ingredients.is_empty()
    });
    if !has_recipe {
        return Step::Done(format!(
            "No crafting recipe found for {}.",
            clean_name(item)
        ));
    }
    let Some(feet) = bot.entity().position(host) else {
        return Step::Done("Missing position.".into());
    };
    let mut selected_recipe = find_craftable_recipe(host, bot, &recipes, item);
    if selected_recipe.is_none() {
        // Two-pass 2x2 intermediate crafting (e.g. logs -> planks -> more planks + sticks).
        const INTERMEDIATES: [&str; 6] = [
            "minecraft:oak_planks",
            "minecraft:birch_planks",
            "minecraft:spruce_planks",
            "minecraft:stick",
            "minecraft:crafting_table",
            "minecraft:iron_ingot",
        ];
        for _pass in 0..2 {
            for intermediate in INTERMEDIATES {
                if let Some(sub) = find_craftable_recipe(host, bot, &recipes, intermediate)
                    && !crafting_requires_table(&sub)
                {
                    let _ = execute_craft_once(host, bot, &sub, 1);
                }
            }
            selected_recipe = find_craftable_recipe(host, bot, &recipes, item);
            if selected_recipe.is_some() {
                break;
            }
        }
    }
    let Some(recipe) = selected_recipe else {
        return Step::Done(format!(
            "Missing ingredients in PlayerTwo's inventory to craft {}.",
            clean_name(item)
        ));
    };
    if crafting_requires_table(&recipe) {
        let existing_table = nearest_block(host, level, feet, 12, -2..=4, |id| {
            id == "minecraft:crafting_table"
        });
        let Some((table_pos, _)) = existing_table else {
            // Craft and place a crafting table automatically if we have or can make one.
            let has_table_item = bot.inventory_slots(host).is_some_and(|s| {
                s.iter()
                    .any(|(idx, st)| *idx < 36 && st.item().id(host) == "minecraft:crafting_table")
            });
            if !has_table_item
                && let Some(tbl_recipe) =
                    find_craftable_recipe(host, bot, &recipes, "minecraft:crafting_table")
                && !crafting_requires_table(&tbl_recipe)
            {
                let _ = execute_craft_once(host, bot, &tbl_recipe, 1);
            }
            if let Some(slot) = bot
                .inventory_slots(host)
                .and_then(|s| {
                    s.iter()
                        .find(|(idx, st)| {
                            *idx < 36 && st.item().id(host) == "minecraft:crafting_table"
                        })
                        .map(|(idx, _)| *idx)
                })
                .and_then(|src| select_slot_to_hotbar(host, bot, src))
            {
                let [fx, fy, fz] = feet.map(|v| v.floor() as i32);
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let place_pos = [
                        fx + dx,
                        ground_surface_y(host, level, fx + dx, fy, fz + dz),
                        fz + dz,
                    ];
                    if level
                        .block_state(host, place_pos)
                        .is_some_and(|s| replaceable_block(&s.block().id(host)))
                        && let Some((sup, face)) = find_support(host, level, place_pos)
                    {
                        return Step::Control(format!(
                            "place {} {} {} {} {}",
                            slot, sup[0], sup[1], sup[2], face
                        ));
                    }
                }
            }
            return Step::Done(
                "I need a crafting table nearby (or 4 planks to place one) for that recipe.".into(),
            );
        };
        if squared_distance(feet, center(table_pos)) > 4.2 * 4.2 {
            return Step::Control(format!(
                "true {} {} {}",
                table_pos[0] as f64 + 0.5,
                table_pos[1] as f64,
                table_pos[2] as f64 + 0.5
            ));
        }
    }
    let per_craft = recipe.results[0].count().max(1);
    let desired_crafts = u32::from(count).div_ceil(per_craft).max(1);
    match execute_craft_once(host, bot, &recipe, desired_crafts) {
        Ok(0) => Step::Done(format!("Could not craft {}.", clean_name(item))),
        Ok(n) => Step::Done(format!("Crafted {n} {}.", clean_name(item))),
        Err(msg) => Step::Done(msg.into()),
    }
}

pub struct Smelting {
    item: String,
    count: u16,
    age: u16,
    furnace: Option<Pos>,
    loaded: bool,
    collected: u32,
}

fn is_fuel_item(id: &str) -> bool {
    id.ends_with("_planks")
        || id.ends_with("_log")
        || matches!(
            id,
            "minecraft:coal"
                | "minecraft:charcoal"
                | "minecraft:coal_block"
                | "minecraft:blaze_rod"
                | "minecraft:lava_bucket"
                | "minecraft:stick"
        )
}

impl Smelting {
    fn tick(&mut self, host: &mut dyn ServerHost, level: LevelRef, bot: PlayerRef) -> Step {
        self.age += 1;
        if self.age > 240 {
            return Step::Done(format!("Smelted {} item(s).", self.collected));
        }
        let Some(feet) = bot.entity().position(host) else {
            return Step::Done("Missing position.".into());
        };
        if self.furnace.is_none() {
            self.furnace = nearest_block(host, level, feet, 14, -2..=4, |id| {
                matches!(
                    id,
                    "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker"
                )
            })
            .map(|(p, _)| p);
        }
        let Some(fpos) = self.furnace else {
            return Step::Done("No furnace nearby within 14 blocks.".into());
        };
        if squared_distance(feet, center(fpos)) > 4.2 * 4.2 {
            return Step::Control(format!(
                "true {} {} {}",
                fpos[0] as f64 + 0.5,
                fpos[1] as f64,
                fpos[2] as f64 + 0.5
            ));
        }
        let Some(handler) = level.capability(host, &ITEMS, fpos, None) else {
            return Step::Done("Furnace inventory unavailable.".into());
        };
        let Some(inv) = bot.entity().capability(host, &ENTITY_ITEMS, ()) else {
            return Step::Done("Inventory unavailable.".into());
        };
        if handler.size(host) < 3 {
            return Step::Done("Furnace slots unavailable.".into());
        }
        if !self.loaded {
            let recipes = host.recipes_of_type("minecraft:smelting");
            let mut matched_input_slot = None;
            for slot in 0..36 {
                let Some(r) = inv.resource(host, slot) else {
                    continue;
                };
                let Some(st) = r.to_stack(1) else {
                    continue;
                };
                let id = st.item().id(host);
                let ok = recipes.iter().any(|rec| {
                    let ing_match = rec.ingredients.first().is_some_and(|i| i.test(host, &st));
                    let out_match = rec
                        .results
                        .first()
                        .is_some_and(|res| res.item().id(host) == self.item);
                    ing_match && (out_match || id == self.item)
                });
                if ok {
                    matched_input_slot = Some((slot, r, inv.amount(host, slot)));
                    break;
                }
            }
            let fuel_slot = (0..36).find_map(|slot| {
                let r = inv.resource(host, slot)?;
                is_fuel_item(&r.item().id(host)).then(|| (slot, r, inv.amount(host, slot)))
            });
            if matched_input_slot.is_none() && handler.amount(host, 2) == 0 {
                return Step::Done(format!(
                    "No smeltable input found for {}.",
                    clean_name(&self.item)
                ));
            }
            let _ = host.transaction(|host, tx| {
                if let Some((slot, r, amt)) = matched_input_slot {
                    let want = amt.min(u32::from(self.count));
                    let moved = handler.insert(host, tx, 0, &r, want);
                    if moved > 0 && inv.extract(host, tx, slot, &r, moved) != moved {
                        return Err(());
                    }
                }
                if handler.amount(host, 1) == 0
                    && let Some((fslot, fr, famt)) = fuel_slot
                {
                    let want = famt.min(8);
                    let moved = handler.insert(host, tx, 1, &fr, want);
                    if moved > 0 && inv.extract(host, tx, fslot, &fr, moved) != moved {
                        return Err(());
                    }
                }
                Ok::<_, ()>(())
            });
            self.loaded = true;
            self.age = 0;
        }
        // Pull any completed output in slot 2
        if let Some(out_r) = handler.resource(host, 2) {
            let out_amt = handler.amount(host, 2);
            if out_amt > 0 {
                let pulled = host
                    .transaction(|host, tx| {
                        let moved = inv.insert_any(host, tx, &out_r, out_amt);
                        if moved > 0 && handler.extract(host, tx, 2, &out_r, moved) != moved {
                            return Err(());
                        }
                        Ok::<_, ()>(moved)
                    })
                    .unwrap_or(0);
                self.collected += pulled;
            }
        }
        if handler.amount(host, 0) == 0 && self.age > 5 {
            return Step::Done(format!("Smelted and collected {} item(s).", self.collected));
        }
        Step::Control("false 0 0 0".into())
    }
}

pub struct ChestOp {
    mode: ChestMode,
    item: Option<String>,
    limit: u32,
    age: u16,
}

impl ChestOp {
    fn tick(&mut self, host: &mut dyn ServerHost, level: LevelRef, bot: PlayerRef) -> Step {
        self.age += 1;
        if self.age > 80 {
            return Step::Done("Timed out reaching chest.".into());
        }
        let Some(feet) = bot.entity().position(host) else {
            return Step::Done("Missing position.".into());
        };
        let Some((cpos, _)) = nearest_block(host, level, feet, 14, -2..=4, |id| {
            matches!(
                id,
                "minecraft:chest" | "minecraft:trapped_chest" | "minecraft:barrel"
            )
        }) else {
            return Step::Done("No chest or barrel nearby within 14 blocks.".into());
        };
        if squared_distance(feet, center(cpos)) > 4.2 * 4.2 {
            return Step::Control(format!(
                "true {} {} {}",
                cpos[0] as f64 + 0.5,
                cpos[1] as f64,
                cpos[2] as f64 + 0.5
            ));
        }
        let Some(chest) = level.capability(host, &ITEMS, cpos, None) else {
            return Step::Done("Chest is locked or unavailable.".into());
        };
        let Some(inv) = bot.entity().capability(host, &ENTITY_ITEMS, ()) else {
            return Step::Done("Inventory unavailable.".into());
        };
        let chest_slots = chest.size(host);
        let moved = host.transaction(|host, tx| {
            let mut total = 0u32;
            match self.mode {
                ChestMode::Store => {
                    for slot in 0..36 {
                        let Some(r) = inv.resource(host, slot) else {
                            continue;
                        };
                        if self.item.as_ref().is_some_and(|i| r.item().id(host) != *i) {
                            continue;
                        }
                        let amt = inv.amount(host, slot).min(self.limit - total);
                        let ins = chest.insert_any(host, tx, &r, amt);
                        if ins > 0 && inv.extract(host, tx, slot, &r, ins) != ins {
                            return Err("Inventory changed during chest transfer.");
                        }
                        total += ins;
                        if total >= self.limit {
                            break;
                        }
                    }
                }
                ChestMode::Take => {
                    for slot in 0..chest_slots {
                        let Some(r) = chest.resource(host, slot) else {
                            continue;
                        };
                        if self.item.as_ref().is_some_and(|i| r.item().id(host) != *i) {
                            continue;
                        }
                        let amt = chest.amount(host, slot).min(self.limit - total);
                        let ins = inv.insert_any(host, tx, &r, amt);
                        if ins > 0 && chest.extract(host, tx, slot, &r, ins) != ins {
                            return Err("Chest changed during transfer.");
                        }
                        total += ins;
                        if total >= self.limit {
                            break;
                        }
                    }
                }
            }
            Ok(total)
        });
        match moved {
            Ok(n) => Step::Done(match self.mode {
                ChestMode::Store => format!("Stored {n} item(s) in the chest."),
                ChestMode::Take => format!("Took {n} item(s) from the chest."),
            }),
            Err(e) => Step::Done(e.into()),
        }
    }
}

fn weapon_score(id: &str) -> u32 {
    match id {
        "minecraft:netherite_sword" => 90,
        "minecraft:diamond_sword" => 80,
        "minecraft:netherite_axe" => 78,
        "minecraft:iron_sword" => 70,
        "minecraft:diamond_axe" => 68,
        "minecraft:stone_sword" => 60,
        "minecraft:iron_axe" => 58,
        "minecraft:wooden_sword" => 50,
        "minecraft:golden_sword" => 48,
        "minecraft:stone_axe" => 46,
        _ => 0,
    }
}

fn armor_slot_and_tier(id: &str) -> Option<(i32, u32)> {
    let tier = if id.contains("netherite_") {
        6
    } else if id.contains("diamond_") {
        5
    } else if id.contains("iron_") {
        4
    } else if id.contains("chainmail_") {
        3
    } else if id.contains("golden_") {
        2
    } else if id.contains("leather_") {
        1
    } else {
        return None;
    };
    let slot = if id.ends_with("_boots") {
        100
    } else if id.ends_with("_leggings") {
        101
    } else if id.ends_with("_chestplate") {
        102
    } else if id.ends_with("_helmet") {
        103
    } else {
        return None;
    };
    Some((slot, tier))
}

pub(crate) fn equip_best_gear(host: &mut dyn ServerHost, bot: PlayerRef) -> usize {
    let Some(slots) = bot.inventory_slots(host) else {
        return 0;
    };
    let player = bot.uuid();
    let mut equipped = 0usize;
    for (src_slot, stack) in &slots {
        if *src_slot >= 36 {
            continue;
        }
        let id = stack.item().id(host);
        if let Some((armor_slot, new_tier)) = armor_slot_and_tier(&id) {
            let current_tier = host
                .transaction(|host, _tx| {
                    let existing = ItemPlace::PlayerSlot {
                        player,
                        slot: armor_slot,
                    }
                    .resource(host)
                    .and_then(|r| armor_slot_and_tier(&r.item().id(host)))
                    .map(|(_, t)| t)
                    .unwrap_or(0);
                    Ok::<_, ()>(existing)
                })
                .unwrap_or(0);
            if new_tier > current_tier {
                let swapped = host
                    .transaction(|host, tx| {
                        let src = ItemPlace::PlayerSlot {
                            player,
                            slot: *src_slot as i32,
                        };
                        let dst = ItemPlace::PlayerSlot {
                            player,
                            slot: armor_slot,
                        };
                        let new_res = src.resource(host).ok_or(())?;
                        let old_res = dst.resource(host);
                        if src.extract(host, tx, &new_res, 1) != 1 {
                            return Err(());
                        }
                        if let Some(ref or) = old_res {
                            if dst.extract(host, tx, or, 1) != 1 {
                                return Err(());
                            }
                        }
                        if dst.insert(host, tx, &new_res, 1) != 1 {
                            return Err(());
                        }
                        if let Some(or) = old_res {
                            let _ = src.insert(host, tx, &or, 1);
                        }
                        Ok::<_, ()>(())
                    })
                    .is_ok();
                if swapped {
                    equipped += 1;
                }
            }
        }
    }
    if let Some((best_slot, _)) = slots
        .iter()
        .filter(|(s, _)| *s < 36)
        .filter_map(|(s, st)| {
            let score = weapon_score(&st.item().id(host));
            (score > 0).then_some((*s, score))
        })
        .max_by_key(|(_, score)| *score)
    {
        if select_slot_to_hotbar(host, bot, best_slot).is_some() {
            equipped += 1;
        }
    }
    equipped
}

fn run_equip(host: &mut dyn ServerHost, bot: PlayerRef, item: Option<&str>) -> String {
    if let Some(wanted) = item {
        let Some(slots) = bot.inventory_slots(host) else {
            return "Inventory unavailable.".into();
        };
        let Some((slot, _)) = slots
            .iter()
            .find(|(s, st)| *s < 36 && st.item().id(host) == wanted)
        else {
            return format!("I don't have {}.", clean_name(wanted));
        };
        if let Some((armor_slot, _)) = armor_slot_and_tier(wanted) {
            let player = bot.uuid();
            let ok = host
                .transaction(|host, tx| {
                    let src = ItemPlace::PlayerSlot {
                        player,
                        slot: *slot as i32,
                    };
                    let dst = ItemPlace::PlayerSlot {
                        player,
                        slot: armor_slot,
                    };
                    let res = src.resource(host).ok_or(())?;
                    let old = dst.resource(host);
                    if src.extract(host, tx, &res, 1) != 1 {
                        return Err(());
                    }
                    if let Some(ref o) = old {
                        if dst.extract(host, tx, o, 1) != 1 {
                            return Err(());
                        }
                    }
                    if dst.insert(host, tx, &res, 1) != 1 {
                        return Err(());
                    }
                    if let Some(o) = old {
                        let _ = src.insert(host, tx, &o, 1);
                    }
                    Ok::<_, ()>(())
                })
                .is_ok();
            return if ok {
                format!("Equipped {}.", clean_name(wanted))
            } else {
                format!("Could not equip {}.", clean_name(wanted))
            };
        }
        return if select_slot_to_hotbar(host, bot, *slot).is_some() {
            format!("Equipped {}.", clean_name(wanted))
        } else {
            "Could not move item to hotbar.".into()
        };
    }
    let count = equip_best_gear(host, bot);
    if count > 0 {
        format!("Equipped best gear ({count} update(s)).")
    } else {
        "No armor or weapons found to equip.".into()
    }
}

fn is_edible(id: &str) -> bool {
    matches!(
        id,
        "minecraft:cooked_beef"
            | "minecraft:cooked_porkchop"
            | "minecraft:cooked_mutton"
            | "minecraft:cooked_chicken"
            | "minecraft:cooked_salmon"
            | "minecraft:cooked_cod"
            | "minecraft:bread"
            | "minecraft:baked_potato"
            | "minecraft:golden_carrot"
            | "minecraft:apple"
            | "minecraft:golden_apple"
            | "minecraft:sweet_berries"
            | "minecraft:melon_slice"
            | "minecraft:carrot"
            | "minecraft:pumpkin_pie"
            | "minecraft:cookie"
    )
}

pub(crate) fn select_edible_slot(host: &mut dyn ServerHost, bot: PlayerRef) -> Option<usize> {
    let slots = bot.inventory_slots(host)?;
    let (food_slot, _) = slots
        .iter()
        .find(|(s, st)| *s < 36 && is_edible(&st.item().id(host)))?;
    select_slot_to_hotbar(host, bot, *food_slot)
}

fn tick_eat(
    host: &mut dyn ServerHost,
    bot: PlayerRef,
    age: &mut u16,
    slot: &mut Option<usize>,
    start_food: &mut Option<i32>,
) -> Step {
    *age += 1;
    let cur_food = bot.food(host).map(|f| f.level).unwrap_or(20);
    let initial = *start_food.get_or_insert(cur_food);
    if cur_food > initial || cur_food >= 20 {
        return Step::Done(format!("Finished eating ({cur_food}/20 food)."));
    }
    if *age > 45 {
        return Step::Done(format!("Food is at {cur_food}/20."));
    }
    if slot.is_none() {
        let Some(slots) = bot.inventory_slots(host) else {
            return Step::Done("Inventory unavailable.".into());
        };
        let Some((food_slot, _)) = slots
            .iter()
            .find(|(s, st)| *s < 36 && is_edible(&st.item().id(host)))
        else {
            return Step::Done("I have no food in my inventory.".into());
        };
        *slot = select_slot_to_hotbar(host, bot, *food_slot);
    }
    let Some(hotbar_slot) = *slot else {
        return Step::Done("Could not select food in hotbar.".into());
    };
    Step::Control(format!("use_item {hotbar_slot}"))
}

fn tick_goto(
    host: &dyn ServerHost,
    owner: PlayerRef,
    bot: PlayerRef,
    pos: Pos,
    age: &mut u16,
) -> Step {
    *age += 1;
    if *age > 300 {
        return Step::Done("Could not reach destination in time.".into());
    }
    let Some(feet) = bot.entity().position(host) else {
        return Step::Done("Missing position.".into());
    };
    let dest = [pos[0] as f64 + 0.5, pos[1] as f64, pos[2] as f64 + 0.5];
    if squared_distance(feet, dest) <= 6.25 {
        let _ = owner;
        return Step::Done(format!("Arrived near {}, {}, {}.", pos[0], pos[1], pos[2]));
    }
    Step::Control(format!("true {} {} {}", dest[0], dest[1], dest[2]))
}

fn tick_sleep(host: &dyn ServerHost, level: LevelRef, bot: PlayerRef, age: &mut u16) -> Step {
    *age += 1;
    if *age > 80 {
        return Step::Done("Timed out trying to reach bed.".into());
    }
    let Some(feet) = bot.entity().position(host) else {
        return Step::Done("Missing position.".into());
    };
    let Some((bed_pos, _)) =
        nearest_block(host, level, feet, 14, -2..=4, |id| id.ends_with("_bed"))
    else {
        return Step::Done("No bed nearby within 14 blocks.".into());
    };
    if squared_distance(feet, center(bed_pos)) > 4.0 * 4.0 {
        return Step::Control(format!(
            "true {} {} {}",
            bed_pos[0] as f64 + 0.5,
            bed_pos[1] as f64,
            bed_pos[2] as f64 + 0.5
        ));
    }
    if *age > 10 {
        return Step::Done("Used nearby bed.".into());
    }
    Step::Control(format!(
        "use_on -1 {} {} {} 1",
        bed_pos[0], bed_pos[1], bed_pos[2]
    ))
}

fn is_activatable(id: &str) -> bool {
    id.ends_with("_button")
        || id.ends_with("_door")
        || id.ends_with("_trapdoor")
        || id.ends_with("_fence_gate")
        || matches!(
            id,
            "minecraft:lever"
                | "minecraft:bell"
                | "minecraft:note_block"
                | "minecraft:crafting_table"
                | "minecraft:ender_chest"
        )
}

fn tick_activate(
    host: &mut dyn ServerHost,
    level: LevelRef,
    bot: PlayerRef,
    wanted: Option<&str>,
    age: &mut u16,
) -> Step {
    *age += 1;
    if *age > 80 {
        return Step::Done("Timed out trying to reach block.".into());
    }
    let Some(feet) = bot.entity().position(host) else {
        return Step::Done("Missing position.".into());
    };
    let Some((pos, id)) = nearest_block(host, level, feet, 12, -2..=4, |id| match wanted {
        Some(w) => id == w,
        None => is_activatable(id),
    }) else {
        return Step::Done("No matching interactive block nearby.".into());
    };
    if squared_distance(feet, center(pos)) > 4.0 * 4.0 {
        return Step::Control(format!(
            "true {} {} {}",
            pos[0] as f64 + 0.5,
            pos[1] as f64,
            pos[2] as f64 + 0.5
        ));
    }
    if *age > 6 {
        return Step::Done(format!("Activated {}.", clean_name(&id)));
    }
    Step::Control(format!("use_on -1 {} {} {} 1", pos[0], pos[1], pos[2]))
}

fn tick_explore(
    host: &dyn ServerHost,
    level: LevelRef,
    bot: PlayerRef,
    distance: u16,
    target: &mut Option<Pos>,
    age: &mut u16,
) -> Step {
    *age += 1;
    if *age > 160 {
        return Step::Done("Finished exploring nearby.".into());
    }
    let Some(feet) = bot.entity().position(host) else {
        return Step::Done("Missing position.".into());
    };
    if target.is_none() {
        let [fx, fy, fz] = feet.map(|v| v.floor() as i32);
        let d = i32::from(distance);
        let dirs = [
            (d, 0),
            (-d, 0),
            (0, d),
            (0, -d),
            (d * 7 / 10, d * 7 / 10),
            (-d * 7 / 10, d * 7 / 10),
            (d * 7 / 10, -d * 7 / 10),
            (-d * 7 / 10, -d * 7 / 10),
        ];
        let mut chosen = [fx + d, fy, fz];
        for (dx, dz) in dirs {
            let gy = ground_surface_y(host, level, fx + dx, fy, fz + dz);
            if level.block_state(host, [fx + dx, gy, fz + dz]).is_some() {
                chosen = [fx + dx, gy, fz + dz];
                break;
            }
        }
        *target = Some(chosen);
    }
    let dest = target.unwrap();
    let dest_f = [dest[0] as f64 + 0.5, dest[1] as f64, dest[2] as f64 + 0.5];
    if squared_distance(feet, dest_f) <= 6.25 {
        return Step::Done(format!(
            "Explored to {}, {}, {}.",
            dest[0], dest[1], dest[2]
        ));
    }
    Step::Control(format!("true {} {} {}", dest_f[0], dest_f[1], dest_f[2]))
}

pub struct CombatJob {
    mode: CombatMode,
    target_kind: Option<String>,
    kills: u16,
    age: u16,
    cooldown: u8,
}

fn is_food_animal(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:cow"
            | "minecraft:pig"
            | "minecraft:sheep"
            | "minecraft:chicken"
            | "minecraft:rabbit"
            | "minecraft:mooshroom"
            | "minecraft:salmon"
            | "minecraft:cod"
    )
}

fn attacker_target(
    host: &dyn ServerHost,
    victim: EntityRef,
    origin: [f64; 3],
    player_entities: &[EntityRef],
    max_dist: f64,
) -> Option<EntityRef> {
    let attacker = host.living(victim)?.last_attacker(host)?;
    if player_entities.contains(&attacker) {
        return None;
    }
    if attacker
        .kind(host)
        .is_some_and(|k| k.id(host) == "minecraft:player")
    {
        return None;
    }
    if host.living(attacker)?.alive(host) != Some(true) {
        return None;
    }
    let pos = attacker.position(host)?;
    (squared_distance(origin, pos) <= max_dist * max_dist).then_some(attacker)
}

pub(crate) fn self_defense_threat(
    host: &dyn ServerHost,
    owner: PlayerRef,
    bot: PlayerRef,
    level: LevelRef,
    following: bool,
) -> bool {
    let Some((feet, owner_pos)) = bot
        .entity()
        .position(host)
        .zip(owner.entity().position(host))
    else {
        return false;
    };
    let player_entities: Vec<EntityRef> = host
        .players()
        .server_players()
        .into_iter()
        .map(|p| p.entity())
        .collect();
    if attacker_target(host, bot.entity(), feet, &player_entities, 10.0).is_some()
        || attacker_target(host, owner.entity(), owner_pos, &player_entities, 10.0).is_some()
    {
        return true;
    }
    if !following && bot.is_creative(host) == Some(true) {
        return false;
    }
    let radius = if following { 6.5 } else { 5.0 };
    level
        .entities_in(host, feet.map(|v| v - radius), feet.map(|v| v + radius))
        .unwrap_or_default()
        .into_iter()
        .any(|e| {
            !player_entities.contains(&e)
                && e.kind(host).is_some_and(|k| hostile(&k.id(host)))
                && host.living(e).and_then(|l| l.alive(host)) == Some(true)
        })
        || (following
            && level
                .entities_in(
                    host,
                    owner_pos.map(|v| v - radius),
                    owner_pos.map(|v| v + radius),
                )
                .unwrap_or_default()
                .into_iter()
                .any(|e| {
                    !player_entities.contains(&e)
                        && e.kind(host).is_some_and(|k| hostile(&k.id(host)))
                        && host.living(e).and_then(|l| l.alive(host)) == Some(true)
                }))
}

impl CombatJob {
    fn tick(
        &mut self,
        host: &mut dyn ServerHost,
        owner: PlayerRef,
        level: LevelRef,
        bot: PlayerRef,
    ) -> Step {
        self.age += 1;
        if self.age == 1 {
            equip_best_gear(host, bot);
        }
        if self.mode == CombatMode::SelfDefense && self.age > 200 {
            return Step::Done(if self.kills > 0 {
                format!("Fought off {} threat(s).", self.kills)
            } else {
                String::new()
            });
        }
        if !matches!(self.mode, CombatMode::Defend | CombatMode::SelfDefense) && self.age > 300 {
            return Step::Done(format!("Combat finished ({} defeated).", self.kills));
        }
        self.cooldown = self.cooldown.saturating_sub(1);
        let Some((feet, eye)) = bot
            .entity()
            .position(host)
            .zip(bot.entity().eye_position(host))
        else {
            return Step::Done("Missing position.".into());
        };
        let Some(owner_pos) = owner.entity().position(host) else {
            return Step::Done("Missing owner position.".into());
        };
        if bot.is_creative(host) != Some(true)
            && host
                .living(bot.entity())
                .and_then(|l| l.health(host))
                .is_some_and(|hp| hp <= 10.0)
            && self.cooldown > 0
            && let Some(food_slot) = select_edible_slot(host, bot)
        {
            return Step::Control(format!("use_item {food_slot}"));
        }
        let search_center = match self.mode {
            CombatMode::Defend => owner_pos,
            CombatMode::SelfDefense | CombatMode::Attack | CombatMode::Hunt => feet,
        };
        let radius = match self.mode {
            CombatMode::Defend => 14.0,
            CombatMode::SelfDefense => 9.0,
            CombatMode::Attack | CombatMode::Hunt => 20.0,
        };
        let player_entities: Vec<EntityRef> = host
            .players()
            .server_players()
            .into_iter()
            .map(|p| p.entity())
            .collect();
        let bot_attacker = attacker_target(host, bot.entity(), feet, &player_entities, 10.0);
        let owner_attacker =
            attacker_target(host, owner.entity(), owner_pos, &player_entities, 12.0);
        let mut targets: Vec<(EntityRef, String, [f64; 3], u32)> = level
            .entities_in(
                host,
                search_center.map(|v| v - radius),
                search_center.map(|v| v + radius),
            )
            .unwrap_or_default()
            .into_iter()
            .filter_map(|e| {
                if e == owner.entity() || e == bot.entity() || player_entities.contains(&e) {
                    return None;
                }
                let kind = e.kind(host)?.id(host);
                if kind == "minecraft:player" {
                    return None;
                }
                let alive = host.living(e)?.alive(host) == Some(true);
                if !alive {
                    return None;
                }
                let matches_mode = match self.mode {
                    CombatMode::SelfDefense | CombatMode::Defend => {
                        Some(e) == bot_attacker || Some(e) == owner_attacker || hostile(&kind)
                    }
                    CombatMode::Attack => {
                        if let Some(ref wanted) = self.target_kind {
                            kind == *wanted
                        } else {
                            Some(e) == bot_attacker || hostile(&kind)
                        }
                    }
                    CombatMode::Hunt => {
                        if let Some(ref wanted) = self.target_kind {
                            kind == *wanted
                        } else {
                            is_food_animal(&kind)
                        }
                    }
                };
                if !matches_mode {
                    return None;
                }
                let pos = e.position(host)?;
                let priority = if Some(e) == bot_attacker {
                    0
                } else {
                    (squared_distance(feet, pos) * 100.0) as u32 + 1
                };
                Some((e, kind, pos, priority))
            })
            .collect();
        targets.sort_by_key(|(_, _, _, p)| *p);
        let Some((target, kind, tpos, _)) = targets.into_iter().next() else {
            return match self.mode {
                CombatMode::SelfDefense => Step::Done(if self.kills > 0 {
                    format!("Fought off {} threat(s).", self.kills)
                } else {
                    String::new()
                }),
                CombatMode::Defend => Step::Control(format!(
                    "true {} {} {}",
                    owner_pos[0], owner_pos[1], owner_pos[2]
                )),
                CombatMode::Attack => Step::Done(if self.kills > 0 {
                    format!("Defeated {} mob(s).", self.kills)
                } else {
                    "No matching hostile mobs nearby.".into()
                }),
                CombatMode::Hunt => Step::Done(if self.kills > 0 {
                    format!("Hunted {} animal(s).", self.kills)
                } else {
                    "No matching animals nearby.".into()
                }),
            };
        };
        let aim = [tpos[0], tpos[1] + 0.9, tpos[2]];
        let eye_dist_sq = squared_distance(eye, aim);
        let creeper = kind == "minecraft:creeper";
        if eye_dist_sq > 2.85 * 2.85 {
            return Step::Control(format!("true {} {} {}", tpos[0], tpos[1], tpos[2]));
        }
        let min_space = if creeper && self.cooldown > 0 {
            2.7
        } else {
            1.4
        };
        if eye_dist_sq < min_space * min_space {
            let dx = feet[0] - tpos[0];
            let dz = feet[2] - tpos[2];
            let horiz = dx.hypot(dz).max(0.01);
            let bx = feet[0] + (dx / horiz) * 2.4;
            let bz = feet[2] + (dz / horiz) * 2.4;
            return Step::Control(format!("true {bx} {} {bz}", feet[1]));
        }
        if self.cooldown == 0 && bot.attack_strength_scale(host, 0.5).unwrap_or(1.0) >= 0.85 {
            self.cooldown = 6;
            if self.age.is_multiple_of(8) {
                equip_best_gear(host, bot);
            }
            if let Some(living) = host.living(bot.entity()) {
                living.swing(host, Hand::Main, true);
            }
            if host
                .living(target)
                .and_then(|l| l.health(host))
                .unwrap_or(1.0)
                <= 4.0
            {
                self.kills += 1;
            }
            return Step::Control(format!(
                "attack {} {} {} {}",
                target.id(),
                aim[0],
                aim[1],
                aim[2]
            ));
        }
        Step::Control(format!("look {} {} {}", aim[0], aim[1], aim[2]))
    }
}

fn tick_move_away(
    host: &dyn ServerHost,
    level: LevelRef,
    owner: PlayerRef,
    bot: PlayerRef,
    distance: u16,
    target: &mut Option<Pos>,
    age: &mut u16,
) -> Step {
    *age += 1;
    if *age > 120 {
        return Step::Done("Moved away as far as I could.".into());
    }
    let Some(bot_pos) = bot.entity().position(host) else {
        return Step::Done("Unable to locate myself.".into());
    };
    let goal = *target.get_or_insert_with(|| {
        let owner_pos = owner.entity().position(host).unwrap_or(bot_pos);
        let dx = bot_pos[0] - owner_pos[0];
        let dz = bot_pos[2] - owner_pos[2];
        let len = dx.hypot(dz);
        let (ux, uz) = if len > 0.1 {
            (dx / len, dz / len)
        } else {
            (1.0, 0.0)
        };
        let gx = (bot_pos[0] + ux * distance as f64).round() as i32;
        let gz = (bot_pos[2] + uz * distance as f64).round() as i32;
        let gy = bot_pos[1].round() as i32;
        [gx, gy, gz]
    });
    let dist = (bot_pos[0] - goal[0] as f64).hypot(bot_pos[2] - goal[2] as f64);
    if dist < 2.0 {
        return Step::Done(format!("Moved {} blocks away.", distance));
    }
    let _ = level;
    Step::Control(format!(
        "true {} {} {}",
        goal[0] as f64 + 0.5,
        goal[1] as f64,
        goal[2] as f64 + 0.5
    ))
}

fn run_discard(host: &mut dyn ServerHost, bot: PlayerRef, item: &str, count: u16) -> String {
    let want = item_id(item.trim());
    let Some(inv) = bot.entity().capability(host, &ENTITY_ITEMS, ()) else {
        return "Inventory unavailable.".into();
    };
    let limit = u32::from(count.max(1));
    let removed = host.transaction(|host, tx| {
        let mut dropped = 0u32;
        for slot in 0..36 {
            if dropped >= limit {
                break;
            }
            let Some(res) = inv.resource(host, slot) else {
                continue;
            };
            let id = res.item().id(host);
            if id == want || clean_name(&id) == item.trim() {
                let amt = inv.amount(host, slot).min(limit - dropped);
                dropped += inv.extract(host, tx, slot, &res, amt);
            }
        }
        Ok::<u32, ()>(dropped)
    });
    match removed {
        Ok(0) | Err(_) => format!("I don't have any {} to discard.", clean_name(&want)),
        Ok(n) => format!("Discarded {} {}.", n, clean_name(&want)),
    }
}

fn tick_dig_down(
    host: &mut dyn ServerHost,
    level: LevelRef,
    bot: PlayerRef,
    depth: u16,
    start_y: &mut Option<i32>,
    age: &mut u16,
) -> Step {
    *age += 1;
    if *age > 200 {
        return Step::Done("Stopped digging down.".into());
    }
    let Some(pos) = bot.entity().position(host) else {
        return Step::Done("Unable to locate myself.".into());
    };
    let y = pos[1].floor() as i32;
    let origin_y = *start_y.get_or_insert(y);
    if origin_y - y >= depth as i32 || y <= -60 {
        return Step::Done(format!("Dug down {} blocks.", (origin_y - y).max(0)));
    }
    let bx = pos[0].floor() as i32;
    let bz = pos[2].floor() as i32;
    let below = [bx, y - 1, bz];
    if let Some(st) = level.block_state(host, below) {
        let block = st.block().id(host);
        if block != "minecraft:air"
            && block != "minecraft:cave_air"
            && block != "minecraft:bedrock"
            && block != "minecraft:lava"
        {
            let _ = level.destroy_block(host, below, true, None, true);
        }
    }
    Step::Control(format!(
        "true {} {} {}",
        bx as f64 + 0.5,
        (y - 1) as f64,
        bz as f64 + 0.5
    ))
}

fn tick_go_to_surface(
    host: &mut dyn ServerHost,
    level: LevelRef,
    bot: PlayerRef,
    age: &mut u16,
) -> Step {
    *age += 1;
    if *age > 240 {
        return Step::Done("Stopped heading to the surface.".into());
    }
    let Some(pos) = bot.entity().position(host) else {
        return Step::Done("Unable to locate myself.".into());
    };
    let bx = pos[0].floor() as i32;
    let by = pos[1].floor() as i32;
    let bz = pos[2].floor() as i32;
    if level.can_see_sky(host, [bx, by + 1, bz]).unwrap_or(false) {
        return Step::Done("Reached the surface.".into());
    }
    for dy in 1..=2 {
        let above = [bx, by + dy, bz];
        if let Some(st) = level.block_state(host, above) {
            let block = st.block().id(host);
            if block != "minecraft:air"
                && block != "minecraft:cave_air"
                && block != "minecraft:bedrock"
            {
                let _ = level.destroy_block(host, above, true, None, true);
            }
        }
    }
    Step::Control(format!(
        "true {} {} {}",
        bx as f64 + 0.5,
        (by + 1) as f64,
        bz as f64 + 0.5
    ))
}

fn run_view_chest(host: &mut dyn ServerHost, level: LevelRef, bot: PlayerRef) -> String {
    let Some(feet) = bot.entity().position(host) else {
        return "Unable to locate myself.".into();
    };
    let Some((cpos, id)) = nearest_block(host, level, feet, 14, -2..=4, |id| {
        matches!(
            id,
            "minecraft:chest" | "minecraft:trapped_chest" | "minecraft:barrel"
        )
    }) else {
        return "No chest or barrel found nearby.".into();
    };
    let Some(chest) = level.capability(host, &ITEMS, cpos, None) else {
        return format!(
            "Found a {} at {} {} {}, but could not read its contents.",
            clean_name(&id),
            cpos[0],
            cpos[1],
            cpos[2]
        );
    };
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for slot in 0..chest.size(host) {
        if let Some(r) = chest.resource(host, slot) {
            let amt = chest.amount(host, slot);
            if amt > 0 {
                *counts.entry(clean_name(&r.item().id(host))).or_default() += amt;
            }
        }
    }
    if counts.is_empty() {
        return format!(
            "The {} at {} {} {} is empty.",
            clean_name(&id),
            cpos[0],
            cpos[1],
            cpos[2]
        );
    }
    let items: Vec<String> = counts
        .into_iter()
        .take(16)
        .map(|(k, v)| format!("{v} {k}"))
        .collect();
    format!(
        "{} at {} {} {} has: {}.",
        clean_name(&id),
        cpos[0],
        cpos[1],
        cpos[2],
        items.join(", ")
    )
}

fn run_nearby_blocks(host: &dyn ServerHost, level: LevelRef, bot: PlayerRef) -> String {
    let Some(feet) = bot.entity().position(host) else {
        return "Unable to locate myself.".into();
    };
    let [cx, cy, cz] = feet.map(|v| v.floor() as i32);
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for dy in -4..=6 {
        for dx in -10..=10 {
            for dz in -10..=10 {
                if let Some(st) = level.block_state(host, [cx + dx, cy + dy, cz + dz]) {
                    let id = st.block().id(host);
                    if !matches!(
                        id.as_str(),
                        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                    ) {
                        *counts.entry(clean_name(&id)).or_default() += 1;
                    }
                }
            }
        }
    }
    if counts.is_empty() {
        return "No notable blocks found nearby.".into();
    }
    let mut sorted: Vec<(String, u32)> = counts.into_iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));
    let list: Vec<String> = sorted
        .into_iter()
        .take(15)
        .map(|(k, v)| format!("{k} ({v})"))
        .collect();
    format!("Nearby blocks: {}.", list.join(", "))
}

fn run_entities(
    host: &dyn ServerHost,
    level: LevelRef,
    owner: PlayerRef,
    bot: PlayerRef,
) -> String {
    let Some(feet) = bot.entity().position(host) else {
        return "Unable to locate myself.".into();
    };
    let mut list = Vec::new();
    for entity in level
        .entities_in(host, feet.map(|v| v - 24.0), feet.map(|v| v + 24.0))
        .unwrap_or_default()
    {
        if entity == bot.entity() {
            continue;
        }
        let Some(pos) = entity.position(host) else {
            continue;
        };
        let dist = squared_distance(feet, pos).sqrt();
        let label = if entity == owner.entity() {
            "owner".to_string()
        } else {
            entity
                .kind(host)
                .map(|k| clean_name(&k.id(host)))
                .unwrap_or_else(|| "entity".into())
        };
        list.push((dist, format!("{label} ({dist:.1}m)")));
    }
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    if list.is_empty() {
        return "No entities nearby.".into();
    }
    let top: Vec<String> = list.into_iter().take(12).map(|(_, s)| s).collect();
    format!("Nearby entities: {}.", top.join(", "))
}

fn run_craftable(host: &dyn ServerHost, bot: PlayerRef) -> String {
    let recipes = host.recipes_of_type("minecraft:crafting");
    let mut craftable = Vec::new();
    for r in recipes.iter() {
        let Some(res) = r.results.first() else {
            continue;
        };
        let id = res.item().id(host);
        let name = clean_name(&id);
        if !craftable.contains(&name) && find_craftable_recipe(host, bot, &recipes, &id).is_some() {
            craftable.push(name);
            if craftable.len() >= 18 {
                break;
            }
        }
    }
    if craftable.is_empty() {
        return "Nothing craftable right now with current inventory.".into();
    }
    format!("Craftable items: {}.", craftable.join(", "))
}

pub fn has_room_for_drops(host: &dyn ServerHost, level: LevelRef, bot: PlayerRef) -> bool {
    let Some(bot_pos) = bot.entity().position(host) else {
        return false;
    };
    let Some(slots) = bot.inventory_slots(host) else {
        return false;
    };
    let occupied = slots.iter().filter(|(s, _)| *s < 36).count();
    let has_free_slot = occupied < 36;
    level
        .entities_in(host, bot_pos.map(|v| v - 6.0), bot_pos.map(|v| v + 6.0))
        .unwrap_or_default()
        .into_iter()
        .any(|e| {
            let Some(item) = host.item_entity(e) else {
                return false;
            };
            if has_free_slot {
                return true;
            }
            let Some(stack) = item.stack(host) else {
                return false;
            };
            let item_id = stack.item().id(host);
            slots
                .iter()
                .any(|(s, st)| *s < 36 && st.item().id(host) == item_id && st.count() < 64)
        })
}

pub fn hazard_escape_needed(host: &dyn ServerHost, level: LevelRef, bot: PlayerRef) -> bool {
    let Some(pos) = bot.entity().position(host) else {
        return false;
    };
    let [bx, by, bz] = pos.map(|v| v.floor() as i32);
    for p in [[bx, by, bz], [bx, by - 1, bz]] {
        if let Some(st) = level.block_state(host, p)
            && matches!(
                st.block().id(host).as_str(),
                "minecraft:lava"
                    | "minecraft:fire"
                    | "minecraft:soul_fire"
                    | "minecraft:magma_block"
                    | "minecraft:sweet_berry_bush"
                    | "minecraft:cactus"
            )
        {
            return true;
        }
    }
    false
}

pub fn needs_torch(host: &dyn ServerHost, level: LevelRef, bot: PlayerRef) -> bool {
    let Some(feet) = bot.entity().position(host) else {
        return false;
    };
    let has_torch = bot.is_creative(host) == Some(true)
        || bot
            .inventory_slots(host)
            .unwrap_or_default()
            .into_iter()
            .any(|(slot, s)| slot < 36 && s.item().id(host) == "minecraft:torch" && s.count() > 0);
    if !has_torch {
        return false;
    }
    let pos = feet.map(|v| v.floor() as i32);
    if level.can_see_sky(host, pos).unwrap_or(true) {
        return false;
    }
    nearest_block(host, level, feet, 7, -2..=3, |id| {
        matches!(id, "minecraft:torch" | "minecraft:wall_torch")
    })
    .is_none()
}

fn tick_look_at(
    host: &dyn ServerHost,
    level: LevelRef,
    owner: PlayerRef,
    bot: PlayerRef,
    target: &str,
) -> Step {
    let Some(feet) = bot.entity().position(host) else {
        return Step::Done("Unable to locate myself.".into());
    };
    let lower = target.to_ascii_lowercase();
    let aim = if lower == "owner" || lower == "player" || lower == "me" {
        owner
            .entity()
            .position(host)
            .map(|p| [p[0], p[1] + 1.5, p[2]])
    } else {
        let parts: Vec<f64> = target
            .split_whitespace()
            .filter_map(|s| s.parse::<f64>().ok())
            .collect();
        if parts.len() == 3 {
            Some([parts[0], parts[1], parts[2]])
        } else {
            level
                .entities_in(host, feet.map(|v| v - 24.0), feet.map(|v| v + 24.0))
                .unwrap_or_default()
                .into_iter()
                .filter(|e| *e != bot.entity())
                .filter_map(|e| {
                    let kind = e.kind(host)?.id(host);
                    let pos = e.position(host)?;
                    (kind.contains(&lower) || clean_name(&kind).contains(&lower))
                        .then_some((squared_distance(feet, pos), [pos[0], pos[1] + 1.0, pos[2]]))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, p)| p)
        }
    };
    let Some([x, y, z]) = aim else {
        return Step::Done(format!("Could not find {target} to look at."));
    };
    Step::Control(format!("look {x:.2} {y:.2} {z:.2}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mining_is_bounded_and_explicit() {
        for text in [
            "mine stone 0",
            "mine dirt 17",
            "mine chest 1",
            "mine stone 2 extra",
            "break bedrock",
        ] {
            assert!(matches!(Job::parse(text), Some(Err(_))));
        }
        for text in ["collect 3 stone", "mine stone 3", "break stone 3!"] {
            assert!(
                matches!(Job::parse(text),Some(Ok(Job::Mine(m))) if m.count==3 && m.drop=="minecraft:cobblestone")
            );
        }
        assert!(Job::parse("how do I mine stone?").is_none());
    }

    #[test]
    fn inventory_directions_are_distinct() {
        assert!(matches!(
            Job::parse("deposit iron_pickaxe 1"),
            Some(Ok(Job::Transfer {
                deposit: true,
                limit: 1,
                ..
            }))
        ));
        assert!(matches!(
            Job::parse("give dirt 3"),
            Some(Ok(Job::Transfer {
                deposit: false,
                limit: 3,
                ..
            }))
        ));
        assert!(matches!(
            Job::parse("collect drops"),
            Some(Ok(Job::Drops { .. }))
        ));
    }

    #[test]
    fn mindcraft_jobs_and_blueprints_are_bounded() {
        let house = blueprint([0, 64, 0], "house");
        assert!(!house.is_empty());
        assert!(house.iter().any(|(_, b)| *b == "minecraft:cobblestone"));
        assert!(house.iter().any(|(_, b)| *b == "minecraft:glass"));
        assert!(house.iter().any(|(_, b)| *b == "minecraft:oak_door"));
        assert!(house.iter().any(|(_, b)| *b == "minecraft:spruce_planks"));
        assert!(house.iter().any(|(_, b)| *b == "minecraft:torch"));
        assert!(!house.iter().any(|(p, _)| *p == [0, 65, -2]));
        assert_eq!(
            resolve_build_material(
                BuildRole::Door,
                "minecraft:oak_door",
                Some("minecraft:spruce_planks")
            ),
            "minecraft:spruce_door"
        );
        assert_eq!(
            resolve_build_material(
                BuildRole::Window,
                "minecraft:glass",
                Some("minecraft:spruce_planks")
            ),
            "minecraft:glass"
        );
        assert_eq!(resolve_craft_item("pickaxe"), "minecraft:wooden_pickaxe");
        assert_eq!(resolve_craft_item("table"), "minecraft:crafting_table");
        assert!(Job::from_mine("diamond", 4).is_ok());
        assert!(matches!(Job::parse("view chest"), Some(Ok(Job::ViewChest))));
        assert!(matches!(Job::parse("craftable"), Some(Ok(Job::Craftable))));
        assert!(!blueprint([0, 64, 0], "shelter").is_empty());
        assert!(!blueprint([0, 64, 0], "house").is_empty());
        assert!(!blueprint([0, 64, 0], "tower").is_empty());
        assert!(!blueprint([0, 64, 0], "farm").is_empty());
        assert!(!blueprint([0, 64, 0], "pillar").is_empty());
        assert!(blueprint([0, 64, 0], "unknown").is_empty());
        assert_eq!(
            normalize_build_material("wood").as_deref(),
            Some("minecraft:oak_planks")
        );
        assert!(Job::from_mine("stone", 32).is_ok());
        assert!(Job::from_mine("stone", 33).is_err());
        assert!(matches!(
            Job::parse("build house oak_planks"),
            Some(Ok(Job::Place(_)))
        ));
        assert!(matches!(
            Job::parse("activate lever"),
            Some(Ok(Job::Activate { .. }))
        ));
        assert!(matches!(
            Job::parse("explore 12"),
            Some(Ok(Job::Explore { distance: 12, .. }))
        ));
        assert!(matches!(
            Job::parse("craft torch 4"),
            Some(Ok(Job::Craft { count: 4, .. }))
        ));
        assert!(matches!(
            Job::parse("smelt iron_ingot 2"),
            Some(Ok(Job::Smelt(_)))
        ));
        assert!(matches!(Job::parse("defend me"), Some(Ok(Job::Combat(_)))));
        assert!(matches!(Job::parse("status"), Some(Ok(Job::Status))));
    }
}
