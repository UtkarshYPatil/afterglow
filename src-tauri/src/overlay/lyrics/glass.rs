//! One quiet line on a translucent panel, filling in as it is sung.

use windows::{
    Win32::Graphics::{Direct2D::Common::D2D_RECT_F, DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD},
    core::Result,
};

use super::{CROSSFADE, Font, Frame, Ink, Look, ease_out, mix, progress, smooth};
use crate::overlay::ink::{Rgb, WHITE};

const FONT_SIZE: f32 = 34.0;
const WAITING_ALPHA: f32 = 0.48;
const PANEL: Rgb = [0.055, 0.055, 0.08];
const PANEL_ALPHA: f32 = 0.82;
/// How much of the album's colors shows in the panel and its edge.
const PANEL_TINT: f32 = 0.14;

pub struct Glass {
    font: Font,
}

impl Glass {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, FONT_SIZE * scale)?,
        })
    }

    fn draw_panel(&self, frame: &Frame) {
        let Some(visit) = frame.visits.last() else {
            return;
        };
        let Some(block) = frame.blocks.get(&visit.line) else {
            return;
        };
        let mut size = [block.width, block.height];
        let mut alpha = frame.level * visit.staying();
        if let [previous, _] = frame.visits
            && let Some(previous) = frame.blocks.get(&previous.line)
        {
            // Grows or shrinks from the line it replaces.
            let share = ease_out(visit.age / CROSSFADE);
            size = [
                previous.width + (size[0] - previous.width) * share,
                previous.height + (size[1] - previous.height) * share,
            ];
        }
        if frame.visits.len() == 1 {
            alpha *= visit.entering();
        }
        let em = self.font.size;
        let [width, height] = [size[0] + 1.8 * em, size[1] + 0.9 * em];
        let middle = [frame.size[0] / 2.0, self.middle(frame)];
        let area = D2D_RECT_F {
            left: middle[0] - width / 2.0,
            top: middle[1] - height / 2.0,
            right: middle[0] + width / 2.0,
            bottom: middle[1] + height / 2.0,
        };
        let radius = 0.75 * em;
        let tint = mix(frame.accents[0], frame.accents[1], 0.5);
        frame.ink.fill_box(
            area,
            radius,
            mix(PANEL, tint, PANEL_TINT),
            PANEL_ALPHA * alpha,
        );
        frame.ink.outline_box(
            area,
            radius,
            mix(WHITE, tint, 0.45),
            0.28 * alpha,
            frame.scale,
        );
    }

    fn middle(&self, frame: &Frame) -> f32 {
        frame.size[1] * 0.74
    }
}

impl Look for Glass {
    fn font(&self) -> &Font {
        &self.font
    }

    fn max_width(&self) -> f32 {
        0.66
    }

    fn draw(&self, frame: &Frame) {
        self.draw_panel(frame);
        for visit in frame.visits {
            let Some(block) = frame.blocks.get(&visit.line) else {
                continue;
            };
            // The old line leaves before the new one arrives, as they share one spot.
            let entering = smooth((visit.age - 0.08) / 0.2);
            let alpha = entering * smooth((visit.left - 0.1) / 0.15) * frame.level;
            let left = ((frame.size[0] - block.width) / 2.0).round();
            let slide = (1.0 - entering) * 0.2 * self.font.size;
            let top = self.middle(frame) - block.height / 2.0 + slide;
            for (word, placed) in frame.lines[visit.line].words.iter().zip(&block.words) {
                let pose = placed.at(left, top, 1.0);
                let sung = progress(word, frame.time);
                frame
                    .ink
                    .draw_part(&placed.sprite, pose, WHITE, alpha, 0.0, sung);
                frame.ink.draw_part(
                    &placed.sprite,
                    pose,
                    WHITE,
                    alpha * WAITING_ALPHA,
                    sung,
                    1.0,
                );
            }
        }
    }
}
