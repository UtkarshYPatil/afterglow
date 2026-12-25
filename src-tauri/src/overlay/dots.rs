//! Thousands of dots that fly between a shape and words. The graphics card moves them, so they
//! cost next to nothing.

use std::{cell::RefCell, mem::size_of};

use windows::{
    Win32::Graphics::{
        Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, Direct3D11::*, Dxgi::Common::*,
    },
    core::{Result, s},
};

use super::{
    gpu::{Gpu, compile, created, over_blend},
    ink::{Canvas, Rgb},
};

const SHADER: &str = include_str!("dots.hlsl");
/// For dots that are not in any words before or after.
pub const LONG_AGO: f32 = -1e9;
pub const NEVER: f32 = 1e9;

/// One dot. Places are in pixels from the middle of the shape. Must match `Dot` in dots.hlsl.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Dot {
    pub home: [f32; 2],
    pub old: [f32; 2],
    pub next: [f32; 2],
    /// When it set off for the old words, when it leaves them, and when it goes to the new ones.
    pub comes: f32,
    pub leaves: f32,
    pub goes: f32,
    pub light: f32,
    /// From 0 to 1, so that no two fly alike.
    pub chance: f32,
}

/// Dots on the graphics card.
#[derive(Clone)]
pub struct Cloud {
    buffer: ID3D11Buffer,
    count: u32,
}

/// Must match `View` in dots.hlsl, which explains the fields.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct View {
    pub screen: [f32; 2],
    pub middle: [f32; 2],
    pub pivot: [f32; 2],
    pub pointer: [f32; 2],
    pub color: Rgb,
    pub level: f32,
    pub time: f32,
    pub turn: f32,
    pub turn_before: f32,
    pub size: f32,
    pub shine: f32,
    pub reach: f32,
    pub unused: [f32; 2],
}

/// Clouds are collected first, and drawn by `paint`.
pub struct Dots {
    device: ID3D11Device,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    inputs: ID3D11InputLayout,
    constants: ID3D11Buffer,
    blend: ID3D11BlendState,
    queue: RefCell<Vec<(Cloud, View)>>,
}

impl Dots {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let device = &gpu.device;
        let vertex_code = compile(SHADER, s!("dots.hlsl"), s!("vs"), s!("vs_4_0"))?;
        let pixel_code = compile(SHADER, s!("dots.hlsl"), s!("ps"), s!("ps_4_0"))?;
        let input = |name, format| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: format,
            AlignedByteOffset: D3D11_APPEND_ALIGNED_ELEMENT,
            InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
            InstanceDataStepRate: 1,
            ..Default::default()
        };
        let inputs_desc = [
            input(s!("HOME"), DXGI_FORMAT_R32G32_FLOAT),
            input(s!("OLD"), DXGI_FORMAT_R32G32_FLOAT),
            input(s!("NEXT"), DXGI_FORMAT_R32G32_FLOAT),
            input(s!("COMES"), DXGI_FORMAT_R32_FLOAT),
            input(s!("FATE"), DXGI_FORMAT_R32G32B32A32_FLOAT),
        ];
        let constants_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<View>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let (mut vertex, mut pixel) = (None, None);
        let (mut inputs, mut constants) = (None, None);
        unsafe {
            device.CreateVertexShader(&vertex_code, None, Some(&mut vertex))?;
            device.CreatePixelShader(&pixel_code, None, Some(&mut pixel))?;
            device.CreateInputLayout(&inputs_desc, &vertex_code, Some(&mut inputs))?;
            device.CreateBuffer(&constants_desc, None, Some(&mut constants))?;
        }
        Ok(Self {
            vertex: created(vertex)?,
            pixel: created(pixel)?,
            inputs: created(inputs)?,
            constants: created(constants)?,
            blend: over_blend(gpu)?,
            device: device.clone(),
            queue: RefCell::default(),
        })
    }

    /// `dots` must not be empty.
    pub fn cloud(&self, dots: &[Dot]) -> Result<Cloud> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(dots) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: dots.as_ptr().cast(),
            ..Default::default()
        };
        let mut buffer = None;
        unsafe {
            self.device
                .CreateBuffer(&desc, Some(&data), Some(&mut buffer))?
        };
        Ok(Cloud {
            buffer: created(buffer)?,
            count: dots.len() as u32,
        })
    }

    pub fn show(&self, cloud: &Cloud, view: View) {
        self.queue.borrow_mut().push((cloud.clone(), view));
    }

    /// Draws everything collected so far on top of what the canvas shows.
    pub fn paint(&self, gpu: &Gpu, canvas: &Canvas) {
        let queue = self.queue.take();
        if queue.is_empty() {
            return;
        }
        let context = &gpu.context;
        let [width, height] = canvas.surface.size.map(|v| v as f32);
        unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.IASetInputLayout(&self.inputs);
            context.VSSetShader(&self.vertex, None);
            context.PSSetShader(&self.pixel, None);
            for set in [
                ID3D11DeviceContext::VSSetConstantBuffers,
                ID3D11DeviceContext::PSSetConstantBuffers,
            ] {
                set(context, 0, Some(&[Some(self.constants.clone())]));
            }
            context.OMSetBlendState(&self.blend, None, u32::MAX);
            context.OMSetRenderTargets(Some(&[Some(canvas.view.clone())]), None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: width,
                Height: height,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            for (cloud, view) in queue {
                let (stride, offset) = (size_of::<Dot>() as u32, 0);
                let data = (&raw const view).cast();
                context.UpdateSubresource(&self.constants, 0, None, data, 0, 0);
                let buffer = Some(cloud.buffer);
                context.IASetVertexBuffers(0, 1, Some(&buffer), Some(&stride), Some(&offset));
                context.DrawInstanced(4, cloud.count, 0, 0);
            }
            // The glow, the stage and Direct2D expect to find the defaults.
            context.ClearState();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiles_and_constants_match_its_layout() {
        for (entry, target) in [(s!("vs"), s!("vs_4_0")), (s!("ps"), s!("ps_4_0"))] {
            assert!(compile(SHADER, s!("dots.hlsl"), entry, target).is_ok());
        }
        // Constant buffers are laid out in 16-byte rows.
        assert_eq!(size_of::<View>(), 80);
        assert_eq!(size_of::<Dot>(), 44);
    }
}
