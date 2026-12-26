//! DirectComposition minimal spike: D3D11 hardware device + DXGI composition swapchain
//! (premultiplied alpha) + DirectComposition HWND target/visual on a WS_EX_NOREDIRECTIONBITMAP
//! ghost window. Also contains compatibility checks, leak cycles and the layered-window probe.
//! Standalone experiment code — does not touch the product renderer or Hook.
#![allow(non_snake_case)]

use crate::cpu::BenchConfig;
use crate::util::*;
use lumen_geometry::{GeometryF, warp_grid};
use lumen_protocol::RectI32;
use std::ffi::c_void;
use windows::core::{BOOL, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_VERTEX_BUFFER, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAP_READ, D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RASTERIZER_DESC, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING, D3D11_VIEWPORT, D3D11CreateDevice, ID3D11Buffer,
    ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16_UINT,
    DXGI_FORMAT_R32G32_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIAdapter3,
    IDXGIDevice, IDXGIFactory2, IDXGIOutput, IDXGISwapChain1,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect,
    UpdateWindow, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, GWL_EXSTYLE, GetForegroundWindow,
    GetSystemMetrics, GetWindowLongPtrW, IsIconic, IsWindowVisible, RegisterClassW, SW_MINIMIZE,
    SW_RESTORE, SW_SHOWNOACTIVATE, ShowWindow, UnregisterClassW, WindowFromPoint, WNDCLASSW,
    WNDCLASS_STYLES, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, GetClientRect, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW,
};

const VS_MESH: &str = r#"
cbuffer Params : register(b0) {
    float2 canvas_origin;
    float2 canvas_size;
    float2 src_size;
    float2 pad;
};
struct VSIn { float2 pos : POSITION; float2 uv : TEXCOORD0; };
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VSOut VSMain(VSIn i) {
    VSOut o;
    float2 rel = i.pos - canvas_origin;
    o.pos = float4(rel.x / canvas_size.x * 2.0 - 1.0, 1.0 - rel.y / canvas_size.y * 2.0, 0.0, 1.0);
    o.uv = i.uv;
    return o;
}
Texture2D src_tex : register(t0);
float4 PSMain(VSOut i) : SV_Target {
    int2 p = int2(floor(i.uv));
    p = clamp(p, int2(0, 0), int2((int)src_size.x - 1, (int)src_size.y - 1));
    return src_tex.Load(int3(p, 0));
}
"#;

const VS_PATTERN: &str = r#"
cbuffer PatternParams : register(b0) { float4 pp; };
struct PVSOut { float4 pos : SV_Position; };
PVSOut VSPattern(uint vid : SV_VertexID) {
    float2 q = float2((vid << 1) & 2, vid & 2);
    PVSOut o;
    o.pos = float4(q.x * 2.0 - 1.0, 1.0 - q.y * 2.0, 0.0, 1.0);
    return o;
}
float4 PSPattern(PVSOut i) : SV_Target {
    float x = i.pos.x;
    if (pp.z < 0.5) {
        if (x < pp.x * 0.25) return float4(1.0, 0.0, 0.0, 1.0);
        if (x < pp.x * 0.50) return float4(0.0, 0.5, 0.0, 0.5);
        if (x < pp.x * 0.75) return float4(0.0, 0.0, 0.5, 0.5);
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    if (x < pp.x * 0.5) return float4(1.0, 1.0, 0.0, 1.0);
    return float4(0.0, 0.0, 0.0, 0.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Vertex {
    x: f32,
    y: f32,
    u: f32,
    v: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MeshParams {
    canvas_origin: [f32; 2],
    canvas_size: [f32; 2],
    src_size: [f32; 2],
    pad: [f32; 2],
}

fn hr_hex(e: &windows::core::Error) -> String {
    format!("0x{:08X}", e.code().0 as u32)
}

fn compile_shader(src: &str, entry: &str, target: &str) -> Result<Vec<u8>, String> {
    unsafe {
        let entry_c = format!("{entry}\0");
        let target_c = format!("{target}\0");
        let mut blob: Option<ID3DBlob> = None;
        let mut errs: Option<ID3DBlob> = None;
        let res = D3DCompile(
            src.as_ptr() as *const c_void,
            src.len(),
            PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            PCSTR(entry_c.as_ptr()),
            PCSTR(target_c.as_ptr()),
            0,
            0,
            &mut blob,
            Some(&mut errs),
        );
        if let Err(e) = res {
            let msg = if let Some(b) = errs {
                let p = b.GetBufferPointer() as *const u8;
                let n = b.GetBufferSize();
                String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).to_string()
            } else {
                hr_hex(&e)
            };
            return Err(format!("D3DCompile({entry}/{target}) failed: {msg}"));
        }
        let blob = blob.ok_or_else(|| "D3DCompile returned no blob".to_string())?;
        let p = blob.GetBufferPointer() as *const u8;
        let n = blob.GetBufferSize();
        Ok(std::slice::from_raw_parts(p, n).to_vec())
    }
}

pub(crate) struct GpuCore {
    pub(crate) device: ID3D11Device,
    pub(crate) context: ID3D11DeviceContext,
    pub(crate) swapchain: IDXGISwapChain1,
    pub(crate) dcomp: IDCompositionDevice,
    pub(crate) target: IDCompositionTarget,
    pub(crate) visual: IDCompositionVisual,
    pub(crate) rtv: ID3D11RenderTargetView,
    pub(crate) adapter: IDXGIAdapter,
    pub(crate) adapter_name: String,
    pub(crate) init_device_ms: f64,
    pub(crate) init_swapchain_ms: f64,
    pub(crate) init_dcomp_ms: f64,
}

pub(crate) fn create_gpu_core(ghost: HWND, w: u32, h: u32) -> Result<GpuCore, String> {
    unsafe {
        let freq = qpc_freq();
        let tc0 = qpc_now();
        let mut device: Option<ID3D11Device> = None;
        let mut level = D3D_FEATURE_LEVEL::default();
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            Some(&mut context),
        )
        .map_err(|e| format!("D3D11CreateDevice failed: {}", hr_hex(&e)))?;
        let device = device.ok_or("D3D11CreateDevice: no device")?;
        let context = context.ok_or("D3D11CreateDevice: no context")?;

        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| format!("cast IDXGIDevice failed: {}", hr_hex(&e)))?;
        let adapter = dxgi_device
            .GetAdapter()
            .map_err(|e| format!("GetAdapter failed: {}", hr_hex(&e)))?;
        let adapter_name = match adapter.GetDesc() {
            Ok(desc) => {
                let n = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                String::from_utf16_lossy(&desc.Description[..n])
            }
            Err(_) => "unknown".to_string(),
        };
        let factory: IDXGIFactory2 = adapter
            .GetParent()
            .map_err(|e| format!("GetParent IDXGIFactory2 failed: {}", hr_hex(&e)))?;
        let tc_dev = qpc_now();

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: BOOL(0),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swapchain = factory
            .CreateSwapChainForComposition(&dxgi_device, &sc_desc, None::<&IDXGIOutput>)
            .map_err(|e| format!("CreateSwapChainForComposition failed: {}", hr_hex(&e)))?;

        // Flip-model swapchain: buffer 0 is always the current back buffer; create one RTV once.
        let bb: ID3D11Texture2D = swapchain
            .GetBuffer(0)
            .map_err(|e| format!("GetBuffer(0) failed: {}", hr_hex(&e)))?;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        device
            .CreateRenderTargetView(&bb, None, Some(&mut rtv))
            .map_err(|e| format!("CreateRenderTargetView(0) failed: {}", hr_hex(&e)))?;
        let rtv = rtv.ok_or("CreateRenderTargetView: none")?;
        let tc_sc = qpc_now();

        let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
            .map_err(|e| format!("DCompositionCreateDevice failed: {}", hr_hex(&e)))?;
        let target = dcomp
            .CreateTargetForHwnd(ghost, true)
            .map_err(|e| format!("CreateTargetForHwnd failed: {}", hr_hex(&e)))?;
        let visual = dcomp
            .CreateVisual()
            .map_err(|e| format!("CreateVisual failed: {}", hr_hex(&e)))?;
        visual
            .SetContent(&swapchain)
            .map_err(|e| format!("visual.SetContent failed: {}", hr_hex(&e)))?;
        target
            .SetRoot(&visual)
            .map_err(|e| format!("target.SetRoot failed: {}", hr_hex(&e)))?;
        dcomp
            .Commit()
            .map_err(|e| format!("dcomp.Commit failed: {}", hr_hex(&e)))?;
        let tc_dc = qpc_now();

        Ok(GpuCore {
            device,
            context,
            swapchain,
            dcomp,
            target,
            visual,
            rtv,
            adapter,
            adapter_name,
            init_device_ms: ticks_to_ms(tc_dev - tc0, freq),
            init_swapchain_ms: ticks_to_ms(tc_sc - tc_dev, freq),
            init_dcomp_ms: ticks_to_ms(tc_dc - tc_sc, freq),
        })
    }
}

/// Persistent D3D11 device used only by the `dcomp-keepalive` experiment to measure the
/// per-animation cost when the device is NOT recreated every time.
pub struct PersistentDevice {
    pub(crate) device: ID3D11Device,
    pub(crate) context: ID3D11DeviceContext,
    pub(crate) adapter: windows::Win32::Graphics::Dxgi::IDXGIAdapter,
    pub(crate) adapter_name: String,
    pub init_ms: f64,
}

pub fn create_persistent_device() -> Result<PersistentDevice, String> {
    unsafe {
        let freq = qpc_freq();
        let t0 = qpc_now();
        let mut device: Option<ID3D11Device> = None;
        let mut level = D3D_FEATURE_LEVEL::default();
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            Some(&mut context),
        )
        .map_err(|e| format!("D3D11CreateDevice failed: {}", hr_hex(&e)))?;
        let device = device.ok_or("D3D11CreateDevice: no device")?;
        let context = context.ok_or("D3D11CreateDevice: no context")?;
        let dxgi_device: IDXGIDevice = device.cast().map_err(|e| format!("cast IDXGIDevice: {}", hr_hex(&e)))?;
        let adapter = dxgi_device.GetAdapter().map_err(|e| format!("GetAdapter: {}", hr_hex(&e)))?;
        let adapter_name = match adapter.GetDesc() {
            Ok(desc) => {
                let n = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
                String::from_utf16_lossy(&desc.Description[..n])
            }
            Err(_) => "unknown".to_string(),
        };
        let init_ms = ticks_to_ms(qpc_now() - t0, freq);
        Ok(PersistentDevice { device, context, adapter, adapter_name, init_ms })
    }
}

