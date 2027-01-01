//! Times for people: what a mesh draw costs that changes nothing of the picture, into six targets and a depth as the title's main pass has them (a
//! measurement, not a test of anything).
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::barriers_cost::signature;
use super::pipelines::tests::compiled;
use super::testgpu::{Gpu, committed};

const EACH: u64 = 2000;
const PROGRAMS: u32 = 32;
const TARGETS: usize = 6;
const COLOUR: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
const SIZE: [u32; 2] = [1280, 720];

#[repr(C, align(8))]
struct Part<T>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, T);

#[repr(C)]
struct All {
    root: Part<*mut std::ffi::c_void>,
    mesh: Part<D3D12_SHADER_BYTECODE>,
    pixel: Part<D3D12_SHADER_BYTECODE>,
    raster: Part<D3D12_RASTERIZER_DESC>,
    depth: Part<D3D12_DEPTH_STENCIL_DESC>,
    topology: Part<D3D12_PRIMITIVE_TOPOLOGY_TYPE>,
    targets: Part<D3D12_RT_FORMAT_ARRAY>,
    depths: Part<DXGI_FORMAT>,
}

/// How the numbers of a draw come to the card.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// No draw at all.
    None,
    /// By the list.
    Plain,
    /// Read by the card, a call for each draw: as the renderer does it.
    Read,
    /// The same, with the groups in x as the number of commands too (at most one): with none there is no command.
    Counted,
    /// Read by the card, so many draws in one call.
    Together(u32),
}

/// A group of 64 triangles beside the picture (`n` makes it a program of its own).
fn mesh(n: u32) -> String {
    format!(
        "RWStructuredBuffer<uint> o : register(u0); struct V {{ float4 at : SV_Position; float4 c : COLOR; }};
        [outputtopology(\"triangle\")] [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex, out vertices V v[64], out indices uint3 t[64]) {{
            SetMeshOutputCounts(64, 64); t[i] = uint3(i, (i + 1) & 63, (i + 2) & 63);
            v[i].at = float4(3 + (i & 7) * 0.01, 3 + (i >> 3) * 0.01 + o[i] * 0.001, 0.5, 1); v[i].c = float(o[i + {n}]) * {n}; }}"
    )
}

fn pixel(n: u32) -> String {
    format!("struct O {{ float4 c[{TARGETS}] : SV_Target; }}; O main(float4 at : SV_Position, float4 c : COLOR) {{ O o; for (uint i = 0; i < {TARGETS}; ++i) o.c[i] = c * (i + {n}); return o; }}")
}

fn pipeline(gpu: &Gpu, root: &ID3D12RootSignature, n: u32) -> Option<ID3D12PipelineState> {
    let (mesh, pixel) = (compiled("ms_6_5", &mesh(n + 1))?, compiled("ps_6_5", &pixel(n + 1))?);
    let code = |c: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: c.as_ptr().cast(), BytecodeLength: c.len() };
    let mut targets = D3D12_RT_FORMAT_ARRAY { NumRenderTargets: TARGETS as u32, ..Default::default() };
    targets.RTFormats[..TARGETS].fill(COLOUR);
    let raster = D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, DepthClipEnable: true.into(), ..Default::default() };
    // (Every other one is of another depth test, as the title's are.)
    let test = if n & 1 == 0 { D3D12_COMPARISON_FUNC_GREATER_EQUAL } else { D3D12_COMPARISON_FUNC_EQUAL };
    let depth = D3D12_DEPTH_STENCIL_DESC { DepthEnable: true.into(), DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL, DepthFunc: test, ..Default::default() };
    let mut all = All {
        root: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
        mesh: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, code(&mesh)),
        pixel: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, code(&pixel)),
        raster: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, raster),
        depth: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL, depth),
        topology: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE),
        targets: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, targets),
        depths: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, DXGI_FORMAT_D32_FLOAT),
    };
    let desc = D3D12_PIPELINE_STATE_STREAM_DESC { SizeInBytes: size_of::<All>(), pPipelineStateSubobjectStream: (&raw mut all).cast() };
    // SAFETY: a description that is whole while this is asked.
    Some(unsafe { gpu.device.cast::<ID3D12Device2>().unwrap().CreatePipelineState(&desc) }.expect("a pipeline"))
}

fn target(d: &ID3D12Device, format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: SIZE[0].into(),
        Height: SIZE[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    };
    let mut r: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { d.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut r) }.expect("a target");
    r.expect("a target")
}

