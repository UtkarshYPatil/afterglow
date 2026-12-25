//! Words drawn by the graphics card, so that they can bend: turned in space or seen through a lens.

use std::{cell::RefCell, mem::size_of};

use windows::{
    Win32::Graphics::{
        Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Direct3D11::*, Dxgi::Common::*,
    },
    core::{Result, s},
};

use super::{
    gpu::{Gpu, compile, created},
    ink::{Canvas, Rgb, Sprite},
};

const SHADER: &str = include_str!("stage.hlsl");
/// Every shape is a grid of small patches, so it bends smoothly.
const COLUMNS: usize = 12;
const ROWS: usize = 4;
const CORNERS: usize = (COLUMNS + 1) * (ROWS + 1);
/// How far blur spreads ink, relative to its strength. The samples in the shader end there.
const BLUR_REACH: f32 = 1.5;
const INDICES: usize = COLUMNS * ROWS * 6;

/// Must match `Corner` in stage.hlsl.
#[derive(Clone, Copy)]
#[repr(C)]
struct Corner {
    position: [f32; 2],
    at: [f32; 2],
    color: [f32; 4],
    part: [f32; 2],
    shape: [f32; 3],
}

/// How a word looks at some point.
#[derive(Clone, Copy)]
pub struct Tone {
    pub rgb: Rgb,
    pub alpha: f32,
    /// In pixels of the word's bitmap.
    pub blur: f32,
}

impl Tone {
    pub fn new(rgb: Rgb, alpha: f32) -> Self {
        Self {
            rgb,
            alpha,
            blur: 0.0,
        }
    }

    fn premultiplied(&self) -> [f32; 4] {
        let ([r, g, b], alpha) = (self.rgb, self.alpha.clamp(0.0, 1.0));
        [r * alpha, g * alpha, b * alpha, alpha]
    }
}

/// Shapes are collected first, and drawn in that order by `paint`.
pub struct Stage {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    inputs: ID3D11InputLayout,
    indices: ID3D11Buffer,
    blend: ID3D11BlendState,
    sampler: ID3D11SamplerState,
    queue: RefCell<Queue>,
}

#[derive(Default)]
struct Queue {
    /// Positions are in pixels until they are painted.
    corners: Vec<Corner>,
    /// One for each shape. Boxes have none.
    pictures: Vec<Option<ID3D11ShaderResourceView>>,
    /// On the graphics card, with the number of corners it holds.
    buffer: Option<(ID3D11Buffer, usize)>,
}

