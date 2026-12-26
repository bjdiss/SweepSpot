//! Conformal 2D quadratic ($P_2$) triangular mesh generator for arbitrary room polygons:
//! ear-clipping base triangulation, longest-edge refinement near reflex corners, Delaunay
//! min-angle flipping, quality-checked Laplacian smoothing, and Reverse Cuthill-McKee ordering.

use crate::room::RoomPolygon;
use std::collections::{HashMap, HashSet, VecDeque};

/// One 6-node quadratic ($P_2$) triangle: 3 corners (`0..3`) and 3 edge midpoints (`3..6`:
/// `m01, m12, m20`).
#[derive(Clone, Copy, Debug)]
pub(super) struct TriElem {
    pub(super) pts: [[f64; 2]; 3],
    pub(super) bbox: [f64; 4],
    pub(super) area: f64,
    pub(super) det: f64,
    /// Constant barycentric gradients `[(dL0/dx, dL0/dy), (dL1/dx, dL1/dy), (dL2/dx, dL2/dy)]`.
    pub(super) grad_l: [[f64; 2]; 3],
    /// Global RCM-ordered node indices `[v0, v1, v2, m01, m12, m20]`.
    pub(super) nodes: [usize; 6],
}

/// One exterior boundary edge of a $P_2$ triangle (`[v0, mid, v1]`).
#[derive(Clone, Copy, Debug)]
pub(super) struct TriBoundaryEdge {
    pub(super) nodes: [usize; 3],
    pub(super) p0: [f64; 2],
    pub(super) p1: [f64; 2],
    pub(super) len: f64,
}

/// Assembled conformal $P_2$ triangular mesh ready for banded FEM eigensolving.
#[derive(Clone, Debug)]
pub(super) struct TriMeshP2 {
    pub(super) elems: Vec<TriElem>,
    pub(super) boundary: Vec<TriBoundaryEdge>,
    pub(super) n_nodes: usize,
    pub(super) bandwidth: usize,
    pub(super) total_area: f64,
}

#[inline]
fn edge_key(a: usize, b: usize) -> (usize, usize) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

