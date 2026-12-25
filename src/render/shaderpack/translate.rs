//! Legacy OptiFine GLSL -> Vulkan-style GLSL 450 -> SPIR-V.

use super::preprocess::{Tok, arguments, join, tokenize};
use anyhow::{Result, bail};
use naga::ShaderStage;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Draws terrain vertices.
    Geometry,
    Fullscreen,
}

/// `(name, type, components)`; matrices are listed separately.
pub const VECTORS: &[(&str, &str)] = &[
    ("cameraPosition", "vec3"), ("previousCameraPosition", "vec3"), ("sunPosition", "vec3"), ("moonPosition", "vec3"),
    ("shadowLightPosition", "vec3"), ("upPosition", "vec3"), ("skyColor", "vec3"), ("fogColor", "vec3"),
    ("near", "float"), ("far", "float"), ("viewWidth", "float"), ("viewHeight", "float"), ("aspectRatio", "float"),
    ("frameTimeCounter", "float"), ("frameTime", "float"), ("sunAngle", "float"), ("shadowAngle", "float"),
    ("rainStrength", "float"), ("wetness", "float"), ("screenBrightness", "float"), ("eyeAltitude", "float"),
    ("nightVision", "float"), ("blindness", "float"), ("centerDepthSmooth", "float"), ("fogStart", "float"), ("fogEnd", "float"),
    ("worldTime", "int"), ("worldDay", "int"), ("moonPhase", "int"), ("frameCounter", "int"), ("isEyeInWater", "int"),
    ("heldItemId", "int"), ("heldBlockLightValue", "int"), ("hideGUI", "int"), ("fogMode", "int"),
    ("eyeBrightness", "ivec2"), ("eyeBrightnessSmooth", "ivec2"), ("atlasSize", "ivec2"),
];
pub const MATRICES: &[&str] = &[
    "gbufferModelView", "gbufferModelViewInverse", "gbufferProjection", "gbufferProjectionInverse",
    "gbufferPreviousModelView", "gbufferPreviousProjection", "shadowModelView", "shadowModelViewInverse",
    "shadowProjection", "shadowProjectionInverse", "rb_modelview", "rb_projection",
];

/// Texture bindings: colortex0-7 at 3-10, then the rest.
pub const BIND_DEPTH0: u32 = 11;
pub const BIND_DEPTH1: u32 = 12;
pub const BIND_SHADOW0: u32 = 13;
pub const BIND_SHADOW1: u32 = 14;
pub const BIND_SHADOWCOLOR: u32 = 15;
pub const BIND_NOISE: u32 = 16;
pub const BIND_BLOCKS: u32 = 17;
pub const BIND_BLOCK_SAMPLER: u32 = 18;

fn sampler_binding(name: &str) -> Option<u32> {
    Some(match name {
        "gcolor" => 3,
        "gdepth" => 4,
        "gnormal" => 5,
        "composite" => 6,
        "depthtex0" | "gdepthtex" => BIND_DEPTH0,
        "depthtex1" | "depthtex2" => BIND_DEPTH1,
        "shadow" | "watershadow" | "shadowtex0" => BIND_SHADOW0,
        "shadowtex1" => BIND_SHADOW1,
        "shadowcolor" | "shadowcolor0" | "shadowcolor1" => BIND_SHADOWCOLOR,
        "noisetex" => BIND_NOISE,
        _ => {
            if let Some(n) = name.strip_prefix("colortex").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n < 8) {
                return Some(3 + n);
            }
            let n = name.strip_prefix("gaux")?.parse::<u32>().ok().filter(|n| (1..=4).contains(n))?;
            6 + n
        }
    })
}

fn header() -> String {
    let mut s = String::from("#version 450\nlayout(std140, set = 0, binding = 0) uniform RbUniforms {\n");
    for m in MATRICES {
        s += &format!("mat4 u_{m};\n");
    }
    for (v, _) in VECTORS {
        s += &format!("vec4 u_{v};\n");
    }
    s + "} rb;\n"
}