pub(crate) fn create_gpu_core_reuse(
    pd: &PersistentDevice,
    ghost: HWND,
    w: u32,
    h: u32,
) -> Result<GpuCore, String> {
    unsafe {
        let freq = qpc_freq();
        let t0 = qpc_now();
        let device = pd.device.clone();
        let context = pd.context.clone();
        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| format!("cast IDXGIDevice failed: {}", hr_hex(&e)))?;
        let factory: IDXGIFactory2 = pd
            .adapter
            .GetParent()
            .map_err(|e| format!("GetParent IDXGIFactory2 failed: {}", hr_hex(&e)))?;
        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: BOOL(0),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swapchain = factory
            .CreateSwapChainForComposition(&dxgi_device, &sc_desc, None::<&IDXGIOutput>)
            .map_err(|e| format!("CreateSwapChainForComposition failed: {}", hr_hex(&e)))?;
        let bb: ID3D11Texture2D = swapchain
            .GetBuffer(0)
            .map_err(|e| format!("GetBuffer(0) failed: {}", hr_hex(&e)))?;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        device
            .CreateRenderTargetView(&bb, None, Some(&mut rtv))
            .map_err(|e| format!("CreateRenderTargetView(0) failed: {}", hr_hex(&e)))?;
        let rtv = rtv.ok_or("CreateRenderTargetView: none")?;
        let t_sc = qpc_now();
        let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
            .map_err(|e| format!("DCompositionCreateDevice failed: {}", hr_hex(&e)))?;
        let target = dcomp
            .CreateTargetForHwnd(ghost, true)
            .map_err(|e| format!("CreateTargetForHwnd failed: {}", hr_hex(&e)))?;
        let visual = dcomp
            .CreateVisual()
            .map_err(|e| format!("CreateVisual failed: {}", hr_hex(&e)))?;
        visual
            .SetContent(&swapchain)
            .map_err(|e| format!("visual.SetContent failed: {}", hr_hex(&e)))?;
        target
            .SetRoot(&visual)
            .map_err(|e| format!("target.SetRoot failed: {}", hr_hex(&e)))?;
        dcomp
            .Commit()
            .map_err(|e| format!("dcomp.Commit failed: {}", hr_hex(&e)))?;
        let t_dc = qpc_now();
        Ok(GpuCore {
            device,
            context,
            swapchain,
            dcomp,
            target,
            visual,
            rtv,
            adapter: pd.adapter.clone(),
            adapter_name: pd.adapter_name.clone(),
            init_device_ms: 0.0,
            init_swapchain_ms: ticks_to_ms(t_sc - t0, freq),
            init_dcomp_ms: ticks_to_ms(t_dc - t_sc, freq),
        })
    }
}

/// Releases DComp/D3D objects in explicit dependency order and destroys the ghost window.
pub(crate) fn shutdown_gpu_core(core: GpuCore, ghost: HWND) {
    let GpuCore {
        device,
        context,
        swapchain,
        dcomp,
        target,
        visual,
        rtv,
        adapter,
        adapter_name: _,
        init_device_ms: _,
        init_swapchain_ms: _,
        init_dcomp_ms: _,
    } = core;
    unsafe {
        let _ = target.SetRoot(None::<&IDCompositionVisual>);
        let _ = dcomp.Commit();
        // Unbind pipeline/RTV/SRV state before releasing swapchain and device resources.
        context.ClearState();
    }
    drop(rtv);
    drop(visual);
    drop(target);
    drop(dcomp);
    drop(swapchain);
    drop(context);
    drop(device);
    drop(adapter);
    unsafe {
        let _ = DestroyWindow(ghost);
    }
}

pub(crate) fn set_viewport(core: &GpuCore, w: u32, h: u32) {
    let vp = D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: w as f32,
        Height: h as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    };
    unsafe {
        core.context.RSSetViewports(Some(&[vp]));
    }
}

pub(crate) struct MeshPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    rasterizer: ID3D11RasterizerState,
    vbuf: ID3D11Buffer,
    ibuf: ID3D11Buffer,
    cbuffer: ID3D11Buffer,
    _texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    index_count: u32,
    tiles: usize,
    _vertex_count: usize,
    pub(crate) canvas_origin: [f32; 2],
    init_shader_compile_ms: f64,
    init_pipeline_resources_ms: f64,
}