impl Stage {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let device = &gpu.device;
        let vertex_code = compile(SHADER, s!("stage.hlsl"), s!("vs"), s!("vs_4_0"))?;
        let pixel_code = compile(SHADER, s!("stage.hlsl"), s!("ps"), s!("ps_4_0"))?;
        let input = |name, format| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: format,
            AlignedByteOffset: D3D11_APPEND_ALIGNED_ELEMENT,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        };
        let inputs_desc = [
            input(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT),
            input(s!("AT"), DXGI_FORMAT_R32G32_FLOAT),
            input(s!("COLOR"), DXGI_FORMAT_R32G32B32A32_FLOAT),
            input(s!("PART"), DXGI_FORMAT_R32G32_FLOAT),
            input(s!("SHAPE"), DXGI_FORMAT_R32G32B32_FLOAT),
        ];
        // Colors are premultiplied, as Windows expects them.
        let over = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let blend_desc = D3D11_BLEND_DESC {
            RenderTarget: [over; 8],
            ..Default::default()
        };
        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            MaxLOD: f32::MAX,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ..Default::default()
        };
        let (mut vertex, mut pixel, mut inputs) = (None, None, None);
        let (mut blend, mut sampler) = (None, None);
        unsafe {
            device.CreateVertexShader(&vertex_code, None, Some(&mut vertex))?;
            device.CreatePixelShader(&pixel_code, None, Some(&mut pixel))?;
            device.CreateInputLayout(&inputs_desc, &vertex_code, Some(&mut inputs))?;
            device.CreateBlendState(&blend_desc, Some(&mut blend))?;
            device.CreateSamplerState(&sampler_desc, Some(&mut sampler))?;
        }
        Ok(Self {
            vertex: created(vertex)?,
            pixel: created(pixel)?,
            inputs: created(inputs)?,
            indices: index_buffer(gpu)?,
            blend: created(blend)?,
            sampler: created(sampler)?,
            queue: RefCell::default(),
        })
    }

    /// Draws a word. `place` turns pixels around the word's middle into pixels on the screen.
    pub fn text(
        &self,
        sprite: &Sprite,
        rgb: Rgb,
        alpha: f32,
        place: impl Fn([f32; 2]) -> [f32; 2],
    ) {
        self.text_part(sprite, [0.0, 1.0], |_| Tone::new(rgb, alpha), place);
    }

    pub fn shadow(&self, sprite: &Sprite, alpha: f32, place: impl Fn([f32; 2]) -> [f32; 2]) {
        self.shadow_part(sprite, [0.0, 1.0], |_| alpha, place);
    }

    /// Draws the part of a word between two shares of its width. `tone` says how the word looks
    /// at each share.
    pub fn text_part(
        &self,
        sprite: &Sprite,
        part: [f32; 2],
        tone: impl Fn(f32) -> Tone,
        place: impl Fn([f32; 2]) -> [f32; 2],
    ) {
        self.picture(sprite, &sprite.text_view, part, tone, place);
    }

    pub fn shadow_part(
        &self,
        sprite: &Sprite,
        part: [f32; 2],
        alpha: impl Fn(f32) -> f32,
        place: impl Fn([f32; 2]) -> [f32; 2],
    ) {
        let tone = |at: f32| Tone::new([0.0; 3], alpha(at));
        self.picture(sprite, &sprite.shadow_view, part, tone, place);
    }

    fn picture(
        &self,
        sprite: &Sprite,
        view: &ID3D11ShaderResourceView,
        [from, to]: [f32; 2],
        tone: impl Fn(f32) -> Tone,
        place: impl Fn([f32; 2]) -> [f32; 2],
    ) {
        let size = sprite.bitmap_size();
        let [left, right] = sprite.slice(from, to);
        let part = [left / size[0], right / size[0]];
        // Blurred parts reach over their neighbors. The ends of the word have room already.
        let reach = BLUR_REACH * tone(from).blur.max(tone(to).blur);
        let left = if from > 0.0 { left - reach } else { left };
        let right = if to < 1.0 { right + reach } else { right };
        self.add(Some(view), |[across, down]| {
            let point = [left + (right - left) * across, down * size[1]];
            let from_middle = [point[0] - size[0] / 2.0, point[1] - size[1] / 2.0];
            let tone = tone((from_middle[0] / sprite.width.max(1.0) + 0.5).clamp(0.0, 1.0));
            Corner {
                position: place(from_middle),
                at: [point[0] / size[0], down],
                color: tone.premultiplied(),
                part,
                shape: [0.0, tone.blur / size[0], tone.blur / size[1]],
            }
        });
    }

    /// Fills a box, given half its size. Its edges fade over `softness` pixels.
    pub fn fill(
        &self,
        half: [f32; 2],
        softness: f32,
        rgb: Rgb,
        alpha: f32,
        place: impl Fn([f32; 2]) -> [f32; 2],
    ) {
        // Room for the soft edge, which is never sharper than a pixel or two.
        let outer = half.map(|h| h + softness / 2.0 + 2.0);
        let color = Tone::new(rgb, alpha).premultiplied();
        self.add(None, |[across, down]| {
            let from_middle = [
                (2.0 * across - 1.0) * outer[0],
                (2.0 * down - 1.0) * outer[1],
            ];
            Corner {
                position: place(from_middle),
                at: from_middle,
                color,
                part: [0.0; 2],
                shape: [half[0], half[1], softness],
            }
        });
    }

    /// Draws a line through these points. Its edges fade over `softness` pixels.
    pub fn line(&self, points: &[[f32; 2]], width: f32, softness: f32, rgb: Rgb, alpha: f32) {
        let color = Tone::new(rgb, alpha).premultiplied();
        let outer = (width + softness) / 2.0 + 1.0;
        // Pieces share their ends, so that they join up.
        for start in (0..points.len().saturating_sub(1)).step_by(COLUMNS) {
            let piece = &points[start..points.len().min(start + COLUMNS + 1)];
            self.add(None, |[across, down]| {
                let along = across * (piece.len() - 1) as f32;
                let from = start + (along as usize).min(piece.len() - 2);
                let share = along - (from - start) as f32;
                // Between its neighbors, so that pieces meet at the same angle.
                let [before, after] = [
                    direction(points, from as isize - 1, from + 1),
                    direction(points, from as isize, from + 2),
                ];
                let [dx, dy] = blend(before, after, share);
                let length = dx.hypot(dy).max(f32::EPSILON);
                let [x, y] = blend(points[from], points[from + 1], share);
                let aside = (2.0 * down - 1.0) * outer;
                Corner {
                    position: [x - dy / length * aside, y + dx / length * aside],
                    at: [0.0, aside],
                    color,
                    part: [0.0; 2],
                    // Endless along the line: only its sides are soft.
                    shape: [f32::MAX, width / 2.0, softness.max(1.0)],
                }
            });
        }
    }

    /// Adds a shape whose corners depend on how far across and down they are.
    fn add(&self, picture: Option<&ID3D11ShaderResourceView>, corner: impl Fn([f32; 2]) -> Corner) {
        let mut queue = self.queue.borrow_mut();
        let start = queue.corners.len();
        queue.corners.extend((0..CORNERS).map(|i| {
            let across = (i % (COLUMNS + 1)) as f32 / COLUMNS as f32;
            let down = (i / (COLUMNS + 1)) as f32 / ROWS as f32;
            corner([across, down])
        }));
        if queue.corners[start..].iter().all(|c| c.color[3] <= 0.0) {
            queue.corners.truncate(start);
        } else {
            queue.pictures.push(picture.cloned());
        }
    }

    /// Draws everything collected so far on top of what the canvas shows.
    pub fn paint(&self, gpu: &Gpu, canvas: &Canvas) -> Result<()> {
        let mut queue = self.queue.borrow_mut();
        if queue.corners.is_empty() {
            return Ok(());
        }
        let [width, height] = canvas.surface.size.map(|v| v as f32);
        for Corner { position, .. } in &mut queue.corners {
            *position = [
                position[0] / width * 2.0 - 1.0,
                1.0 - position[1] / height * 2.0,
            ];
        }
        let result = self.draw(gpu, canvas, &mut queue, [width, height]);
        queue.corners.clear();
        queue.pictures.clear();
        result
    }

    fn draw(
        &self,
        gpu: &Gpu,
        canvas: &Canvas,
        queue: &mut Queue,
        [width, height]: [f32; 2],
    ) -> Result<()> {
        let buffer = queue.upload(gpu)?;
        let context = &gpu.context;
        let (stride, offset) = (size_of::<Corner>() as u32, 0);
        unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.IASetInputLayout(&self.inputs);
            context.IASetVertexBuffers(0, 1, Some(&Some(buffer)), Some(&stride), Some(&offset));
            context.IASetIndexBuffer(&self.indices, DXGI_FORMAT_R16_UINT, 0);
            context.VSSetShader(&self.vertex, None);
            context.PSSetShader(&self.pixel, None);
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.OMSetBlendState(&self.blend, None, u32::MAX);
            context.OMSetRenderTargets(Some(&[Some(canvas.view.clone())]), None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: width,
                Height: height,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            for (i, picture) in queue.pictures.iter().enumerate() {
                if picture.is_some() {
                    context.PSSetShaderResources(0, Some(std::slice::from_ref(picture)));
                }
                context.DrawIndexed(INDICES as u32, 0, (i * CORNERS) as i32);
            }
            // The glow and Direct2D expect to find the defaults.
            context.ClearState();
        }
        Ok(())
    }
}

