use crate::terrain::{Pos, Terrain};
use horizon_protocol::packets::play::{AcceptTeleportation, MovePlayerPosRot};

#[derive(Default)]
pub struct Follow {
    pub target: String,
    pub terrain: Terrain,
    pub tracked: Option<(i32, [f64; 3])>,
    route: Vec<Pos>,
    goal: Option<Pos>,
    step: Option<Pos>,
    velocity: f64,
    cooldown: u8,
    stalled_ticks: u8,
    pickup: bool,
}

impl Follow {
    pub fn new(target: String, terrain: Terrain) -> Self {
        Self {
            target,
            terrain,
            ..Self::default()
        }
    }

    pub fn lost(&mut self, id: i32) {
        if self.tracked.is_some_and(|(current, _)| current == id) {
            self.tracked = None;
            self.route.clear();
            // Complete any jump already in progress.
            if self.velocity == 0. {
                self.step = None;
            }
        }
    }

    pub fn set_pickup(&mut self, value: bool) {
        if self.pickup != value {
            self.pickup = value;
            self.route.clear();
            self.cooldown = 0;
        }
    }
    pub fn reset(&mut self) {
        self.step = None;
        self.velocity = 0.;
        self.route.clear();
        self.cooldown = 0;
        self.stalled_ticks = 0;
    }
    #[cfg(test)]
    pub fn tick(&mut self, p: &mut AcceptTeleportation) -> Option<MovePlayerPosRot> {
        self.tick_controlled(p, true)
    }

    pub fn relax_head(&mut self, p: &mut AcceptTeleportation) -> Option<MovePlayerPosRot> {
        let mut changed = false;
        let mut desired_pitch = 0.0f32;
        if let Some((_, target)) = self.tracked {
            let dx = target[0] - p.x;
            let dz = target[2] - p.z;
            let horiz = dx.hypot(dz);
            if horiz > 0.25 && horiz <= 14.0 {
                let angle = (-dx).atan2(dz).to_degrees() as f32;
                let turn = (angle - p.yaw + 180.).rem_euclid(360.) - 180.;
                if turn.abs() > 2.0 {
                    p.yaw += turn.clamp(-20.0, 20.0);
                    changed = true;
                }
                let dy = (target[1] + 1.5) - (p.y + 1.62);
                desired_pitch = (-(dy.atan2(horiz).to_degrees()) as f32).clamp(-35.0, 35.0);
            }
        }
        let pitch_delta = desired_pitch - p.pitch;
        if pitch_delta.abs() > 0.8 {
            p.pitch += pitch_delta.clamp(-15.0, 15.0);
            changed = true;
        }
        changed.then_some(MovePlayerPosRot {
            x: p.x,
            y: p.y,
            z: p.z,
            yaw: p.yaw,
            pitch: p.pitch,
            flags: u8::from(self.velocity == 0.),
        })
    }

