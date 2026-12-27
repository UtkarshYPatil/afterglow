//! Reads album covers, and picks two glow colors from them.

use std::{
    f32::consts::{PI, TAU},
    io::Cursor,
};

use image::{ImageReader, ImageResult, Limits, RgbImage};

/// Linear RGB, 0 to 1.
pub type Color = [f32; 3];

/// Violet and coral, for songs without a cover.
pub const DEFAULT: [Color; 2] = [[0.20, 0.11, 1.0], [1.0, 0.19, 0.10]];
/// Soft white and pale blue, for black-and-white covers.
const NEUTRAL: [Color; 2] = [[0.80, 0.78, 0.74], [0.42, 0.50, 0.62]];

const SAMPLE_SIZE: u32 = 64;
/// Large enough for showing covers on high-resolution screens.
const PICTURE_SIZE: u32 = 160;
const MAX_COVER_PIXELS_PER_SIDE: u32 = 8192;
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;

const HUE_BUCKETS: usize = 36;
/// Second color must be at least this many buckets (30°) from the first.
const MIN_BUCKET_GAP: usize = 3;
/// Second color must carry at least this share of the first one's weight.
const MIN_SECOND_SHARE: f32 = 0.08;
/// Average squared colorfulness below which a cover counts as black-and-white.
const MIN_MEAN_WEIGHT: f32 = 0.0004;
/// Hue shift for the partner color when a cover has only one.
const PARTNER_SHIFT: f32 = TAU / 9.0;

/// Every glow color gets the same brightness, so dark covers still light the screen.
const GLOW_LIGHTNESS: f32 = 0.66;
const GLOW_CHROMA: (f32, f32) = (0.17, 0.26);

/// The two colors, and the middle of the cover as a small square.
pub fn from_cover(bytes: &[u8]) -> ImageResult<([Color; 2], RgbImage)> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_COVER_PIXELS_PER_SIDE);
    limits.max_image_height = Some(MAX_COVER_PIXELS_PER_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    reader.limits(limits);
    let cover = reader.decode()?;
    let sample = cover.thumbnail_exact(SAMPLE_SIZE, SAMPLE_SIZE).to_rgb8();
    let (width, height) = (cover.width(), cover.height());
    let side = width.min(height);
    let picture = cover
        .crop_imm((width - side) / 2, (height - side) / 2, side, side)
        .thumbnail_exact(PICTURE_SIZE, PICTURE_SIZE)
        .to_rgb8();
    Ok((pick(sample.pixels().map(|p| p.0)), picture))
}

/// A color picked by the user, as "#rrggbb".
pub fn from_hex(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6)?;
    // Parsing alone would let a sign through.
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let number = u32::from_str_radix(digits, 16).ok()?;
    let [_, rgb @ ..] = number.to_be_bytes();
    Some(rgb.map(|v| (f32::from(v) / 255.0).powf(2.2)))
}

/// Sums of OKLab a and b for pixels of similar hue. Weighting by squared colorfulness keeps
/// a large, nearly black or gray background from outvoting the colors people notice.
#[derive(Clone, Copy, Default)]
struct Bucket {
    weight: f32,
    a: f32,
    b: f32,
}

impl Bucket {
    fn plus(self, other: Self) -> Self {
        Self {
            weight: self.weight + other.weight,
            a: self.a + other.a,
            b: self.b + other.b,
        }
    }

    fn hue(self) -> f32 {
        self.b.atan2(self.a)
    }

    fn chroma(self) -> f32 {
        self.a.hypot(self.b) / self.weight
    }
}