pub(crate) fn create_mesh_pipeline(
    core: &GpuCore,
    w: u32,
    h: u32,
    tiles: usize,
    src_w: u32,
    src_h: u32,
    image: &[u8],
    canvas_left: i32,
    canvas_top: i32,
) -> Result<MeshPipeline, String> {
    unsafe {
        let freq = qpc_freq();
        let tp0 = qpc_now();
        let vs_bc = compile_shader(VS_MESH, "VSMain", "vs_5_0")?;
        let ps_bc = compile_shader(VS_MESH, "PSMain", "ps_5_0")?;
        let mut vs: Option<ID3D11VertexShader> = None;
        let mut ps: Option<ID3D11PixelShader> = None;
        core.device
            .CreateVertexShader(&vs_bc, None, Some(&mut vs))
            .map_err(|e| format!("CreateVertexShader: {}", hr_hex(&e)))?;
        core.device
            .CreatePixelShader(&ps_bc, None, Some(&mut ps))
            .map_err(|e| format!("CreatePixelShader: {}", hr_hex(&e)))?;
        let tp1 = qpc_now();

        let elems = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(b"POSITION\0".as_ptr()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 8,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut layout: Option<ID3D11InputLayout> = None;
        core.device
            .CreateInputLayout(&elems, &vs_bc, Some(&mut layout))
            .map_err(|e| format!("CreateInputLayout: {}", hr_hex(&e)))?;

        let rs_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: BOOL(0),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: BOOL(0),
            ScissorEnable: BOOL(0),
            MultisampleEnable: BOOL(0),
            AntialiasedLineEnable: BOOL(0),
        };
        let mut rasterizer: Option<ID3D11RasterizerState> = None;
        core.device
            .CreateRasterizerState(&rs_desc, Some(&mut rasterizer))
            .map_err(|e| format!("CreateRasterizerState: {}", hr_hex(&e)))?;

        let vertex_count = (tiles + 1) * (tiles + 1);
        let vb_desc = D3D11_BUFFER_DESC {
            ByteWidth: (vertex_count * std::mem::size_of::<Vertex>()) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut vbuf: Option<ID3D11Buffer> = None;
        core.device
            .CreateBuffer(&vb_desc, None, Some(&mut vbuf))
            .map_err(|e| format!("CreateBuffer(VB): {}", hr_hex(&e)))?;

        let mut indices: Vec<u16> = Vec::with_capacity(tiles * tiles * 6);
        let row = (tiles + 1) as u16;
        for ty in 0..tiles as u16 {
            for tx in 0..tiles as u16 {
                let p1 = ty * row + tx;
                let p2 = p1 + 1;
                let p3 = p1 + row;
                let p4 = p3 + 1;
                indices.extend_from_slice(&[p1, p2, p3, p2, p4, p3]);
            }
        }
        let ib_desc = D3D11_BUFFER_DESC {
            ByteWidth: (indices.len() * 2) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let ib_init = D3D11_SUBRESOURCE_DATA {
            pSysMem: indices.as_ptr() as *const c_void,
            SysMemPitch: 0,
            SysMemSlicePitch: 0,
        };
        let mut ibuf: Option<ID3D11Buffer> = None;
        core.device
            .CreateBuffer(&ib_desc, Some(&ib_init), Some(&mut ibuf))
            .map_err(|e| format!("CreateBuffer(IB): {}", hr_hex(&e)))?;

        let params = MeshParams {
            canvas_origin: [canvas_left as f32, canvas_top as f32],
            canvas_size: [w as f32, h as f32],
            src_size: [src_w as f32, src_h as f32],
            pad: [0.0, 0.0],
        };
        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<MeshParams>() as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let cb_init = D3D11_SUBRESOURCE_DATA {
            pSysMem: &params as *const MeshParams as *const c_void,
            SysMemPitch: 0,
            SysMemSlicePitch: 0,
        };
        let mut cbuffer: Option<ID3D11Buffer> = None;
        core.device
            .CreateBuffer(&cb_desc, Some(&cb_init), Some(&mut cbuffer))
            .map_err(|e| format!("CreateBuffer(CB): {}", hr_hex(&e)))?;

        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: src_w,
            Height: src_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let tex_init = D3D11_SUBRESOURCE_DATA {
            pSysMem: image.as_ptr() as *const c_void,
            SysMemPitch: src_w * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        core.device
            .CreateTexture2D(&tex_desc, Some(&tex_init), Some(&mut texture))
            .map_err(|e| format!("CreateTexture2D(src): {}", hr_hex(&e)))?;
        let texture = texture.ok_or("CreateTexture2D: none")?;
        let mut srv: Option<ID3D11ShaderResourceView> = None;
        core.device
            .CreateShaderResourceView(&texture, None, Some(&mut srv))
            .map_err(|e| format!("CreateShaderResourceView: {}", hr_hex(&e)))?;

        Ok(MeshPipeline {
            vs: vs.unwrap(),
            ps: ps.unwrap(),
            layout: layout.unwrap(),
            rasterizer: rasterizer.unwrap(),
            vbuf: vbuf.unwrap(),
            ibuf: ibuf.unwrap(),
            cbuffer: cbuffer.unwrap(),
            _texture: texture,
            srv: srv.unwrap(),
            index_count: indices.len() as u32,
            tiles,
            _vertex_count: vertex_count,
            canvas_origin: [canvas_left as f32, canvas_top as f32],
            init_shader_compile_ms: ticks_to_ms(tp1 - tp0, freq),
            init_pipeline_resources_ms: ticks_to_ms(qpc_now() - tp1, freq),
        })
    }
}

pub(crate) fn bind_mesh_state(core: &GpuCore, mp: &MeshPipeline) {
    unsafe {
        let ctx = &core.context;
        ctx.IASetInputLayout(&mp.layout);
        ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.RSSetState(&mp.rasterizer);
        ctx.VSSetShader(&mp.vs, None);
        ctx.PSSetShader(&mp.ps, None);
        let vbs = [Some(mp.vbuf.clone())];
        ctx.IASetVertexBuffers(0, 1, Some(vbs.as_ptr()), Some(&16u32), Some(&0u32));
        ctx.IASetIndexBuffer(&mp.ibuf, DXGI_FORMAT_R16_UINT, 0);
        ctx.VSSetConstantBuffers(0, Some(&[Some(mp.cbuffer.clone())]));
        ctx.PSSetConstantBuffers(0, Some(&[Some(mp.cbuffer.clone())]));
        ctx.PSSetShaderResources(0, Some(&[Some(mp.srv.clone())]));
    }
}

pub(crate) fn update_mesh_vertices(
    core: &GpuCore,
    mp: &MeshPipeline,
    grid: &[lumen_geometry::PointF],
    src_w: u32,
    src_h: u32,
) -> Result<(), String> {
    unsafe {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        core.context
            .Map(&mp.vbuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
            .map_err(|e| format!("Map(VB): {}", hr_hex(&e)))?;
        let dst = mapped.pData as *mut Vertex;
        let tiles = mp.tiles;
        let row = tiles + 1;
        for ty in 0..=tiles {
            for tx in 0..=tiles {
                let idx = ty * row + tx;
                let pt = grid[idx];
                *dst.add(idx) = Vertex {
                    x: pt.x,
                    y: pt.y,
                    u: (tx as f32) * (src_w as f32) / (tiles as f32),
                    v: (ty as f32) * (src_h as f32) / (tiles as f32),
                };
            }
        }
        core.context.Unmap(&mp.vbuf, 0);
    }
    Ok(())
}

/// Draws the mesh into the current swapchain back buffer without presenting.
pub(crate) fn render_mesh(core: &GpuCore, mp: &MeshPipeline) {
    unsafe {
        let rtv = &core.rtv;
        core.context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
        core.context.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 0.0]);
        core.context.DrawIndexed(mp.index_count, 0, 0);
    }
}

/// Returns Present HRESULT as Result<(), HRESULT>.
pub(crate) fn draw_mesh(core: &GpuCore, mp: &MeshPipeline, sync_interval: u32) -> Result<(), windows::core::HRESULT> {
    render_mesh(core, mp);
    let hr = unsafe { core.swapchain.Present(sync_interval, DXGI_PRESENT(0)) };
    if hr.is_ok() {
        Ok(())
    } else {
        Err(hr)
    }
}

struct PatternPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cbuffer: ID3D11Buffer,
    rasterizer: ID3D11RasterizerState,
}

fn create_pattern_pipeline(core: &GpuCore) -> Result<PatternPipeline, String> {
    unsafe {
        let vs_bc = compile_shader(VS_PATTERN, "VSPattern", "vs_5_0")?;
        let ps_bc = compile_shader(VS_PATTERN, "PSPattern", "ps_5_0")?;
        let mut vs: Option<ID3D11VertexShader> = None;
        let mut ps: Option<ID3D11PixelShader> = None;
        core.device
            .CreateVertexShader(&vs_bc, None, Some(&mut vs))
            .map_err(|e| format!("CreateVertexShader(pattern): {}", hr_hex(&e)))?;
        core.device
            .CreatePixelShader(&ps_bc, None, Some(&mut ps))
            .map_err(|e| format!("CreatePixelShader(pattern): {}", hr_hex(&e)))?;
        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: 16,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cbuffer: Option<ID3D11Buffer> = None;
        core.device
            .CreateBuffer(&cb_desc, None, Some(&mut cbuffer))
            .map_err(|e| format!("CreateBuffer(pattern CB): {}", hr_hex(&e)))?;
        let rs_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: BOOL(0),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: BOOL(0),
            ScissorEnable: BOOL(0),
            MultisampleEnable: BOOL(0),
            AntialiasedLineEnable: BOOL(0),
        };
        let mut rasterizer: Option<ID3D11RasterizerState> = None;
        core.device
            .CreateRasterizerState(&rs_desc, Some(&mut rasterizer))
            .map_err(|e| format!("CreateRasterizerState(pattern): {}", hr_hex(&e)))?;
        Ok(PatternPipeline {
            vs: vs.unwrap(),
            ps: ps.unwrap(),
            cbuffer: cbuffer.unwrap(),
            rasterizer: rasterizer.unwrap(),
        })
    }
}

fn draw_pattern(
    core: &GpuCore,
    pp: &PatternPipeline,
    mode: f32,
    w: f32,
    h: f32,
    sync_interval: u32,
) -> Result<(), windows::core::HRESULT> {
    unsafe {
        let ctx = &core.context;
        let rtv = &core.rtv;
        ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
        ctx.RSSetState(&pp.rasterizer);
        ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.VSSetShader(&pp.vs, None);
        ctx.PSSetShader(&pp.ps, None);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if ctx
            .Map(&pp.cbuffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
            .is_err()
        {
            return Err(windows::Win32::Foundation::E_FAIL);
        }
        let vals: [f32; 4] = [w, h, mode, 0.0];
        std::ptr::copy_nonoverlapping(vals.as_ptr(), mapped.pData as *mut f32, 4);
        ctx.Unmap(&pp.cbuffer, 0);
        ctx.PSSetConstantBuffers(0, Some(&[Some(pp.cbuffer.clone())]));
        ctx.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 0.0]);
        ctx.Draw(3, 0);
        let hr = core.swapchain.Present(sync_interval, DXGI_PRESENT(0));
        if hr.is_ok() {
            Ok(())
        } else {
            Err(hr)
        }
    }
}

pub(crate) fn create_noredir_ghost(x: i32, y: i32, w: i32, h: i32) -> Result<HWND, String> {
    unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_TRANSPARENT
                | WS_EX_NOACTIVATE,
            windows::core::w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            None,
            None,
        )
        .map_err(|e| format!("CreateWindowExW(noredir ghost): {}", hr_hex(&e)))
    }
}

