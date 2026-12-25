//! Draws the edge glow: four strips per monitor, colored by a shader.

use std::{ffi::c_void, mem::size_of};

use windows::{
    Win32::Graphics::{
        Direct3D::{
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
            ID3DBlob,
        },
        Direct3D11::*,
    },
    core::{PCSTR, Result, s},
};

use super::gpu::{Gpu, Layers, Surface, created};
use crate::palette::Color;

const SHADER: &str = include_str!("glow.hlsl");
/// Sizes in unscaled pixels (at 100% display scaling).
const REACH: f32 = 150.0;
const CORNER: f32 = 28.0;
/// Strips on opposite edges must never meet, even on a tiny monitor.
const MAX_REACH_SHARE: f32 = 1.0 / 3.0;
/// Width of the bright line at the edge, relative to how far the glow extends.
const RIM_SHARE: f32 = 0.08;

/// What the shader needs each frame, the same for every monitor.
#[derive(Clone, Copy)]
pub struct Look {
    /// First color, the bridge between them, second color.
    pub colors: [Color; 3],
    pub phase: f32,
    /// How much of the maximum reach the glow fills, up to 1.
    pub extent: f32,
    pub brightness: f32,
}

/// Must match `Frame` in glow.hlsl.
#[repr(C)]
struct Constants {
    screen: [f32; 2],
    offset: [f32; 2],
    color_a: Color,
    phase: f32,
    bridge: Color,
    level: f32,
    color_b: Color,
    reach: f32,
    rim: f32,
    corner: f32,
    unused: [f32; 2],
}

/// The compiled shader, shared by all monitors.
pub struct Shader {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    constants: ID3D11Buffer,
}

impl Shader {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let (mut vertex, mut pixel, mut constants) = (None, None, None);
        let buffer = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<Constants>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let device = &gpu.device;
        unsafe {
            device.CreateVertexShader(
                &compile(s!("vs"), s!("vs_4_0"))?,
                None,
                Some(&mut vertex),
            )?;
            device.CreatePixelShader(&compile(s!("ps"), s!("ps_4_0"))?, None, Some(&mut pixel))?;
            device.CreateBuffer(&buffer, None, Some(&mut constants))?;
        }
        Ok(Self {
            vertex: created(vertex)?,
            pixel: created(pixel)?,
            constants: created(constants)?,
        })
    }
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut errors) = (None, None);
    let result = unsafe {
        D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            s!("glow.hlsl"),
            None,
            None,
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let (Err(_), Some(errors)) = (&result, &errors) {
        eprintln!(
            "glow shader: {}",
            String::from_utf8_lossy(&blob_bytes(errors))
        );
    }
    result?;
    Ok(blob_bytes(&created(code)?))
}

fn blob_bytes(blob: &ID3DBlob) -> Vec<u8> {
    // SAFETY: the blob owns this memory and outlives the copy.
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    }
    .to_vec()
}

/// The glow of one monitor.
pub struct Glow {
    screen: [f32; 2],
    reach: f32,
    scale: f32,
    strips: Vec<Strip>,
}

struct Strip {
    surface: Surface,
    view: ID3D11RenderTargetView,
}

impl Glow {
    /// `scale` is the monitor's display scaling, 1.0 for 100%.
    pub fn new(gpu: &Gpu, layers: &Layers, [width, height]: [u32; 2], scale: f32) -> Result<Self> {
        let reach = reach_for(width, height, scale);
        let strips = strip_rects(width, height, reach)
            .into_iter()
            .map(|(offset, size)| {
                let surface = layers.add(gpu, offset, size)?;
                let buffer: ID3D11Texture2D = surface.buffer()?;
                let mut view = None;
                unsafe {
                    gpu.device
                        .CreateRenderTargetView(&buffer, None, Some(&mut view))?
                };
                Ok(Strip {
                    surface,
                    view: created(view)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            screen: [width as f32, height as f32],
            reach: reach as f32,
            scale,
            strips,
        })
    }

    pub fn surfaces(&self) -> impl Iterator<Item = &Surface> {
        self.strips.iter().map(|s| &s.surface)
    }

    /// Call only after waiting for the surfaces.
    pub fn draw(
        &self,
        gpu: &Gpu,
        shader: &Shader,
        look: Look,
        level: f32,
        vsyncs_per_frame: u32,
    ) -> Result<()> {
        let context = &gpu.context;
        unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&shader.vertex, None);
            context.PSSetShader(&shader.pixel, None);
            context.PSSetConstantBuffers(0, Some(&[Some(shader.constants.clone())]));
        }
        for Strip { surface, view } in &self.strips {
            let constants = Constants {
                screen: self.screen,
                offset: surface.offset.map(|v| v as f32),
                color_a: look.colors[0],
                phase: look.phase,
                bridge: look.colors[1],
                level: level * look.brightness,
                color_b: look.colors[2],
                reach: self.reach * look.extent,
                rim: self.reach * look.extent * RIM_SHARE,
                corner: (CORNER * self.scale).min(self.reach),
                unused: [0.0; 2],
            };
            let data: *const c_void = (&raw const constants).cast();
            unsafe {
                context.UpdateSubresource(&shader.constants, 0, None, data, 0, 0);
                context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    Width: surface.size[0] as f32,
                    Height: surface.size[1] as f32,
                    MaxDepth: 1.0,
                    ..Default::default()
                }]));
                context.OMSetRenderTargets(Some(&[Some(view.clone())]), None);
                context.Draw(3, 0);
            }
            surface.present(vsyncs_per_frame)?;
        }
        Ok(())
    }
}

fn reach_for(width: u32, height: u32, scale: f32) -> u32 {
    (REACH * scale).min(width.min(height) as f32 * MAX_REACH_SHARE) as u32
}

/// Top, bottom, left and right strips as (offset, size), covering the border exactly once.
fn strip_rects(width: u32, height: u32, reach: u32) -> [([u32; 2], [u32; 2]); 4] {
    let side = height - 2 * reach;
    [
        ([0, 0], [width, reach]),
        ([0, height - reach], [width, reach]),
        ([0, reach], [reach, side]),
        ([width - reach, reach], [reach, side]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_cover_the_border_once_and_leave_the_middle_free() {
        let (width, height, reach) = (100, 60, 10);
        let covering = |x: u32, y: u32| {
            strip_rects(width, height, reach)
                .iter()
                .filter(|(o, s)| {
                    (o[0]..o[0] + s[0]).contains(&x) && (o[1]..o[1] + s[1]).contains(&y)
                })
                .count()
        };
        for y in 0..height {
            for x in 0..width {
                let depth = x.min(y).min(width - 1 - x).min(height - 1 - y);
                assert_eq!(covering(x, y), usize::from(depth < reach), "at {x},{y}");
            }
        }
    }

    #[test]
    fn reach_follows_display_scaling_but_never_fills_the_screen() {
        assert_eq!(reach_for(2560, 1600, 1.0), 150);
        assert_eq!(reach_for(2560, 1600, 1.5), 225);
        assert_eq!(reach_for(300, 90, 3.0), 30);
    }

    #[test]
    fn shader_compiles_and_constants_match_its_layout() {
        assert!(compile(s!("vs"), s!("vs_4_0")).is_ok());
        assert!(compile(s!("ps"), s!("ps_4_0")).is_ok());
        // Constant buffers are laid out in 16-byte rows.
        assert_eq!(size_of::<Constants>(), 80);
    }
}
