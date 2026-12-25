//! Draws the edge glow: four GPU strips per monitor, composited by Windows.

use std::{
    ffi::c_void,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};

use windows::{
    Win32::{
        Foundation::{E_FAIL, HANDLE, HMODULE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
                Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
                ID3DBlob,
            },
            Direct3D11::*,
            DirectComposition::{
                DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget,
            },
            Dxgi::{Common::*, *},
        },
        System::Threading::WaitForMultipleObjects,
    },
    core::{Error, Interface, PCSTR, Result, s},
};

use crate::palette::Color;

const SHADER: &str = include_str!("glow.hlsl");
/// Sizes in unscaled pixels (at 100% display scaling).
const REACH: f32 = 150.0;
const CORNER: f32 = 28.0;
/// Strips on opposite edges must never meet, even on a tiny monitor.
const MAX_REACH_SHARE: f32 = 1.0 / 3.0;
/// Width of the bright line at the edge, relative to how far the glow extends.
const RIM_SHARE: f32 = 0.08;
/// Longest wait for a frame; runs out only while the monitor is asleep.
const FRAME_TIMEOUT_MS: u32 = 100;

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

/// The graphics device, shared by all monitors.
pub struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    composition: IDCompositionDevice,
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    constants: ID3D11Buffer,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        let (mut device, mut context) = (None, None);
        let (mut vertex_shader, mut pixel_shader, mut constants) = (None, None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device: ID3D11Device = created(device)?;
            let dxgi: IDXGIDevice = device.cast()?;
            device.CreateVertexShader(
                &compile(s!("vs"), s!("vs_4_0"))?,
                None,
                Some(&mut vertex_shader),
            )?;
            device.CreatePixelShader(
                &compile(s!("ps"), s!("ps_4_0"))?,
                None,
                Some(&mut pixel_shader),
            )?;
            let buffer = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Constants>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            device.CreateBuffer(&buffer, None, Some(&mut constants))?;
            Ok(Self {
                factory: dxgi.GetAdapter()?.GetParent()?,
                composition: DCompositionCreateDevice(&dxgi)?,
                context: created(context)?,
                vertex_shader: created(vertex_shader)?,
                pixel_shader: created(pixel_shader)?,
                constants: created(constants)?,
                device,
            })
        }
    }
}

/// Direct3D hands objects back through optional pointers; a success without one is a driver fault.
fn created<T>(object: Option<T>) -> Result<T> {
    object.ok_or_else(|| Error::from_hresult(E_FAIL))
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
    /// Keeps the strips attached to the window.
    _target: IDCompositionTarget,
}

struct Strip {
    offset: [f32; 2],
    size: [u32; 2],
    swap_chain: IDXGISwapChain2,
    view: ID3D11RenderTargetView,
    /// Signaled when Windows can take another frame.
    ready: OwnedHandle,
}

impl Glow {
    /// `scale` is the monitor's display scaling, 1.0 for 100%.
    pub fn new(gpu: &Gpu, window: HWND, width: u32, height: u32, scale: f32) -> Result<Self> {
        let reach = reach_for(width, height, scale);
        unsafe {
            let target = gpu.composition.CreateTargetForHwnd(window, true)?;
            let root = gpu.composition.CreateVisual()?;
            let strips = strip_rects(width, height, reach)
                .into_iter()
                .map(|(offset, size)| {
                    let strip = Strip::new(gpu, offset, size)?;
                    let visual = gpu.composition.CreateVisual()?;
                    visual.SetOffsetX2(offset[0] as f32)?;
                    visual.SetOffsetY2(offset[1] as f32)?;
                    visual.SetContent(&strip.swap_chain)?;
                    root.AddVisual(&visual, true, None)?;
                    Ok(strip)
                })
                .collect::<Result<Vec<_>>>()?;
            target.SetRoot(&root)?;
            gpu.composition.Commit()?;
            Ok(Self {
                screen: [width as f32, height as f32],
                reach: reach as f32,
                scale,
                strips,
                _target: target,
            })
        }
    }

    /// Sleeps until Windows can take a frame, then draws one. Skips it if the monitor is asleep.
    pub fn draw(&self, gpu: &Gpu, look: Look, level: f32, vsyncs_per_frame: u32) -> Result<()> {
        let context = &gpu.context;
        let ready: Vec<_> = self
            .strips
            .iter()
            .map(|s| HANDLE(s.ready.as_raw_handle()))
            .collect();
        unsafe {
            // Presenting a strip that isn't ready keeps a whole CPU core spinning.
            match WaitForMultipleObjects(&ready, true, FRAME_TIMEOUT_MS) {
                WAIT_OBJECT_0 => {}
                // Reports an error if the driver crashed or was updated, which also stops the signals.
                WAIT_TIMEOUT => return gpu.device.GetDeviceRemovedReason(),
                _ => return Err(Error::from_thread()),
            }
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&gpu.vertex_shader, None);
            context.PSSetShader(&gpu.pixel_shader, None);
            context.PSSetConstantBuffers(0, Some(&[Some(gpu.constants.clone())]));
            for strip in &self.strips {
                let constants = Constants {
                    screen: self.screen,
                    offset: strip.offset,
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
                context.UpdateSubresource(&gpu.constants, 0, None, data, 0, 0);
                context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    Width: strip.size[0] as f32,
                    Height: strip.size[1] as f32,
                    MaxDepth: 1.0,
                    ..Default::default()
                }]));
                context.OMSetRenderTargets(Some(&[Some(strip.view.clone())]), None);
                context.Draw(3, 0);
                strip
                    .swap_chain
                    .Present(vsyncs_per_frame, DXGI_PRESENT(0))
                    .ok()?;
            }
        }
        Ok(())
    }
}

impl Strip {
    fn new(gpu: &Gpu, offset: [u32; 2], size: [u32; 2]) -> Result<Self> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size[0],
            Height: size[1],
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            ..Default::default()
        };
        let mut view = None;
        unsafe {
            let swap_chain: IDXGISwapChain2 = gpu
                .factory
                .CreateSwapChainForComposition(&gpu.device, &desc, None)?
                .cast()?;
            swap_chain.SetMaximumFrameLatency(1)?;
            let buffer: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
            gpu.device
                .CreateRenderTargetView(&buffer, None, Some(&mut view))?;
            Ok(Self {
                offset: offset.map(|v| v as f32),
                size,
                view: created(view)?,
                // SAFETY: Windows hands us this handle to own and close.
                ready: OwnedHandle::from_raw_handle(swap_chain.GetFrameLatencyWaitableObject().0),
                swap_chain,
            })
        }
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
