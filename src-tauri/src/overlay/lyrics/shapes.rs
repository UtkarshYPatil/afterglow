//! Drawings made of dots. Lengths are relative to the font size, and y points down.

use std::f32::consts::{PI, TAU};

use super::{scatter, smooth};

/// A place in a shape and how bright it is there.
#[derive(Clone, Copy)]
pub struct Spot {
    pub at: [f32; 2],
    pub light: f32,
}

pub const RECORD_RADIUS: f32 = 3.9;
const RECORD_SPACING: f32 = 0.078;

/// The middle of the rose's bloom, from the middle of the whole flower, and its lowest point.
pub const BLOOM: [f32; 2] = [0.0, -2.3];
pub const ROOT: [f32; 2] = [0.5, 5.0];
const ROSE_SPACING: f32 = 0.072;

/// A vinyl record: grooves in a few bands around a label.
pub fn record() -> Vec<Spot> {
    let mut spots = Vec::new();
    let rings = (RECORD_RADIUS / RECORD_SPACING) as usize;
    for ring in 1..=rings {
        let radius = ring as f32 * RECORD_SPACING;
        let share = radius / RECORD_RADIUS;
        let light = match share {
            // The hole, then the label with its edge.
            ..0.05 => continue,
            0.05..0.07 => 0.8,
            0.07..0.27 => 0.16,
            0.27..0.3 => 0.75,
            0.3..0.35 => continue,
            0.98.. => 0.6,
            // Songs are set apart by thin gaps.
            _ if (share * 9.0).fract() < 0.1 => 0.1,
            _ => 0.4,
        };
        let count = (TAU * radius / RECORD_SPACING) as usize;
        for i in 0..count {
            let chance = scatter(ring, 2 * i);
            let angle = TAU * (i as f32 + 0.5 * chance) / count as f32;
            // Something like print on the label, or it would not be seen to turn.
            let printed = (0.13..0.22).contains(&share) && (angle * 1.5).sin() > 0.55;
            let light = if printed { 0.8 } else { light };
            let (sin, cos) = angle.sin_cos();
            spots.push(Spot {
                at: [radius * cos, radius * sin],
                light: light * (0.6 + 0.8 * scatter(ring, 2 * i + 1)),
            });
        }
    }
    spots
}

/// A rose on its stem, seen from the front and a little from above.
pub fn rose() -> Vec<Spot> {
    let (columns, rows) = (6.8 / ROSE_SPACING, 10.4 / ROSE_SPACING);
    let mut spots = Vec::new();
    for row in 0..rows as usize {
        for column in 0..columns as usize {
            let stray = |n: usize| 0.35 * (scatter(row, 2 * column + n) - 0.5);
            let at = [
                (column as f32 - columns / 2.0 + stray(0)) * ROSE_SPACING,
                (row as f32 - rows / 2.0 + stray(1)) * ROSE_SPACING,
            ];
            let light = bloom(at)
                .or_else(|| LEAVES.iter().find_map(|leaf| leaf.light(at)))
                .or_else(|| stem(at));
            if let Some(light) = light {
                let light = 1.15 * light;
                spots.push(Spot { at, light });
            }
        }
    }
    spots
}

struct Petal {
    middle: [f32; 2],
    size: [f32; 2],
    /// In radians.
    turn: f32,
    /// How much of its light is on the upper edge.
    lip: f32,
}

const fn petal(x: f32, y: f32, width: f32, height: f32, turn: f32, lip: f32) -> Petal {
    Petal {
        middle: [x, y],
        size: [width, height],
        turn,
        lip,
    }
}

/// Around the middle of the bloom. Later ones lie on top.
const PETALS: [Petal; 15] = [
    // Behind the heart.
    petal(-1.05, -0.8, 1.15, 1.35, -0.4, 0.2),
    petal(1.12, -0.72, 1.15, 1.35, 0.4, 0.2),
    petal(0.05, -1.25, 1.25, 1.15, 0.0, 0.2),
    petal(-0.5, -1.0, 0.98, 1.1, 0.35, 0.3),
    petal(0.58, -0.95, 0.98, 1.1, -0.35, 0.3),
    // The heart, rolled up.
    petal(0.02, -0.9, 0.92, 0.92, 0.2, 0.35),
    petal(0.1, -0.96, 0.72, 0.72, 0.9, 0.35),
    petal(-0.04, -1.02, 0.54, 0.52, -0.5, 0.35),
    petal(0.06, -1.05, 0.37, 0.34, 0.7, 0.35),
    petal(0.01, -1.08, 0.2, 0.17, 0.0, 0.35),
    // In front of it.
    petal(-1.18, 0.25, 1.2, 1.2, 0.6, 0.8),
    petal(1.22, 0.32, 1.2, 1.2, -0.6, 0.8),
    petal(-0.15, 0.35, 1.25, 1.05, 0.12, 0.9),
    petal(0.72, 0.72, 1.15, 1.2, -0.5, 1.0),
    petal(-0.5, 0.85, 1.3, 1.2, 0.38, 1.0),
];

