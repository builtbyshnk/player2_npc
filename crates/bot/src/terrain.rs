use crate::Result;
use horizon_protocol::packets::play::LevelChunkWithLight;
use horizon_world::{
    collision::CachedCollisionRegistry,
    registry::{BlockRegistry, BlockStateId, BlockTableFile},
};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    path::Path,
};

pub type Pos = [i32; 3];
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cell {
    Open,
    Solid,
    Water,
    Avoid,
}

#[derive(Default)]
pub struct Terrain {
    states: Vec<Cell>,
    columns: HashMap<[i32; 2], Vec<Cell>>,
}

fn is_passable_non_solid(name: &str) -> bool {
    matches!(
        name,
        "air"
            | "cave_air"
            | "void_air"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "dead_bush"
            | "bush"
            | "firefly_bush"
            | "wildflowers"
            | "leaf_litter"
            | "pink_petals"
            | "dandelion"
            | "poppy"
            | "blue_orchid"
            | "allium"
            | "azure_bluet"
            | "red_tulip"
            | "orange_tulip"
            | "white_tulip"
            | "pink_tulip"
            | "oxeye_daisy"
            | "cornflower"
            | "lily_of_the_valley"
            | "sunflower"
            | "lilac"
            | "rose_bush"
            | "peony"
            | "torch"
            | "wall_torch"
            | "soul_torch"
            | "soul_wall_torch"
            | "redstone_torch"
            | "redstone_wall_torch"
            | "lever"
            | "rail"
            | "powered_rail"
            | "detector_rail"
            | "activator_rail"
            | "ladder"
            | "vine"
            | "glow_lichen"
            | "sugar_cane"
            | "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "redstone_wire"
            | "tripwire"
            | "tripwire_hook"
            | "snow"
            | "moss_carpet"
            | "pale_moss_carpet"
            | "lily_pad"
    ) || name.ends_with("_carpet")
        || name.ends_with("_button")
        || name.ends_with("_pressure_plate")
        || name.ends_with("_sapling")
        || name.ends_with("_sign")
        || name.ends_with("_wall_sign")
        || name.ends_with("_hanging_sign")
}

fn is_walkable_surface(name: &str) -> bool {
    matches!(
        name,
        "dirt_path"
            | "farmland"
            | "soul_sand"
            | "mud"
            | "chest"
            | "trapped_chest"
            | "ender_chest"
            | "barrel"
            | "enchanting_table"
            | "lectern"
            | "stonecutter"
            | "composter"
            | "cauldron"
            | "hopper"
    ) || name.ends_with("_slab")
        || name.ends_with("_stairs")
        || name.ends_with("_bed")
}

impl Terrain {
    pub fn load(dir: &Path) -> Result<Self> {
        let (reg, flags) =
            BlockRegistry::from_facts_json_bytes(&std::fs::read(dir.join("facts.json"))?)?;
        let file = BlockTableFile::open(&dir.join("cached-collision.nbt"), &reg)?;
        let shapes = CachedCollisionRegistry::from_table(file.table("collision")?)?;
        let mut states = Vec::new();
        for (i, (air, fluid)) in flags.into_iter().enumerate() {
            let id = BlockStateId(i as u32);
            let name = reg
                .state(id)
                .ok_or("missing block state")?
                .name
                .trim_start_matches("minecraft:");
            let cell = if air {
                Cell::Open
            } else if matches!(
                name,
                "fire"
                    | "soul_fire"
                    | "lava"
                    | "magma_block"
                    | "cactus"
                    | "campfire"
                    | "soul_campfire"
                    | "powder_snow"
                    | "sweet_berry_bush"
                    | "cobweb"
                    | "wither_rose"
                    | "nether_portal"
                    | "end_portal"
                    | "pointed_dripstone"
                    | "bubble_column"
            ) {
                Cell::Avoid
            } else if matches!(
                name,
                "water" | "seagrass" | "tall_seagrass" | "kelp" | "kelp_plant"
            ) || fluid
            {
                Cell::Water
            } else if is_passable_non_solid(name) {
                Cell::Open
            } else if is_walkable_surface(name) {
                Cell::Solid
            } else {
                match shapes.cached_shape(id)? {
                    Some(s) if s.is_block() => Cell::Solid,
                    Some(s) if s.is_empty() => Cell::Open,
                    _ => Cell::Avoid,
                }
            };
            states.push(cell);
        }
        Ok(Self {
            states,
            ..Self::default()
        })
    }

