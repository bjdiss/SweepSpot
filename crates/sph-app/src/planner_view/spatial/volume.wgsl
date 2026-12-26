struct VolUniforms {
    inv_projection: mat4x4<f32>,
    room: vec4<f32>,   // width, length, max_height, phase
    params: vec4<f32>, // viewport_w, viewport_h, dark_flag, reserved
}

@group(0) @binding(0) var<uniform> vol: VolUniforms;
@group(0) @binding(1) var volume_tex: texture_3d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var depth_tex: texture_depth_2d;

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(pos[idx], 0.0, 1.0);
}

fn intersect_room(ro: vec3<f32>, rd: vec3<f32>, hi: vec3<f32>) -> vec2<f32> {
    let inv = 1.0 / rd;
    let t0 = -ro * inv;
    let t1 = (hi - ro) * inv;
    let tmin = min(t0, t1);
    let tmax = max(t0, t1);
    let enter = max(max(tmin.x, tmin.y), tmin.z);
    let exit = min(min(tmax.x, tmax.y), tmax.z);
    return vec2<f32>(enter, exit);
}

fn ign(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let vp = max(vol.params.xy, vec2<f32>(1.0));
    let ndc = vec2<f32>(frag.x / vp.x * 2.0 - 1.0, 1.0 - frag.y / vp.y * 2.0);

    let p0 = (vol.inv_projection * vec4<f32>(ndc, 0.0, 1.0)).xyz;
    let p1 = (vol.inv_projection * vec4<f32>(ndc, 1.0, 1.0)).xyz;
    let rd = p1 - p0;
    let safe_rd = select(rd, vec3<f32>(1e-6), abs(rd) < vec3<f32>(1e-6));

    let scene_depth = textureLoad(depth_tex, vec2<i32>(frag.xy), 0);
    let hit = intersect_room(p0, safe_rd, vol.room.xyz);
    let t_enter = max(hit.x, 0.0);
    let t_exit = min(hit.y, scene_depth);
    if t_exit <= t_enter {
        discard;
    }

    let ray_len_m = (t_exit - t_enter) * length(rd);
    // Adaptive step count: fewer steps on short grazing rays, finer sampling across long diagonals.
    let steps = u32(clamp(ceil(ray_len_m / 0.085), 24.0, 96.0));
    let dt = (t_exit - t_enter) / f32(steps);
    let dt_m = ray_len_m / f32(steps);
    let jitter = ign(frag.xy);
    let cos_p = cos(vol.room.w);
    let sin_p = sin(vol.room.w);
    let inv_room = 1.0 / vol.room.xyz;
    let dark = vol.params.z > 0.5;
    let density_gain = select(1.0, 1.12, dark);
    let step_scale = (dt_m / 0.16) * density_gain;

    var accum = vec4<f32>(0.0);
    for (var i = 0u; i < steps; i = i + 1u) {
        let t = t_enter + (f32(i) + jitter) * dt;
        let wp = p0 + rd * t;
        let uvw = clamp(wp * inv_room, vec3<f32>(0.001), vec3<f32>(0.999));
        let sample = textureSampleLevel(volume_tex, linear_sampler, uvw, 0.0);
        let mask = smoothstep(0.35, 0.80, sample.b);
        if mask <= 0.001 {
            continue;
        }
        let re = (sample.r * 2.0 - 1.0) * 1.5;
        let im = (sample.g * 2.0 - 1.0) * 1.5;
        let p = re * cos_p - im * sin_p;
        let mag = abs(p);
        if mag < 0.20 {
            continue;
        }

        let norm_m = min(1.0, (mag - 0.20) * (1.0 / 0.80));
        let sd = (mag - 0.58) * (1.0 / 0.105);
        let shell = exp(-(sd * sd));
        let alpha = min(0.85, (norm_m * norm_m * 0.24 + shell * 0.12) * step_scale * mask);
        let hi_col = vec3<f32>(0.937 + shell * 0.06, 0.267 + shell * 0.20, 0.267 + shell * 0.16);
        let lo_col = vec3<f32>(0.231 + shell * 0.14, 0.510 + shell * 0.22, 0.965);
        let col = select(lo_col, hi_col, p >= 0.0);

        let w = (1.0 - accum.a) * alpha;
        accum = vec4<f32>(accum.rgb + w * col, accum.a + w);
        if accum.a > 0.94 {
            break;
        }
    }

    if accum.a <= 0.002 {
        discard;
    }
    return accum;
}
