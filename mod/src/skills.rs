//! Owner requests run during a level tick, outside command actor swaps.
use crate::server::{near, squared_distance};
use mod_api::*;

type Pos = [i32; 3];
pub enum Job {
    Menu,
    Drops {
        start: Option<u32>,
        remaining: u8,
    },
    List,
    Transfer {
        item: Option<String>,
        limit: u32,
        deposit: bool,
    },
    Mine(Mining),
}

pub enum Step {
    Control(String),
    Done(String),
}

fn material(id: &str) -> Option<(f32, &str)> {
    Some(match id {
        "dirt" | "sand" => (0.5, id),
        "grass_block" => (0.6, "dirt"),
        "gravel" => (0.6, id),
        "stone" => (1.5, "cobblestone"),
        "cobblestone" => (2., id),
        "coal_ore" => (3., "coal"),
        "iron_ore" => (3., "raw_iron"),
        "oak_log" | "birch_log" | "spruce_log" | "jungle_log" | "acacia_log" | "dark_oak_log"
        | "cherry_log" | "mangrove_log" | "pale_oak_log" => (2., id),
        _ => return None,
    })
}
fn item_id(raw: &str) -> String {
    format!("minecraft:{}", raw.trim_start_matches("minecraft:"))
}
impl Job {
    pub fn parse(text: &str) -> Option<Result<Self, &'static str>> {
        let text = text
            .trim()
            .trim_end_matches(['.', '!'])
            .to_ascii_lowercase();
        let words = text.split_whitespace().collect::<Vec<_>>();
        let amount = |n: &str, max: u32| n.parse::<u32>().ok().filter(|x| (1..=max).contains(x));
        Some(match words.as_slice() {
            ["collect", "drops"] | ["pick", "up", "items"] => Ok(Self::Drops {
                start: None,
                remaining: 100,
            }),
            ["inventory"] | ["show", "inventory"] => Ok(Self::List),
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
            ["mine" | "collect" | "break", tail @ ..] => {
                let (kind, n) = match tail {
                    [kind] => (*kind, Some(1)),
                    [n, kind] if amount(n, 16).is_some() => (*kind, amount(n, 16)),
                    [kind, n] => (*kind, amount(n, 16)),
                    _ => ("", None),
                };
                let kind = kind.trim_start_matches("minecraft:");
                match (material(kind), n) {
                    (Some((hardness, drop)), Some(count)) => Ok(Self::Mine(Mining {
                        block: item_id(kind),
                        drop: item_id(drop),
                        hardness,
                        count,
                        done: 0,
                        target: None,
                        age: 0,
                        breaking: None,
                        collecting: false,
                        before: 0,
                        received: 0,
                    })),
                    _ => Err("Try mine dirt 2, mine oak_log 1 or mine stone 3. Use 1–16 blocks."),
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
        if !near(host, owner, bot.entity(), 16.) {
            return Step::Done("Task stopped. You are too far away.".into());
        }
        let result = match self {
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
                // Aim for the item itself and let vanilla enforce pickup delay and ownership.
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
            Self::Menu => open(host, owner, bot),
            Self::List => Ok(summary(host, bot)),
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
    let mut totals = std::collections::BTreeMap::new();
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
        .map(|(k, v)| format!("{v} {}", k.trim_start_matches("minecraft:")))
        .collect::<Vec<_>>();
    if totals.len() > 12 {
        parts.push("…".into());
    }
    format!("Carrying {}", parts.join(", "))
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

pub struct Mining {
    block: String,
    drop: String,
    hardness: f32,
    count: u32,
    done: u32,
    target: Option<Pos>,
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
impl Mining {
    fn find(
        &self,
        host: &dyn ServerHost,
        level: LevelRef,
        feet: [f64; 3],
        eye: [f64; 3],
    ) -> Option<Pos> {
        let [x, y, z] = feet.map(|v| v.floor() as i32);
        let mut candidates = vec![];
        // Search a short horizontal radius. Never dig out the floor or tunnel through a wall.
        for dy in 0..=2 {
            for dx in -6..=6 {
                for dz in -6..=6 {
                    let p = [x + dx, y + dy, z + dz];
                    if dx * dx + dz * dz <= 36
                        && level
                            .block_state(host, p)
                            .is_some_and(|s| s.block().id(host) == self.block)
                    {
                        candidates.push(p);
                    }
                }
            }
        }
        candidates.sort_by_key(|&p| (squared_distance(feet, center(p)) * 100.) as u32);
        candidates
            .into_iter()
            .find(|&p| visible(host, level, eye, p).is_some())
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
            self.drop.trim_start_matches("minecraft:"),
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
        if self.age > 100 {
            return self.finish("Timed out or blocked.");
        }
        if self.target.is_none() {
            self.target = self.find(host, level, feet, eye);
            self.before = self.total(host, bot);
        }
        let Some(pos) = self.target else {
            return self.finish("No more exposed matching blocks nearby.");
        };
        let [x, y, z] = pos;
        if !self.collecting {
            let Some(state) = level.block_state(host, pos) else {
                return self.finish("Chunk unavailable.");
            };
            if state.block().id(host) != self.block {
                if self.breaking.is_none() || !state.block().id(host).ends_with(":air") {
                    return self.finish("Target changed.");
                }
                self.done += 1;
                self.collecting = true;
                self.age = 0;
            } else {
                let Some(face) = visible(host, level, eye, pos) else {
                    return self.finish("Target obstructed.");
                };
                if squared_distance(eye, center(pos)) > 4.3 * 4.3 {
                    if self.breaking.is_some() {
                        return self.finish("Out of reach.");
                    }
                    return Step::Control(format!(
                        "true {} {} {}",
                        x as f64 + 0.5,
                        feet[1],
                        z as f64 + 0.5
                    ));
                }
                if self.breaking.is_none() {
                    let Some(slots) = bot.inventory_slots(host) else {
                        return self.finish("Inventory unavailable.");
                    };
                    if slots.iter().filter(|(i, _)| *i < 36).count() >= 36
                        && !slots.iter().any(|(i, s)| {
                            *i < 36 && s.item().id(host) == self.drop && s.count() < 64
                        })
                    {
                        return self.finish("Inventory full.");
                    }
                    // Avoid damaging the equipped tool on hand-mineable blocks.
                    let free = (0..9).find(|slot| !slots.iter().any(|(i, _)| *i == *slot));
                    let mut best = (1., free.map(|i| i as usize));
                    for (i, s) in slots.iter().filter(|(i, _)| *i < 9) {
                        let speed = level.block_break_speed(host, pos, Some(s)).unwrap_or(1.);
                        if speed > best.0 {
                            best = (speed, Some(*i as usize));
                        }
                    }
                    if let Some(i) = best.1 {
                        bot.set_selected_slot(host, i);
                    }
                    if bot.has_correct_tool_for_drops(host, state) != Some(true) {
                        return self.finish("Put a suitable tool in PlayerTwo's hotbar.");
                    }
                    let ticks = (self.hardness * 30. / best.0).ceil() as u16 + 2;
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
}