#[test]
#[ignore = "a measurement"]
fn what_draws_with_nothing_to_show_cost() {
    let Some(gpu) = Gpu::get() else { return };
    let d = &gpu.device;
    let root = signature(d);
    let Some(states) = (0..PROGRAMS).map(|n| pipeline(&gpu, &root, n)).collect::<Option<Vec<_>>>() else { return };
    // SAFETY: plain creations and lists of our own, run to their end; the buffers hold what the draws read.
    unsafe {
        let heap = |kind, count| -> ID3D12DescriptorHeap { d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: count, ..Default::default() }).unwrap() };
        let (colours, depths) = (heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, TARGETS as u32), heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1));
        let step = d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
        let places: Vec<_> = (0..TARGETS).map(|n| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: colours.GetCPUDescriptorHandleForHeapStart().ptr + n * step }).collect();
        let depth_place = depths.GetCPUDescriptorHandleForHeapStart();
        let pictures: Vec<_> = places.iter().map(|_| target(d, COLOUR, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET)).collect();
        let depth = target(d, DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE);
        pictures.iter().zip(&places).for_each(|(picture, &place)| d.CreateRenderTargetView(picture, None, place));
        d.CreateDepthStencilView(&depth, None, depth_place);

        let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, ..Default::default() };
        let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
        let mut calls: Option<ID3D12CommandSignature> = None;
        d.CreateCommandSignature(&desc, None, &mut calls).unwrap();
        let calls = calls.unwrap();
        let read = committed(d, D3D12_HEAP_TYPE_DEFAULT, 65536, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        gpu.write_buffer(&read, 0, &[0; 65536]);
        let numbers = committed(d, D3D12_HEAP_TYPE_DEFAULT, EACH * 24, D3D12_RESOURCE_FLAG_NONE);
        // The first half says nought, the second one group.
        let words: Vec<u8> = (0..EACH * 6).flat_map(|i| u32::from(i >= EACH * 3).to_le_bytes()).collect();
        gpu.write_buffer(&numbers, 0, &words);
        let mut queries: Option<ID3D12QueryHeap> = None;
        d.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut queries).unwrap();
        let (queries, times) = (queries.unwrap(), committed(d, D3D12_HEAP_TYPE_DEFAULT, 16, D3D12_RESOURCE_FLAG_NONE));
        let rate = gpu.queue.GetTimestampFrequency().unwrap() as f64;
        // (name, groups, how, another program after so many draws)
        for (name, groups, way, turns) in [
            ("no draw, another program each time", 0, Way::None, 1),
            ("nothing", 0, Way::Read, 0),
            ("nothing, counted", 0, Way::Counted, 0),
            ("nothing, plain", 0, Way::Plain, 0),
            ("nothing, 4 in a call", 0, Way::Together(4), 0),
            ("nothing, 100 in a call", 0, Way::Together(100), 0),
            ("nothing, another program before each", 0, Way::Read, 1),
            ("nothing, counted, another program before each", 0, Way::Counted, 1),
            ("nothing, plain, another program before each", 0, Way::Plain, 1),
            ("a group beside the picture", 1, Way::Read, 0),
            ("a group beside the picture, counted", 1, Way::Counted, 0),
            ("a group beside the picture, plain", 1, Way::Plain, 0),
            ("a group beside the picture, 4 in a call", 1, Way::Together(4), 0),
            ("a group beside the picture, 100 in a call", 1, Way::Together(100), 0),
            ("a group beside the picture, another program before each", 1, Way::Read, 1),
            ("a group beside the picture, counted, another program before each", 1, Way::Counted, 1),
            ("a group beside the picture, plain, another program before each", 1, Way::Plain, 1),
        ] {
            let mut all = Vec::new();
            for _ in 0..9 {
                gpu.run(|l| {
                    l.SetGraphicsRootSignature(&root);
                    l.SetPipelineState(&states[0]);
                    l.SetGraphicsRootUnorderedAccessView(0, read.GetGPUVirtualAddress());
                    l.OMSetRenderTargets(TARGETS as u32, Some(places.as_ptr()), false, Some(&depth_place));
                    l.RSSetViewports(&[D3D12_VIEWPORT { Width: SIZE[0] as f32, Height: SIZE[1] as f32, MaxDepth: 1.0, ..Default::default() }]);
                    l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: SIZE[0] as i32, bottom: SIZE[1] as i32 }]);
                    l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                    for i in 0..EACH {
                        if turns != 0 && i % turns == 0 {
                            l.SetPipelineState(&states[(i / turns) as usize % states.len()]);
                        }
                        l.SetGraphicsRootUnorderedAccessView(0, read.GetGPUVirtualAddress() + 256 * (i & 7));
                        let at = groups * EACH * 12 + i * 12;
                        match way {
                            Way::None => {}
                            Way::Plain => l.DispatchMesh(groups as u32, 1, 1),
                            Way::Read => l.ExecuteIndirect(&calls, 1, &numbers, at, None, 0),
                            Way::Counted => l.ExecuteIndirect(&calls, 1, &numbers, at, &numbers, at),
                            Way::Together(n) if i % u64::from(n) == 0 => l.ExecuteIndirect(&calls, n, &numbers, at, None, 0),
                            Way::Together(_) => {}
                        }
                    }
                    l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                    l.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
                });
                let t: Vec<u64> = gpu.read_buffer(&times, 0, 16).chunks(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
                all.push((t[1] - t[0]) as f64 / rate * 1e6 / EACH as f64);
            }
            all.sort_by(f64::total_cmp);
            println!("  {:7.3} us at least, {:7.3} in the middle  {name}", all[0], all[all.len() / 2]);
        }
    }
    let said = gpu.complaints();
    println!("{} complaints{}", said.len(), said.first().map_or(String::new(), |s| format!(": {s}")));
}