    // Vanilla 26.3 Overworld spans sections -4 through 19. Palettes carry wire widths.
    pub fn chunk(&mut self, p: &LevelChunkWithLight) -> Result<()> {
        let mut cells = Vec::with_capacity(24 * 4096);
        for section in p.chunk.sections(24, 0, 0)? {
            for index in 0..4096 {
                cells.push(self.classify(section.states.get(index)));
            }
        }
        self.columns.insert([p.x, p.z], cells);
        Ok(())
    }
    fn classify(&self, id: i32) -> Cell {
        self.states.get(id as usize).copied().unwrap_or(Cell::Avoid)
    }
    pub fn clear_chunks(&mut self) {
        self.columns.clear();
    }
    pub fn forget(&mut self, pos: [i32; 2]) {
        self.columns.remove(&pos);
    }
    fn index([x, y, z]: Pos) -> usize {
        ((y + 64) * 256 + (z & 15) * 16 + (x & 15)) as usize
    }
    pub fn update(&mut self, p: Pos, id: i32) {
        let cell = self.classify(id);
        if let Some(c) = self
            .columns
            .get_mut(&[p[0] >> 4, p[2] >> 4])
            .and_then(|v| v.get_mut(Self::index(p)))
        {
            *c = cell;
        }
    }
    fn cell(&self, p: Pos) -> Cell {
        self.columns
            .get(&[p[0] >> 4, p[2] >> 4])
            .and_then(|v| v.get(Self::index(p)))
            .copied()
            .unwrap_or(Cell::Avoid)
    }
    pub fn clear(&self, [x, y, z]: [f64; 3]) -> bool {
        for i in [(x - 0.29999).floor() as i32, (x + 0.29999).floor() as i32] {
            for k in [(z - 0.29999).floor() as i32, (z + 0.29999).floor() as i32] {
                for j in y.floor() as i32..=(y + 1.79999).floor() as i32 {
                    if !matches!(self.cell([i, j, k]), Cell::Open | Cell::Water) {
                        return false;
                    }
                }
            }
        }
        true
    }
    pub fn in_water(&self, pos: Pos) -> bool {
        self.cell(pos) == Cell::Water
    }
    pub fn stand(&self, [x, y, z]: Pos) -> bool {
        let feet = self.cell([x, y, z]);
        let head = self.cell([x, y + 1, z]);
        let below = self.cell([x, y - 1, z]);
        if !matches!(head, Cell::Open | Cell::Water) {
            return false;
        }
        (feet == Cell::Open && matches!(below, Cell::Solid | Cell::Water))
            || (feet == Cell::Water && matches!(below, Cell::Solid | Cell::Water))
    }
    pub fn edge(&self, [x, y, z]: Pos, [i, j, k]: Pos) -> bool {
        if i != x && k != z {
            return j == y
                && self.stand([i, y, z])
                && self.stand([x, y, k])
                && self.stand([i, j, k]);
        }
        if !self.stand([i, j, k]) {
            return false;
        }
        let dy = j - y;
        match dy {
            0 => true,
            1 => {
                matches!(self.cell([x, y + 2, z]), Cell::Open | Cell::Water)
                    && matches!(self.cell([i, j + 2, k]), Cell::Open | Cell::Water)
            }
            -3..=-1 => {
                (j + 1..=y + 1).all(|cy| matches!(self.cell([i, cy, k]), Cell::Open | Cell::Water))
            }
            _ => false,
        }
    }