pub fn run_dcomp(
    cfg: &BenchConfig,
    src_rect: RectI32,
    target_rect: RectI32,
    mon_union: RectI32,
    image: &[u8],
    sync_interval: u32,
    persistent: Option<&PersistentDevice>,
) -> String {
    let freq = qpc_freq();
    let canvas = compute_canvas(src_rect, target_rect, mon_union).expect("canvas");
    let cw = canvas.width();
    let ch = canvas.height();
    let tiles = cfg.tiles.clamp(4, 96);
    let sw = cfg.src_w as i32;
    let sh = cfg.src_h as i32;
    let input_hash = image_hash(image);
    let probe0 = GpuMemProbe::new();
    let probe0_luid = probe0.adapter_luid.clone();
    let (gm_before_l, gm_before_nl) = probe0.query_mb();
    let pm_before = proc_metrics();

    let t0 = qpc_now();
    let ghost = match create_noredir_ghost(canvas.left, canvas.top, cw, ch) {
        Ok(h) => h,
        Err(e) => return format!("{{\"ok\":false,\"error\":\"{e}\"}}"),
    };
    let t_win = qpc_now();
    let core = match persistent {
        Some(pd) => create_gpu_core_reuse(pd, ghost, cw as u32, ch as u32),
        None => create_gpu_core(ghost, cw as u32, ch as u32),
    };
    let core = match core {
        Ok(c) => c,
        Err(e) => {
            unsafe {
                let _ = DestroyWindow(ghost);
            }
            return format!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'"));
        }
    };
    let t_core = qpc_now();
    let mp = match create_mesh_pipeline(
        &core,
        cw as u32,
        ch as u32,
        tiles,
        cfg.src_w,
        cfg.src_h,
        image,
        canvas.left,
        canvas.top,
    ) {
        Ok(p) => p,
        Err(e) => {
            shutdown_gpu_core(core, ghost);
            return format!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'"));
        }
    };
    let t_pipe = qpc_now();
    set_viewport(&core, cw as u32, ch as u32);
    bind_mesh_state(&core, &mp);
    let t_init = qpc_now();
    let init_ms = ticks_to_ms(t_init - t0, freq);
    let init_window_ms = ticks_to_ms(t_win - t0, freq);
    let init_device_swapchain_dcomp_ms = ticks_to_ms(t_core - t_win, freq);
    let init_device_ms = core.init_device_ms;
    let init_swapchain_ms = core.init_swapchain_ms;
    let init_dcomp_ms = core.init_dcomp_ms;
    let init_pipeline_texture_ms = ticks_to_ms(t_pipe - t_core, freq);
    let init_shader_compile_ms = mp.init_shader_compile_ms;
    let init_pipeline_resources_ms = mp.init_pipeline_resources_ms;
    let init_bind_ms = ticks_to_ms(t_init - t_pipe, freq);
    let probe = GpuMemProbe::from_adapter(&core.adapter);
    let adapter_luid = probe.adapter_luid.clone();
    let (gm_init_l, gm_init_nl) = probe.query_mb();
    let mut gm_peak_l = gm_init_l;
    let mut gm_peak_nl = gm_init_nl;
    let mesh_origin_ok = mp.canvas_origin == [canvas.left as f32, canvas.top as f32];
    let mesh_origin = mp.canvas_origin;

    let timer = HiResTimer::new();
    let i_geom = GeometryF::from_rect(target_rect);
    let mut first_cpu_work_ms = 0.0;
    let mut first_draw_ms = 0.0;
    let mut first_present_ms = 0.0;
    let mut first_submit_ms = 0.0;
    let mut first_dwmflush_ms = 0.0;
    let mut first_total_ms = 0.0;
    let mut first_frame_wall_ms = 0.0;
    let mut presented = 0u32;
    let mut degenerate_frames = 0u32;
    let mut present_failures = 0u32;
    let mut first_present_hr = String::from("S_OK");
    let mut steady_cpu: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut steady_draw: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut steady_present: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut steady_submit: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut steady_total: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut steady_intervals: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut prev_end: Option<i64> = None;
    let mut prev_presented = false;

    let pm_loop0 = proc_metrics();
    let loop_t0 = qpc_now();
    let n = cfg.frames.max(2);
    'outer: for i in 0..n {
        let frame_start = qpc_now();
        let raw = i as f32 / (n - 1) as f32;
        let p = {
            let p = raw.clamp(0.0, 1.0);
            p * p * (3.0 - 2.0 * p)
        };
        let grid = warp_grid(GeometryF::from_rect(src_rect), i_geom, p, tiles, tiles, false);
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for pt in &grid {
            min_x = min_x.min(pt.x);
            max_x = max_x.max(pt.x);
            min_y = min_y.min(pt.y);
            max_y = max_y.max(pt.y);
        }
        let degenerate = (max_x - min_x) < 2.0 || (max_y - min_y) < 2.0;

        let rf0 = qpc_now();
        let mut cpu_end = rf0;
        let mut draw_end = rf0;
        let mut submit_end = rf0;
        let mut presented_this = false;
        let mut first_this = false;
        if !degenerate {
            if update_mesh_vertices(&core, &mp, &grid, cfg.src_w, cfg.src_h).is_err() {
                break 'outer;
            }
            cpu_end = qpc_now();
            match draw_mesh(&core, &mp, sync_interval) {
                Ok(()) => {
                    draw_end = qpc_now();
                    submit_end = draw_end;
                    if presented == 0 {
                        unsafe {
                            ShowWindow(ghost, SW_SHOWNOACTIVATE);
                        }
                        let df0 = qpc_now();
                        unsafe {
                            let _ = DwmFlush();
                        }
                        let df1 = qpc_now();
                        first_cpu_work_ms = ticks_to_ms(cpu_end - rf0, freq);
                        first_draw_ms = ticks_to_ms(draw_end - cpu_end, freq);
                        first_present_ms = ticks_to_ms(submit_end - draw_end, freq);
                        first_submit_ms = ticks_to_ms(submit_end - cpu_end, freq);
                        first_dwmflush_ms = ticks_to_ms(df1 - df0, freq);
                        first_this = true;
                    }
                    presented += 1;
                    presented_this = true;
                }
                Err(hr) => {
                    present_failures += 1;
                    if present_failures == 1 {
                        first_present_hr = format!("0x{:08X}", hr.0 as u32);
                    }
                    draw_end = qpc_now();
                    submit_end = draw_end;
                    break 'outer;
                }
            }
        } else {
            degenerate_frames += 1;
        }
        let rf1 = qpc_now();
        let frame_total = ticks_to_ms(rf1 - frame_start, freq);
        if first_this {
            first_total_ms = frame_total;
            first_frame_wall_ms = ticks_to_ms(rf1 - t0, freq);
        }
        let is_steady = presented_this && !first_this;
        if is_steady {
            steady_cpu.push(ticks_to_ms(cpu_end - rf0, freq));
            steady_draw.push(ticks_to_ms(draw_end - cpu_end, freq));
            steady_present.push(ticks_to_ms(submit_end - draw_end, freq));
            steady_submit.push(ticks_to_ms(submit_end - cpu_end, freq));
            steady_total.push(frame_total);
            if prev_presented {
                if let Some(pe) = prev_end {
                    steady_intervals.push(ticks_to_ms(rf1 - pe, freq));
                }
            }
        }
        prev_presented = presented_this;
        prev_end = Some(rf1);
        if i + 1 < n {
            let now = qpc_now();
            let spent = ticks_to_ms(now - rf0, freq);
            let wait_ms = cfg.interval_ms - spent;
            if let Some(t) = &timer {
                t.sleep_ms(wait_ms);
            } else {
                std::thread::sleep(std::time::Duration::from_millis(wait_ms.max(0.0) as u64));
            }
        }
        if let Some((l, nl)) = probe.query() {
            gm_peak_l = gm_peak_l.max(l as f64 / 1048576.0);
            gm_peak_nl = gm_peak_nl.max(nl as f64 / 1048576.0);
        }
    }
    let loop_t1 = qpc_now();
    let pm_loop1 = proc_metrics();
    let loop_wall_ms = ticks_to_ms(loop_t1 - loop_t0, freq);
    let loop_cpu_ms = (pm_loop1.cpu_s - pm_loop0.cpu_s) * 1000.0;
    let loop_cpu_one_core = if loop_wall_ms > 0.0 { loop_cpu_ms / loop_wall_ms * 100.0 } else { 0.0 };
    let device_removed = match unsafe { core.device.GetDeviceRemovedReason() } {
        Ok(()) => "S_OK".to_string(),
        Err(e) => hr_hex(&e),
    };
    let adapter_name = core.adapter_name.clone();

    let tc0 = qpc_now();
    drop(mp);
    shutdown_gpu_core(core, ghost);
    let cleanup_ms = ticks_to_ms(qpc_now() - tc0, freq);
    let (gm_after_l, gm_after_nl) = probe.query_mb();
    let pm_after = proc_metrics();
    let total_wall_ms = ticks_to_ms(qpc_now() - t0, freq);
    let total_cpu_ms = (pm_after.cpu_s - pm_before.cpu_s) * 1000.0;
    let total_cpu_one_core = if total_wall_ms > 0.0 { total_cpu_ms / total_wall_ms * 100.0 } else { 0.0 };

    let cpu_json = fmt_stats(&mut steady_cpu);
    let draw_json = fmt_stats(&mut steady_draw);
    let present_json = fmt_stats(&mut steady_present);
    let submit_json = fmt_stats(&mut steady_submit);
    let total_json = fmt_stats(&mut steady_total);
    let interval_json = fmt_stats(&mut steady_intervals);

    format!(
        concat!(
            "{{\"ok\":true,\"mode\":\"dcomp\",\"sync_interval\":{sync_interval},\"device_reused\":{device_reused},\"cold_device_init_ms\":{cold_dev:.3},",
            "\"adapter\":\"{adapter}\",\"adapter_luid\":\"{adapter_luid}\",\"probe_luid\":\"{probe_luid}\",",
            "\"canvas_w\":{cw},\"canvas_h\":{ch},\"canvas_left\":{cl},\"canvas_top\":{ct},",
            "\"mesh_canvas_origin\":[{mo_x},{mo_y}],\"mesh_origin_ok\":{origin_ok},\"input_hash\":\"{ih}\",",
            "\"src_w\":{sw},\"src_h\":{sh},",
            "\"tiles\":{tiles},\"frames\":{n},\"presented\":{presented},\"degenerate\":{degenerate_frames},",
            "\"present_failures\":{present_failures},\"first_present_hr\":\"{first_present_hr}\",",
            "\"device_removed_reason\":\"{device_removed}\",",
            "\"init_ms\":{init_ms:.3},\"init_window_ms\":{init_window_ms:.3},",
            "\"init_device_swapchain_dcomp_ms\":{init_dev:.3},\"init_device_ms\":{init_device:.3},",
            "\"init_swapchain_ms\":{init_sc:.3},\"init_dcomp_ms\":{init_dcomp:.3},",
            "\"init_pipeline_texture_ms\":{init_pipe:.3},\"init_shader_compile_ms\":{init_shader:.3},",
            "\"init_pipeline_resources_ms\":{init_res:.3},",
            "\"init_bind_ms\":{init_bind:.3},",
            "\"first_cpu_work_ms\":{first_cpu:.3},\"first_draw_ms\":{first_draw:.3},",
            "\"first_present_ms\":{first_present:.3},\"first_submit_ms\":{first_submit:.3},",
            "\"first_dwmflush_ms\":{first_dwmflush:.3},\"first_total_ms\":{first_total:.3},",
            "\"first_frame_wall_ms\":{first_wall:.3},",
            "\"steady_cpu_work_ms\":{cpu_json},\"steady_draw_ms\":{draw_json},",
            "\"steady_present_ms\":{present_json},\"steady_submit_ms\":{submit_json},",
            "\"steady_frame_total_ms\":{total_json},\"steady_interval_ms\":{interval_json},",
            "\"gpu_mem_before_mb\":[{gm_before_l:.2},{gm_before_nl:.2}],",
            "\"gpu_mem_after_init_mb\":[{gm_init_l:.2},{gm_init_nl:.2}],",
            "\"gpu_mem_peak_mb\":[{gm_peak_l:.2},{gm_peak_nl:.2}],",
            "\"gpu_mem_after_cleanup_mb\":[{gm_after_l:.2},{gm_after_nl:.2}],",
            "\"loop_wall_ms\":{loop_wall:.3},\"loop_cpu_ms\":{loop_cpu:.3},",
            "\"loop_cpu_one_core_pct\":{loop_cpu_pct:.2},",
            "\"total_wall_ms\":{total_wall:.3},\"total_cpu_ms\":{total_cpu:.3},",
            "\"total_cpu_one_core_pct\":{total_cpu_pct:.2},",
            "\"cleanup_ms\":{cleanup_ms:.3},",
            "\"ws_mb_before\":{ws_b:.3},\"ws_mb_after\":{ws_a:.3},",
            "\"private_mb_before\":{pr_b:.3},\"private_mb_after\":{pr_a:.3},",
            "\"handles_before\":{h_b},\"handles_after\":{h_a},",
            "\"gdi_before\":{g_b},\"gdi_after\":{g_a},",
            "\"user_before\":{u_b},\"user_after\":{u_a}}}"
        ),
        sync_interval = sync_interval,
        device_reused = persistent.is_some(),
        cold_dev = persistent.map(|p| p.init_ms).unwrap_or(0.0),
        adapter = adapter_name,
        adapter_luid = adapter_luid,
        probe_luid = probe0_luid,
        cw = cw,
        ch = ch,
        cl = canvas.left,
        ct = canvas.top,
        mo_x = mesh_origin[0],
        mo_y = mesh_origin[1],
        origin_ok = mesh_origin_ok,
        ih = input_hash,
        sw = sw,
        sh = sh,
        tiles = tiles,
        n = n,
        presented = presented,
        degenerate_frames = degenerate_frames,
        present_failures = present_failures,
        first_present_hr = first_present_hr,
        device_removed = device_removed,
        init_ms = init_ms,
        init_window_ms = init_window_ms,
        init_dev = init_device_swapchain_dcomp_ms,
        init_device = init_device_ms,
        init_sc = init_swapchain_ms,
        init_dcomp = init_dcomp_ms,
        init_pipe = init_pipeline_texture_ms,
        init_shader = init_shader_compile_ms,
        init_res = init_pipeline_resources_ms,
        init_bind = init_bind_ms,
        first_cpu = first_cpu_work_ms,
        first_draw = first_draw_ms,
        first_present = first_present_ms,
        first_submit = first_submit_ms,
        first_dwmflush = first_dwmflush_ms,
        first_total = first_total_ms,
        first_wall = first_frame_wall_ms,
        cpu_json = cpu_json,
        draw_json = draw_json,
        present_json = present_json,
        submit_json = submit_json,
        total_json = total_json,
        interval_json = interval_json,
        gm_before_l = gm_before_l,
        gm_before_nl = gm_before_nl,
        gm_init_l = gm_init_l,
        gm_init_nl = gm_init_nl,
        gm_peak_l = gm_peak_l,
        gm_peak_nl = gm_peak_nl,
        gm_after_l = gm_after_l,
        gm_after_nl = gm_after_nl,
        loop_wall = loop_wall_ms,
        loop_cpu = loop_cpu_ms,
        loop_cpu_pct = loop_cpu_one_core,
        total_wall = total_wall_ms,
        total_cpu = total_cpu_ms,
        total_cpu_pct = total_cpu_one_core,
        cleanup_ms = cleanup_ms,
        ws_b = pm_before.ws_mb,
        ws_a = pm_after.ws_mb,
        pr_b = pm_before.private_mb,
        pr_a = pm_after.private_mb,
        h_b = pm_before.handles,
        h_a = pm_after.handles,
        g_b = pm_before.gdi_objects,
        g_a = pm_after.gdi_objects,
        u_b = pm_before.user_objects,
        u_a = pm_after.user_objects,
    )
}

