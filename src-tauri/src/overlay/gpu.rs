//! The graphics device, and the surfaces Windows shows in the overlay windows.

use std::{
    cell::Cell,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};

use windows::{
    Win32::{
        Foundation::{E_FAIL, HANDLE, HMODULE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE,
                Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
                ID3DBlob,
            },
            Direct3D11::*,
            DirectComposition::{
                DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget,
                IDCompositionVisual,
            },
            Dxgi::{Common::*, *},
        },
        System::Threading::WaitForMultipleObjects,
    },
    core::{Error, Interface, PCSTR, Result},
};

/// Longest wait for a frame; runs out only while the monitor is asleep.
const FRAME_TIMEOUT_MS: u32 = 100;

/// Shared by all monitors.
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    composition: IDCompositionDevice,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        let (mut device, mut context) = (None, None);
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
            Ok(Self {
                factory: dxgi.GetAdapter()?.GetParent()?,
                composition: DCompositionCreateDevice(&dxgi)?,
                context: created(context)?,
                device,
            })
        }
    }

    /// Sleeps until Windows can take a frame for all of these surfaces. False if the monitor
    /// is asleep. Presenting a surface that isn't ready keeps a whole CPU core spinning.
    pub fn wait_for<'a>(&self, surfaces: impl Iterator<Item = &'a Surface>) -> Result<bool> {
        let surfaces: Vec<_> = surfaces.filter(|s| !s.is_ready.get()).collect();
        if surfaces.is_empty() {
            return Ok(true);
        }
        let signals = surfaces.iter().map(|s| HANDLE(s.ready.as_raw_handle()));
        let signals: Vec<_> = signals.collect();
        match unsafe { WaitForMultipleObjects(&signals, true, FRAME_TIMEOUT_MS) } {
            WAIT_OBJECT_0 => {
                surfaces.iter().for_each(|s| s.is_ready.set(true));
                Ok(true)
            }
            // Reports an error if the driver crashed or was updated, which also stops the signals.
            WAIT_TIMEOUT => unsafe { self.device.GetDeviceRemovedReason() }.map(|()| false),
            _ => Err(Error::from_thread()),
        }
    }
}

/// Direct3D hands objects back through optional pointers; a success without one is a driver fault.
pub fn created<T>(object: Option<T>) -> Result<T> {
    object.ok_or_else(|| Error::from_hresult(E_FAIL))
}

/// Compiles one function of a shader. The name only appears in error messages.
pub fn compile(source: &str, name: PCSTR, entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut errors) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            name,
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
        eprintln!("shader: {}", String::from_utf8_lossy(&blob_bytes(errors)));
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

/// Draws colors over what is there. They are premultiplied, as Windows expects them.
pub fn over_blend(gpu: &Gpu) -> Result<ID3D11BlendState> {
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
    let desc = D3D11_BLEND_DESC {
        RenderTarget: [over; 8],
        ..Default::default()
    };
    let mut blend = None;
    unsafe { gpu.device.CreateBlendState(&desc, Some(&mut blend))? };
    created(blend)
}

/// Everything shown in one window.
pub struct Layers {
    root: IDCompositionVisual,
    /// Keeps the surfaces attached to the window.
    target: IDCompositionTarget,
}

impl Layers {
    pub fn new(gpu: &Gpu, window: HWND) -> Result<Self> {
        unsafe {
            let target = gpu.composition.CreateTargetForHwnd(window, true)?;
            let root = gpu.composition.CreateVisual()?;
            Ok(Self { root, target })
        }
    }

    /// Adds a surface on top of the others.
    pub fn add(&self, gpu: &Gpu, offset: [u32; 2], size: [u32; 2]) -> Result<Surface> {
        let surface = Surface::new(gpu, offset, size)?;
        unsafe {
            let visual = gpu.composition.CreateVisual()?;
            visual.SetOffsetX2(offset[0] as f32)?;
            visual.SetOffsetY2(offset[1] as f32)?;
            visual.SetContent(&surface.swap_chain)?;
            // Not above any other means at the bottom, so on top is not below any other.
            self.root.AddVisual(&visual, false, None)?;
        }
        Ok(surface)
    }

    /// Makes the added surfaces part of the window.
    pub fn apply(&self, gpu: &Gpu) -> Result<()> {
        unsafe {
            self.target.SetRoot(&self.root)?;
            gpu.composition.Commit()
        }
    }
}

/// A rectangle of the window that can be drawn to.
pub struct Surface {
    /// In pixels, from the window's top-left corner.
    pub offset: [u32; 2],
    pub size: [u32; 2],
    swap_chain: IDXGISwapChain2,
    /// Signaled once when Windows can take another frame.
    ready: OwnedHandle,
    /// Whether that signal has come since the last frame.
    is_ready: Cell<bool>,
}

impl Surface {
    pub(super) fn new(gpu: &Gpu, offset: [u32; 2], size: [u32; 2]) -> Result<Self> {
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
        unsafe {
            let swap_chain: IDXGISwapChain2 = gpu
                .factory
                .CreateSwapChainForComposition(&gpu.device, &desc, None)?
                .cast()?;
            swap_chain.SetMaximumFrameLatency(1)?;
            Ok(Self {
                offset,
                size,
                // SAFETY: Windows hands us this handle to own and close.
                ready: OwnedHandle::from_raw_handle(swap_chain.GetFrameLatencyWaitableObject().0),
                is_ready: Cell::new(false),
                swap_chain,
            })
        }
    }

    /// What to draw on. Stays valid from frame to frame.
    pub fn buffer<T: Interface>(&self) -> Result<T> {
        unsafe { self.swap_chain.GetBuffer(0) }
    }

    /// The same, for shaders to draw on.
    pub fn view(&self, gpu: &Gpu) -> Result<ID3D11RenderTargetView> {
        let buffer: ID3D11Texture2D = self.buffer()?;
        let mut view = None;
        unsafe {
            gpu.device
                .CreateRenderTargetView(&buffer, None, Some(&mut view))?
        };
        created(view)
    }

    /// Shows what was drawn. Call only after waiting for this surface.
    pub fn present(&self, vsyncs_per_frame: u32) -> Result<()> {
        self.is_ready.set(false);
        unsafe { self.swap_chain.Present(vsyncs_per_frame, DXGI_PRESENT(0)) }.ok()
    }
}