fn pick(pixels: impl Iterator<Item = [u8; 3]>) -> [Color; 2] {
    let mut raw = [Bucket::default(); HUE_BUCKETS];
    let mut count = 0.0;
    for pixel in pixels {
        let [_, a, b] = to_oklab(pixel);
        let weight = a * a + b * b;
        let turn = b.atan2(a).rem_euclid(TAU) / TAU;
        let index = (turn * HUE_BUCKETS as f32) as usize % HUE_BUCKETS;
        raw[index] = raw[index].plus(Bucket {
            weight,
            a: a * weight,
            b: b * weight,
        });
        count += 1.0;
    }
    if raw.iter().map(|b| b.weight).sum::<f32>() <= MIN_MEAN_WEIGHT * count {
        return NEUTRAL;
    }

    // Merge neighbors so a color sitting on a bucket boundary isn't counted as two weak ones.
    let merged: [Bucket; HUE_BUCKETS] = std::array::from_fn(|i| {
        raw[(i + HUE_BUCKETS - 1) % HUE_BUCKETS]
            .plus(raw[i])
            .plus(raw[(i + 1) % HUE_BUCKETS])
    });
    let heaviest = |candidates: &mut dyn Iterator<Item = usize>| {
        candidates.max_by(|&x, &y| merged[x].weight.total_cmp(&merged[y].weight))
    };
    let Some(first) = heaviest(&mut (0..HUE_BUCKETS)) else {
        return NEUTRAL;
    };
    let far_from_first = |i: &usize| {
        let gap = i.abs_diff(first);
        gap.min(HUE_BUCKETS - gap) >= MIN_BUCKET_GAP
    };
    let main = merged[first];
    let second = heaviest(&mut (0..HUE_BUCKETS).filter(far_from_first))
        .map(|i| merged[i])
        .filter(|b| b.weight >= MIN_SECOND_SHARE * main.weight);
    let main_color = glow_color(main.hue(), main.chroma());
    match second {
        Some(b) => [main_color, glow_color(b.hue(), b.chroma())],
        None => [
            main_color,
            glow_color(main.hue() + PARTNER_SHIFT, main.chroma()),
        ],
    }
}

/// Adds the color halfway around the hue circle, so opposites like pink and teal
/// meet in blue instead of gray.
pub fn with_bridge([first, second]: [Color; 2]) -> [Color; 3] {
    let [la, aa, ba] = linear_to_oklab(first);
    let [lb, ab, bb] = linear_to_oklab(second);
    let (hue_a, hue_b) = (ba.atan2(aa), bb.atan2(ab));
    let shortest_turn = (hue_b - hue_a + PI).rem_euclid(TAU) - PI;
    let hue = hue_a + shortest_turn / 2.0;
    let chroma = (aa.hypot(ba) + ab.hypot(bb)) / 2.0;
    let bridge = from_oklab([(la + lb) / 2.0, chroma * hue.cos(), chroma * hue.sin()]);
    [first, bridge, second]
}

fn glow_color(hue: f32, chroma: f32) -> Color {
    let chroma = chroma.clamp(GLOW_CHROMA.0, GLOW_CHROMA.1);
    from_oklab([GLOW_LIGHTNESS, chroma * hue.cos(), chroma * hue.sin()])
}

// OKLab keeps brightness and hue independent, so evening out brightness doesn't shift colors.
// Matrices: https://bottosson.github.io/posts/oklab/

fn to_oklab(srgb: [u8; 3]) -> [f32; 3] {
    linear_to_oklab(srgb.map(|v| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }))
}

