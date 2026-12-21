struct Scene {
    projection: mat4x4<f32>,
    room: vec4<f32>,
}

@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var overlay: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var vert_overlay: texture_2d<f32>;

struct Vertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) world: vec3<f32>,
    @location(2) material: vec3<f32>,
}

@vertex
fn vs(@location(0) point: vec3<f32>, @location(1) color: vec3<f32>, @location(2) material: vec3<f32>) -> Vertex {
    var p = scene.projection * vec4(point, 1.);
    if material.z == 4. { p.z = 0.001; }
    return Vertex(p, color, point, material);
}

@vertex
fn vs_depth(@location(0) point: vec3<f32>, @location(2) material: vec3<f32>) -> @builtin(position) vec4<f32> {
    if material.z == 3. || material.z == 4. {
        return vec4<f32>(0.0, 0.0, 2.0, 1.0);
    }
    return scene.projection * vec4(point, 1.);
}

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(p.xyx * .1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth value noise, 0..1, one cell per unit.
fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3. - 2. * f);
    let lo = mix(hash(i), hash(i + vec2(1., 0.)), u.x);
    let hi = mix(hash(i + vec2(0., 1.)), hash(i + vec2(1., 1.)), u.x);
    return mix(lo, hi, u.y);
}

@fragment
fn fs(v: Vertex) -> @location(0) vec4<f32> {
    let xy = v.world.xy;
    let uv = v.material.xy;
    let edge_d = max(abs(uv.x), abs(uv.y));
    // Compute screen-space derivatives in uniform control flow (WGSL uniformity rule).
    let fw_plank = fwidth(vec2(xy.x * 4.0, xy.y * 0.53));
    let fw_xy = fwidth(xy);
    let fw_uv = fwidth(uv);
    let fw_uv_max = max(fw_uv.x, fw_uv.y);
    var c = v.color;
    let kind = v.material.z;
    if kind == 1. || kind == 18. {
        if kind == 1. {
            let board = floor(xy.x * 4.0);
            let plank = vec2(xy.x * 4.0, xy.y * .53 + fract(board * .618));
            let seam = abs(fract(plank) - 0.5);
            let edge = smoothstep(vec2(.49, .497) - fw_plank, vec2(.5), seam);
            c *= .98 + .028 * cos(board * 46.) - .065 * max(edge.x, edge.y);
        } else {
            // Carpet: no seams, a fine pile grain (stronger for a deeper pile, uv.x = 1..3) over
            // soft mottling. Each fades to its mean before its cells get smaller than a pixel.
            let fw = max(fw_xy.x, fw_xy.y);
            let grain = (noise(xy * 16.) - .5) * (1. - smoothstep(.25, .6, fw * 16.));
            let mottle = (noise(xy * 2.5) - .5) * (1. - smoothstep(.25, .6, fw * 2.5));
            c *= 1. + (.022 + .012 * uv.x) * grain + .03 * mottle;
        }
        let gap = min(xy, scene.room.xy - xy);
        c *= .88 + .12 * smoothstep(0., .20, min(gap.x, gap.y));
        if scene.room.z > .5 && scene.room.z < 1.5 {
            let map = textureSampleLevel(overlay, linear_sampler, xy / scene.room.xy, 0.);
            c = mix(c, map.rgb, min(1., map.a * 1.18));
        }
    } else if kind == 2. {
        c *= .86 + .15 * smoothstep(0., 1.1, v.world.z);
    } else if kind == 3. {
        let q = max(abs(uv) - vec2(.62), vec2(0.));
        let alpha = .27 * (1. - smoothstep(0., .38, length(q)));
        return vec4(c, alpha);
    } else if kind == 5. {
        c *= .86 + .14 * (1. - smoothstep(.62, 1., edge_d));
    } else if kind == 6. {
        c *= .86 + .15 * smoothstep(0., 1.1, v.world.z);
        if scene.room.z > 1.5 {
            let u = select(v.world.y / scene.room.y, v.world.x / scene.room.x, scene.room.z > 2.5);
            let suv = vec2(u, 1. - v.world.z / scene.room.w);
            let map = textureSampleLevel(vert_overlay, linear_sampler, suv, 0.);
            c = mix(c, map.rgb, min(1., map.a * 1.18));
        }
    } else if kind == 7. {
        let huv = clamp(xy / scene.room.xy, vec2(0.001), vec2(0.999));
        let map = textureSampleLevel(overlay, linear_sampler, huv, 0.);
        let a = select(min(0.76, map.a * 1.18), 0.10, map.a < 0.04);
        let rgb = select(map.rgb, c, map.a < 0.04);
        return vec4(rgb, a);
    } else if kind == 8. {
        let vuv = clamp(vec2(v.world.y / scene.room.y, 1. - v.world.z / scene.room.w), vec2(0.001), vec2(0.999));
        let map = textureSampleLevel(vert_overlay, linear_sampler, vuv, 0.);
        let a = select(min(0.72, map.a * 1.14), 0.10, map.a < 0.04);
        let rgb = select(map.rgb, c, map.a < 0.04);
        return vec4(rgb, a);
    } else if kind == 9. {
        return vec4(c, uv.x);
    } else if kind == 10. {
        // Wood: anti-aliased subtle stave tone + gentle directional warmth + crisp chamfer bevel.
        let stave_coord = uv.x * 3.5;
        let stave = floor(stave_coord);
        let seam_d = abs(fract(stave_coord) - 0.5);
        let fw = fw_uv.x * 3.5;
        let seam = smoothstep(0.47 - fw, 0.5, seam_d) * (1.0 - smoothstep(0.18, 0.45, fw));
        let tone = cos(stave * 2.4 + 0.7) * 0.025 + uv.y * 0.035;
        let bevel = 1.0 - 0.12 * smoothstep(0.84, 1.0, edge_d);
        c *= (0.98 + tone - seam * 0.05) * bevel;
    } else if kind == 11. {
        // Upholstery fabric: plush cushion pillowing + subtle stitched welt border (no moiré).
        let pillow = 0.85 + 0.18 * (1.0 - smoothstep(0.38, 1.0, edge_d));
        let stitch = smoothstep(0.84 - fw_uv_max, 0.87, edge_d) * (1.0 - smoothstep(0.89, 0.92 + fw_uv_max, edge_d));
        let sheen = 0.035 * (1.0 - smoothstep(0.0, 0.8, length(uv - vec2(-0.18, 0.22))));
        c = c * (pillow - stitch * 0.06) + vec3(sheen);
    } else if kind == 12. {
        // Woven rug: smooth tonal warmth + anti-aliased inset woven border frame.
        let outer_trim = smoothstep(0.80 - fw_uv_max, 0.83, edge_d) * (1.0 - smoothstep(0.88, 0.91 + fw_uv_max, edge_d));
        let inner_line = smoothstep(0.73 - fw_uv_max, 0.75, edge_d) * (1.0 - smoothstep(0.76, 0.78 + fw_uv_max, edge_d));
        let rim = 1.0 - 0.14 * smoothstep(0.93, 1.0, edge_d);
        let center_soft = 0.96 + 0.05 * (1.0 - smoothstep(0.0, 0.9, length(uv)));
        c = mix(c * center_soft, c * 0.78, outer_trim * 0.85 + inner_line * 0.45) * rim;
    } else if kind == 13. {
        // Acoustic absorber: clean matte cloth + crisp chamfered bevel border.
        let frame = 1.0 - 0.20 * smoothstep(0.82, 1.0, edge_d);
        let grad = 0.95 + 0.07 * (uv.y * 0.5 + 0.5);
        let inner_bevel = 0.035 * (1.0 - smoothstep(0.70, 0.88, edge_d));
        c = c * grad * frame + vec3(inner_bevel * 0.45);
    } else if kind == 14. {
        // Speaker cabinet: clean satin matte gradient + crisp top chamfer highlight.
        let grad = 0.93 + 0.11 * (uv.y * 0.5 + 0.5);
        let rim = 1.0 - 0.16 * smoothstep(0.86, 1.0, edge_d);
        let hl = 0.05 * smoothstep(0.76, 0.90, uv.y) * (1.0 - smoothstep(0.90, 1.0, edge_d));
        c = c * grad * rim + vec3(hl);
    } else if kind == 15. {
        // Architectural glass: sky-light gradient + crisp diagonal specular streaks + edge tint.
        let sky = mix(c * 0.82, c * 1.16 + vec3(0.07, 0.09, 0.12), uv.y * 0.5 + 0.5);
        let d1 = uv.x * 0.68 - uv.y * 0.52;
        let streak1 = (1.0 - smoothstep(0.04, 0.24, abs(d1 - 0.18))) * 0.24;
        let streak2 = (1.0 - smoothstep(0.02, 0.11, abs(d1 + 0.26))) * 0.16;
        let fresnel = smoothstep(0.76, 1.0, edge_d) * 0.18;
        c = sky + vec3(streak1 + streak2) - c * fresnel;
    } else if kind == 16. {
        // Pleated curtain drape: anti-aliased vertical folds + top gather & hem shading.
        let cycles = 3.5;
        let fw = fw_uv.x * cycles;
        let fade = 1.0 - smoothstep(0.20, 0.55, fw);
        let fold = cos((uv.x + 1.0) * 3.1415927 * cycles) * 0.14 * fade;
        let top_pinch = smoothstep(0.68, 1.0, uv.y) * 0.14;
        let hem = smoothstep(0.82, 1.0, -uv.y) * 0.09;
        let edge_ao = 1.0 - 0.15 * smoothstep(0.86, 1.0, abs(uv.x));
        c = c * (0.90 + fold - top_pinch - hem) * edge_ao;
    } else if kind == 17. {
        // Brushed metal hardware: smooth anisotropic sheen + crisp edge bevel.
        let sheen = 0.85 + 0.24 * (1.0 - abs(uv.x * 0.6 - uv.y * 0.4));
        let edge = 1.0 - 0.14 * smoothstep(0.86, 1.0, edge_d);
        c = c * sheen * edge;
    }
    return vec4(c, 1.);
}