/// Shared by both stages of geometry programs. `rb_v_uv.x` carries `layer * 64 + 8 + u`.
const VERTEX_PRELUDE: &str = r"
layout(location = 0) in uvec2 rb_data;
layout(location = 1) in ivec3 rb_origin;
layout(location = 2) in uint rb_kind;
layout(location = 14) out vec4 rb_v_tint;
vec4 rb_Vertex; vec3 rb_Normal; vec4 rb_Color; vec4 rb_Uv; vec4 rb_Lm; vec4 rb_Entity; vec4 rb_Tangent;
void rb_unpack() {
    uint a = rb_data.x; uint b = rb_data.y;
    vec3 p; uint n; vec2 lm = vec2(0.0, 15.0); vec2 uv = vec2(0.0); float layer = 4096.0; float solid = 0.0;
    if (rb_kind == 0u) {
        p = vec3(float(a & 511u), float((a >> 9u) & 511u), float((a >> 18u) & 511u)) / 16.0;
        n = (a >> 27u) & 7u;
        uint t = (b >> 11u) & 4095u;
        float ao = 0.45 + 0.55 * float(a >> 30u) / 3.0;
        rb_Color = vec4(vec3(float(t >> 8u), float((t >> 4u) & 15u), float(t & 15u)) / 15.0, 1.0);
        rb_v_tint = vec4(rb_Color.rgb, 1.0 - float(b >> 31u));
        rb_Color.rgb *= ao;
        lm = vec2(float((b >> 27u) & 15u), float((b >> 23u) & 15u));
        layer = float(b & 2047u);
        if (n < 2u) { uv = vec2(p.z, 16.0 - p.y); } else if (n < 4u) { uv = vec2(p.x, p.z); } else { uv = vec2(p.x, 16.0 - p.y); }
    } else {
        float cell = float(1u << (rb_kind - 1u));
        p = vec3(float(a & 63u) * cell, float((a >> 12u) & 511u) - 64.0, float((a >> 6u) & 63u) * cell);
        n = (a >> 21u) & 7u;
        rb_Color = vec4(float(b & 255u), float((b >> 8u) & 255u), float((b >> 16u) & 255u), 255.0) / 255.0;
        rb_v_tint = vec4(1.0, 1.0, 1.0, 0.0);
    }
    if (n == 0u) { rb_Normal = vec3(-1.0, 0.0, 0.0); } else if (n == 1u) { rb_Normal = vec3(1.0, 0.0, 0.0); }
    else if (n == 2u) { rb_Normal = vec3(0.0, -1.0, 0.0); } else if (n == 3u) { rb_Normal = vec3(0.0, 1.0, 0.0); }
    else if (n == 4u) { rb_Normal = vec3(0.0, 0.0, -1.0); } else if (n == 5u) { rb_Normal = vec3(0.0, 0.0, 1.0); }
    else { rb_Normal = vec3(0.0, 1.0, 0.0); }
    vec3 cam = floor(rb.u_cameraPosition.xyz);
    rb_Vertex = vec4(vec3(rb_origin - ivec3(cam)) - (rb.u_cameraPosition.xyz - cam) + p, 1.0);
    rb_Uv = vec4(layer * 64.0 + 8.0 + uv.x, uv.y, 0.0, 1.0);
    rb_Lm = vec4(lm * 16.0, 0.0, 1.0);
    rb_Entity = vec4(0.0);
    rb_Tangent = vec4(n < 2u ? vec3(0.0, 0.0, 1.0) : vec3(1.0, 0.0, 0.0), 1.0);
}
";

const FULLSCREEN_PRELUDE: &str = r"
vec4 rb_Vertex; vec3 rb_Normal; vec4 rb_Color; vec4 rb_Uv; vec4 rb_Lm; vec4 rb_Entity; vec4 rb_Tangent;
void rb_unpack() {
    vec2 p = vec2(float((gl_VertexIndex << 1) & 2), float(gl_VertexIndex & 2));
    rb_Vertex = vec4(p, 0.0, 1.0); rb_Normal = vec3(0.0, 0.0, 1.0); rb_Color = vec4(1.0);
    rb_Uv = vec4(p, 0.0, 1.0); rb_Lm = vec4(0.0); rb_Entity = vec4(0.0); rb_Tangent = vec4(1.0);
}
";