fn linear_to_oklab([r, g, b]: Color) -> [f32; 3] {
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn from_oklab([l, a, b]: [f32; 3]) -> Color {
    let x = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let y = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let z = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z,
        -1.268_438 * x + 2.609_757_4 * y - 0.341_319_38 * z,
        -0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z,
    ]
    .map(|v| v.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 3] = [200, 20, 20];
    const BLUE: [u8; 3] = [20, 40, 200];

    fn mix(parts: &[([u8; 3], usize)]) -> [Color; 2] {
        pick(
            parts
                .iter()
                .flat_map(|&(color, n)| std::iter::repeat_n(color, n)),
        )
    }

    fn brightest_channel(c: Color) -> usize {
        (0..3).max_by(|&x, &y| c[x].total_cmp(&c[y])).unwrap()
    }

    fn spread(c: Color) -> f32 {
        c.iter().copied().fold(0.0, f32::max) - c.iter().copied().fold(1.0, f32::min)
    }

    #[test]
    fn finds_both_colors_with_the_dominant_one_first() {
        let [first, second] = mix(&[(RED, 600), (BLUE, 400)]);
        assert_eq!(
            (brightest_channel(first), brightest_channel(second)),
            (0, 2)
        );
        let [first, second] = mix(&[(RED, 200), (BLUE, 800)]);
        assert_eq!(
            (brightest_channel(first), brightest_channel(second)),
            (2, 0)
        );
    }

    #[test]
    fn ignores_large_gray_areas_around_a_colored_subject() {
        let [first, _] = mix(&[([15, 15, 15], 700), ([240, 240, 240], 200), (BLUE, 100)]);
        assert_eq!(brightest_channel(first), 2);
    }

    #[test]
    fn ignores_the_tint_of_a_nearly_black_background() {
        let cover = [
            ([20, 16, 30], 600),
            ([240, 160, 32], 260),
            ([192, 48, 26], 140),
        ];
        let [orange, red] = mix(&cover);
        assert_eq!((brightest_channel(orange), brightest_channel(red)), (0, 0));
        assert!(orange[1] > red[1], "{orange:?} {red:?}");
    }

    #[test]
    fn gives_a_single_color_cover_a_related_partner() {
        let [first, second] = mix(&[(BLUE, 1000)]);
        assert_eq!(brightest_channel(first), 2);
        assert_ne!(first, second);
        assert!(spread(second) > 0.2);
    }

    #[test]
    fn stray_specks_do_not_become_the_second_color() {
        let [_, second] = mix(&[(RED, 990), (BLUE, 10)]);
        assert_ne!(brightest_channel(second), 2);
    }

    #[test]
    fn uses_neutral_light_for_black_and_white_covers() {
        assert_eq!(mix(&[([10, 10, 10], 500), ([230, 230, 230], 500)]), NEUTRAL);
        assert_eq!(mix(&[]), NEUTRAL);
    }

    #[test]
    fn dark_covers_still_give_a_bright_glow() {
        let [first, _] = mix(&[([40, 5, 5], 1000)]);
        assert!(first[0] > 0.5, "{first:?}");
    }

    #[test]
    fn opposite_colors_meet_in_a_vivid_color_not_gray() {
        let pink_and_teal = [[0.98, 0.13, 0.45], [0.01, 0.50, 0.47]];
        let [first, bridge, second] = with_bridge(pink_and_teal);
        assert_eq!([first, second], pink_and_teal);
        assert!(spread(bridge) > 0.4, "{bridge:?}");
    }

    #[test]
    fn reads_picked_colors_and_nothing_else() {
        assert_eq!(from_hex("#ff0000"), Some([1.0, 0.0, 0.0]));
        assert!(
            from_hex("#808080").unwrap()[0] < 0.3,
            "stored as linear light"
        );
        for wrong in ["", "#", "ff0000", "#ff00", "#gg0000", "#+f0000", "#éé00"] {
            assert_eq!(from_hex(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn makes_wide_covers_square_without_squeezing_them() {
        let wide = RgbImage::from_fn(320, 180, |x, _| {
            image::Rgb(if (70..250).contains(&x) { RED } else { BLUE })
        });
        let mut file = Cursor::new(Vec::new());
        wide.write_to(&mut file, image::ImageFormat::Png).unwrap();
        let (_, picture) = from_cover(file.get_ref()).unwrap();
        assert_eq!(picture.dimensions(), (PICTURE_SIZE, PICTURE_SIZE));
        assert!(picture.pixels().all(|p| p.0 == RED));
    }

    #[test]
    fn rejects_data_that_is_not_an_image() {
        assert!(from_cover(b"not an image").is_err());
        assert!(from_cover(&[]).is_err());
    }
}
