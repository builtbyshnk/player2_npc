//! Digging uses the same server-checked start, abort and finish packets as a player.
use horizon_protocol::packets::play::{
    AcceptTeleportation, MovePlayerRot, PlayerAction, Serverbound,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dig {
    pub pos: [i32; 3],
    pub face: u8,
    pub ticks: u16,
}
impl Dig {
    pub fn parse(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        if words.next()? != "dig" {
            return None;
        }
        let mut pos = [0i32; 3];
        for n in &mut pos {
            *n = words.next()?.parse().ok()?;
        }
        let face = words.next()?.parse().ok()?;
        let ticks = words.next()?.parse().ok()?;
        (words.next().is_none() && face < 6 && (1..=200).contains(&ticks)).then_some(Self {
            pos,
            face,
            ticks,
        })
    }
}

#[derive(Default)]
pub struct Miner {
    current: Option<Dig>,
    elapsed: u16,
    sequence: i32,
}
impl Miner {
    fn action(&mut self, d: Dig, action: i32) -> Serverbound {
        self.sequence = self.sequence.wrapping_add(1);
        Serverbound::PlayerAction(PlayerAction {
            action,
            pos: d.pos,
            direction: d.face,
            sequence: self.sequence,
        })
    }
    pub fn tick(&mut self, p: &mut AcceptTeleportation, request: Option<Dig>) -> Vec<Serverbound> {
        let mut out = Vec::new();
        if request != self.current {
            if let Some(old) = self.current.take()
                && self.elapsed < old.ticks
            {
                out.push(self.action(old, 2));
            }
            self.elapsed = 0;
            if let Some(d) = request {
                let [x, y, z] = d.pos.map(|n| f64::from(n) + 0.5);
                let (dx, dy, dz) = (x - p.x, y - p.y - 1.62, z - p.z);
                if dx.hypot(dz).hypot(dy) > 4.5 {
                    return out;
                }
                p.yaw = (-dx).atan2(dz).to_degrees() as f32;
                p.pitch = (-dy).atan2(dx.hypot(dz)).to_degrees() as f32;
                out.push(Serverbound::MovePlayerRot(MovePlayerRot {
                    yaw: p.yaw,
                    pitch: p.pitch,
                    flags: 1,
                }));
                out.push(self.action(d, 0));
                self.current = Some(d);
            }
        } else if let Some(d) = self.current
            && self.elapsed < d.ticks
        {
            self.elapsed += 1;
            if self.elapsed == d.ticks {
                out.push(self.action(d, 3));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turns_starts_finishes_once_and_aborts_interrupted_work() {
        let mut p = AcceptTeleportation {
            id: 1,
            x: 0.5,
            y: 64.,
            z: 0.5,
            yaw: 0.,
            pitch: 0.,
        };
        let mut m = Miner::default();
        let task = Dig::parse("dig 1 64 0 4 2");
        assert!(matches!(
            m.tick(&mut p, task).as_slice(),
            [
                Serverbound::MovePlayerRot(_),
                Serverbound::PlayerAction(PlayerAction { action: 0, .. })
            ]
        ));
        assert!(m.tick(&mut p, task).is_empty());
        assert!(matches!(
            m.tick(&mut p, task).as_slice(),
            [Serverbound::PlayerAction(PlayerAction { action: 3, .. })]
        ));
        assert!(m.tick(&mut p, task).is_empty());
        assert!(m.tick(&mut p, None).is_empty());
        m.tick(&mut p, task);
        assert!(matches!(
            m.tick(&mut p, None).as_slice(),
            [Serverbound::PlayerAction(PlayerAction { action: 2, .. })]
        ));
        assert!(m.tick(&mut p, Dig::parse("dig 14 64 0 4 2")).is_empty());
        assert!(Dig::parse("dig 1 2 3 6 0").is_none());
    }
}
