//! Draws every style into picture files, to look at without playing a song.

use std::{env, fs, path::Path};

use image::{Rgba, RgbaImage, imageops};
use windows::Win32::Graphics::Direct3D11::*;

use super::*;
use crate::{lyrics::is_unspaced, overlay::gpu::Gpu};

const SCREEN: [u32; 2] = [1920, 1200];
const COLUMNS: u32 = 6;
const FRAMES: u32 = 30;
/// How much of the screen's width and height to show of styles that stay in its middle.
const MIDDLE: f32 = 0.6;
const CELL: [u32; 2] = [330, 206];
const BLUE: [f32; 3] = [28.0, 80.0, 125.0];
const COLORS: [Color; 2] = [[0.05, 0.25, 0.75], [0.8, 0.1, 0.3]];

/// Lines of (word, seconds until the next one).
const LINES: [&[(&str, f32)]; 5] = [
    &[
        ("Every", 0.4),
        ("river", 0.23),
        ("in", 0.12),
        ("the", 0.17),
        ("valley", 0.2),
        ("turns", 0.22),
        ("gold", 0.6),
    ],
    &[
        ("Lanterns", 0.35),
        ("float", 0.25),
        ("when", 0.2),
        ("you", 0.15),
        ("whisper", 0.45),
        ("low", 0.5),
    ],
    &[("Stay", 0.5), ("with", 0.3), ("me", 0.8)],
    // Written without spaces, and from right to left.
    &[
        ("星", 0.2),
        ("が", 0.2),
        ("降", 0.2),
        ("る", 0.2),
        ("夜", 0.5),
    ],
    &[("يا", 0.3), ("قمر", 0.4), ("الليل", 0.6)],
];

fn song() -> Arc<Lyrics> {
    let mut at = 1.0;
    let lines = LINES.iter().map(|line| {
        let start = at;
        let words = line
            .iter()
            .map(|(text, seconds)| {
                let start = at;
                at += seconds;
                Word {
                    text: (*text).into(),
                    start,
                    end: at,
                    space_after: !text.contains(is_unspaced),
                }
            })
            .collect();
        Line {
            start,
            end: at,
            words,
        }
    });
    Arc::new(Lyrics {
        lines: lines.collect(),
    })
}

/// PREVIEW="1.3 2.0" looks closer at part of the song.
#[test]
#[ignore = "writes pictures to target/previews"]
fn draws_every_style() {
    let range: Vec<f32> = env::var("PREVIEW")
        .unwrap_or("0.8 8.0".into())
        .split(' ')
        .map(|s| s.parse().unwrap())
        .collect();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/previews");
    fs::create_dir_all(&folder).unwrap();
    let tools = Tools::new().unwrap();
    let lyrics = song();
    for style in [
        Style::Ship,
        Style::Fisheye,
        Style::Typewriter,
        Style::Glass,
        Style::Constellation,
        Style::Wall,
    ] {
        let surface = Surface::new(&tools.gpu, [0, 0], SCREEN).unwrap();
        let mut layer = LyricsLayer::new(&tools, surface, 1.25).unwrap();
        let show = |layer: &mut LyricsLayer, time: f32, step: f32| {
            let lyrics = lyrics.clone();
            let song = Song { lyrics, time };
            layer.update(&tools.ink, Some((style, song)), step).unwrap();
            layer.paint(&tools, COLORS).unwrap();
        };
        // Fade in first.
        (0..3).for_each(|_| show(&mut layer, range[0], 10.0));
        let fills_screen = layer.look.as_ref().is_some_and(|(_, l)| l.fills_screen());
        let shown = if fills_screen { MIDDLE } else { 1.0 };
        let mut sheet = RgbaImage::new(COLUMNS * CELL[0], CELL[1] * FRAMES.div_ceil(COLUMNS));
        for i in 0..FRAMES {
            let share = i as f32 / (FRAMES - 1) as f32;
            show(&mut layer, range[0] + (range[1] - range[0]) * share, 0.01);
            let background = if i < FRAMES / 2 { BLUE } else { [255.0; 3] };
            let picture = screenshot(
                &tools.gpu,
                &layer.canvas.surface,
                CELL.map(|v| v - 2),
                shown,
                background,
            );
            let (x, y) = (i % COLUMNS * CELL[0], i / COLUMNS * CELL[1]);
            imageops::replace(&mut sheet, &picture, x.into(), y.into());
        }
        let name = serde_json::to_string(&style).unwrap();
        let name = folder.join(format!("{}.png", name.trim_matches('"')));
        sheet.save(name).unwrap();
    }
}

/// The middle of what the surface shows, made smaller, on a background of this color.
fn screenshot(
    gpu: &Gpu,
    surface: &Surface,
    [width, height]: [u32; 2],
    shown: f32,
    below: [f32; 3],
) -> RgbaImage {
    let texture: ID3D11Texture2D = surface.buffer().unwrap();
    let (mut desc, mut copy) = (D3D11_TEXTURE2D_DESC::default(), None);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let pixels = unsafe {
        texture.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut copy))
            .unwrap();
        let copy = copy.unwrap();
        gpu.context.CopyResource(&copy, &texture);
        gpu.context
            .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
        let bytes = (mapped.RowPitch * desc.Height) as usize;
        // SAFETY: Windows mapped this many bytes, and they are copied before being unmapped.
        let pixels = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), bytes).to_vec();
        gpu.context.Unmap(&copy, 0);
        pixels
    };
    let all = RgbaImage::from_raw(mapped.RowPitch / 4, desc.Height, pixels).unwrap();
    let part = [desc.Width, desc.Height].map(|v| (v as f32 * shown) as u32);
    let [left, top] = [(desc.Width - part[0]) / 2, (desc.Height - part[1]) / 2];
    let screen = imageops::crop_imm(&all, left, top, part[0], part[1]);
    let mut small = imageops::thumbnail(&*screen, width, height);
    for pixel in small.pixels_mut() {
        // Windows stores blue first.
        let Rgba([b, g, r, a]) = *pixel;
        let over =
            |color: u8, below: f32| (f32::from(color) + below * f32::from(255 - a) / 255.0) as u8;
        *pixel = Rgba([over(r, below[0]), over(g, below[1]), over(b, below[2]), 255]);
    }
    small
}
