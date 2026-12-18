use super::*;
use crate::protocol::Intent;
use std::time::Instant;

pub struct ToolJob {
    intent: Intent,
    started: Instant,
    age: u16,
    stage: u16,
    target: Option<EntityRef>,
    cells: Vec<Pos>,
    completed: u16,
    before: u32,
}
impl Job {
    pub fn tool(intent: Intent) -> Self {
        if let Intent::FillBlocks {
            block,
            x,
            y,
            z,
            x2,
            y2,
            z2,
        } = &intent
            && block != "minecraft:air"
            && intent.validate()
        {
            let Self::Place(mut plan) = Self::place(block, 1) else {
                unreachable!()
            };
            plan.label = format!("fill with {}", clean_name(block));
            plan.targets = cells([*x, *y, *z], [*x2, *y2, *z2])
                .into_iter()
                .map(|p| (p, BuildRole::Wall, ""))
                .collect();
            return Self::Place(plan);
        }
        Self::Tool(ToolJob {
            intent,
            started: Instant::now(),
            age: 0,
            stage: 0,
            target: None,
            cells: vec![],
            completed: 0,
            before: 0,
        })
    }
}

fn cells(a: Pos, b: Pos) -> Vec<Pos> {
    let range = |i: usize| a[i].min(b[i])..=a[i].max(b[i]);
    let mut out = vec![];
    for y in range(1) {
        for z in range(2) {
            for x in range(0) {
                out.push([x, y, z])
            }
        }
    }
    out
}
fn coords(t: &str) -> Option<Pos> {
    let p: Pos = t
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()
        .ok()?
        .try_into()
        .ok()?;
    Intent::BlockAt {
        x: p[0],
        y: p[1],
        z: p[2],
    }
    .validate()
    .then_some(p)
}
fn approach([x, y, z]: [f64; 3]) -> Step {
    Step::Control(format!("true {x} {y} {z}"))
}
fn done(s: impl Into<String>) -> Step {
    Step::Done(s.into())
}