    pub fn tick_controlled(
        &mut self,
        p: &mut AcceptTeleportation,
        walking: bool,
    ) -> Option<MovePlayerPosRot> {
        if !walking && self.velocity == 0. {
            self.reset();
            return None;
        }
        let here = [p.x, p.y, p.z].map(|n| n.floor() as i32);
        if self.step.is_none() {
            let (_, target) = self.tracked?;
            let goal = target.map(|n| n.floor() as i32);
            let distance = (target[0] - p.x).hypot(target[2] - p.z);
            let stop_dist = if self.pickup { 0.45 } else { 2.25 };
            if distance <= stop_dist && (p.y - target[1]).abs() < 1.1 {
                self.route.clear();
                return None;
            }
            let Some(start) = (if self.terrain.stand(here) {
                Some(here)
            } else {
                self.terrain.snap_stand(here)
            }) else {
                self.route.clear();
                return None;
            };
            let goal_drift = self.goal.map_or(i32::MAX, |prev| {
                (prev[0] - goal[0])
                    .abs()
                    .max((prev[1] - goal[1]).abs())
                    .max((prev[2] - goal[2]).abs())
            });
            let replan_threshold = if distance < 6.0 { 2 } else { 3 };
            if goal_drift >= replan_threshold
                || self
                    .route
                    .last()
                    .is_some_and(|&next| !self.terrain.edge(start, next))
            {
                self.route.clear();
                if goal_drift >= 4 {
                    self.cooldown = 0;
                }
            }
            if self.route.is_empty() {
                if self.cooldown > 0 {
                    self.cooldown -= 1;
                    return None;
                }
                self.goal = Some(goal);
                self.route = self.terrain.path_to(start, goal, self.pickup);
                if self.route.is_empty() {
                    self.cooldown = 8;
                    return None;
                }
                println!(
                    "Following {} from {start:?} toward {goal:?} via {} steps",
                    self.target,
                    self.route.len()
                );
            }
            let next = self.route.pop()?;
            self.step = Some(next);
            self.stalled_ticks = 0;
            let climbing = next[0] == start[0]
                && next[2] == start[2]
                && (self.terrain.is_climbable(start) || self.terrain.is_climbable(next));
            let gap_jump = (next[0] - start[0]).abs().max((next[2] - start[2]).abs()) > 1;
            if (!climbing && next[1] > start[1]) || gap_jump {
                self.velocity = 0.42;
                println!("Jump to {next:?}");
            }
        }
        let [x, y, z] = self.step?;
        let floor = f64::from(y);
        let dx = x as f64 + 0.5 - p.x;
        let dz = z as f64 + 0.5 - p.z;
        let dist = dx.hypot(dz);
        let climbing = dist <= 0.75
            && (self.terrain.is_climbable(here) || self.terrain.is_climbable([x, y, z]))
            && (p.y - floor).abs() > 0.001;
        // Never start crossing a newly opened hole or a newly blocked landing.
        if self.velocity == 0. && !climbing && p.y <= floor + 0.05 && !self.terrain.stand([x, y, z])
        {
            self.reset();
            return None;
        }
        if dist > 0.001 {
            let angle = (-dx).atan2(dz).to_degrees() as f32;
            let turn = (angle - p.yaw + 180.).rem_euclid(360.) - 180.;
            p.yaw += turn.clamp(-30., 30.);
        }
        if p.pitch.abs() > 0.5 {
            p.pitch = if p.pitch.abs() <= 15.0 {
                0.0
            } else {
                p.pitch + (-p.pitch).clamp(-15.0, 15.0)
            };
        }
        let mut pos = [p.x, p.y, p.z];
        let in_water =
            self.terrain
                .in_water([p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32]);
        if climbing {
            self.velocity = 0.;
            let dy = floor - pos[1];
            pos[1] += dy.clamp(-0.15, 0.15);
        } else {
            if in_water && pos[1] < floor + 0.1 {
                self.velocity = self.velocity.max(0.18);
            }
            if self.velocity != 0. {
                let raw_y = p.y + self.velocity;
                let mut next_y = if self.velocity < 0. && dist <= 0.65 {
                    raw_y.max(floor)
                } else {
                    raw_y
                };
                if next_y > p.y && !self.terrain.clear([p.x, next_y, p.z]) {
                    next_y = if p.y >= floor && self.terrain.clear([p.x, floor, p.z]) {
                        floor
                    } else {
                        p.y
                    };
                    self.velocity = 0.;
                } else {
                    self.velocity = if in_water {
                        (self.velocity - 0.04) * 0.85
                    } else {
                        (self.velocity - 0.08) * 0.98
                    };
                }
                pos[1] = next_y;
            }
        }
        let step_speed = if in_water {
            0.15
        } else if dist > 1.2 {
            0.26
        } else {
            0.21
        };
        let fraction = step_speed / dist.max(step_speed);
        let candidate = [p.x + dx * fraction, pos[1], p.z + dz * fraction];
        if self.terrain.clear(candidate) {
            pos = candidate;
        }
        if !climbing && pos[1] > floor && self.velocity == 0. && dist <= 0.45 {
            self.velocity = -0.0784;
        }
        if !climbing
            && pos[1] <= floor
            && self.velocity <= 0.
            && (dist <= 0.65
                || self
                    .terrain
                    .stand([pos[0].floor() as i32, y, pos[2].floor() as i32]))
        {
            pos[1] = floor;
            self.velocity = 0.;
        }
        if !self.terrain.clear(pos) {
            self.reset();
            return None;
        }
        if pos == [p.x, p.y, p.z] && (dist > 0.001 || (pos[1] - floor).abs() > 0.001) {
            self.stalled_ticks = self.stalled_ticks.saturating_add(1);
            if self.stalled_ticks >= 14 {
                self.reset();
                self.cooldown = 4;
            }
            return None;
        }
        self.stalled_ticks = 0;
        [p.x, p.y, p.z] = pos;
        if (p.x - x as f64 - 0.5).hypot(p.z - z as f64 - 0.5) < 0.001 && (p.y - floor).abs() < 0.001
        {
            p.y = floor;
            self.step = None;
            self.velocity = 0.;
        }
        Some(MovePlayerPosRot {
            x: p.x,
            y: p.y,
            z: p.z,
            yaw: p.yaw,
            pitch: p.pitch,
            flags: u8::from(self.velocity == 0.),
        })
    }
}

impl Follow {
    pub fn observe(
        &mut self,
        packet: horizon_protocol::packets::play::Clientbound,
    ) -> crate::Result<()> {
        use horizon_protocol::packets::play::{self, Clientbound as In};
        match packet {
            In::LevelChunkWithLight(p) => self.terrain.chunk(&p)?,
            In::ForgetLevelChunk(p) => self.terrain.forget(p.pos),
            In::BlockUpdate(p) => self.terrain.update(p.pos, p.state),
            In::SectionBlocksUpdate(p) => {
                let [x, y, z] = p.section.map(|v| v * 16);
                for change in p.changes {
                    let local = |shift: i64| ((change >> shift) & 15) as i32;
                    self.terrain.update(
                        [x + local(8), y + local(0), z + local(4)],
                        (change >> 12) as i32,
                    );
                }
            }
            In::MoveEntityPos(play::MoveEntityPos(m))
            | In::MoveEntityPosRot(play::MoveEntityPosRot(m)) => {
                if let Some((id, pos)) = &mut self.tracked
                    && *id == m.id
                    && let Some(d) = m.delta
                {
                    *pos = d.end(*pos);
                }
            }
            In::EntityPositionSync(p) => {
                if let Some((id, pos)) = &mut self.tracked
                    && *id == p.id
                {
                    *pos = p.path.end();
                }
            }
            In::TeleportEntity(p) => {
                if let Some((id, pos)) = &mut self.tracked
                    && *id == p.id
                {
                    for (i, v) in pos.iter_mut().enumerate() {
                        *v = p.position[i] + if p.relatives & (1 << i) != 0 { *v } else { 0. };
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}