/// Renders mesh frames through DComp pipeline and CPU reference rasterizer at the same
/// phase values, reads back the GPU back buffer, and compares coverage/bbox/pixels to
/// prove both paths process the same canvas region with the same origin and input.
pub fn run_verify_mesh(
    cfg: &BenchConfig,
    src_rect: RectI32,
    target_rect: RectI32,
    mon_union: RectI32,
    image: &[u8],
) -> String {
    let canvas = match compute_canvas(src_rect, target_rect, mon_union) {
        Some(c) => c,
        None => return "{\"ok\":false,\"error\":\"compute_canvas failed\"}".to_string(),
    };
    let cw = canvas.width();
    let ch = canvas.height();
    let tiles = cfg.tiles.clamp(4, 96);
    let sw = cfg.src_w as i32;
    let sh = cfg.src_h as i32;
    let stride = (cfg.src_w * 4) as usize;
    let input_hash = image_hash(image);
    let ghost = match create_noredir_ghost(canvas.left, canvas.top, cw, ch) {
        Ok(h) => h,
        Err(e) => return format!("{{\"ok\":false,\"error\":\"{e}\"}}"),
    };
    let core = match create_gpu_core(ghost, cw as u32, ch as u32) {
        Ok(c) => c,
        Err(e) => {
            unsafe { let _ = DestroyWindow(ghost); }
            return format!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'"));
        }
    };
    let mp = match create_mesh_pipeline(
        &core, cw as u32, ch as u32, tiles, cfg.src_w, cfg.src_h, image, canvas.left, canvas.top,
    ) {
        Ok(p) => p,
        Err(e) => {
            shutdown_gpu_core(core, ghost);
            return format!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'"));
        }
    };
    let origin_ok = mp.canvas_origin == [canvas.left as f32, canvas.top as f32];
    let adapter_name = core.adapter_name.clone();
    set_viewport(&core, cw as u32, ch as u32);
    bind_mesh_state(&core, &mp);

    let staging = unsafe {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: cw as u32,
            Height: ch as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut st: Option<ID3D11Texture2D> = None;
        match core.device.CreateTexture2D(&desc, None, Some(&mut st)) {
            Ok(()) => st,
            Err(e) => {
                drop(mp);
                shutdown_gpu_core(core, ghost);
                return format!("{{\"ok\":false,\"error\":\"CreateTexture2D(staging): {}\"}}", hr_hex(&e));
            }
        }
    };
    let staging = match staging {
        Some(s) => s,
        None => {
            drop(mp);
            shutdown_gpu_core(core, ghost);
            return "{\"ok\":false,\"error\":\"no staging texture\"}".to_string();
        }
    };

    let mut rows: Vec<String> = Vec::new();
    for &p in &[0.0_f32, 0.25, 0.5, 0.75, 1.0] {
        let grid = warp_grid(
            GeometryF::from_rect(src_rect),
            GeometryF::from_rect(target_rect),
            p,
            tiles,
            tiles,
            false,
        );
        let mut gmin_x = f32::INFINITY;
        let mut gmax_x = f32::NEG_INFINITY;
        let mut gmin_y = f32::INFINITY;
        let mut gmax_y = f32::NEG_INFINITY;
        for pt in &grid {
            gmin_x = gmin_x.min(pt.x);
            gmax_x = gmax_x.max(pt.x);
            gmin_y = gmin_y.min(pt.y);
            gmax_y = gmax_y.max(pt.y);
        }
        // CPU reference on the exact same grid/canvas/origin.
        let mut cpu = vec![0u8; (cw as usize) * (ch as usize) * 4];
        crate::cpu::render_frame(
            image, sw, sh, stride, &mut cpu, cw, ch, &grid, tiles, canvas.left, canvas.top,
        );
        // GPU render into current swapchain back buffer (no Present), then read back.
        if let Err(e) = update_mesh_vertices(&core, &mp, &grid, cfg.src_w, cfg.src_h) {
            drop(mp);
            shutdown_gpu_core(core, ghost);
            return format!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'"));
        }
        render_mesh(&core, &mp);
        let readback = unsafe {
            let bb: ID3D11Texture2D = match core.swapchain.GetBuffer(0) {
                Ok(b) => b,
                Err(e) => {
                    drop(mp);
                    shutdown_gpu_core(core, ghost);
                    return format!("{{\"ok\":false,\"error\":\"GetBuffer: {}\"}}", hr_hex(&e));
                }
            };
            core.context.CopyResource(&staging, &bb);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if let Err(e) = core.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) {
                drop(mp);
                shutdown_gpu_core(core, ghost);
                return format!("{{\"ok\":false,\"error\":\"Map(staging): {}\"}}", hr_hex(&e));
            }
            let mut gpu = vec![0u8; (cw as usize) * (ch as usize) * 4];
            let row_bytes = (cw as usize) * 4;
            let src = mapped.pData as *const u8;
            for y in 0..ch as usize {
                let s = src.add(y * mapped.RowPitch as usize);
                let d = gpu.as_mut_ptr().add(y * row_bytes);
                std::ptr::copy_nonoverlapping(s, d, row_bytes);
            }
            core.context.Unmap(&staging, 0);
            gpu
        };

        let mut cov_cpu = 0u64;
        let mut cov_gpu = 0u64;
        let mut mismatch = 0u64;
        let mut max_diff = 0u8;
        let mut sum_diff = 0u64;
        let mut bmin_x = i32::MAX;
        let mut bmin_y = i32::MAX;
        let mut bmax_x = i32::MIN;
        let mut bmax_y = i32::MIN;
        let mut gmin_bx = i32::MAX;
        let mut gmin_by = i32::MAX;
        let mut gmax_bx = i32::MIN;
        let mut gmax_by = i32::MIN;
        for y in 0..ch {
            for x in 0..cw {
                let i = ((y as usize) * (cw as usize) + (x as usize)) * 4;
                let ca = cpu[i + 3];
                let ga = readback[i + 3];
                if ca != 0 {
                    cov_cpu += 1;
                    bmin_x = bmin_x.min(x); bmax_x = bmax_x.max(x);
                    bmin_y = bmin_y.min(y); bmax_y = bmax_y.max(y);
                }
                if ga != 0 {
                    cov_gpu += 1;
                    gmin_bx = gmin_bx.min(x); gmax_bx = gmax_bx.max(x);
                    gmin_by = gmin_by.min(y); gmax_by = gmax_by.max(y);
                }
                let mut dmax = 0u8;
                for c in 0..4 {
                    let d = (cpu[i + c] as i32 - readback[i + c] as i32).unsigned_abs() as u8;
                    dmax = dmax.max(d);
                }
                if dmax > 0 {
                    mismatch += 1;
                    max_diff = max_diff.max(dmax);
                    sum_diff += dmax as u64;
                }
            }
        }
        let total = (cw as u64) * (ch as u64);
        let mismatch_ratio = if total > 0 { mismatch as f64 / total as f64 } else { 0.0 };
        let bbox_cpu = if cov_cpu > 0 { format!("[{bmin_x},{bmin_y},{bmax_x},{bmax_y}]") } else { "null".to_string() };
        let bbox_gpu = if cov_gpu > 0 { format!("[{gmin_bx},{gmin_by},{gmax_bx},{gmax_by}]") } else { "null".to_string() };
        rows.push(format!(
            concat!(
                "{{\"p\":{p:.3},\"origin_ok\":{origin_ok},\"canvas_left\":{cl},\"canvas_top\":{ct},",
                "\"canvas_w\":{cw},\"canvas_h\":{ch},\"grid_screen_bbox\":[{gx0:.2},{gy0:.2},{gx1:.2},{gy1:.2}],",
                "\"coverage_cpu\":{cov_cpu},\"coverage_gpu\":{cov_gpu},\"bbox_cpu\":{bbox_cpu},\"bbox_gpu\":{bbox_gpu},",
                "\"mismatch_pixels\":{mismatch},\"mismatch_ratio\":{mismatch_ratio:.6},",
                "\"max_abs_diff\":{max_diff},\"mean_abs_diff\":{mean_diff:.4}}}"
            ),
            p = p,
            origin_ok = origin_ok,
            cl = canvas.left,
            ct = canvas.top,
            cw = cw,
            ch = ch,
            gx0 = gmin_x,
            gy0 = gmin_y,
            gx1 = gmax_x,
            gy1 = gmax_y,
            cov_cpu = cov_cpu,
            cov_gpu = cov_gpu,
            bbox_cpu = bbox_cpu,
            bbox_gpu = bbox_gpu,
            mismatch = mismatch,
            mismatch_ratio = mismatch_ratio,
            max_diff = max_diff,
            mean_diff = if mismatch > 0 { sum_diff as f64 / mismatch as f64 } else { 0.0 },
        ));
    }
    drop(mp);
    shutdown_gpu_core(core, ghost);
    format!(
        "{{\"ok\":true,\"adapter\":\"{}\",\"canvas_left\":{},\"canvas_top\":{},\"canvas_w\":{},\"canvas_h\":{},\"src_w\":{},\"src_h\":{},\"tiles\":{},\"input_hash\":\"{}\",\"mesh_canvas_origin\":[{},{}],\"origin_ok\":{},\"frames\":[{}]}}",
        adapter_name,
        canvas.left, canvas.top, cw, ch, cfg.src_w, cfg.src_h, tiles, input_hash,
        canvas.left, canvas.top, origin_ok, rows.join(",")
    )
}

