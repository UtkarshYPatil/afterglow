//! Draws every style into picture files, to look at without playing a song.

use std::{env, fs, path::Path};

use image::{Rgb as Pixel, RgbImage, Rgba, RgbaImage, imageops};
use windows::Win32::Graphics::Direct3D11::*;

use super::*;
use crate::{lyrics::is_unspaced, overlay::gpu::Gpu};

const SCREEN: [u32; 2] = [1920, 1200];
const COLUMNS: u32 = 6;
const FRAMES: u32 = 30;
/// How much of the screen's width and height to show of styles that stay in its middle.
const MIDDLE: f32 = 0.7;
const CELL: [u32; 2] = [330, 206];
const BLUE: [f32; 3] = [28.0, 80.0, 125.0];
const COLORS: [Color; 2] = [[0.05, 0.25, 0.75], [0.8, 0.1, 0.3]];

const STYLES: [Style; 18] = [
    Style::Ship,
    Style::Fisheye,
    Style::Visual,
    Style::FisheyeVisual,
    Style::Butter,
    Style::SlotMachine,
    Style::Silk,
    Style::Codestyle,
    Style::CodestyleVisual,
    Style::Wall,
    Style::Constellation,
    Style::Branches,
    Style::Web,
    Style::NativeDesign,
    Style::Record,
    Style::MagneticRose,
    Style::Glass,
    Style::Pill,
];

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
    &[("Dance", 0.5), ("under", 0.3), ("rain", 0.8)],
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

fn plain(style: Style) -> Choice {
    Choice {
        style,
        size: 1.0,
        font: None,
    }
}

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

/// A sun over the sea.
fn cover() -> Arc<RgbImage> {
    Arc::new(RgbImage::from_fn(160, 160, |x, y| {
        let from_sun = (x as f32 - 80.0).hypot(y as f32 - 70.0);
        Pixel(match (from_sun < 34.0, y > 100) {
            (true, _) => [255, 214, 90],
            (_, true) => [24, 60, 110],
            _ => [240, 110 + (y / 2) as u8, 90],
        })
    }))
}

/// PREVIEW="1.3 2.0" looks closer at part of the song, and STYLES="silk butter" draws only those.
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
    let (lyrics, cover) = (song(), cover());
    let wanted = env::var("STYLES").unwrap_or_default();
    for style in STYLES {
        let name = serde_json::to_string(&style).unwrap();
        let name = name.trim_matches('"');
        if !wanted.is_empty() && !wanted.split(' ').any(|w| w == name) {
            continue;
        }
        let surface = Surface::new(&tools.gpu, [0, 0], SCREEN).unwrap();
        let mut layer = LyricsLayer::new(&tools, surface, [0.0; 2], 1.25).unwrap();
        let show = |layer: &mut LyricsLayer, time: f32, step: f32| {
            let lyrics = lyrics.clone();
            let cover = Some(cover.clone());
            let song = Song {
                lyrics,
                cover,
                time,
            };
            layer
                .update(&tools.ink, Some((plain(style), song)), step)
                .unwrap();
            layer.paint(&tools, COLORS).unwrap();
        };
        // Fade in first.
        (0..3).for_each(|_| show(&mut layer, range[0], 10.0));
        let fills_screen = layer.look.as_ref().is_some_and(|(_, l)| l.fills_screen());
        let in_middle = fills_screen && style != Style::Pill;
        let shown = if in_middle { MIDDLE } else { 1.0 };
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
        sheet.save(folder.join(format!("{name}.png"))).unwrap();
    }
}

/// Run with --release and --nocapture. The numbers only mean something next to each other.
#[test]
#[ignore = "prints how long each style takes to draw"]
fn times_every_style() {
    let tools = Tools::new().unwrap();
    let (lyrics, cover) = (song(), cover());
    for style in STYLES {
        let surface = Surface::new(&tools.gpu, [0, 0], [2560, 1600]).unwrap();
        let mut layer = LyricsLayer::new(&tools, surface, [0.0; 2], 1.5).unwrap();
        let mut show = |time: f32| {
            let lyrics = lyrics.clone();
            let cover = Some(cover.clone());
            let song = Song {
                lyrics,
                cover,
                time,
            };
            layer
                .update(&tools.ink, Some((plain(style), song)), 0.1)
                .unwrap();
            layer.paint(&tools, COLORS).unwrap();
        };
        // The first time around, words still have to be prepared.
        (80..200).for_each(|t| show(t as f32 / 100.0));
        let frames = 600;
        let took: Vec<f32> = (0..frames)
            .map(|i| {
                let start = std::time::Instant::now();
                show(1.0 + 5.5 * i as f32 / frames as f32);
                start.elapsed().as_secs_f32() * 1000.0
            })
            .collect();
        let mean = took.iter().sum::<f32>() / frames as f32;
        let most = took.iter().copied().fold(0.0, f32::max);
        println!("{style:?}: {mean:.3} ms a frame, {most:.1} ms at most");
    }
}

#[test]
#[ignore = "writes a picture to target/previews"]
fn draws_every_icon() {
    let tools = Tools::new().unwrap();
    let surface = Surface::new(&tools.gpu, [0, 0], SCREEN).unwrap();
    let canvas = tools.ink.canvas(&tools.gpu, surface).unwrap();
    let font = tools.ink.icon_font(80.0).unwrap();
    let icons: Vec<_> = icons::all()
        .map(|name| (name, tools.ink.icon(name, &font).unwrap()))
        .collect();
    tools.ink.paint(&canvas, [0.0; 2], || ()).unwrap();
    for (i, (name, icon)) in icons.iter().enumerate() {
        // Names that are not in the font would come out as a row of boxes.
        assert!((icon.width - font.size).abs() < 1.0, "{name}");
        let middle = [(i % 20) as f32 * 96.0 + 48.0, (i / 20) as f32 * 96.0 + 48.0];
        let place = |[x, y]: [f32; 2]| [middle[0] + x, middle[1] + y];
        tools.stage.text(icon, WHITE, 1.0, place);
    }
    tools.stage.paint(&tools.gpu, &canvas).unwrap();
    let picture = screenshot(&tools.gpu, &canvas.surface, SCREEN, 1.0, BLUE);
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/previews");
    fs::create_dir_all(&folder).unwrap();
    picture.save(folder.join("icons.png")).unwrap();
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