const FRAGMENT_PRELUDE: &str = r"
layout(set = 0, binding = 1) uniform sampler rb_linear;
layout(set = 0, binding = 2) uniform sampler rb_point;
";

const ATLAS: &str = r"
layout(location = 14) in vec4 rb_v_tint;
layout(set = 0, binding = 17) uniform texture2DArray rb_blocks;
layout(set = 0, binding = 18) uniform sampler rb_block_sampler;
vec4 rb_atlas(vec2 uv) {
    float layer = floor(uv.x / 64.0);
    if (layer >= 4096.0) { return vec4(1.0); }
    vec4 c = texture(sampler2DArray(rb_blocks, rb_block_sampler), vec3(uv.x - layer * 64.0 - 8.0, uv.y, layer));
    if (rb_v_tint.a > 0.5) {
        vec3 t = max(rb_v_tint.rgb, vec3(0.02));
        c.rgb *= mix(vec3(1.0), rb_v_tint.rgb, c.a) / t;
        c.a = 1.0;
    }
    return c;
}
vec4 rb_lightmap(vec2 lm) {
    vec2 l = clamp(lm, vec2(0.0), vec2(1.0));
    float day = clamp(rb.u_sunPosition.w, 0.1, 1.0);
    return vec4(max(vec3(1.0, 0.9, 0.75) * pow(l.x, 2.2), vec3(pow(l.y, 1.6) * day)) + 0.03, 1.0);
}
";

const TEXMAT: &str = "mat4 rb_texmat(int i) { if (i == 1 || i == 2) { return mat4(0.00390625, 0.0, 0.0, 0.0, 0.0, 0.00390625, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.03125, 0.03125, 0.0, 1.0); } return mat4(1.0); }\n";

/// What a parsed stage declares, needed to link the pair.
#[derive(Default, Debug)]
pub struct Stage {
    body: Vec<Tok>,
    /// Interface variables by name.
    varyings: BTreeMap<String, String>,
    samplers: BTreeSet<String>,
    globals: String,
    outputs: BTreeMap<String, u32>,
    pub consts: HashMap<String, f64>,
}

fn ident(s: &str) -> Tok {
    Tok::Ident(s.into())
}

/// Splits `TYPE a, b[2] = x` into names (array suffix kept in the type).
fn declarators(toks: &[Tok]) -> Vec<(String, String)> {
    let mut it = toks.iter().filter(|t| !matches!(t.text(), "highp" | "mediump" | "lowp"));
    let Some(ty) = it.next().map(|t| t.text().to_string()) else { return vec![] };
    let rest: Vec<Tok> = it.cloned().collect();
    let wrapped: Vec<Tok> = tokenize("(").into_iter().chain(rest).chain(tokenize(")")).collect();
    let Some((parts, _)) = arguments(&wrapped, 0) else { return vec![] };
    parts
        .iter()
        .filter_map(|p| {
            let name = p.first()?.text().to_string();
            let array: String = p.iter().skip(1).take_while(|t| !t.is("=")).map(Tok::text).collect();
            Some((name, format!("{ty}{array}")))
        })
        .collect()
}