fn core_name_placeholder() -> &'static str {
    "adapter"
}

fn adapter_placeholder_workaround(_p: &GpuMemProbe) -> String {
    // The adapter name is embedded via a separate formatting pass in main; keep valid JSON here.
    String::new()
}

// ---------------------------------------------------------------------------
// Compatibility checks (transparency, topmost/click-through/no-activate,
// target minimize/restore coverage, update semantics, cleanup & leak cycles)
// ---------------------------------------------------------------------------

unsafe extern "system" fn bg_wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let brush = CreateSolidBrush(COLORREF(0x00FF_0000));
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let _ = FillRect(hdc, &rc, brush);
        let _ = DeleteObject(brush.into());
        let _ = EndPaint(hwnd, &ps);
        return LRESULT(0);
    }
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_ERASEBKGND {
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, w, l)
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let v = &mut *(lparam.0 as *mut Vec<isize>);
    v.push(hwnd.0 as isize);
    BOOL(1)
}

fn z_order() -> Vec<isize> {
    let mut v: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut v as *mut Vec<isize> as isize));
    }
    v
}

fn close_rgb(px: [u8; 4], exp: [u8; 3], tol: i32) -> bool {
    let d = |a: u8, b: u8| (a as i32 - b as i32).abs() <= tol;
    d(px[0], exp[0]) && d(px[1], exp[1]) && d(px[2], exp[2])
}

fn bgra_str(px: [u8; 4]) -> String {
    format!("[{},{},{},{}]", px[0], px[1], px[2], px[3])
}

struct BgWindow {
    hwnd: HWND,
    class_name: Vec<u16>,
    brush: windows::Win32::Graphics::Gdi::HBRUSH,
    hinst: HINSTANCE,
}

fn create_bg_window(x: i32, y: i32, w: i32, h: i32) -> Result<BgWindow, String> {
    unsafe {
        let hinst_mod = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {}", hr_hex(&e)))?;
        let hinst = HINSTANCE(hinst_mod.0);
        let class_name = wide("P2C1BgClass");
        let brush = CreateSolidBrush(COLORREF(0x00FF_0000)); // pure blue
        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(bg_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: windows::Win32::UI::WindowsAndMessaging::HICON::default(),
            hCursor: windows::Win32::UI::WindowsAndMessaging::HCURSOR::default(),
            hbrBackground: brush,
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
        };
        let atom = RegisterClassW(&wc);
        if atom == 0 {
            return Err("RegisterClassW failed".into());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(wide("P2C1Bg").as_ptr()),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(hinst),
            None,
        )
        .map_err(|e| format!("CreateWindowExW(bg): {}", hr_hex(&e)))?;
        Ok(BgWindow { hwnd, class_name, brush, hinst })
    }
}

impl Drop for BgWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(self.brush.into());
            let _ = UnregisterClassW(PCWSTR(self.class_name.as_ptr()), Some(self.hinst));
        }
    }
}

fn sample_quarter(px: &[u8], w: i32, h: i32, frac: f32) -> [u8; 4] {
    bgra_at(px, w, (w as f32 * frac) as i32, h / 2)
}

fn leak_cycle(probe: &GpuMemProbe) -> Result<(ProcMetrics, (f64, f64)), String> {
    let ghost = create_noredir_ghost(450, 250, 320, 220)?;
    let core = match create_gpu_core(ghost, 320, 220) {
        Ok(c) => c,
        Err(e) => {
            unsafe {
                let _ = DestroyWindow(ghost);
            }
            return Err(e);
        }
    };
    let pp = match create_pattern_pipeline(&core) {
        Ok(p) => p,
        Err(e) => {
            shutdown_gpu_core(core, ghost);
            return Err(e);
        }
    };
    set_viewport(&core, 320, 220);
    let _ = draw_pattern(&core, &pp, 0.0, 320.0, 220.0, 1);
    unsafe {
        ShowWindow(ghost, SW_SHOWNOACTIVATE);
        let _ = DwmFlush();
    }
    std::thread::sleep(std::time::Duration::from_millis(30));
    drop(pp);
    shutdown_gpu_core(core, ghost);
    Ok((proc_metrics(), probe.query_mb()))
}

