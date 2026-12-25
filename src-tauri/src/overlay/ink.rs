//! Text and shapes for lyrics, drawn with Direct2D.

use std::{cell::Cell, mem::ManuallyDrop};

use windows::{
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        Direct3D11::*,
        DirectWrite::*,
        Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice, IDXGISurface},
    },
    core::{BOOL, HSTRING, Interface, PCWSTR, Result, w},
};
use windows_numerics::{Matrix3x2, Matrix4x4, Vector2};

use super::gpu::{Gpu, Surface, created};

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
/// Distance of the viewer from a tilted sheet, relative to its width. Closer looks more dramatic.
const VIEWING_DISTANCE: f32 = 0.95;
/// Solid icons by Phosphor, MIT license. Typing the name of an icon draws it.
const ICONS: &[u8] = include_bytes!("../../fonts/Phosphor-Fill.ttf");
const ICONS_FAMILY: PCWSTR = w!("Phosphor-Fill");
/// Each half the size of the one before.
const SMALLER_VERSIONS: u32 = 5;
/// Wide enough that single words never wrap.
const UNLIMITED: f32 = 100_000.0;

pub struct Ink {
    device: ID3D11Device,
    context: ID2D1DeviceContext,
    fonts: IDWriteFactory5,
    icons: Icons,
    brush: ID2D1SolidColorBrush,
    shadow: ID2D1Effect,
    /// Where on the canvas everything is drawn from.
    origin: Cell<[f32; 2]>,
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

/// An intermediate drawing that is shown tilted.
pub struct Sheet(ID2D1Bitmap1);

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
    shadow: ID2D1Bitmap1,
    /// The same bitmaps, for shaders.
    pub text_view: ID3D11ShaderResourceView,
    pub shadow_view: ID3D11ShaderResourceView,
    pub width: f32,
    pub height: f32,
    padding: f32,
    /// Where each letter ends, as a share of the width. One for the whole word if its letters
    /// can't be told apart.
    pub letters: Vec<f32>,
}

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
                context,
                device: gpu.device.clone(),
                origin: Cell::default(),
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

    /// Uses the first of these font families that is installed.
    pub fn font(&self, families: &[&str], weight: DWRITE_FONT_WEIGHT, size: f32) -> Result<Font> {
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
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            let layout = self
                .fonts
                .CreateTextLayout(&text, format, UNLIMITED, UNLIMITED)?;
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
                shadow,
                width,
                height,
                padding,
            })
        }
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

    /// A sheet to draw on before showing it tilted on a canvas of this size.
    pub fn sheet(&self, size: [u32; 2]) -> Result<Sheet> {
        let size = D2D_SIZE_U {
            width: size[0],
            height: size[1],
        };
        let properties = bitmap_properties(D2D1_BITMAP_OPTIONS_TARGET);
        Ok(Sheet(unsafe {
            self.context.CreateBitmap(size, None, 0, &properties)?
        }))
    }

    /// Like `paint`, but turns the drawing around its vertical axis by some degrees.
    pub fn paint_tilted(
        &self,
        canvas: &Canvas,
        origin: [f32; 2],
        sheet: &Sheet,
        degrees: f32,
        draw: impl FnOnce(),
    ) -> Result<()> {
        self.paint_on(&sheet.0, draw)?;
        let D2D_SIZE_F { width, height } = unsafe { sheet.0.GetSize() };
        let (x, y) = (width / 2.0, height / 2.0);
        let view = Matrix4x4::translation(-x, -y, 0.0)
            * Matrix4x4::rotation_y(degrees)
            * Matrix4x4::perspective_projection(width * VIEWING_DISTANCE)
            * Matrix4x4::translation(x, y, 0.0);
        self.paint(canvas, origin, || unsafe {
            self.set_transform(Matrix3x2::identity());
            let smooth = D2D1_INTERPOLATION_MODE_ANISOTROPIC;
            self.context
                .DrawBitmap(&sheet.0, None, 1.0, smooth, None, Some(&view));
        })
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

    pub fn draw_shadow(&self, sprite: &Sprite, pose: Pose, alpha: f32) {
        let area = sprite.area(0.0, 1.0);
        unsafe {
            self.set_transform(sprite.transform(pose));
            let smooth = D2D1_INTERPOLATION_MODE_LINEAR;
            self.context.DrawBitmap(
                &sprite.shadow,
                Some(&area.1),
                alpha,
                smooth,
                Some(&area.0),
                None,
            );
        }
    }

    pub fn draw_text(&self, sprite: &Sprite, pose: Pose, rgb: Rgb, alpha: f32) {
        self.draw_part(sprite, pose, rgb, alpha, 0.0, 1.0);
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

    pub fn line(&self, from: [f32; 2], to: [f32; 2], width: f32, rgb: Rgb, alpha: f32) {
        let [from, to] = [from, to].map(|[x, y]| Vector2 { X: x, Y: y });
        unsafe {
            self.set_transform(Matrix3x2::identity());
            self.brush.SetColor(&color(rgb, alpha));
            self.context.DrawLine(from, to, &self.brush, width, None);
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