fn bloom([x, y]: [f32; 2]) -> Option<f32> {
    let at = [x - BLOOM[0], y - BLOOM[1]];
    PETALS.iter().rev().find_map(|petal| petal.light(at))
}

impl Petal {
    /// Dark inside, and bright toward the rim.
    fn light(&self, [x, y]: [f32; 2]) -> Option<f32> {
        let (dx, dy) = (x - self.middle[0], y - self.middle[1]);
        let (sin, cos) = self.turn.sin_cos();
        let across = (dx * cos + dy * sin) / self.size[0];
        let down = (dy * cos - dx * sin) / self.size[1];
        // Not quite round.
        let wave = (4.0 * down.atan2(across) + 5.0 * self.middle[0]).sin();
        let out = across.hypot(down) * (1.0 + 0.03 * wave);
        if out >= 1.0 {
            return None;
        }
        let upper = (1.0 - down / out.max(0.01)) / 2.0;
        let lit = (1.0 - self.lip) * (0.55 - 0.3 * across) + self.lip * upper;
        let rim = (-((1.0 - out) / 0.075).powi(2)).exp();
        let inside = 0.5 * smooth((out - 0.25) / 0.7) * (0.35 + 0.65 * lit);
        Some((0.1 + inside + 0.75 * rim * (0.25 + 0.75 * lit)).min(1.0))
    }
}

/// An almond with veins, from where it grows to its tip.
struct Leaf {
    from: [f32; 2],
    to: [f32; 2],
    width: f32,
}

const LEAVES: [Leaf; 6] = [
    Leaf {
        from: [0.12, 2.35],
        to: [-2.3, 1.1],
        width: 0.52,
    },
    Leaf {
        from: [0.2, 3.0],
        to: [2.6, 1.55],
        width: 0.52,
    },
    // Small ones under the bloom.
    Leaf {
        from: [0.0, -0.55],
        to: [-1.35, 0.1],
        width: 0.24,
    },
    Leaf {
        from: [0.0, -0.55],
        to: [1.35, 0.12],
        width: 0.24,
    },
    Leaf {
        from: [0.0, -0.5],
        to: [-0.5, 0.55],
        width: 0.24,
    },
    Leaf {
        from: [0.05, -0.5],
        to: [0.6, 0.5],
        width: 0.24,
    },
];

impl Leaf {
    fn light(&self, [x, y]: [f32; 2]) -> Option<f32> {
        let [dx, dy] = [self.to[0] - self.from[0], self.to[1] - self.from[1]];
        let length = dx.hypot(dy);
        let (px, py) = (x - self.from[0], y - self.from[1]);
        let along = (px * dx + py * dy) / (length * length);
        let aside = ((py * dx - px * dy) / length).abs();
        if !(0.0..1.0).contains(&along) {
            return None;
        }
        let out = aside / (self.width * (PI * along.powf(0.8)).sin()).max(0.01);
        let vein = (7.0 * along - 1.6 * aside).rem_euclid(1.0) < 0.16;
        match out {
            1.0.. => None,
            _ if aside < 0.04 => Some(0.85),
            _ if vein => Some(0.65),
            _ => Some(0.25 + 0.4 * out * out),
        }
    }
}

fn stem([x, y]: [f32; 2]) -> Option<f32> {
    let share = (y + 0.4) / (ROOT[1] + 0.4);
    let middle = ROOT[0] * share * share + 0.1 * (3.0 * share).sin();
    let across = (x - middle) / 0.12;
    ((0.0..1.0).contains(&share) && across.abs() < 1.0).then_some(0.6 - 0.3 * across)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_have_thousands_of_dots_where_they_belong() {
        let record = record();
        assert!((4000..9000).contains(&record.len()), "{}", record.len());
        let radius = |spot: &Spot| spot.at[0].hypot(spot.at[1]);
        assert!(record.iter().all(|s| radius(s) <= RECORD_RADIUS + 0.01));
        let rose = rose();
        assert!((3000..9000).contains(&rose.len()), "{}", rose.len());
        for spot in record.iter().chain(&rose) {
            assert!((0.0..=1.2).contains(&spot.light), "{}", spot.light);
            assert!(spot.at.iter().all(|v| v.abs() < 5.4));
        }
    }
}