pub fn run_compat() -> String {
    let probe = GpuMemProbe::new();
    let pm_before = proc_metrics();
    let (gm_before_l, gm_before_nl) = probe.query_mb();

    let x = 300;
    let y = 200;
    let w = 700;
    let h = 500;
    let bg = match create_bg_window(x, y, w, h) {
        Ok(b) => b,
        Err(e) => return format!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'")),
    };
    unsafe {
        ShowWindow(bg.hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(bg.hwnd);
        let _ = SetWindowPos(bg.hwnd, Some(HWND_TOP), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    std::thread::sleep(std::time::Duration::from_millis(150));
    let bg_px_before = match capture_screen_rect(x, y, w, h) {
        Ok(p) => bgra_at(&p, w, w / 2, h / 2),
        Err(e) => return format!("{{\"ok\":false,\"error\":\"capture bg failed: {}\"}}", e.replace('"', "'")),
    };

    let ghost = match create_noredir_ghost(x, y, w, h) {
        Ok(g) => g,
        Err(e) => return format!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'")),
    };
    let exstyle = unsafe { GetWindowLongPtrW(ghost, GWL_EXSTYLE) as u32 };
    let style_checks = format!(
        "{{\"layered\":{},\"noredirectionbitmap\":{},\"topmost\":{},\"toolwindow\":{},\"transparent\":{},\"noactivate\":{}}}",
        (exstyle & WS_EX_LAYERED.0) != 0,
        (exstyle & WS_EX_NOREDIRECTIONBITMAP.0) != 0,
        (exstyle & WS_EX_TOPMOST.0) != 0,
        (exstyle & WS_EX_TOOLWINDOW.0) != 0,
        (exstyle & WS_EX_TRANSPARENT.0) != 0,
        (exstyle & WS_EX_NOACTIVATE.0) != 0,
    );

    let core = match create_gpu_core(ghost, w as u32, h as u32) {
        Ok(c) => c,
        Err(e) => {
            unsafe {
                let _ = DestroyWindow(ghost);
            }
            return format!(
                "{{\"ok\":true,\"stage\":\"create_gpu_core\",\"gpu_core_ok\":false,\"error\":\"{}\",\"bg_px_before\":{},\"styles\":{}}}",
                e.replace('"', "'"),
                bgra_str(bg_px_before),
                style_checks
            );
        }
    };
    let adapter_name = core.adapter_name.clone();
    let pp = match create_pattern_pipeline(&core) {
        Ok(p) => p,
        Err(e) => {
            shutdown_gpu_core(core, ghost);
            return format!(
                "{{\"ok\":false,\"error\":\"pattern pipeline: {}\"}}",
                e.replace('"', "'")
            );
        }
    };
    set_viewport(&core, w as u32, h as u32);

    let fg_before = unsafe { GetForegroundWindow() };

    // Initial frame (mode 0): quarters red opaque / green 50% / blue 50% / transparent.
    let mut initial_step = "present+show".to_string();
    let mut present_ok = draw_pattern(&core, &pp, 0.0, w as f32, h as f32, 1).is_ok();
    unsafe {
        ShowWindow(ghost, SW_SHOWNOACTIVATE);
        let _ = DwmFlush();
    }
    std::thread::sleep(std::time::Duration::from_millis(180));
    let mut cap = capture_screen_rect(x, y, w, h).unwrap_or_default();
    let mut q1 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.125) };
    if !close_rgb(q1, [0, 0, 255], 16) {
        unsafe {
            let _ = core.dcomp.Commit();
        }
        let _ = unsafe { DwmFlush() };
        std::thread::sleep(std::time::Duration::from_millis(120));
        cap = capture_screen_rect(x, y, w, h).unwrap_or_default();
        q1 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.125) };
        initial_step = "present+show+commit".to_string();
        if !close_rgb(q1, [0, 0, 255], 16) {
            present_ok = present_ok && draw_pattern(&core, &pp, 0.0, w as f32, h as f32, 1).is_ok();
            let _ = unsafe { DwmFlush() };
            std::thread::sleep(std::time::Duration::from_millis(120));
            cap = capture_screen_rect(x, y, w, h).unwrap_or_default();
            q1 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.125) };
            initial_step = "present+show+commit+present".to_string();
        }
    }
    let q2 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.375) };
    let q3 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.625) };
    let q4 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.875) };
    let q1_ok = close_rgb(q1, [0, 0, 255], 16);
    let q2_ok = close_rgb(q2, [128, 128, 0], 20);
    let q3_ok = close_rgb(q3, [255, 0, 0], 16);
    let q4_ok = close_rgb(q4, [255, 0, 0], 16);

    let fg_after = unsafe { GetForegroundWindow() };
    let fg_unchanged = fg_before.0 == fg_after.0;
    let visible = unsafe { IsWindowVisible(ghost).0 != 0 };
    let wfp = unsafe { WindowFromPoint(POINT { x: x + w / 2, y: y + h / 2 }) };
    let wfp_is_ghost = wfp.0 == ghost.0;

    let z1 = z_order();
    let gi1 = z1.iter().position(|&hh| hh == hwnd_raw(ghost));
    let bi1 = z1.iter().position(|&hh| hh == hwnd_raw(bg.hwnd));
    let ghost_above_bg_initial = matches!((gi1, bi1), (Some(g), Some(b)) if g < b);

    // Update semantics: mode 1 (left half opaque yellow, right half transparent).
    let _ = draw_pattern(&core, &pp, 1.0, w as f32, h as f32, 1);
    let _ = unsafe { DwmFlush() };
    std::thread::sleep(std::time::Duration::from_millis(160));
    let cap_u = capture_screen_rect(x, y, w, h).unwrap_or_default();
    let u_left_no_commit = if cap_u.is_empty() { [0u8; 4] } else { sample_quarter(&cap_u, w, h, 0.125) };
    let mut mode1_visible = close_rgb(u_left_no_commit, [0, 255, 255], 16);
    let mut mode1_with_commit = false;
    let mut u_left = u_left_no_commit;
    if !mode1_visible {
        unsafe {
            let _ = core.dcomp.Commit();
        }
        let _ = unsafe { DwmFlush() };
        std::thread::sleep(std::time::Duration::from_millis(120));
        let cap_c = capture_screen_rect(x, y, w, h).unwrap_or_default();
        u_left = if cap_c.is_empty() { [0u8; 4] } else { sample_quarter(&cap_c, w, h, 0.125) };
        mode1_with_commit = close_rgb(u_left, [0, 255, 255], 16);
        mode1_visible = mode1_with_commit;
    }

    // Target minimize/restore coverage.
    unsafe {
        ShowWindow(bg.hwnd, SW_MINIMIZE);
    }
    std::thread::sleep(std::time::Duration::from_millis(220));
    let ghost_visible_when_min = unsafe { IsWindowVisible(ghost).0 != 0 };
    let bg_iconic_when_min = unsafe { IsIconic(bg.hwnd).0 != 0 };
    let cap_min = capture_screen_rect(x, y, w, h).unwrap_or_default();
    let min_left = if cap_min.is_empty() { [0u8; 4] } else { sample_quarter(&cap_min, w, h, 0.125) };
    let min_right = if cap_min.is_empty() { [0u8; 4] } else { sample_quarter(&cap_min, w, h, 0.875) };
    let ghost_over_minimized_target = close_rgb(min_left, [0, 255, 255], 16);

    unsafe {
        ShowWindow(bg.hwnd, SW_RESTORE);
    }
    std::thread::sleep(std::time::Duration::from_millis(180));
    unsafe {
        // Both simulated target and ghost are topmost here; re-assert ghost topmost after restore
        // (in the product the target is non-topmost, so the topmost ghost never needs re-assertion).
        let _ = SetWindowPos(ghost, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(bg.hwnd), None, true);
        UpdateWindow(bg.hwnd);
        let _ = DwmFlush();
    }
    std::thread::sleep(std::time::Duration::from_millis(180));
    let bg_visible_after_restore = unsafe { IsWindowVisible(bg.hwnd).0 != 0 };
    let bg_iconic_after_restore = unsafe { IsIconic(bg.hwnd).0 != 0 };
    let ghost_visible_after_restore = unsafe { IsWindowVisible(ghost).0 != 0 };
    let cap_rest = capture_screen_rect(x, y, w, h).unwrap_or_default();
    let rest_left = if cap_rest.is_empty() { [0u8; 4] } else { sample_quarter(&cap_rest, w, h, 0.125) };
    let rest_right = if cap_rest.is_empty() { [0u8; 4] } else { sample_quarter(&cap_rest, w, h, 0.875) };
    let ghost_over_restored_target = close_rgb(rest_left, [0, 255, 255], 16);
    let transparent_shows_bg_after_restore = close_rgb(rest_right, [255, 0, 0], 16);
    let z2 = z_order();
    let gi2 = z2.iter().position(|&hh| hh == hwnd_raw(ghost));
    let bi2 = z2.iter().position(|&hh| hh == hwnd_raw(bg.hwnd));
    let ghost_above_bg_after_restore = matches!((gi2, bi2), (Some(g), Some(b)) if g < b);

    // Cleanup main compat resources.
    let tc0 = qpc_now();
    let freq = qpc_freq();
    drop(pp);
    shutdown_gpu_core(core, ghost);
    drop(bg);
    let cleanup_ms = ticks_to_ms(qpc_now() - tc0, freq);
    let (gm_after_l, gm_after_nl) = probe.query_mb();
    let pm_after = proc_metrics();

    // Leak cycles: create/destroy 5 times, record metrics after each cycle.
    let mut leak_entries: Vec<String> = Vec::new();
    let mut leak_err: Option<String> = None;
    for i in 0..5 {
        match leak_cycle(&probe) {
            Ok((pm, (gl, gnl))) => leak_entries.push(format!(
                "{{\"i\":{},\"handles\":{},\"gdi\":{},\"user\":{},\"ws_mb\":{:.2},\"private_mb\":{:.2},\"gpu_local_mb\":{:.2},\"gpu_nonlocal_mb\":{:.2}}}",
                i, pm.handles, pm.gdi_objects, pm.user_objects, pm.ws_mb, pm.private_mb, gl, gnl
            )),
            Err(e) => {
                leak_err = Some(e);
                break;
            }
        }
    }

    let ok = q1_ok && q2_ok && q3_ok && q4_ok && mode1_visible && ghost_over_minimized_target && ghost_over_restored_target && transparent_shows_bg_after_restore && !wfp_is_ghost;
    format!(
        concat!(
            "{{\"ok\":{ok},\"adapter\":\"{adapter}\",\"rect\":[{x},{y},{w},{h}],",
            "\"styles\":{styles},",
            "\"bg_px_before\":{bg_before},\"bg_blue_ok\":{bg_blue_ok},",
            "\"gpu_core_ok\":true,\"present_ok\":{present_ok},\"initial_step\":\"{initial_step}\",",
            "\"initial\":{{\"q1_red_opaque\":{q1},\"q2_green50_over_blue\":{q2},\"q3_blue50_over_blue\":{q3},\"q4_transparent_over_blue\":{q4},",
            "\"q1_ok\":{q1_ok},\"q2_ok\":{q2_ok},\"q3_ok\":{q3_ok},\"q4_ok\":{q4_ok}}},",
            "\"update\":{{\"mode1_without_commit_px\":{u_no},\"mode1_visible_without_commit\":{u_no_ok},",
            "\"mode1_visible_after_commit\":{u_commit_ok}}},",
            "\"window\":{{\"ghost_visible\":{visible},\"foreground_unchanged\":{fg_unchanged},",
            "\"window_from_point_is_ghost\":{wfp_ghost},\"window_from_point\":\"0x{wfp:X}\",",
            "\"ghost_above_bg_initial\":{z_init},\"ghost_above_bg_after_restore\":{z_rest}}},",
            "\"min_restore\":{{\"ghost_visible_when_target_minimized\":{vis_min},\"target_iconic_when_minimized\":{iconic_min},",
            "\"ghost_over_minimized_target\":{over_min},\"min_left_px\":{min_l},\"min_right_px\":{min_r},",
            "\"target_iconic_after_restore\":{iconic_after},\"ghost_visible_after_restore\":{vis_rest},\"bg_visible_after_restore\":{bg_vis_rest},",
            "\"ghost_over_restored_target\":{over_rest},\"transparent_shows_bg_after_restore\":{transp_bg},",
            "\"rest_left_px\":{rest_l},\"rest_right_px\":{rest_r}}},",
            "\"cleanup\":{{\"cleanup_ms\":{cleanup_ms:.3},",
            "\"gpu_mem_before_mb\":[{gm_b:.2},{gm_bn:.2}],\"gpu_mem_after_cleanup_mb\":[{gm_a:.2},{gm_an:.2}],",
            "\"handles_before\":{h_b},\"handles_after\":{h_a},",
            "\"gdi_before\":{g_b},\"gdi_after\":{g_a},",
            "\"user_before\":{u_b},\"user_after\":{u_a},",
            "\"ws_mb_before\":{ws_b:.2},\"ws_mb_after\":{ws_a:.2},",
            "\"private_mb_before\":{pr_b:.2},\"private_mb_after\":{pr_a:.2}}},",
            "\"leak_cycles\":[{leaks}],\"leak_error\":{leak_err}}}"
        ),
        ok = ok,
        adapter = adapter_name,
        x = x,
        y = y,
        w = w,
        h = h,
        styles = style_checks,
        bg_before = bgra_str(bg_px_before),
        bg_blue_ok = close_rgb(bg_px_before, [255, 0, 0], 16),
        present_ok = present_ok,
        initial_step = initial_step,
        q1 = bgra_str(q1),
        q2 = bgra_str(q2),
        q3 = bgra_str(q3),
        q4 = bgra_str(q4),
        q1_ok = q1_ok,
        q2_ok = q2_ok,
        q3_ok = q3_ok,
        q4_ok = q4_ok,
        u_no = bgra_str(u_left_no_commit),
        u_no_ok = close_rgb(u_left_no_commit, [0, 255, 255], 16),
        u_commit_ok = mode1_with_commit,
        visible = visible,
        fg_unchanged = fg_unchanged,
        wfp_ghost = wfp_is_ghost,
        wfp = wfp.0 as usize,
        z_init = ghost_above_bg_initial,
        z_rest = ghost_above_bg_after_restore,
        vis_min = ghost_visible_when_min,
        iconic_min = bg_iconic_when_min,
        over_min = ghost_over_minimized_target,
        min_l = bgra_str(min_left),
        min_r = bgra_str(min_right),
        iconic_after = bg_iconic_after_restore,
        vis_rest = ghost_visible_after_restore,
        bg_vis_rest = bg_visible_after_restore,
        over_rest = ghost_over_restored_target,
        transp_bg = transparent_shows_bg_after_restore,
        rest_l = bgra_str(rest_left),
        rest_r = bgra_str(rest_right),
        cleanup_ms = cleanup_ms,
        gm_b = gm_before_l,
        gm_bn = gm_before_nl,
        gm_a = gm_after_l,
        gm_an = gm_after_nl,
        h_b = pm_before.handles,
        h_a = pm_after.handles,
        g_b = pm_before.gdi_objects,
        g_a = pm_after.gdi_objects,
        u_b = pm_before.user_objects,
        u_a = pm_after.user_objects,
        ws_b = pm_before.ws_mb,
        ws_a = pm_after.ws_mb,
        pr_b = pm_before.private_mb,
        pr_a = pm_after.private_mb,
        leaks = leak_entries.join(","),
        leak_err = match leak_err {
            Some(e) => format!("\"{}\"", e.replace('"', "'")),
            None => "null".to_string(),
        },
    )
}

