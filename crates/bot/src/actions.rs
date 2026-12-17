//! High-level player actions (block placement, item use, entity attack) over real packets.
use horizon_protocol::packets::{
    Empty,
    play::{
        AcceptTeleportation, Attack, MovePlayerRot, Serverbound, SetCarriedItem, UseItem, UseItemOn,
    },
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActionCmd {
    Place {
        slot: i16,
        pos: [i32; 3],
        face: i32,
    },
    UseOn {
        slot: Option<i16>,
        pos: [i32; 3],
        face: i32,
    },
    UseItem {
        slot: i16,
    },
    AttackEntity {
        id: i32,
        target: [f64; 3],
    },
    SelectSlot {
        slot: i16,
    },
}

impl ActionCmd {
    pub fn parse(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        let kind = words.next()?;
        match kind {
            "place" => {
                let slot: i16 = words.next()?.parse().ok()?;
                let x: i32 = words.next()?.parse().ok()?;
                let y: i32 = words.next()?.parse().ok()?;
                let z: i32 = words.next()?.parse().ok()?;
                let face: i32 = words.next()?.parse().ok()?;
                (words.next().is_none() && (0..9).contains(&slot) && (0..6).contains(&face))
                    .then_some(Self::Place {
                        slot,
                        pos: [x, y, z],
                        face,
                    })
            }
            "use_on" => {
                let raw_slot: i16 = words.next()?.parse().ok()?;
                let x: i32 = words.next()?.parse().ok()?;
                let y: i32 = words.next()?.parse().ok()?;
                let z: i32 = words.next()?.parse().ok()?;
                let face: i32 = words.next()?.parse().ok()?;
                let slot = if raw_slot < 0 {
                    None
                } else if (0..9).contains(&raw_slot) {
                    Some(raw_slot)
                } else {
                    return None;
                };
                (words.next().is_none() && (0..6).contains(&face)).then_some(Self::UseOn {
                    slot,
                    pos: [x, y, z],
                    face,
                })
            }
            "use_item" => {
                let slot: i16 = words.next()?.parse().ok()?;
                (words.next().is_none() && (0..9).contains(&slot))
                    .then_some(Self::UseItem { slot })
            }
            "attack" => {
                let id: i32 = words.next()?.parse().ok()?;
                let x: f64 = words.next()?.parse().ok()?;
                let y: f64 = words.next()?.parse().ok()?;
                let z: f64 = words.next()?.parse().ok()?;
                (words.next().is_none()
                    && x.is_finite()
                    && y.is_finite()
                    && z.is_finite()
                    && x.abs() <= 30_000_000.
                    && z.abs() <= 30_000_000.)
                    .then_some(Self::AttackEntity {
                        id,
                        target: [x, y, z],
                    })
            }
            "slot" => {
                let slot: i16 = words.next()?.parse().ok()?;
                (words.next().is_none() && (0..9).contains(&slot))
                    .then_some(Self::SelectSlot { slot })
            }
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Performer {
    sequence: i32,
}

impl Performer {
    fn next_seq(&mut self) -> i32 {
        self.sequence = self.sequence.wrapping_add(1);
        self.sequence
    }

    pub fn execute(&mut self, p: &mut AcceptTeleportation, cmd: ActionCmd) -> Vec<Serverbound> {
        let mut out = Vec::new();
        match cmd {
            ActionCmd::SelectSlot { slot } => {
                out.push(Serverbound::SetCarriedItem(SetCarriedItem { slot }));
            }
            ActionCmd::UseItem { slot } => {
                out.push(Serverbound::SetCarriedItem(SetCarriedItem { slot }));
                let sequence = self.next_seq();
                out.push(Serverbound::UseItem(UseItem {
                    hand: 0,
                    sequence,
                    yaw: p.yaw,
                    pitch: p.pitch,
                }));
            }
            ActionCmd::Place { slot, pos, face } => {
                out.push(Serverbound::SetCarriedItem(SetCarriedItem { slot }));
                aim_at(
                    p,
                    [
                        f64::from(pos[0]) + 0.5,
                        f64::from(pos[1]) + 0.5,
                        f64::from(pos[2]) + 0.5,
                    ],
                );
                out.push(Serverbound::MovePlayerRot(MovePlayerRot {
                    yaw: p.yaw,
                    pitch: p.pitch,
                    flags: 1,
                }));
                let sequence = self.next_seq();
                out.push(Serverbound::UseItemOn(UseItemOn {
                    hand: 0,
                    pos,
                    face,
                    cursor: [0.5, 0.5, 0.5],
                    inside: false,
                    world_border: false,
                    sequence,
                }));
                out.push(Serverbound::Punch(Empty));
            }
            ActionCmd::UseOn { slot, pos, face } => {
                if let Some(slot) = slot {
                    out.push(Serverbound::SetCarriedItem(SetCarriedItem { slot }));
                }
                aim_at(
                    p,
                    [
                        f64::from(pos[0]) + 0.5,
                        f64::from(pos[1]) + 0.5,
                        f64::from(pos[2]) + 0.5,
                    ],
                );
                out.push(Serverbound::MovePlayerRot(MovePlayerRot {
                    yaw: p.yaw,
                    pitch: p.pitch,
                    flags: 1,
                }));
                let sequence = self.next_seq();
                out.push(Serverbound::UseItemOn(UseItemOn {
                    hand: 0,
                    pos,
                    face,
                    cursor: [0.5, 0.5, 0.5],
                    inside: false,
                    world_border: false,
                    sequence,
                }));
                out.push(Serverbound::Punch(Empty));
            }
            ActionCmd::AttackEntity { id, target } => {
                aim_at(p, target);
                out.push(Serverbound::MovePlayerRot(MovePlayerRot {
                    yaw: p.yaw,
                    pitch: p.pitch,
                    flags: 1,
                }));
                out.push(Serverbound::Attack(Attack { id }));
                out.push(Serverbound::Punch(Empty));
            }
        }
        out
    }
}

fn aim_at(p: &mut AcceptTeleportation, [tx, ty, tz]: [f64; 3]) {
    let (dx, dy, dz) = (tx - p.x, ty - (p.y + 1.62), tz - p.z);
    let horiz = dx.hypot(dz).max(1e-6);
    p.yaw = (-dx).atan2(dz).to_degrees() as f32;
    p.pitch = (-dy).atan2(horiz).to_degrees() as f32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_emits_place_use_and_attack_packets() {
        let mut pose = AcceptTeleportation {
            id: 1,
            x: 0.5,
            y: 64.0,
            z: 0.5,
            yaw: 0.0,
            pitch: 0.0,
        };
        let mut perf = Performer::default();

        let place = ActionCmd::parse("place 2 1 63 0 1").unwrap();
        let packets = perf.execute(&mut pose, place);
        assert!(matches!(
            packets.as_slice(),
            [
                Serverbound::SetCarriedItem(SetCarriedItem { slot: 2 }),
                Serverbound::MovePlayerRot(_),
                Serverbound::UseItemOn(UseItemOn {
                    pos: [1, 63, 0],
                    face: 1,
                    ..
                }),
                Serverbound::Punch(_)
            ]
        ));

        let attack = ActionCmd::parse("attack 42 2.5 64.0 0.5").unwrap();
        let packets = perf.execute(&mut pose, attack);
        assert!(matches!(
            packets.as_slice(),
            [
                Serverbound::MovePlayerRot(_),
                Serverbound::Attack(Attack { id: 42 }),
                Serverbound::Punch(_)
            ]
        ));

        assert!(ActionCmd::parse("place 9 0 0 0 1").is_none());
        assert!(ActionCmd::parse("attack 1 NaN 0 0").is_none());
    }
}