fn named_player(host: &dyn ServerHost, level: LevelRef, name: &str) -> Option<PlayerRef> {
    host.players().server_players().into_iter().find(|p| {
        p.level(host) == Some(level) && p.name(host).is_some_and(|n| n.eq_ignore_ascii_case(name))
    })
}
fn nearby(
    host: &dyn ServerHost,
    level: LevelRef,
    bot: PlayerRef,
    feet: [f64; 3],
    t: &str,
) -> Vec<(EntityRef, [f64; 3])> {
    if let Some(p) = named_player(host, level, t)
        && p != bot
    {
        return p
            .entity()
            .position(host)
            .map(|at| (p.entity(), at))
            .into_iter()
            .collect();
    }
    let kind = item_id(t);
    let id = t.strip_prefix('#').and_then(|v| v.parse::<u32>().ok());
    let mut out = level
        .entities_in(host, feet.map(|v| v - 32.), feet.map(|v| v + 32.))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| {
            if e == bot.entity() || (id != Some(e.id()) && e.kind(host)?.id(host) != kind) {
                return None;
            }
            Some((e, e.position(host)?))
        })
        .collect::<Vec<_>>();
    out.sort_by_key(|(_, p)| (100. * squared_distance(*p, feet)) as u32);
    out
}
fn blocks(host: &dyn ServerHost, level: LevelRef, feet: [f64; 3], t: &str) -> Vec<Pos> {
    let id = item_id(t);
    let mut out = vec![];
    let [x, y, z] = feet.map(|v| v.floor() as i32);
    for p in cells([x - 9, y - 5, z - 9], [x + 9, y + 5, z + 9]) {
        if level
            .block_state(host, p)
            .is_some_and(|s| s.block().id(host) == id)
        {
            out.push(p)
        }
    }
    out.sort_by_key(|p| (100. * squared_distance(center(*p), feet)) as u32);
    out
}
fn slot(host: &mut dyn ServerHost, bot: PlayerRef, item: &str) -> Option<usize> {
    let (i, _) = bot
        .inventory_slots(host)?
        .into_iter()
        .find(|(i, s)| *i < 36 && s.item().id(host) == item)?;
    select_slot_to_hotbar(host, bot, i)
}
fn count_item(host: &dyn ServerHost, bot: PlayerRef, id: &str) -> u32 {
    bot.inventory_slots(host)
        .unwrap_or_default()
        .iter()
        .filter(|(i, s)| *i < 36 && s.item().id(host) == id)
        .map(|(_, s)| s.count())
        .sum()
}
fn block_report(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Step {
    let Some(s) = level.block_state(host, p) else {
        return done("Block is not loaded.");
    };
    let props = [
        "facing",
        "axis",
        "half",
        "shape",
        "open",
        "lit",
        "age",
        "waterlogged",
        "powered",
        "level",
        "type",
        "part",
        "moisture",
    ]
    .into_iter()
    .filter_map(|k| level.block_property(host, p, k).map(|v| format!("{k}={v}")))
    .collect::<Vec<_>>();
    done(format!("{p:?} {} {}", s.block().id(host), props.join(", ")))
}
fn scan(host: &dyn ServerHost, level: LevelRef, a: Pos, b: Pos) -> Step {
    let mut counts = BTreeMap::new();
    let mut map = String::new();
    let mut legend = Vec::new();
    for p in cells(a, b) {
        let id = level
            .block_state(host, p)
            .map(|s| clean_name(&s.block().id(host)))
            .unwrap_or_else(|| "?".into());
        *counts.entry(id.clone()).or_insert(0usize) += 1;
        if p[0] == a[0].min(b[0]) {
            if p[2] == a[2].min(b[2]) {
                map.push_str(&format!(" y{} ", p[1]))
            } else {
                map.push('/')
            }
        }
        let n = legend.iter().position(|s| s == &id).unwrap_or_else(|| {
            legend.push(id);
            legend.len() - 1
        });
        map.push(char::from_digit(n as u32, 36).unwrap_or('?'));
    }
    let key = legend
        .iter()
        .enumerate()
        .map(|(n, id)| {
            format!(
                "{}={id}×{}",
                char::from_digit(n as u32, 36).unwrap_or('?'),
                counts[id]
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    if key.len() + map.len() < 490 && legend.len() <= 36 {
        done(format!("{key}{map}"))
    } else {
        done(format!(
            "Counts (scan smaller slices for maps): {}",
            counts
                .iter()
                .take(12)
                .map(|(k, v)| format!("{k}×{v}"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}

impl ToolJob {
    pub fn label(&self) -> String {
        format!("{:?}", self.intent)
            .split_whitespace()
            .next()
            .unwrap_or("tool")
            .to_owned()
    }
    pub fn tick(
        &mut self,
        host: &mut dyn ServerHost,
        owner: PlayerRef,
        bot: PlayerRef,
        level: LevelRef,
    ) -> Step {
        self.age += 1;
        let Some(feet) = bot.entity().position(host) else {
            return done("PlayerTwo unavailable.");
        };
        if self.age > 6000 || !self.intent.validate() {
            return done("Tool timed out or invalid parameters.");
        }
        let close = |p: Pos| squared_distance(feet, center(p)) <= 48. * 48.;
        match &self.intent {
            Intent::BlockAt { x, y, z } if close([*x, *y, *z]) => {
                block_report(host, level, [*x, *y, *z])
            }
            Intent::ScanBlocks {
                x,
                y,
                z,
                x2,
                y2,
                z2,
            } if close([*x, *y, *z]) && close([*x2, *y2, *z2]) => {
                scan(host, level, [*x, *y, *z], [*x2, *y2, *z2])
            }
            Intent::Locate { target }
            | Intent::GoToTarget { target }
            | Intent::FollowTarget { target, .. } => {
                if let Intent::FollowTarget { seconds, .. } = &self.intent {
                    if self.started.elapsed().as_secs() >= u64::from(*seconds) {
                        return done("Finished following.");
                    }
                } else if self.age > 300 {
                    return done("Could not reach target.");
                }
                let entities = nearby(host, level, bot, feet, target);
                if matches!(self.intent, Intent::Locate { .. }) {
                    let results = if entities.is_empty() {
                        blocks(host, level, feet, target)
                            .iter()
                            .take(6)
                            .map(|p| format!("{p:?}"))
                            .collect::<Vec<_>>()
                    } else {
                        entities
                            .iter()
                            .take(6)
                            .map(|(e, p)| format!("#{} {:?}", e.id(), p.map(|v| v.floor() as i32)))
                            .collect()
                    };
                    return if results.is_empty() {
                        done("No matching target nearby.")
                    } else {
                        done(format!("{target} nearest first: {}", results.join(", ")))
                    };
                }
                let at = if let Some((e, p)) = entities
                    .iter()
                    .find(|(e, _)| self.target.is_none_or(|t| t == *e))
                {
                    self.target = Some(*e);
                    *p
                } else if self.target.is_none() && matches!(self.intent, Intent::GoToTarget { .. })
                {
                    if self.cells.is_empty() {
                        self.cells = coords(target)
                            .map(|p| vec![p])
                            .unwrap_or_else(|| blocks(host, level, feet, target))
                    }
                    let Some(p) = self.cells.first() else {
                        return done("Couldn't locate that target.");
                    };
                    center(*p)
                } else {
                    return done("Lost the target.");
                };
                let dist = squared_distance(feet, at);
                if dist > 48. * 48. {
                    return done("Target is too far away.");
                }
                if dist > 6.25 {
                    approach(at)
                } else if matches!(self.intent, Intent::FollowTarget { .. }) {
                    Step::Control(format!("false {} {} {}", at[0], at[1], at[2]))
                } else {
                    done(format!("Reached {target}."))
                }
            }
            Intent::GivePlayer { name, .. } | Intent::AttackPlayer { name } => {
                let Some(p) = named_player(host, level, name).filter(|p| *p != bot) else {
                    return done("Player not found.");
                };
                let Some(at) = p.entity().position(host) else {
                    return done("Player unavailable.");
                };
                if self.age > 200 || squared_distance(feet, at) > 48. * 48. {
                    return done("Could not reach player.");
                }
                if squared_distance(feet, at) > 8. {
                    return approach(at);
                }
                if let Intent::GivePlayer { item, count, .. } = &self.intent {
                    return match transfer(host, bot, p, Some(item), u32::from(*count)) {
                        Ok(n) => done(format!("Gave {n} {item} to {name}.")),
                        Err(e) => done(e),
                    };
                }
                if p == owner || crate::player_bot::is_bot(p.uuid()) {
                    return done("Cannot target my owner or another companion.");
                }
                if self.target.is_some_and(|e| e != p.entity())
                    || host.living(p.entity()).and_then(|l| l.alive(host)) != Some(true)
                {
                    return done("Target gone.");
                }
                self.target = Some(p.entity());
                if self.age % 7 == 1 {
                    Step::Control(format!(
                        "attack {} {} {} {}",
                        p.entity().id(),
                        at[0],
                        at[1] + 1.,
                        at[2]
                    ))
                } else {
                    Step::Control(format!("look {} {} {}", at[0], at[1] + 1., at[2]))
                }
            }
            Intent::CraftingPlan { item, count } => recipe_plan(host, bot, item, *count),
            Intent::ClearFurnace {} => unload(host, level, bot, feet, self.age),
            Intent::Consume { item } => {
                if self.age == 1 {
                    self.before = count_item(host, bot, item)
                }
                if count_item(host, bot, item) < self.before {
                    return done(format!("Consumed {item}."));
                }
                if self.age > 45 {
                    return done("Item consumption was not confirmed.");
                }
                let Some(i) = slot(host, bot, item) else {
                    return done("Missing item.");
                };
                Step::Control(format!("use_item {i}"))
            }
            Intent::UseOn { item, target } => {
                if self.stage > 0 {
                    return done("Sent interaction. Check the target state.");
                }
                if self.age > 100 {
                    return done("Couldn't reach target.");
                }
                let entity = nearby(host, level, bot, feet, target).first().copied();
                let pos = coords(target).or_else(|| {
                    if entity.is_none() {
                        blocks(host, level, feet, target).first().copied()
                    } else {
                        None
                    }
                });
                let Some(at) = entity.map(|(_, p)| p).or_else(|| pos.map(center)) else {
                    return done("No matching target.");
                };
                if squared_distance(feet, at) > 12. {
                    return approach(at);
                }
                let i = if item.is_empty() {
                    -1
                } else if let Some(i) = slot(host, bot, item) {
                    i as i32
                } else {
                    return done("Missing tool.");
                };
                self.stage = 1;
                if let Some((e, _)) = entity {
                    Step::Control(format!("interact {} {i}", e.id()))
                } else if let Some([x, y, z]) = pos {
                    Step::Control(format!("use_on {i} {x} {y} {z} 1"))
                } else {
                    done("Target lost.")
                }
            }
            Intent::FillBlocks {
                x,
                y,
                z,
                x2,
                y2,
                z2,
                ..
            } => {
                if self.age == 1 {
                    if !close([*x, *y, *z]) || !close([*x2, *y2, *z2]) {
                        return done("Box is too far away.");
                    }
                    self.cells = cells([*x, *y, *z], [*x2, *y2, *z2]);
                }
                while let Some(&p) = self.cells.last() {
                    let Some(s) = level.block_state(host, p) else {
                        return done("Stopped at unloaded terrain.");
                    };
                    if s.block().id(host).ends_with("air")
                        && matches!(
                            s.block().id(host).as_str(),
                            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                        )
                    {
                        self.cells.pop();
                        self.stage = 0;
                        continue;
                    }
                    self.stage += 1;
                    if self.stage > 100 {
                        return done(format!("Unable to clear {p:?}."));
                    }
                    if squared_distance(feet, center(p)) > 12. {
                        return approach(center(p));
                    }
                    let [x, y, z] = p;
                    return Step::Control(format!("dig {x} {y} {z} 1 40"));
                }
                done("Area clear.")
            }
            Intent::TendFarm {} => self.farm(host, level, bot, feet),
            Intent::ShowTrades {} | Intent::Trade { .. } => self.merchant(host, level, bot, feet),
            _ => done("Unsupported request or coordinates outside local range."),
        }
    }
}

fn recipe_plan(host: &dyn ServerHost, bot: PlayerRef, id: &str, count: u16) -> Step {
    let inventory = bot.inventory_slots(host).unwrap_or_default();
    let recipes = host.recipes_of_type("minecraft:crafting");
    let mut best = None;
    for r in recipes.iter() {
        let Some(result) = r.results.first().filter(|s| s.item().id(host) == id) else {
            continue;
        };
        if r.ingredients.is_empty() {
            continue;
        }
        let runs = u32::from(count).div_ceil(result.count().max(1));
        let mut available = inventory.iter().map(|(_, s)| s.count()).collect::<Vec<_>>();
        let mut need = BTreeMap::new();
        let mut missing = BTreeMap::new();
        let mut deficit = 0;
        for ing in &r.ingredients {
            for _ in 0..runs {
                let name = if let Some((i, (_, s))) = inventory
                    .iter()
                    .enumerate()
                    .find(|(i, (slot, s))| *slot < 36 && available[*i] > 0 && ing.test(host, s))
                {
                    available[i] -= 1;
                    s.item().id(host)
                } else {
                    let n = ing
                        .order
                        .first()
                        .or_else(|| ing.items.iter().min())
                        .cloned()
                        .unwrap_or_else(|| "special ingredient".into());
                    *missing.entry(clean_name(&n)).or_insert(0) += 1;
                    deficit += 1;
                    n
                };
                *need.entry(clean_name(&name)).or_insert(0) += 1;
            }
        }
        let report = format!(
            "{runs} craft(s) of {id}. Need {need:?}. Missing {missing:?}. Table required: {}",
            crafting_requires_table(r)
        );
        if best.as_ref().is_none_or(|(n, _)| deficit < *n) {
            best = Some((deficit, report))
        }
    }
    done(
        best.map(|(_, s)| s)
            .unwrap_or_else(|| "No crafting recipe found.".into()),
    )
}
fn unload(
    host: &mut dyn ServerHost,
    level: LevelRef,
    bot: PlayerRef,
    feet: [f64; 3],
    age: u16,
) -> Step {
    let Some((p, _)) = nearest_block(host, level, feet, 14, -2..=4, |s| {
        matches!(
            s,
            "minecraft:furnace" | "minecraft:smoker" | "minecraft:blast_furnace"
        )
    }) else {
        return done("No furnace nearby.");
    };
    if age > 100 {
        return done("Furnace unreachable.");
    }
    if squared_distance(feet, center(p)) > 16. {
        return approach(center(p));
    }
    let (Some(src), Some(dst)) = (
        level.capability(host, &ITEMS, p, None),
        bot.entity().capability(host, &ENTITY_ITEMS, ()),
    ) else {
        return done("Inventory unavailable.");
    };
    let result = host.transaction(|host, tx| {
        let mut total = 0;
        for i in 0..src.size(host) {
            if let Some(r) = src.resource(host, i) {
                let amount = src.amount(host, i);
                let n = dst.insert_any(host, tx, &r, amount);
                if n != amount || src.extract(host, tx, i, &r, n) != n {
                    return Err("Not enough space or furnace locked. Rolled back.");
                }
                total += n;
            }
        }
        Ok(total)
    });
    match result {
        Ok(n) => done(format!("Unloaded {n} items.")),
        Err(e) => done(e),
    }
}
impl ToolJob {
    fn farm(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        bot: PlayerRef,
        feet: [f64; 3],
    ) -> Step {
        if self.age == 1 {
            let [x, y, z] = feet.map(|v| v.floor() as i32);
            self.cells = cells([x - 4, y - 2, z - 4], [x + 4, y, z + 4]);
        }
        while let Some(&[x, y, z]) = self.cells.last() {
            let p = [x, y, z];
            let top = [x, y + 1, z];
            let id = |p| {
                level
                    .block_state(host, p)
                    .map(|s| s.block().id(host))
                    .unwrap_or_default()
            };
            let ground = id(p);
            let crop = id(top);
            if self.stage > 60 {
                return done("Farm action blocked. Check reach and permissions.");
            }
            if ground == "minecraft:farmland"
                && crop == "minecraft:wheat"
                && level.block_property(host, top, "age").as_deref() == Some("7")
            {
                self.stage += 1;
                if squared_distance(feet, center(top)) > 12. {
                    return approach(center(top));
                }
                return Step::Control(format!("dig {x} {} {z} 1 2", y + 1));
            }
            let till = matches!(ground.as_str(), "minecraft:dirt" | "minecraft:grass_block");
            if (till || ground == "minecraft:farmland") && crop == "minecraft:air" {
                self.stage += 1;
                if squared_distance(feet, center(p)) > 12. {
                    return approach(center(p));
                }
                let Some((i, _)) = bot
                    .inventory_slots(host)
                    .unwrap_or_default()
                    .into_iter()
                    .find(|(i, s)| {
                        *i < 36
                            && if till {
                                s.item().id(host).ends_with("_hoe")
                            } else {
                                s.item().id(host) == "minecraft:wheat_seeds"
                            }
                    })
                else {
                    return done("Need a hoe and wheat seeds.");
                };
                let Some(i) = select_slot_to_hotbar(host, bot, i) else {
                    return done("Couldn't equip farming item.");
                };
                return Step::Control(format!("use_on {i} {x} {y} {z} 1"));
            }
            if self.stage > 0 {
                self.completed += 1
            }
            self.stage = 0;
            self.cells.pop();
        }
        done(format!(
            "Farm pass finished. Updated {} plots.",
            self.completed
        ))
    }
    fn merchant(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        bot: PlayerRef,
        feet: [f64; 3],
    ) -> Step {
        let Some((e, at)) = nearby(host, level, bot, feet, "villager")
            .into_iter()
            .find(|(e, _)| self.target.is_none_or(|t| t == *e))
        else {
            return done("Villager not found.");
        };
        self.target = Some(e);
        if self.age > 100 {
            return done("Trade timed out.");
        }
        if squared_distance(feet, at) > 9. {
            return approach(at);
        }
        let offers = host
            .merchant(e)
            .and_then(|m| m.offers(host))
            .unwrap_or_default();
        if self.stage == 0 {
            self.stage = 1;
            return Step::Control(format!("interact {} -1", e.id()));
        }
        let Some(menu) = bot.container_menu(host).filter(|m| {
            m.kind(host)
                .flatten()
                .is_some_and(|k| k.ends_with("merchant"))
        }) else {
            return Step::Control("false 0 0 0".into());
        };
        let Intent::Trade { index, item, count } = &self.intent else {
            let fmt = |s: &ItemStack| format!("{} {}", s.count(), clean_name(&s.item().id(host)));
            let list = offers
                .iter()
                .enumerate()
                .map(|(i, o)| {
                    format!(
                        "#{i} {}{} -> {}{}",
                        o.cost_a(host).as_ref().map(fmt).unwrap_or_default(),
                        o.cost_b()
                            .as_ref()
                            .map(|s| format!(" + {}", fmt(s)))
                            .unwrap_or_default(),
                        fmt(&o.result),
                        if o.out_of_stock() { " sold out" } else { "" }
                    )
                })
                .collect::<Vec<_>>();
            menu.close_container(host);
            return done(format!("Offers: {}", list.join(", ")));
        };
        let Some(o) = offers.get(*index as usize) else {
            menu.close_container(host);
            return done("Unknown offer.");
        };
        if self.stage == 3 {
            if o.uses > self.before as i32 {
                menu.close_container(host);
                return done("Villager confirmed trade.");
            }
            return Step::Control("false 0 0 0".into());
        }
        if o.out_of_stock()
            || o.cost_b.is_some()
            || o.cost_a(host)
                .is_none_or(|s| s.item().id(host) != *item || s.count() > u32::from(*count))
        {
            menu.close_container(host);
            return done("Offer unavailable or exceeds the single-item spending limit.");
        }
        if self.stage == 1 {
            self.stage = 2;
            return Step::Control(format!("trade {index}"));
        }
        if menu
            .slot(host, 2)
            .flatten()
            .is_some_and(|s| s.item() == o.result.item() && s.count() == o.result.count())
            && let Some(id) = menu.container_id(host)
        {
            self.before = o.uses as u32;
            self.stage = 3;
            return Step::Control(format!("take_trade {id}"));
        }
        Step::Control("false 0 0 0".into())
    }
}