impl Queue {
    /// Copies the corners to the graphics card.
    fn upload(&mut self, gpu: &Gpu) -> Result<ID3D11Buffer> {
        let count = self.corners.len();
        let buffer = match &self.buffer {
            Some((buffer, room)) if *room >= count => buffer.clone(),
            _ => {
                let room = count.next_power_of_two();
                let desc = D3D11_BUFFER_DESC {
                    ByteWidth: (room * size_of::<Corner>()) as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                };
                let mut buffer = None;
                unsafe { gpu.device.CreateBuffer(&desc, None, Some(&mut buffer))? };
                self.buffer.insert((created(buffer)?, room)).0.clone()
            }
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            gpu.context
                .Map(&buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            // SAFETY: the buffer has room for at least this many corners.
            std::ptr::copy_nonoverlapping(self.corners.as_ptr(), mapped.pData.cast(), count);
            gpu.context.Unmap(&buffer, 0);
        }
        Ok(buffer)
    }
}

/// From one of these points to another, as far as they exist.
fn direction(points: &[[f32; 2]], from: isize, to: usize) -> [f32; 2] {
    let (from, to) = (
        points[from.max(0) as usize],
        points[to.min(points.len() - 1)],
    );
    [to[0] - from[0], to[1] - from[1]]
}

fn blend(from: [f32; 2], to: [f32; 2], share: f32) -> [f32; 2] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * share)
}

/// Two triangles for each patch of the grid, the same for every shape.
fn index_buffer(gpu: &Gpu) -> Result<ID3D11Buffer> {
    let indices = grid_indices();
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of_val(indices.as_slice()) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: indices.as_ptr().cast(),
        ..Default::default()
    };
    let mut buffer = None;
    unsafe {
        gpu.device
            .CreateBuffer(&desc, Some(&data), Some(&mut buffer))?
    };
    created(buffer)
}

fn grid_indices() -> Vec<u16> {
    let mut indices = Vec::with_capacity(INDICES);
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let here = (row * (COLUMNS + 1) + column) as u16;
            let below = here + COLUMNS as u16 + 1;
            // Clockwise, or Direct3D takes them for the back and leaves them out.
            indices.extend([here, here + 1, below, below, here + 1, below + 1]);
        }
    }
    indices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiles() {
        for (entry, target) in [(s!("vs"), s!("vs_4_0")), (s!("ps"), s!("ps_4_0"))] {
            assert!(compile(SHADER, s!("stage.hlsl"), entry, target).is_ok());
        }
    }

    #[test]
    fn grid_uses_every_corner_and_no_others() {
        let indices = grid_indices();
        assert_eq!(indices.len(), INDICES);
        let used: std::collections::HashSet<_> = indices.into_iter().collect();
        assert_eq!(used.len(), CORNERS);
        assert!(used.iter().all(|i| usize::from(*i) < CORNERS));
    }
}