#[inline]
fn signed_area2_tri(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn min_tri_angle_cos(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let d = |u: [f64; 2], v: [f64; 2]| (v[0] - u[0]).hypot(v[1] - u[1]);
    let (la, lb, lc) = (d(b, c), d(c, a), d(a, b));
    if la < 1e-9 || lb < 1e-9 || lc < 1e-9 {
        return 1.0;
    }
    let cos_a = ((lb * lb + lc * lc - la * la) / (2.0 * lb * lc)).clamp(-1.0, 1.0);
    let cos_b = ((la * la + lc * lc - lb * lb) / (2.0 * la * lc)).clamp(-1.0, 1.0);
    let cos_c = ((la * la + lb * lb - lc * lc) / (2.0 * la * lb)).clamp(-1.0, 1.0);
    // Larger cosine means smaller angle; return the maximum cosine (smallest angle).
    cos_a.max(cos_b).max(cos_c)
}

/// Build a conformal $P_2$ triangular mesh of `poly` targeting element size `h_target` while staying
/// within `max_nodes`.
pub(super) fn build_tri_mesh_p2(poly: &RoomPolygon, h_target: f64, max_nodes: usize) -> TriMeshP2 {
    let base_pts = poly.as_slice();
    let n_poly = base_pts.len();
    let mut verts: Vec<[f64; 2]> = base_pts.to_vec();
    let mut tris: Vec<[usize; 3]> = poly
        .triangulate()
        .into_iter()
        .filter(|&[a, b, c]| signed_area2_tri(verts[a], verts[b], verts[c]).abs() > 1e-10)
        .map(|[a, b, c]| if signed_area2_tri(verts[a], verts[b], verts[c]) >= 0.0 { [a, b, c] } else { [a, c, b] })
        .collect();

    // Mark reflex corners for slightly finer local grading.
    let mut reflex: Vec<[f64; 2]> = Vec::new();
    for i in 0..n_poly {
        let p = base_pts[(i + n_poly - 1) % n_poly];
        let c = base_pts[i];
        let n = base_pts[(i + 1) % n_poly];
        if (c[0] - p[0]) * (n[1] - c[1]) - (c[1] - p[1]) * (n[0] - c[0]) < -1e-9 {
            reflex.push(c);
        }
    }

    let mut bnd_edges: HashSet<(usize, usize)> = HashSet::with_capacity(n_poly * 4);
    for i in 0..n_poly {
        bnd_edges.insert(edge_key(i, (i + 1) % n_poly));
    }

    delaunay_flip(&verts, &mut tris, &bnd_edges, 24);

    // Estimate $P_2$ node count `V + E` (`E ≈ (3T + B)/2`).
    let est_nodes = |nv: usize, nt: usize, nb: usize| nv + (3 * nt + nb) / 2;
    let max_iters = 600usize;
    for iter in 0..max_iters {
        if est_nodes(verts.len(), tris.len(), bnd_edges.len()) + 8 >= max_nodes {
            break;
        }
        let mut worst: Option<(f64, (usize, usize))> = None;
        for &[a, b, c] in &tris {
            let near_reflex = reflex.iter().any(|&rc| {
                [verts[a], verts[b], verts[c]].iter().any(|&p| (p[0] - rc[0]).hypot(p[1] - rc[1]) < 1.3 * h_target)
            });
            let h_loc = if near_reflex { 0.72 * h_target } else { h_target };
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let len = (verts[v][0] - verts[u][0]).hypot(verts[v][1] - verts[u][1]);
                let ratio = len / h_loc;
                if ratio > 1.06 && worst.is_none_or(|(br, _)| ratio > br) {
                    worst = Some((ratio, edge_key(u, v)));
                }
            }
        }
        let Some((_, (u, v))) = worst else {
            break;
        };
        let mid = [0.5 * (verts[u][0] + verts[v][0]), 0.5 * (verts[u][1] + verts[v][1])];
        let m_idx = verts.len();
        verts.push(mid);
        let was_bnd = bnd_edges.remove(&(u, v));
        if was_bnd {
            bnd_edges.insert(edge_key(u, m_idx));
            bnd_edges.insert(edge_key(v, m_idx));
        }
        let mut next_tris = Vec::with_capacity(tris.len() + 2);
        for [a, b, c] in tris {
            let edges = [(a, b, c), (b, c, a), (c, a, b)];
            if let Some((e0, e1, opp)) = edges.into_iter().find(|&(x, y, _)| edge_key(x, y) == (u, v)) {
                next_tris.push([e0, m_idx, opp]);
                next_tris.push([m_idx, e1, opp]);
            } else {
                next_tris.push([a, b, c]);
            }
        }
        tris = next_tris;
        if iter % 4 == 3 {
            delaunay_flip(&verts, &mut tris, &bnd_edges, 8);
        }
    }
    delaunay_flip(&verts, &mut tris, &bnd_edges, 32);
    smooth_interior_verts(&mut verts, &tris, &bnd_edges);
    delaunay_flip(&verts, &mut tris, &bnd_edges, 16);

    assemble_p2(&verts, &tris)
}

/// Lawson interior-edge flipping maximizing minimum triangle angle (2D Delaunay criterion).
fn delaunay_flip(verts: &[[f64; 2]], tris: &mut [[usize; 3]], bnd: &HashSet<(usize, usize)>, max_passes: usize) {
    for _ in 0..max_passes {
        let mut edge_to_tris: HashMap<(usize, usize), Vec<usize>> = HashMap::with_capacity(tris.len() * 2);
        for (ti, &[a, b, c]) in tris.iter().enumerate() {
            for (u, v) in [(a, b), (b, c), (c, a)] {
                edge_to_tris.entry(edge_key(u, v)).or_default().push(ti);
            }
        }
        let mut flipped = false;
        let mut touched = vec![false; tris.len()];
        for (&ek, list) in &edge_to_tris {
            if bnd.contains(&ek) || list.len() != 2 {
                continue;
            }
            let (t0, t1) = (list[0], list[1]);
            if touched[t0] || touched[t1] {
                continue;
            }
            let Some((a, b, c)) = orient_edge_first(tris[t0], ek) else { continue };
            let Some((b2, a2, d)) = orient_edge_first(tris[t1], ek) else { continue };
            if a != a2 || b != b2 || c == d {
                continue;
            }
            let (pa, pb, pc, pd) = (verts[a], verts[b], verts[c], verts[d]);
            // Proposed diagonal `c — d`: triangles `(a, d, c)` and `(d, b, c)`.
            let s1 = signed_area2_tri(pa, pd, pc);
            let s2 = signed_area2_tri(pd, pb, pc);
            if s1 <= 1e-10 || s2 <= 1e-10 {
                continue;
            }
            let old_worst = min_tri_angle_cos(pa, pb, pc).max(min_tri_angle_cos(pb, pa, pd));
            let new_worst = min_tri_angle_cos(pa, pd, pc).max(min_tri_angle_cos(pd, pb, pc));
            if new_worst + 1e-5 < old_worst {
                tris[t0] = [a, d, c];
                tris[t1] = [d, b, c];
                touched[t0] = true;
                touched[t1] = true;
                flipped = true;
            }
        }
        if !flipped {
            break;
        }
    }
}