/// Informational probe: what happens if DComp targets a WS_EX_LAYERED window (product ghost style)?
pub fn run_layered_probe() -> String {
    let probe = GpuMemProbe::new();
    let x = 300;
    let y = 200;
    let w = 400;
    let h = 300;
    let bg = match create_bg_window(x, y, w, h) {
        Ok(b) => b,
        Err(e) => return format!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'")),
    };
    unsafe {
        ShowWindow(bg.hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(bg.hwnd);
        let _ = SetWindowPos(bg.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    std::thread::sleep(std::time::Duration::from_millis(120));
    let bg_px = match capture_screen_rect(x, y, w, h) {
        Ok(p) => bgra_at(&p, w, w / 2, h / 2),
        Err(_) => [0u8; 4],
    };
    let ghost = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            windows::core::w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            None,
            None,
        )
    };
    let ghost = match ghost {
        Ok(h) => h,
        Err(e) => return format!("{{\"ok\":false,\"error\":\"CreateWindowExW(layered): {}\"}}", hr_hex(&e)),
    };
    let exstyle = unsafe { GetWindowLongPtrW(ghost, GWL_EXSTYLE) as u32 };
    let has_layered = (exstyle & WS_EX_LAYERED.0) != 0;
    match create_gpu_core(ghost, w as u32, h as u32) {
        Err(e) => {
            unsafe {
                let _ = DestroyWindow(ghost);
            }
            format!(
                "{{\"ok\":true,\"layered_window\":true,\"has_layered_style\":{has_layered},\"target_created\":false,\"error\":\"{}\"}}",
                e.replace('"', "'")
            )
        }
        Ok(core) => {
            let adapter_name = core.adapter_name.clone();
            let pp = match create_pattern_pipeline(&core) {
                Ok(p) => p,
                Err(e) => {
                    shutdown_gpu_core(core, ghost);
                    return format!(
                        "{{\"ok\":true,\"layered_window\":true,\"has_layered_style\":{has_layered},\"target_created\":true,\"pipeline_error\":\"{}\"}}",
                        e.replace('"', "'")
                    );
                }
            };
            set_viewport(&core, w as u32, h as u32);
            let present_ok = draw_pattern(&core, &pp, 0.0, w as f32, h as f32, 1).is_ok();
            unsafe {
                ShowWindow(ghost, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(ghost, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                let _ = DwmFlush();
            }
            std::thread::sleep(std::time::Duration::from_millis(180));
            let cap = capture_screen_rect(x, y, w, h).unwrap_or_default();
            let q1 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.125) };
            let q2 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.375) };
            let q3 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.625) };
            let q4 = if cap.is_empty() { [0u8; 4] } else { sample_quarter(&cap, w, h, 0.875) };
            let visible_red = close_rgb(q1, [0, 0, 255], 16);
            let q2_ok = close_rgb(q2, [128, 128, 0], 20);
            let q3_ok = close_rgb(q3, [255, 0, 0], 16);
            let q4_ok = close_rgb(q4, [255, 0, 0], 16);
            let (gl, gnl) = probe.query_mb();
            drop(pp);
            shutdown_gpu_core(core, ghost);
            drop(bg);
            format!(
                "{{\"ok\":true,\"layered_window\":true,\"has_layered_style\":{has_layered},\"target_created\":true,\"adapter\":\"{adapter}\",\"present_ok\":{present_ok},\"bg_px\":{bg},\"q1_px\":{q1},\"q2_px\":{q2},\"q3_px\":{q3},\"q4_px\":{q4},\"content_visible\":{visible_red},\"q1_ok\":{visible_red},\"q2_ok\":{q2_ok},\"q3_ok\":{q3_ok},\"q4_ok\":{q4_ok},\"gpu_mem_mb\":[{gl:.2},{gnl:.2}]}}",
                has_layered = has_layered,
                adapter = adapter_name,
                present_ok = present_ok,
                bg = bgra_str(bg_px),
                q1 = bgra_str(q1),
                q2 = bgra_str(q2),
                q3 = bgra_str(q3),
                q4 = bgra_str(q4),
                visible_red = visible_red,
                q2_ok = q2_ok,
                q3_ok = q3_ok,
                q4_ok = q4_ok,
                gl = gl,
                gnl = gnl,
            )
        }
    }
}
