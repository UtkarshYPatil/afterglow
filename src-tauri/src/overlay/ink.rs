//! Text and shapes for lyrics, drawn with Direct2D.

use std::{
    cell::{Cell, RefCell},
    mem::ManuallyDrop,
};

use image::{
    RgbImage,
    imageops::{self, FilterType},
};
use windows::{
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        Direct3D11::*,
        DirectWrite::*,
        Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice, IDXGISurface},
    },
    core::{BOOL, HSTRING, Interface, PCWSTR, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

use super::{
    gpu::{Gpu, Surface, created},
    lyrics::is_rtl,
};

/// As shown on screen, 0 to 1.
pub type Rgb = [f32; 3];
pub const WHITE: Rgb = [1.0; 3];

const DPI: f32 = 96.0;
/// The bit that marks right-to-left text in DWRITE_CLUSTER_METRICS.
const RIGHT_TO_LEFT: u16 = 1 << 4;
/// Room around each word for its shadow and overhanging letters, relative to the font size.
const PADDING: f32 = 0.4;
const SHADOW_BLUR: f32 = 0.07;
/// Shadows are painted this many times over, to stay readable on white windows.
const SHADOW_PASSES: usize = 3;
/// Larger than any screen; graphics cards accept no more than 16384.
const MAX_SPRITE_SIZE: u32 = 8192;
/// Solid icons by Phosphor, MIT license. Typing the name of an icon draws it.
const ICONS: &[u8] = include_bytes!("../../fonts/Phosphor-Fill.ttf");
const ICONS_FAMILY: PCWSTR = w!("Phosphor-Fill");
/// Each half the size of the one before.
const SMALLER_VERSIONS: u32 = 5;
/// Wide enough that single words never wrap.
const UNLIMITED: f32 = 100_000.0;

pub struct Ink {
    device: ID3D11Device,
    factory: ID2D1Factory1,
    context: ID2D1DeviceContext,
    fonts: IDWriteFactory5,
    icons: Icons,
    brush: ID2D1SolidColorBrush,
    shadow: ID2D1Effect,
    /// Where on the canvas everything is drawn from.
    origin: Cell<[f32; 2]>,
    /// The font that the user chose, if any.
    family: RefCell<Option<String>>,
}

/// The icon font, which is part of this program rather than installed.
struct Icons {
    collection: IDWriteFontCollection1,
    _loader: Loader,
}

struct Loader {
    fonts: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
}

pub struct Canvas {
    pub surface: Surface,
    target: ID2D1Bitmap1,
    /// The same, for shaders to draw on.
    pub view: ID3D11RenderTargetView,
}

pub struct Font {
    format: IDWriteTextFormat,
    /// Letter height in pixels.
    pub size: f32,
    /// Width of a space.
    pub space: f32,
}

/// A word drawn once and reused every frame.
pub struct Sprite {
    text: ID2D1Bitmap1,
    /// The word and its shadow, for shaders.
    pub text_view: ID3D11ShaderResourceView,
    pub shadow_view: ID3D11ShaderResourceView,
    pub width: f32,
    pub height: f32,
    padding: f32,
    /// Where each letter ends, as a share of the width. One for the whole word if its letters
    /// can't be told apart.
    pub letters: Vec<f32>,
}

/// A square picture, prepared for one size.
pub struct Picture(ID2D1BitmapBrush1);

/// Where to draw a sprite: its top-left corner, and its size around its center.
#[derive(Clone, Copy)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

impl Ink {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        unsafe {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let context = factory
                .CreateDevice(&dxgi)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let fonts: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self {
                brush: context.CreateSolidColorBrush(&color(WHITE, 1.0), None)?,
                shadow: context.CreateEffect(&CLSID_D2D1Shadow)?,
                icons: Icons::new(&fonts)?,
                fonts,
                factory,
                context,
                device: gpu.device.clone(),
                origin: Cell::default(),
                family: RefCell::default(),
            })
        }
    }

    pub fn canvas(&self, gpu: &Gpu, surface: Surface) -> Result<Canvas> {
        let buffer: IDXGISurface = surface.buffer()?;
        let options = D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
        let target = unsafe {
            self.context
                .CreateBitmapFromDxgiSurface(&buffer, Some(&bitmap_properties(options)))?
        };
        Ok(Canvas {
            view: surface.view(gpu)?,
            surface,
            target,
        })
    }

    /// From now on, uses this font instead of those that styles ask for.
    pub fn set_family(&self, family: Option<String>) {
        *self.family.borrow_mut() = family;
    }

    /// The user's font, or the first of these font families that is installed.
    pub fn font(&self, families: &[&str], weight: DWRITE_FONT_WEIGHT, size: f32) -> Result<Font> {
        let family = self.family.borrow();
        let families: Vec<&str> = family
            .as_deref()
            .into_iter()
            .chain(families.iter().copied())
            .collect();
        self.exact_font(&families, weight, size)
    }

    /// The first of these font families that is installed, whatever the user chose.
    pub fn exact_font(
        &self,
        families: &[&str],
        weight: DWRITE_FONT_WEIGHT,
        size: f32,
    ) -> Result<Font> {
        unsafe {
            let mut installed = None;
            let fonts: IDWriteFactory = self.fonts.cast()?;
            fonts.GetSystemFontCollection(&mut installed, false)?;
            let installed = created(installed)?;
            let family = families
                .iter()
                .map(|name| HSTRING::from(*name))
                .find(|name| {
                    let (mut index, mut exists) = (0, BOOL::default());
                    installed
                        .FindFamilyName(name, &mut index, &mut exists)
                        .is_ok()
                        && exists.as_bool()
                })
                .unwrap_or_else(|| HSTRING::from("Segoe UI"));
            let format = self.fonts.CreateTextFormat(
                &family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            let space = self
                .measure(" ", &format)?
                .1
                .widthIncludingTrailingWhitespace;
            Ok(Font {
                format,
                size,
                space,
            })
        }
    }

    /// A font whose words are the names of icons.
    pub fn icon_font(&self, size: f32) -> Result<Font> {
        let format = unsafe {
            self.fonts.CreateTextFormat(
                ICONS_FAMILY,
                &self.icons.collection,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?
        };
        Ok(Font {
            format,
            size,
            space: 0.0,
        })
    }

    pub fn icon(&self, name: &str, font: &Font) -> Result<Sprite> {
        self.sprite(&format!("{name}-fill"), font)
    }

    fn measure(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
    ) -> Result<(IDWriteTextLayout, DWRITE_TEXT_METRICS)> {
        let from_right = text.contains(is_rtl);
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            let layout = self
                .fonts
                .CreateTextLayout(&text, format, UNLIMITED, UNLIMITED)?;
            if from_right {
                // Otherwise, a comma at the end would come out at the beginning.
                layout.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
                // Here, this means at the left, where all other words are, too.
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
            }
            layout.GetMetrics(&mut metrics)?;
            Ok((layout, metrics))
        }
    }

    /// Must not be called while painting a canvas.
    pub fn sprite(&self, text: &str, font: &Font) -> Result<Sprite> {
        let (layout, metrics) = self.measure(text, &font.format)?;
        let padding = (font.size * PADDING).ceil();
        let (width, height) = (metrics.widthIncludingTrailingWhitespace, metrics.height);
        let letters = letter_ends(text, &layout, width)?;
        let pixels =
            |length: f32| ((length + 2.0 * padding).ceil() as u32).clamp(1, MAX_SPRITE_SIZE);
        let size = D2D_SIZE_U {
            width: pixels(width),
            height: pixels(height),
        };
        let properties = bitmap_properties(D2D1_BITMAP_OPTIONS_TARGET);
        let context = &self.context;
        unsafe {
            let text = context.CreateBitmap(size, None, 0, &properties)?;
            let shadow = context.CreateBitmap(size, None, 0, &properties)?;
            self.paint_on(&text, || {
                self.brush.SetColor(&color(WHITE, 1.0));
                let origin = Vector2 {
                    X: padding,
                    Y: padding,
                };
                context.DrawTextLayout(origin, &layout, &self.brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            })?;
            let blur = (font.size * SHADOW_BLUR).to_ne_bytes();
            self.shadow.SetValue(
                D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &blur,
            )?;
            self.shadow.SetInput(0, &text, true);
            let blurred = self.shadow.GetOutput()?;
            self.paint_on(&shadow, || {
                for _ in 0..SHADOW_PASSES {
                    context.DrawImage(
                        &blurred,
                        None,
                        None,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        D2D1_COMPOSITE_MODE_SOURCE_OVER,
                    );
                }
            })?;
            // Let go of the word's bitmap, so it is freed along with the sprite.
            self.shadow.SetInput(0, None, true);
            Ok(Sprite {
                letters,
                text_view: self.smooth_view_of(&text)?,
                shadow_view: self.view_of(&shadow)?,
                text,
                width,
                height,
                padding,
            })
        }
    }

    pub fn picture(&self, image: &RgbImage, side: u32) -> Result<Picture> {
        let side = side.max(1);
        // Windows wants blue first.
        let pixels: Vec<u8> = imageops::resize(image, side, side, FilterType::CatmullRom)
            .pixels()
            .flat_map(|pixel| {
                let [r, g, b] = pixel.0;
                [b, g, r, u8::MAX]
            })
            .collect();
        let size = D2D_SIZE_U {
            width: side,
            height: side,
        };
        let properties = bitmap_properties(D2D1_BITMAP_OPTIONS_NONE);
        unsafe {
            // SAFETY: there are `side` rows of `side` pixels with four bytes each. They are copied.
            let data = Some(pixels.as_ptr().cast());
            let bitmap = self
                .context
                .CreateBitmap(size, data, 4 * side, &properties)?;
            Ok(Picture(
                self.context.CreateBitmapBrush(&bitmap, None, None)?,
            ))
        }
    }

    /// Places spread evenly over a word's letters, from its middle and from left to right. Waits
    /// for the graphics card, so call this only while preparing words.
    pub fn dots(&self, sprite: &Sprite, most: usize) -> Result<Vec<[f32; 2]>> {
        let (mut desc, mut copy) = (D3D11_TEXTURE2D_DESC::default(), None);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let pixels = unsafe {
            let texture: ID3D11Texture2D = sprite.text.GetSurface()?.cast()?;
            texture.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            self.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
            let copy = created(copy)?;
            let context = self.device.GetImmediateContext()?;
            context.CopyResource(&copy, &texture);
            context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            // SAFETY: Windows mapped this many bytes, and they are copied before being unmapped.
            let bytes = (mapped.RowPitch * desc.Height) as usize;
            let pixels = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), bytes).to_vec();
            context.Unmap(&copy, 0);
            pixels
        };
        let inked = |x: usize, y: usize| pixels[y * mapped.RowPitch as usize + 4 * x + 3] > 127;
        let (width, height) = (desc.Width as usize, desc.Height as usize);
        let rows = 0..height;
        let area = rows
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter(|(x, y)| inked(*x, *y))
            .count();
        // One in the middle of every square this large.
        let step = (area as f32 / most as f32).sqrt().max(1.0);
        let places = |length: usize| {
            (0..(length as f32 / step) as usize).map(move |i| (i as f32 + 0.5) * step)
        };
        Ok(places(width)
            .flat_map(|x| places(height).map(move |y| [x, y]))
            .filter(|[x, y]| inked(*x as usize, *y as usize))
            .map(|[x, y]| [x - width as f32 / 2.0, y - height as f32 / 2.0])
            .collect())
    }

    /// Lets shaders read a copy of a bitmap that comes with smaller versions of itself. They keep
    /// words smooth when they are blurred or drawn small.
    fn smooth_view_of(&self, bitmap: &ID2D1Bitmap1) -> Result<ID3D11ShaderResourceView> {
        let (mut copy, mut view) = (None, None);
        unsafe {
            let texture: ID3D11Texture2D = bitmap.GetSurface()?.cast()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            desc.MipLevels = SMALLER_VERSIONS.min(desc.Width.min(desc.Height).ilog2()) + 1;
            desc.BindFlags = (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32;
            desc.MiscFlags = D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32;
            self.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
            let copy = created(copy)?;
            self.device
                .CreateShaderResourceView(&copy, None, Some(&mut view))?;
            let view = created(view)?;
            let context = self.device.GetImmediateContext()?;
            context.CopySubresourceRegion(&copy, 0, 0, 0, 0, &texture, 0, None);
            context.GenerateMips(&view);
            Ok(view)
        }
    }

    fn view_of(&self, bitmap: &ID2D1Bitmap1) -> Result<ID3D11ShaderResourceView> {
        let mut view = None;
        unsafe {
            let texture: ID3D11Texture2D = bitmap.GetSurface()?.cast()?;
            self.device
                .CreateShaderResourceView(&texture, None, Some(&mut view))?;
        }
        created(view)
    }

    /// Clears the canvas and draws on it, measuring from `origin`. Present its surface afterwards.
    pub fn paint(&self, canvas: &Canvas, origin: [f32; 2], draw: impl FnOnce()) -> Result<()> {
        self.origin.set(origin);
        let result = self.paint_on(&canvas.target, draw);
        self.origin.set([0.0; 2]);
        result
    }

    fn set_transform(&self, transform: Matrix3x2) {
        let [x, y] = self.origin.get();
        unsafe {
            self.context
                .SetTransform(&(transform * Matrix3x2::translation(x, y)))
        };
    }

    fn paint_on(&self, target: &ID2D1Bitmap1, draw: impl FnOnce()) -> Result<()> {
        unsafe {
            self.context.SetTarget(target);
            self.context.BeginDraw();
            self.context.SetTransform(&Matrix3x2::identity());
            self.context.Clear(None);
            draw();
            let result = self.context.EndDraw(None, None);
            self.context.SetTarget(None);
            result
        }
    }

    /// Draws a vertical slice of a word, given as fractions of its width.
    pub fn draw_part(&self, sprite: &Sprite, pose: Pose, rgb: Rgb, alpha: f32, from: f32, to: f32) {
        if alpha <= 0.0 || to <= from {
            return;
        }
        let area = sprite.area(from, to);
        unsafe {
            self.set_transform(sprite.transform(pose));
            self.brush.SetColor(&color(rgb, alpha));
            // Direct2D refuses to draw masks in any other mode; their soft edges are in the bitmap.
            self.context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            self.context
                .FillOpacityMask(&sprite.text, &self.brush, Some(&area.1), Some(&area.0));
            self.context
                .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
    }

    pub fn dot(&self, [x, y]: [f32; 2], radius: f32, rgb: Rgb, alpha: f32) {
        let point = Vector2 { X: x, Y: y };
        unsafe {
            self.set_transform(Matrix3x2::identity());
            self.brush.SetColor(&color(rgb, alpha));
            let dot = D2D1_ELLIPSE {
                point,
                radiusX: radius,
                radiusY: radius,
            };
            self.context.FillEllipse(&dot, &self.brush);
        }
    }

    /// Draws a line through each of these lists of points.
    pub fn paths(&self, paths: &[Vec<[f32; 2]>], width: f32, rgb: Rgb, alpha: f32) {
        let shape = || -> Result<ID2D1PathGeometry1> {
            unsafe {
                let shape = self.factory.CreatePathGeometry()?;
                let sink = shape.Open()?;
                for path in paths {
                    let points: Vec<Vector2> =
                        path.iter().map(|&[x, y]| Vector2 { X: x, Y: y }).collect();
                    let Some((first, rest)) = points.split_first() else {
                        continue;
                    };
                    sink.BeginFigure(*first, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLines(rest);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                sink.Close()?;
                Ok(shape)
            }
        };
        // Fails only without memory, and then painting the canvas reports it, too.
        if let Ok(shape) = shape() {
            unsafe {
                self.set_transform(Matrix3x2::identity());
                self.brush.SetColor(&color(rgb, alpha));
                self.context.DrawGeometry(&shape, &self.brush, width, None);
            }
        }
    }

    pub fn fill_box(&self, area: D2D_RECT_F, radius: f32, rgb: Rgb, alpha: f32) {
        unsafe {
            self.set_transform(Matrix3x2::identity());
            self.brush.SetColor(&color(rgb, alpha));
            self.context
                .FillRoundedRectangle(&rounded(area, radius), &self.brush);
        }
    }

    /// Draws a picture with round corners. The area should be as large as the picture.
    pub fn draw_picture(&self, picture: &Picture, area: D2D_RECT_F, radius: f32, alpha: f32) {
        unsafe {
            self.set_transform(Matrix3x2::identity());
            picture
                .0
                .SetTransform(&Matrix3x2::translation(area.left, area.top));
            picture.0.SetOpacity(alpha);
            self.context
                .FillRoundedRectangle(&rounded(area, radius), &picture.0);
        }
    }

    pub fn outline_box(&self, area: D2D_RECT_F, radius: f32, rgb: Rgb, alpha: f32, width: f32) {
        unsafe {
            self.set_transform(Matrix3x2::identity());
            self.brush.SetColor(&color(rgb, alpha));
            self.context
                .DrawRoundedRectangle(&rounded(area, radius), &self.brush, width, None);
        }
    }
}

impl Icons {
    fn new(fonts: &IDWriteFactory5) -> Result<Self> {
        unsafe {
            let loader = Loader {
                loader: fonts.CreateInMemoryFontFileLoader()?,
                fonts: fonts.clone(),
            };
            fonts.RegisterFontFileLoader(&loader.loader)?;
            let data = ICONS.as_ptr().cast();
            let file = loader.loader.CreateInMemoryFontFileReference(
                fonts,
                data,
                ICONS.len() as u32,
                None,
            )?;
            let set = fonts.CreateFontSetBuilder()?;
            set.AddFontFile(&file)?;
            Ok(Self {
                collection: fonts.CreateFontCollectionFromFontSet(&set.CreateFontSet()?)?,
                _loader: loader,
            })
        }
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // The factory is shared by the whole program and would keep the font forever.
        let _ = unsafe { self.fonts.UnregisterFontFileLoader(&self.loader) };
    }
}

/// Where each letter ends, as a share of the word's width.
fn letter_ends(text: &str, layout: &IDWriteTextLayout, width: f32) -> Result<Vec<f32>> {
    let mut clusters = vec![DWRITE_CLUSTER_METRICS::default(); text.encode_utf16().count()];
    let mut count = 0;
    unsafe { layout.GetClusterMetrics(Some(&mut clusters), &mut count)? };
    // Letters that join up, or run from right to left, only move as a whole.
    let whole = width <= 0.0 || clusters.iter().any(|c| c._bitfield & RIGHT_TO_LEFT != 0);
    if whole {
        return Ok(vec![1.0]);
    }
    let mut ends: Vec<f32> = clusters[..count as usize]
        .iter()
        .scan(0.0, |end, cluster| {
            *end += cluster.width;
            Some(*end / width)
        })
        .collect();
    // Exactly, or rounding would cut off what reaches past the last letter.
    if let Some(last) = ends.last_mut() {
        *last = 1.0;
    }
    Ok(ends)
}

impl Sprite {
    /// Including the padding, in pixels. The word is in the middle.
    pub fn bitmap_size(&self) -> [f32; 2] {
        let size = unsafe { self.text.GetPixelSize() };
        [size.width as f32, size.height as f32]
    }

    /// The left and right edge of a slice between two fractions of the word's width, in pixels
    /// from the left of the bitmap. Outer edges include the padding.
    pub fn slice(&self, from: f32, to: f32) -> [f32; 2] {
        let ends = self.area(from, to).0;
        [ends.left, ends.right]
    }

    /// The slice between two fractions of the word's width, in the bitmap and around the word.
    /// Outer edges include the padding.
    fn area(&self, from: f32, to: f32) -> (D2D_RECT_F, D2D_RECT_F) {
        let left = if from <= 0.0 {
            -self.padding
        } else {
            from * self.width
        };
        let right = if to >= 1.0 {
            self.width + self.padding
        } else {
            to * self.width
        };
        let around = D2D_RECT_F {
            left,
            top: -self.padding,
            right,
            bottom: self.height + self.padding,
        };
        let in_bitmap = D2D_RECT_F {
            left: around.left + self.padding,
            top: 0.0,
            right: around.right + self.padding,
            bottom: around.bottom + self.padding,
        };
        (in_bitmap, around)
    }

    fn transform(&self, Pose { x, y, scale }: Pose) -> Matrix3x2 {
        Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: x + self.width / 2.0 * (1.0 - scale),
            M32: y + self.height / 2.0 * (1.0 - scale),
        }
    }
}

fn rounded(rect: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect,
        radiusX: radius,
        radiusY: radius,
    }
}

fn color([r, g, b]: Rgb, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn bitmap_properties(options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: DPI,
        dpiY: DPI,
        bitmapOptions: options,
        colorContext: ManuallyDrop::new(None),
    }
}

/// The names of all installed font families.
pub fn font_families() -> Result<Vec<String>> {
    let mut names = Vec::new();
    unsafe {
        let fonts: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut installed = None;
        fonts.GetSystemFontCollection(&mut installed, false)?;
        let installed = created(installed)?;
        for i in 0..installed.GetFontFamilyCount() {
            let family = installed.GetFontFamily(i)?.GetFamilyNames()?;
            let mut name = vec![0; family.GetStringLength(0)? as usize + 1];
            family.GetString(0, &mut name)?;
            names.push(String::from_utf16_lossy(&name[..name.len() - 1]));
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}