fn orient_edge_first(tri: [usize; 3], ek: (usize, usize)) -> Option<(usize, usize, usize)> {
    for (u, v, opp) in [(tri[0], tri[1], tri[2]), (tri[1], tri[2], tri[0]), (tri[2], tri[0], tri[1])] {
        if edge_key(u, v) == ek {
            return Some((u, v, opp));
        }
    }
    None
}

fn smooth_interior_verts(verts: &mut [[f64; 2]], tris: &[[usize; 3]], bnd: &HashSet<(usize, usize)>) {
    let mut is_bnd = vec![false; verts.len()];
    for &(u, v) in bnd {
        is_bnd[u] = true;
        is_bnd[v] = true;
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    let mut inc: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    for (ti, &[a, b, c]) in tris.iter().enumerate() {
        for &u in &[a, b, c] {
            inc[u].push(ti);
        }
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if !adj[u].contains(&v) {
                adj[u].push(v);
            }
            if !adj[v].contains(&u) {
                adj[v].push(u);
            }
        }
    }
    for _ in 0..3 {
        for v in 0..verts.len() {
            if is_bnd[v] || adj[v].is_empty() {
                continue;
            }
            let avg = [
                adj[v].iter().map(|&u| verts[u][0]).sum::<f64>() / adj[v].len() as f64,
                adj[v].iter().map(|&u| verts[u][1]).sum::<f64>() / adj[v].len() as f64,
            ];
            let cand = [0.5 * (verts[v][0] + avg[0]), 0.5 * (verts[v][1] + avg[1])];
            let old = verts[v];
            let old_q = inc[v]
                .iter()
                .map(|&ti| {
                    let [a, b, c] = tris[ti];
                    min_tri_angle_cos(verts[a], verts[b], verts[c])
                })
                .fold(f64::NEG_INFINITY, f64::max);
            verts[v] = cand;
            let ok = inc[v].iter().all(|&ti| {
                let [a, b, c] = tris[ti];
                signed_area2_tri(verts[a], verts[b], verts[c]) > 1e-10
            });
            let new_q = inc[v]
                .iter()
                .map(|&ti| {
                    let [a, b, c] = tris[ti];
                    min_tri_angle_cos(verts[a], verts[b], verts[c])
                })
                .fold(f64::NEG_INFINITY, f64::max);
            if !ok || new_q > old_q + 1e-6 {
                verts[v] = old;
            }
        }
    }
}