    // A* with octile distance. The goal includes the four adjacent spaces.
    // Return the route backwards so the next waypoint can be popped in O(1).
    pub fn path_to(&self, start: Pos, goal: Pos, exact: bool) -> Vec<Pos> {
        let distance = |[x, y, z]: Pos| {
            let dx = (x - goal[0]).abs();
            let dz = (z - goal[2]).abs();
            (10 * dx.max(dz) + 4 * dx.min(dz) - if exact { 0 } else { 10 }).max(0)
                + 10 * (y - goal[1]).abs()
        };
        let mut queue = BinaryHeap::from([Reverse((0, 0, start))]);
        let mut seen = HashMap::from([(start, (0, start))]);
        while let Some(Reverse((_, cost, p))) = queue.pop() {
            if seen.len() > 8192 {
                break;
            }
            if cost != seen[&p].0 {
                continue;
            }
            if distance(p) == 0 {
                let mut route = vec![];
                let mut node = p;
                while node != start {
                    route.push(node);
                    node = seen[&node].1;
                }
                return route;
            }
            for [dx, dz] in [
                [1, 0],
                [-1, 0],
                [0, 1],
                [0, -1],
                [1, 1],
                [-1, 1],
                [1, -1],
                [-1, -1],
            ] {
                for dy in [0, 1, -1, -2, -3] {
                    if dx != 0 && dz != 0 && dy != 0 {
                        continue;
                    }
                    let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                    let water_penalty = if self.cell(q) == Cell::Water { 18 } else { 0 };
                    let next = cost
                        + water_penalty
                        + match dy {
                            1 => 26,
                            -1 => 20,
                            -2 => 28,
                            -3 => 36,
                            _ if dx != 0 && dz != 0 => 14,
                            _ => 10,
                        };
                    if seen.get(&q).is_some_and(|&(c, _)| c <= next) || !self.edge(p, q) {
                        continue;
                    }
                    seen.insert(q, (next, p));
                    queue.push(Reverse((next + distance(q), next, q)));
                }
            }
        }
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::follow::Follow;
    use horizon_protocol::packets::play::AcceptTeleportation;

    fn platform() -> Terrain {
        let mut t = Terrain {
            states: vec![Cell::Open, Cell::Solid, Cell::Avoid, Cell::Water],
            ..Terrain::default()
        };
        t.columns.insert([0, 0], vec![Cell::Open; 24 * 4096]);
        for x in 0..16 {
            for z in 0..16 {
                t.update([x, 63, z], 1);
            }
        }
        t
    }

    #[test]
    fn traverses_water_and_safe_two_block_drops() {
        let mut t = platform();
        for x in 5..=7 {
            t.update([x, 63, 2], 3); // water pool
            t.update([x, 62, 2], 1);
        }
        let path = t.path_to([2, 64, 2], [9, 64, 2], false);
        assert!(!path.is_empty());

        // Safe 2-block drop
        let mut t2 = platform();
        for x in 6..16 {
            t2.update([x, 63, 3], 0);
            t2.update([x, 62, 3], 0);
            t2.update([x, 61, 3], 1);
        }
        let drop_path = t2.path_to([3, 64, 3], [9, 62, 3], true);
        assert!(!drop_path.is_empty());
        assert!(drop_path.contains(&[9, 62, 3]));

        // Swimming across water surface (Open at y=64 above Water at y=63)
        let mut t3 = platform();
        for x in 5..=8 {
            t3.update([x, 63, 4], 3);
            t3.update([x, 62, 4], 1);
        }
        assert!(t3.stand([6, 64, 4]));
        assert!(!t3.path_to([3, 64, 4], [10, 64, 4], false).is_empty());
    }

    #[test]
    fn avoids_hazards_unknown_chunks_and_deep_drops() {
        let mut t = platform();
        t.update([4, 64, 2], 2);
        t.update([5, 63, 2], 0);
        let path = t.path_to([2, 64, 2], [9, 64, 2], false);
        assert!(!path.is_empty());
        assert!(!path.contains(&[4, 64, 2]) && !path.contains(&[5, 64, 2]));
        assert!(!t.stand([16, 64, 2]));
        t.forget([0, 0]);
        assert!(t.path_to([2, 64, 2], [9, 64, 2], false).is_empty());
    }

    #[test]
    fn diagonal_needs_clear_corners_and_jumps_need_headroom() {
        let mut t = platform();
        let p = [1, 64, 1];
        assert!(t.edge(p, [2, 64, 2]));
        t.update([2, 64, 1], 1);
        assert!(!t.edge(p, [2, 64, 2]));
        assert!(t.edge(p, [2, 65, 1]));
        t.update([2, 67, 1], 1);
        assert!(!t.edge(p, [2, 65, 1]));
    }

    fn walker() -> (Follow, AcceptTeleportation) {
        let mut f = Follow::new("Observer".into(), platform());
        f.tracked = Some((42, [11.5, 64., 3.5]));
        (
            f,
            AcceptTeleportation {
                id: 1,
                x: 1.5,
                y: 64.,
                z: 3.5,
                yaw: 0.,
                pitch: 0.,
            },
        )
    }

    #[test]
    fn climbs_and_descends_without_clipping_or_teleporting() {
        let (mut f, mut p) = walker();
        for z in 0..16 {
            f.terrain.update([6, 64, z], 1);
        }
        let mut peak = 64_f64;
        for _ in 0..100 {
            let before = p.clone();
            f.tick(&mut p);
            assert!(f.terrain.clear([p.x, p.y, p.z]));
            assert!((p.x - before.x).hypot(p.z - before.z) <= 0.211);
            assert!((p.y - before.y).abs() <= 0.421);
            peak = peak.max(p.y);
        }
        assert!((65.2..65.3).contains(&peak));
        assert_eq!([p.x, p.y, p.z], [9.5, 64., 3.5]);
    }

    #[test]
    fn reroutes_for_new_wall_and_stops_on_target_loss() {
        let (mut f, mut p) = walker();
        f.tick(&mut p);
        for y in 64..67 {
            f.terrain.update([5, y, 3], 1);
        }
        let mut detour = false;
        for _ in 0..100 {
            f.tick(&mut p);
            assert!(f.terrain.clear([p.x, p.y, p.z]));
            detour |= (p.z - 3.5).abs() >= 1.;
        }
        assert!(detour && p.x >= 9.);
        f.tracked = Some((42, [1.5, 64., 3.5]));
        assert!(f.tick(&mut p).is_some());
        f.lost(42);
        assert!(f.tick(&mut p).is_none());
    }
}
