use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use naga::back::{glsl, hlsl, msl};
use naga::proc::BoundsCheckPolicies;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use naga::{ResourceBinding, ShaderStage};

const ENTRY_POINTS: &[(ShaderStage, &str, &str)] = &[
    (ShaderStage::Vertex, "vs_rect", "ui_vs_rect.glsl"),
    (ShaderStage::Fragment, "fs_rect", "ui_fs_rect.glsl"),
    (ShaderStage::Vertex, "vs_hbgpu", "ui_vs_hbgpu.glsl"),
    (ShaderStage::Fragment, "fs_hbgpu_draw", "ui_fs_hbgpu_draw.glsl"),
    (ShaderStage::Fragment, "fs_hbgpu_paint", "ui_fs_hbgpu_paint.glsl"),
    (ShaderStage::Vertex, "vs_image", "ui_vs_image.glsl"),
    (ShaderStage::Fragment, "fs_image", "ui_fs_image.glsl"),
];

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR");
    let out_path = Path::new(&out_dir);

    let wgsl_path = Path::new(&manifest_dir).join("../thing-hbgpu/shaders/hbgpu.wgsl");
    println!("cargo::rerun-if-changed={}", wgsl_path.display());

    let wgsl_src = fs::read_to_string(&wgsl_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", wgsl_path.display()));
    let module = naga::front::wgsl::parse_str(&wgsl_src)
        .unwrap_or_else(|e| panic!("WGSL parse failed:\n{}", e.emit_to_string(&wgsl_src)));
    let info = Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("WGSL validation failed:\n{e:?}"));

    // 1. Canonical WGSL
    fs::write(out_path.join("ui_shader.wgsl"), &wgsl_src).expect("write ui_shader.wgsl");

    // 2. HLSL SM 5.0 (naga 30.0.2)
    let mut hlsl_binding_map = hlsl::BindingMap::default();
    let bt = |space: u8, register: u32| hlsl::BindTarget {
        space,
        register,
        binding_array_size: None,
        dynamic_storage_buffer_offsets_index: None,
        restrict_indexing: false,
    };
    hlsl_binding_map.insert(ResourceBinding { group: 0, binding: 0 }, bt(0, 0));
    hlsl_binding_map.insert(ResourceBinding { group: 0, binding: 1 }, bt(0, 1));
    hlsl_binding_map.insert(ResourceBinding { group: 0, binding: 2 }, bt(0, 2));
    hlsl_binding_map.insert(ResourceBinding { group: 0, binding: 3 }, bt(0, 3));
    hlsl_binding_map.insert(ResourceBinding { group: 0, binding: 4 }, bt(0, 4));
    hlsl_binding_map.insert(ResourceBinding { group: 1, binding: 0 }, bt(0, 0));
    hlsl_binding_map.insert(ResourceBinding { group: 1, binding: 1 }, bt(0, 0));

    let mut sampler_buffer_binding_map = hlsl::SamplerIndexBufferBindingMap::default();
    sampler_buffer_binding_map.insert(hlsl::SamplerIndexBufferKey { group: 1 }, bt(1, 1));

    let hlsl_options = hlsl::Options {
        shader_model: hlsl::ShaderModel::V5_0,
        binding_map: hlsl_binding_map,
        fake_missing_bindings: false,
        special_constants_binding: Some(bt(0, 1)),
        sampler_heap_target: hlsl::SamplerHeapBindTargets {
            standard_samplers: bt(0, 0),
            comparison_samplers: bt(1, 0),
        },
        sampler_buffer_binding_map,
        ..Default::default()
    };
    let hlsl_pipeline = hlsl::PipelineOptions { entry_point: None };
    let mut hlsl_body = String::new();
    let hlsl_refl = hlsl::Writer::new(&mut hlsl_body, &hlsl_options, &hlsl_pipeline)
        .write(&module, &info, None)
        .expect("naga HLSL write failed");
    for res in &hlsl_refl.entry_point_names {
        if let Err(err) = res {
            panic!("naga HLSL entry point reflection error: {err}");
        }
    }
    // Lower naga's SM 5.1 sampler-heap + ConstantBuffer<NagaConstants> lines to drop-in SM 5.0 bindings.
    let old_naga_constants = "ConstantBuffer<NagaConstants> _NagaConstants: register(b1);";
    let new_naga_constants = "cbuffer _NagaConstants : register(b1) { NagaConstants _NagaConstants; }";
    let const_matches = hlsl_body.matches(old_naga_constants).count();
    assert_eq!(
        const_matches, 1,
        "expected exactly 1 ConstantBuffer<NagaConstants> in naga HLSL output, found {const_matches}"
    );
    let hlsl_body = hlsl_body.replacen(old_naga_constants, new_naga_constants, 1);

    let old_sampler_heap = "\
Texture2D<float4> img_tex : register(t0);
SamplerState nagaSamplerHeap[2048]: register(s0, space0);
SamplerComparisonState nagaComparisonSamplerHeap[2048]: register(s0, space1);
StructuredBuffer<uint> nagaGroup1SamplerIndexArray : register(t1, space1);
static const SamplerState img_sampler = nagaSamplerHeap[nagaGroup1SamplerIndexArray[0]];";
    let new_sampler_direct = "\
Texture2D<float4> img_tex : register(t0);
SamplerState img_sampler : register(s0);";
    let heap_matches = hlsl_body.matches(old_sampler_heap).count();
    assert_eq!(
        heap_matches, 1,
        "expected exactly 1 single-sampler nagaSamplerHeap block in naga HLSL output, found {heap_matches}"
    );
    let hlsl_body = hlsl_body.replacen(old_sampler_heap, new_sampler_direct, 1);

    let hlsl_banner = "\
// Generated by naga 30.0.2 from hbgpu.wgsl (HLSL Shader Model 5.0).
// Storage buffers (clips @ t1, instances @ t2, stops @ t3, hb_gpu_atlas @ t4)
// lower to ByteAddressBuffer (Unity GraphicsBuffer.Target.Raw), NOT StructuredBuffer and NOT cbuffer.
// Uniforms: globals @ b0; cbuffer _NagaConstants { NagaConstants _NagaConstants; } @ b1 (set first_instance = batch.start).
// Image texture & sampler: img_tex @ t0, img_sampler @ s0 (drop-in Unity ShaderLab / DX11 FXC vs_5_0/ps_5_0 / DX12 DXC).
";
    let hlsl_out = format!("{hlsl_banner}{hlsl_body}");
    assert!(!hlsl_out.contains("nagaSamplerHeap"), "ui_shader.hlsl must not contain nagaSamplerHeap");
    assert!(
        !hlsl_out.contains("nagaComparisonSamplerHeap"),
        "ui_shader.hlsl must not contain nagaComparisonSamplerHeap"
    );
    assert!(
        !hlsl_out.contains("nagaGroup1SamplerIndexArray"),
        "ui_shader.hlsl must not contain nagaGroup1SamplerIndexArray"
    );
    assert!(!hlsl_out.contains("space0"), "ui_shader.hlsl must not contain space0");
    assert!(!hlsl_out.contains("space1"), "ui_shader.hlsl must not contain space1");
    assert!(
        !hlsl_out.contains("ConstantBuffer<"),
        "ui_shader.hlsl must not contain ConstantBuffer<"
    );
    fs::write(out_path.join("ui_shader.hlsl"), hlsl_out)
        .expect("write ui_shader.hlsl");

    // 3. GLSL 430 (7 entry points; omit DRAW_PARAMETERS -> uniform uint naga_vs_first_instance)
    let mut glsl_binding_map = glsl::BindingMap::default();
    glsl_binding_map.insert(ResourceBinding { group: 0, binding: 0 }, 0);
    glsl_binding_map.insert(ResourceBinding { group: 0, binding: 1 }, 1);
    glsl_binding_map.insert(ResourceBinding { group: 0, binding: 2 }, 2);
    glsl_binding_map.insert(ResourceBinding { group: 0, binding: 3 }, 3);
    glsl_binding_map.insert(ResourceBinding { group: 0, binding: 4 }, 4);
    glsl_binding_map.insert(ResourceBinding { group: 1, binding: 0 }, 0);
    glsl_binding_map.insert(ResourceBinding { group: 1, binding: 1 }, 0);

    let glsl_options = glsl::Options {
        version: glsl::Version::Desktop(430),
        writer_flags: glsl::WriterFlags::empty(),
        binding_map: glsl_binding_map,
        zero_initialize_workgroup_memory: true,
    };

    for &(stage, entry, filename) in ENTRY_POINTS {
        let glsl_pipeline = glsl::PipelineOptions {
            shader_stage: stage,
            entry_point: entry.to_string(),
            multiview: None,
        };
        let mut glsl_body = String::new();
        let refl = glsl::Writer::new(
            &mut glsl_body,
            &module,
            &info,
            &glsl_options,
            &glsl_pipeline,
            BoundsCheckPolicies::default(),
        )
        .expect("naga GLSL writer init failed")
        .write()
        .unwrap_or_else(|e| panic!("naga GLSL write failed for {entry}: {e}"));

        let mut header = format!(
            "// Generated by naga 30.0.2 from hbgpu.wgsl (GLSL 430 core, entry: {entry}).\n\
             // Draw base instance: set uniform uint naga_vs_first_instance = batch.start on vertex stage.\n"
        );
        if !refl.texture_mapping.is_empty() {
            let mut entries: Vec<_> = refl.texture_mapping.iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            for (combined_name, mapping) in entries {
                let tex = &module.global_variables[mapping.texture];
                let samp = mapping
                    .sampler
                    .map(|h| module.global_variables[h].name.as_deref().unwrap_or("sampler"))
                    .unwrap_or("none");
                let _ = writeln!(
                    header,
                    "// Combined sampler2D '{combined_name}' <- texture '{}', sampler '{samp}' (binding 0).",
                    tex.name.as_deref().unwrap_or("tex")
                );
            }
        }
        // Keep `#version ...` as line 1 for strict GLSL driver compliance.
        let glsl_out = if let Some(nl) = glsl_body.find('\n') {
            let (first_line, rest) = glsl_body.split_at(nl + 1);
            format!("{first_line}{header}{rest}")
        } else {
            format!("{glsl_body}\n{header}")
        };
        fs::write(out_path.join(filename), glsl_out)
            .unwrap_or_else(|e| panic!("write {filename}: {e}"));
    }

    // 4. MSL 2.3
    let mut msl_resources = msl::BindingMap::default();
    for (b, slot) in [(0, 0u8), (1, 1), (2, 2), (3, 3), (4, 4)] {
        msl_resources.insert(
            ResourceBinding { group: 0, binding: b },
            msl::BindTarget {
                buffer: Some(slot),
                ..Default::default()
            },
        );
    }
    msl_resources.insert(
        ResourceBinding { group: 1, binding: 0 },
        msl::BindTarget {
            texture: Some(0),
            ..Default::default()
        },
    );
    msl_resources.insert(
        ResourceBinding { group: 1, binding: 1 },
        msl::BindTarget {
            sampler: Some(msl::BindSamplerTarget::Resource(0)),
            ..Default::default()
        },
    );
    let mut per_entry_point_map = msl::EntryPointResourceMap::default();
    for &(_, entry, _) in ENTRY_POINTS {
        per_entry_point_map.insert(
            entry.to_string(),
            msl::EntryPointResources {
                resources: msl_resources.clone(),
                sizes_buffer: Some(5),
                ..Default::default()
            },
        );
    }
    let msl_options = msl::Options {
        lang_version: (2, 3),
        per_entry_point_map,
        fake_missing_bindings: false,
        ..Default::default()
    };
    let msl_pipeline = msl::PipelineOptions::default();
    let mut msl_body = String::new();
    let msl_info = msl::Writer::new(&mut msl_body)
        .write(&module, &info, &msl_options, &msl_pipeline)
        .expect("naga MSL write failed");
    for res in &msl_info.entry_point_names {
        if let Err(err) = res {
            panic!("naga MSL entry point error: {err}");
        }
    }
    let msl_banner = "\
// Generated by naga 30.0.2 from hbgpu.wgsl (MSL 2.3).
// Buffers: globals @ buffer(0), clips @ buffer(1), instances @ buffer(2), stops @ buffer(3), hb_gpu_atlas @ buffer(4), runtime array sizes @ buffer(5).
// Image: img_tex @ texture(0), img_sampler @ sampler(0).
";
    fs::write(out_path.join("ui_shader.msl"), format!("{msl_banner}{msl_body}"))
        .expect("write ui_shader.msl");
}