fn assemble_p2(verts: &[[f64; 2]], tris: &[[usize; 3]]) -> TriMeshP2 {
    // Filter degenerate/sliver triangles with the same 1e-10 area2 threshold BEFORE allocating
    // P2 DOFs so no orphaned zero-row nodes can ever enter the stiffness/mass matrices.
    let valid_tris: Vec<[usize; 3]> = tris
        .iter()
        .copied()
        .filter(|&[a, b, c]| signed_area2_tri(verts[a], verts[b], verts[c]).abs() > 1e-10)
        .collect();
    let mut vert_node: Vec<Option<usize>> = vec![None; verts.len()];
    let mut next_node = 0usize;
    for &[a, b, c] in &valid_tris {
        for v in [a, b, c] {
            if vert_node[v].is_none() {
                vert_node[v] = Some(next_node);
                next_node += 1;
            }
        }
    }

    let mut mid_id: HashMap<(usize, usize), usize> = HashMap::with_capacity(valid_tris.len() * 2);
    let mut edge_count: HashMap<(usize, usize), usize> = HashMap::with_capacity(valid_tris.len() * 2);
    let mut raw_elems: Vec<([usize; 3], [usize; 6])> = Vec::with_capacity(valid_tris.len());
    for &[a, b, c] in &valid_tris {
        let (na, nb, nc) = (vert_node[a].unwrap(), vert_node[b].unwrap(), vert_node[c].unwrap());
        let mut get_mid = |u: usize, v: usize| -> usize {
            let k = edge_key(u, v);
            *edge_count.entry(k).or_insert(0) += 1;
            *mid_id.entry(k).or_insert_with(|| {
                let id = next_node;
                next_node += 1;
                id
            })
        };
        let (m01, m12, m20) = (get_mid(a, b), get_mid(b, c), get_mid(c, a));
        raw_elems.push(([a, b, c], [na, nb, nc, m01, m12, m20]));
    }
    let n_nodes = next_node;

    // Reverse Cuthill-McKee ordering for minimal symmetric band width.
    let perm = rcm_order(n_nodes, &raw_elems);
    let mut inv_perm = vec![0usize; n_nodes];
    for (new_id, &old_id) in perm.iter().enumerate() {
        inv_perm[old_id] = new_id;
    }

    let mut elems = Vec::with_capacity(raw_elems.len());
    let mut bw = 0usize;
    let mut total_area = 0.0;
    for ([a, b, c], raw_nodes) in raw_elems {
        let pts = [verts[a], verts[b], verts[c]];
        let det = (pts[1][0] - pts[0][0]) * (pts[2][1] - pts[0][1]) - (pts[2][0] - pts[0][0]) * (pts[1][1] - pts[0][1]);
        let area = 0.5 * det.abs();
        total_area += area;
        let grad_l = [
            [(pts[1][1] - pts[2][1]) / det, (pts[2][0] - pts[1][0]) / det],
            [(pts[2][1] - pts[0][1]) / det, (pts[0][0] - pts[2][0]) / det],
            [(pts[0][1] - pts[1][1]) / det, (pts[1][0] - pts[0][0]) / det],
        ];
        let nodes = raw_nodes.map(|id| inv_perm[id]);
        let min_id = nodes.into_iter().min().unwrap_or(0);
        let max_id = nodes.into_iter().max().unwrap_or(0);
        bw = bw.max(max_id - min_id);
        let bbox = [
            pts[0][0].min(pts[1][0]).min(pts[2][0]),
            pts[0][1].min(pts[1][1]).min(pts[2][1]),
            pts[0][0].max(pts[1][0]).max(pts[2][0]),
            pts[0][1].max(pts[1][1]).max(pts[2][1]),
        ];
        elems.push(TriElem { pts, bbox, area, det, grad_l, nodes });
    }

    let mut boundary = Vec::new();
    for (&(u, v), &cnt) in &edge_count {
        if cnt == 1 {
            let m = mid_id[&(u, v)];
            let (nu, nv) = (vert_node[u].unwrap(), vert_node[v].unwrap());
            let (p0, p1) = (verts[u], verts[v]);
            let len = (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
            boundary.push(TriBoundaryEdge { nodes: [inv_perm[nu], inv_perm[m], inv_perm[nv]], p0, p1, len });
        }
    }
    TriMeshP2 { elems, boundary, n_nodes, bandwidth: bw, total_area }
}

fn rcm_order(n_nodes: usize, elems: &[([usize; 3], [usize; 6])]) -> Vec<usize> {
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n_nodes];
    for (_, nodes) in elems {
        for &u in nodes {
            for &v in nodes {
                if u != v && !adj[u].contains(&v) {
                    adj[u].push(v);
                }
            }
        }
    }
    for nbrs in &mut adj {
        nbrs.sort_unstable();
    }
    let mut visited = vec![false; n_nodes];
    let mut order = Vec::with_capacity(n_nodes);
    let mut queue = VecDeque::new();
    while order.len() < n_nodes {
        let Some(start) = (0..n_nodes).filter(|&i| !visited[i]).min_by_key(|&i| adj[i].len()) else {
            break;
        };
        // One BFS to find a pseudo-peripheral start node in this component.
        let far = bfs_farthest(start, &adj);
        visited[far] = true;
        queue.push_back(far);
        while let Some(u) = queue.pop_front() {
            order.push(u);
            let mut nexts: Vec<usize> = adj[u].iter().copied().filter(|&v| !visited[v]).collect();
            nexts.sort_by_key(|&v| adj[v].len());
            for v in nexts {
                if !visited[v] {
                    visited[v] = true;
                    queue.push_back(v);
                }
            }
        }
    }
    order.reverse();
    order
}

fn bfs_farthest(start: usize, adj: &[Vec<usize>]) -> usize {
    let mut seen = vec![false; adj.len()];
    let mut q = VecDeque::new();
    seen[start] = true;
    q.push_back(start);
    let mut last = start;
    while let Some(u) = q.pop_front() {
        last = u;
        for &v in &adj[u] {
            if !seen[v] {
                seen[v] = true;
                q.push_back(v);
            }
        }
    }
    last
}