/// Pulls global declarations out of a preprocessed stage.
pub fn parse(toks: Vec<Tok>, stage: ShaderStage) -> Result<Stage> {
    let mut out = Stage::default();
    let mut i = 0;
    while i < toks.len() {
        // One global item: a declaration ending in `;` or a definition ending in `}`.
        let start = i;
        let mut depth = 0i32;
        let mut is_block = false;
        while i < toks.len() {
            match toks[i].text() {
                "{" => {
                    depth += 1;
                    is_block = true;
                }
                "(" | "[" => depth += 1,
                ")" | "]" => depth -= 1,
                "}" => {
                    depth -= 1;
                    if depth == 0 && !toks.get(i + 1).is_some_and(|t| t.is(";")) && toks[start..i].iter().any(|t| t.is("(")) && !toks[start..i].iter().take_while(|t| !t.is("{")).any(|t| t.is("=")) {
                        i += 1;
                        break;
                    }
                }
                ";" if depth == 0 => {
                    i += 1;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        let item = &toks[start..i];
        if item.is_empty() {
            break;
        }
        // Strip qualifiers, remembering the ones that matter.
        let mut j = 0;
        let mut location = None;
        let mut qualifier = None;
        while let Some(t) = item.get(j) {
            match t.text() {
                "layout" => {
                    let Some((args, next)) = arguments(item, j + 1) else { bail!("malformed layout()") };
                    for a in args {
                        if a.first().is_some_and(|t| t.is("location")) {
                            location = a.last().and_then(|t| t.text().parse().ok());
                        }
                    }
                    j = next;
                    continue;
                }
                "flat" | "smooth" | "noperspective" | "centroid" | "invariant" | "precise" => {}
                "uniform" | "varying" | "attribute" | "in" | "out" => qualifier = Some(t.text().to_string()),
                _ => break,
            }
            j += 1;
        }
        let decl = &item[j..item.len().saturating_sub(usize::from(!is_block))];
        match qualifier.as_deref() {
            None => {
                if item[0].is("const") && item.len() >= 6 && item[3].is("=") {
                    let sign = if item[4].is("-") { -1.0 } else { 1.0 };
                    let v = item[4 + usize::from(sign < 0.0)].text().trim_end_matches(['f', 'F', 'u']).parse::<f64>();
                    if let Ok(v) = v {
                        out.consts.insert(item[2].text().into(), v * sign);
                    }
                    // Format directives name GL enums that do not exist here.
                    if item[2].text().ends_with("Format") {
                        continue;
                    }
                }
                if item[0].is("precision") || item.len() == 1 {
                    continue;
                }
                out.body.extend_from_slice(item);
            }
            Some("uniform") => {
                if is_block {
                    bail!("uniform blocks are not supported");
                }
                for (name, ty) in declarators(decl) {
                    if ty.contains("sampler") {
                        out.samplers.insert(name);
                    } else if !MATRICES.contains(&name.as_str()) && !VECTORS.iter().any(|v| v.0 == name) {
                        // Custom uniforms read as zero rather than failing the whole pack.
                        out.globals += &format!("{ty} {name} = {ty}(0);\n");
                    }
                }
            }
            Some("attribute") => {}
            Some("in") if stage == ShaderStage::Vertex => {}
            Some("out") if stage == ShaderStage::Fragment => {
                for (n, (name, _)) in declarators(decl).into_iter().enumerate() {
                    let next = out.outputs.len() as u32;
                    out.outputs.insert(name, location.map_or(next, |l: u32| l + n as u32));
                }
            }
            Some(_) => {
                for (name, ty) in declarators(decl) {
                    out.varyings.insert(name, ty);
                }
            }
        }
    }
    Ok(out)
}

/// Replaces legacy built-ins and texture calls.
fn rewrite(toks: &[Tok], s: &Stage, kind: Kind, stage: ShaderStage, used: &mut BTreeSet<String>) -> Result<Vec<Tok>> {
    let mut out: Vec<Tok> = Vec::with_capacity(toks.len());
    let mut i = 0;
    let atlas = |n: &str| kind == Kind::Geometry && matches!(n, "texture" | "tex" | "gtexture");
    while i < toks.len() {
        let t = &toks[i];
        let member = out.last().is_some_and(|p| p.is("."));
        let Tok::Ident(name) = t else {
            out.push(t.clone());
            i += 1;
            continue;
        };
        if member {
            out.push(t.clone());
            i += 1;
            continue;
        }
        let call = toks.get(i + 1).is_some_and(|t| t.is("("));
        const SAMPLE: &[(&str, &str)] = &[
            ("texture2D", "texture"), ("texture", "texture"), ("texture2DLod", "textureLod"), ("textureLod", "textureLod"), ("texture2DLodEXT", "textureLod"),
            ("texelFetch", "texelFetch"), ("texelFetch2D", "texelFetch"), ("texture2DGradARB", "textureGrad"), ("textureGrad", "textureGrad"),
            ("textureSize", "textureSize"), ("textureSize2D", "textureSize"), ("shadow2D", "shadow"), ("shadow2DLod", "shadow"),
        ];
        if call && let Some((_, f)) = SAMPLE.iter().find(|(n, _)| n == name) {
            let Some((args, next)) = arguments(toks, i + 1) else { bail!("unbalanced call to {name}") };
            let sampler = args.first().filter(|a| a.len() == 1).map(|a| a[0].text().to_string()).unwrap_or_default();
            if !s.samplers.contains(&sampler) {
                bail!("{name}() on `{sampler}`, which is not a global sampler");
            }
            let mut rest = Vec::new();
            for a in &args[1..] {
                rest.push(rewrite(a, s, kind, stage, used)?);
            }
            i = next;
            let args_src = rest.iter().map(|a| join(a).trim().to_string()).collect::<Vec<_>>();
            let first = args_src.first().cloned().unwrap_or_default();
            if atlas(&sampler) {
                out.extend(tokenize(&match *f {
                    "textureSize" => "ivec2(1024)".to_string(),
                    _ => format!("rb_atlas(vec2({first}))"),
                }));
                continue;
            }
            if kind == Kind::Geometry && sampler == "lightmap" {
                out.extend(tokenize(&format!("rb_lightmap(vec2({first}))")));
                continue;
            }
            let Some(binding) = sampler_binding(&sampler) else {
                // normals, specular and custom textures: neutral values.
                out.extend(tokenize(match (*f, sampler.as_str()) {
                    ("textureSize", _) => "ivec2(1)",
                    (_, "normals") => "vec4(0.5, 0.5, 1.0, 1.0)",
                    _ => "vec4(0.0)",
                }));
                continue;
            };
            used.insert(sampler.clone());
            let depth = matches!(binding, BIND_DEPTH0 | BIND_DEPTH1 | BIND_SHADOW0 | BIND_SHADOW1);
            let samp = if depth { "rb_point" } else { "rb_linear" };
            let tex = format!("rb_t_{sampler}");
            // The shared sampler clamps; noise is the one texture packs expect to tile.
            let first = if binding == BIND_NOISE && matches!(*f, "texture" | "textureLod" | "textureGrad") { format!("fract({first})") } else { first };
            let combined = format!("sampler2D({tex}, {samp})");
            let shadow = |p: &str| format!("vec4(step({p}.z, textureLod({combined}, {p}.xy, 0.0).x))");
            let code = match *f {
                "shadow" => shadow(&format!("vec3({first})")),
                // `sampler2DShadow` with the modern overload returns a float.
                "texture" if depth && rest.first().is_some_and(|a| a.len() > 1 && a[0].is("vec3")) => format!("({}).x", shadow(&format!("({first})"))),
                // Depth has one mip, and explicit LOD also works in non-uniform control flow.
                "texture" if depth => format!("textureLod({combined}, {first}, 0.0)"),
                "texture" => format!("texture({combined}, {first})"),
                "textureLod" | "textureGrad" => format!("{f}({combined}, {first}, {})", args_src[1..].join(", ")),
                "textureSize" => format!("textureSize({combined}, 0)"),
                g => format!("{g}({combined}, {})", args_src.join(", ")),
            };
            out.extend(tokenize(&code));
            continue;
        }
        i += 1;
        let replacement = match name.as_str() {
            "main" => "rb_main".to_string(),
            "gl_Vertex" => "rb_Vertex".into(),
            "gl_Normal" => "rb_Normal".into(),
            "gl_Color" if stage == ShaderStage::Vertex => "rb_Color".into(),
            "gl_MultiTexCoord0" | "vaUV0" | "mc_midTexCoord" => "rb_Uv".into(),
            "gl_MultiTexCoord1" | "gl_MultiTexCoord2" => "rb_Lm".into(),
            "mc_Entity" => "rb_Entity".into(),
            "at_tangent" => "rb_Tangent".into(),
            "gl_ModelViewMatrix" => "rb.u_rb_modelview".into(),
            "gl_ProjectionMatrix" => "rb.u_rb_projection".into(),
            "gl_ModelViewProjectionMatrix" => "(rb.u_rb_projection * rb.u_rb_modelview)".into(),
            "gl_NormalMatrix" => "mat3(rb.u_rb_modelview)".into(),
            "gl_VertexID" => "gl_VertexIndex".into(),
            "gl_FragColor" => {
                out.extend(tokenize("rb_out0"));
                continue;
            }
            "gl_FragData" => {
                let n = toks.get(i + 1).map(|t| t.text().to_string()).unwrap_or_default();
                if toks.get(i).is_none_or(|t| !t.is("[")) || n.parse::<u32>().is_err() {
                    bail!("gl_FragData needs a constant index");
                }
                i += 3;
                out.push(ident(&format!("rb_out{n}")));
                continue;
            }
            "gl_TextureMatrix" => {
                let n = toks.get(i + 1).map(|t| t.text().to_string()).unwrap_or_default();
                i += 3;
                out.extend(tokenize(&format!("rb_texmat({n})")));
                continue;
            }
            "ftransform" => {
                i += 2;
                out.extend(tokenize("(rb.u_rb_projection * rb.u_rb_modelview * rb_Vertex)"));
                continue;
            }
            n if s.outputs.contains_key(n) => format!("rb_out{}", s.outputs[n]),
            n if MATRICES.contains(&n) => format!("rb.u_{n}"),
            n => match VECTORS.iter().find(|v| v.0 == n) {
                // A local variable may reuse the name; declarations follow a type name.
                Some(_) if out.last().is_some_and(|p| matches!(p.text(), "float" | "int" | "vec2" | "vec3" | "vec4" | "ivec2")) => format!("l_{n}"),
                Some((_, ty)) => match *ty {
                    "vec3" => format!("(rb.u_{n}.xyz)"),
                    "int" => format!("int(rb.u_{n}.x)"),
                    "ivec2" => format!("ivec2(rb.u_{n}.xy)"),
                    _ => format!("(rb.u_{n}.x)"),
                },
                // Words that became reserved after GLSL 1.20.
                None if matches!(n, "sample" | "common" | "filter" | "active" | "partition" | "input" | "output" | "buffer" | "shared") => format!("rb_{n}"),
                None => n.to_string(),
            },
        };
        out.extend(tokenize(&replacement));
    }
    Ok(out)
}

fn components(ty: &str) -> Option<&'static str> {
    // Boolean and matrix varyings cannot cross stages as they are.
    Some(match ty {
        "float" => "float",
        "vec2" => "vec2",
        "vec3" => "vec3",
        "vec4" => "vec4",
        "int" => "int",
        "ivec2" => "ivec2",
        "ivec3" => "ivec3",
        "uint" => "uint",
        _ => return None,
    })
}

/// Emits a linked vertex/fragment pair. `targets` maps shader outputs to attachment slots.
pub fn link(vs: &Stage, fs: &Stage, kind: Kind, targets: usize, flip: bool) -> Result<(String, String)> {
    // Matrices are split into column varyings.
    let mut slots: Vec<(String, String, usize)> = Vec::new(); // name, scalar type, columns
    for (name, ty) in &vs.varyings {
        if let Some(c) = components(ty) {
            slots.push((name.clone(), c.into(), 1));
        } else if let Some(n) = ty.strip_prefix("mat").and_then(|n| n.parse::<usize>().ok()) {
            slots.push((name.clone(), format!("vec{n}"), n));
        } else {
            bail!("varying {name} has the unsupported type {ty}");
        }
    }
    let locations: usize = slots.iter().map(|s| s.2).sum();
    if locations > 14 {
        bail!("too many varyings ({locations})");
    }
    let mut used = BTreeSet::new();
    let vbody = rewrite(&vs.body, vs, kind, ShaderStage::Vertex, &mut used)?;
    if !used.is_empty() {
        bail!("texture reads in vertex shaders are not supported");
    }
    let fbody = rewrite(&fs.body, fs, kind, ShaderStage::Fragment, &mut used)?;

    let mut v = header();
    let mut f = header();
    f += FRAGMENT_PRELUDE;
    if kind == Kind::Geometry {
        f += ATLAS;
    }
    let (mut copies_out, mut copies_in) = (String::new(), String::new());
    let mut at = 0;
    for (name, ty, columns) in &slots {
        let flat = if ty.contains("int") { "flat " } else { "" };
        let full = &vs.varyings[name];
        v += &format!("{full} {name};\n");
        let read = fs.varyings.contains_key(name);
        if read {
            f += &format!("{} {name};\n", fs.varyings[name]);
        }
        for c in 0..*columns {
            let var = format!("rb_i_{name}_{c}");
            v += &format!("layout(location = {at}) {flat}out {ty} {var};\n");
            f += &format!("layout(location = {at}) {flat}in {ty} {var};\n");
            let index = if *columns > 1 { format!("[{c}]") } else { String::new() };
            copies_out += &format!("{var} = {name}{index};\n");
            if read {
                copies_in += &format!("{name}{index} = {var};\n");
            }
            at += 1;
        }
    }
    for (name, ty) in &fs.varyings {
        if !vs.varyings.contains_key(name) {
            f += &format!("{ty} {name} = {ty}(0);\n");
        }
    }
    v += if kind == Kind::Geometry { VERTEX_PRELUDE } else { FULLSCREEN_PRELUDE };
    v += TEXMAT;
    v += &vs.globals;
    v += &join(&vbody);
    // OpenGL clip space -> wgpu: depth 0..1, and rows stored bottom-up for off-screen targets.
    let y = if flip { "gl_Position.y = -gl_Position.y;" } else { "" };
    v += &format!("void main() {{\nrb_unpack();\nrb_main();\n{copies_out}gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;\n{y}\n}}\n");

    for s in &used {
        let b = sampler_binding(s).expect("only bound samplers are marked used");
        f += &format!("layout(set = 0, binding = {b}) uniform texture2D rb_t_{s};\n");
    }
    for n in 0..targets {
        f += &format!("layout(location = {n}) out vec4 rb_o{n};\n");
    }
    // Outputs are written through globals because packs read and swizzle them freely.
    for n in 0..8 {
        f += &format!("vec4 rb_out{n} = vec4(0.0, 0.0, 0.0, 1.0);\n");
    }
    f += &fs.globals;
    f += &join(&fbody);
    let writes: String = (0..targets).map(|n| format!("rb_o{n} = vec4(rb_out{n});\n")).collect();
    f += &format!("void main() {{\n{copies_in}rb_main();\n{writes}}}\n");
    Ok((v, f))
}

/// Compiles Vulkan GLSL to SPIR-V words.
pub fn to_spirv(src: &str, stage: ShaderStage) -> Result<Vec<u32>> {
    let mut front = naga::front::glsl::Frontend::default();
    let module = front.parse(&naga::front::glsl::Options::from(stage), src).map_err(|e| anyhow::anyhow!("{}", describe(&e, src)))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| anyhow::anyhow!("{}", e.emit_to_string(src).lines().take(6).collect::<Vec<_>>().join(" | ")))?;
    let mut options = naga::back::spv::Options { lang_version: (1, 0), ..Default::default() };
    // `link` already converts clip space; naga's own Y flip would undo it.
    options.flags.remove(naga::back::spv::WriterFlags::ADJUST_COORDINATE_SPACE);
    let pipeline = naga::back::spv::PipelineOptions { shader_stage: stage, entry_point: "main".into() };
    naga::back::spv::write_vec(&module, &info, &options, Some(&pipeline)).map_err(|e| anyhow::anyhow!("SPIR-V: {e}"))
}

fn describe(e: &naga::front::glsl::ParseErrors, src: &str) -> String {
    e.errors
        .iter()
        .take(3)
        .map(|e| {
            let l = e.meta.location(src);
            let line = src.lines().nth(l.line_number.saturating_sub(1) as usize).unwrap_or_default().trim();
            format!("{} near `{}`", e.kind, line.chars().take(120).collect::<String>())
        })
        .collect::<Vec<_>>()
        .join("; ")
}
