//! Motion of the trigger faces and rear paddles. The hinge stays on the
//! measured seam. The contact edge moves down into the grip, away from
//! the centreline of the controller. Only the photograph is transformed.
//! Input thresholds and the reported travel remain independent of the view.
use super::{REAR, SHAPES, XY};
use crate::ui::{Paddles, Position};

pub(super) const SKIRT_BASE: f32 = 103.;

#[derive(Clone, Copy)]
pub(super) struct Lever {
    top: f32,
    reach: f32,
    side: f32,
    pub(super) trigger: bool,
}

impl Lever {
    pub(super) fn new(id: usize, depth: f32) -> Option<Self> {
        if !depth.is_finite() || depth <= 0. {
            return None;
        }
        let depth = depth.min(1.);
        match id {
            15..=18 => {
                let (s, c) = (0.165 * depth).sin_cos();
                Some(Self {
                    top: if id <= 16 { 217. } else { 296. },
                    reach: c + 0.42 * s,
                    side: if matches!(id, 15 | 17) {
                        -0.46 * s
                    } else {
                        0.46 * s
                    },
                    trigger: false,
                })
            }
            22..=25 => {
                let (s, c) = (0.315 * depth).sin_cos();
                Some(Self {
                    top: 46.3,
                    reach: c + 1.44 * s,
                    side: 0.,
                    trigger: true,
                })
            }
            _ => None,
        }
    }

    fn hinge(self, x: f32) -> f32 {
        if !self.trigger {
            return self.top;
        }
        let d = x.min(800. - x) - 247.;
        self.top + 0.0038 * d * d
    }

    pub(super) fn project(self, (x, y): XY) -> XY {
        let arm = (y - self.hinge(x)).max(0.);
        (x + self.side * arm, y + (self.reach - 1.) * arm)
    }

    pub(super) fn source(self, x: f32, y: f32) -> XY {
        let arm = (y - self.hinge(x)).max(0.) / self.reach;
        (x - self.side * arm, y - (self.reach - 1.) * arm)
    }

    // The glossy skirt below the trigger foreshortens as its upper edge
    // descends. Keep the bumper above it and the housing below it fixed.
    pub(super) fn skirt(self, x: f32, y: f32) -> Option<(f32, f32)> {
        let x = x.min(800. - x);
        if !self.trigger || !(186.0..270.).contains(&x) {
            return None;
        }
        let d = (240. - x).max(0.);
        let lip = 67. + 0.0057 * d * d;
        let tip = self.project((x, lip)).1;
        let floor = 102. - 0.003 * (x - 221.) * (x - 221.);
        if !(tip..floor).contains(&y) {
            return None;
        }
        let t = (y - tip) / (floor - tip);
        let edge = (x - 186. - 6. * t).min(270. - 15. * t - x);
        Some((lip + t * (floor - lip), (edge / 6.).clamp(0., 1.)))
    }
}

// A projected tip can fall outside the resting outline. Check the moving
// surface before falling back to the stationary socket and its click margin.
pub(super) fn hit(
    x: f32,
    y: f32,
    left: &Position,
    right: &Position,
    paddles: Paddles,
) -> Option<i32> {
    SHAPES.with(|sides| {
        for (i, &(id, _, _)) in REAR.iter().enumerate() {
            let depth = match id {
                15 => paddles.r4,
                16 => paddles.l4,
                17 => paddles.r5,
                18 => paddles.l5,
                22 if left.active && left.dx >= 8 => left.dx as f32 * 0.01,
                23 if right.active && right.dx >= 8 => right.dx as f32 * 0.01,
                _ => continue,
            };
            let Some(lever) = Lever::new(id, depth) else {
                continue;
            };
            let (u, v) = lever.source(x, y);
            if sides[0][i].distance(u, v) <= 0. {
                return Some(i as i32);
            }
        }
        None
    })
}

#[cfg(test)]
mod tests;
