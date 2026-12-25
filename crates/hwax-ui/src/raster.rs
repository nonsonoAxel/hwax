//! CPU rasterizer for egui meshes: no GPU driver is loaded (the GL/DX driver alone costs 80–450 MB).
//! Blending matches egui's GPU backends: premultiplied alpha in gamma space.
use egui::epaint::textures::TexturesDelta;
use egui::epaint::{ClippedPrimitive, Color32, ImageData, Primitive, TextureId, Vertex};
use std::collections::HashMap;

struct Tex {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}

#[derive(Default)]
pub struct Raster {
    tex: HashMap<TextureId, Tex>,
}

#[derive(Clone, Copy)]
struct Clip {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Raster {
    pub fn set_textures(&mut self, d: &TexturesDelta) {
        for (id, deltas) in &d.set {
            for delta in deltas {
                let ImageData::Color(img) = &delta.image;
                let (iw, ih, src) = (img.width(), img.height(), img.pixels());
                match delta.pos {
                    None => {
                        self.tex.insert(*id, Tex { w: iw, h: ih, px: src.to_vec() });
                    }
                    Some([x, y]) => {
                        let Some(t) = self.tex.get_mut(id) else { continue };
                        if x >= t.w || y >= t.h {
                            continue;
                        }
                        let cw = iw.min(t.w - x);
                        for row in 0..ih.min(t.h - y) {
                            let dst = (y + row) * t.w + x;
                            t.px[dst..dst + cw].copy_from_slice(&src[row * iw..row * iw + cw]);
                        }
                    }
                }
            }
        }
    }

    pub fn free_textures(&mut self, d: &TexturesDelta) {
        for id in &d.free {
            self.tex.remove(id);
        }
    }

    /// `buf` is 0x00RRGGBB, `w * h` pixels.
    pub fn render(&self, buf: &mut [u32], w: usize, h: usize, prims: &[ClippedPrimitive], ppp: f32, clear: Color32) {
        buf.fill(pack(clear));
        for p in prims {
            let r = p.clip_rect;
            let clip = Clip {
                x0: ((r.min.x * ppp).round() as i32).max(0),
                y0: ((r.min.y * ppp).round() as i32).max(0),
                x1: ((r.max.x * ppp).round() as i32).min(w as i32),
                y1: ((r.max.y * ppp).round() as i32).min(h as i32),
            };
            if clip.x0 >= clip.x1 || clip.y0 >= clip.y1 {
                continue;
            }
            match &p.primitive {
                Primitive::Mesh(m) => {
                    let tex = self.tex.get(&m.texture_id);
                    for t in m.indices.as_chunks::<3>().0 {
                        let v = |i: u32| m.vertices.get(i as usize);
                        if let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) {
                            triangle(buf, w, clip, tex, [a, b, c], ppp);
                        }
                    }
                }
                Primitive::Clear(_) | Primitive::Callback(_) => {}
            }
        }
    }
}

fn pack(c: Color32) -> u32 {
    (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32
}

fn edge(a: (f32, f32), b: (f32, f32), p: (f32, f32)) -> f32 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

/// Antisymmetric tie-break: a pixel centre on an edge shared by two triangles is drawn exactly once.
fn owns(a: (f32, f32), b: (f32, f32)) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    dy > 0.0 || (dy == 0.0 && dx > 0.0)
}

/// Premultiplied source over opaque destination, integer math (x/255 rounded).
#[inline]
fn blend(d: u32, s: [u32; 4]) -> u32 {
    let ia = 255 - s[3];
    let ch = |sh: u32, sv: u32| {
        let x = ((d >> sh) & 0xff) * ia + 128;
        (sv + ((x + (x >> 8)) >> 8)).min(255) << sh
    };
    ch(16, s[0]) | ch(8, s[1]) | ch(0, s[2])
}

fn triangle(buf: &mut [u32], w: usize, clip: Clip, tex: Option<&Tex>, mut v: [&Vertex; 3], ppp: f32) {
    let pt = |v: &Vertex| (v.pos.x * ppp, v.pos.y * ppp);
    let mut p = [pt(v[0]), pt(v[1]), pt(v[2])];
    let mut area = edge(p[0], p[1], p[2]);
    if area.abs() < 1e-6 || !area.is_finite() {
        return;
    }
    if area < 0.0 {
        v.swap(1, 2);
        p.swap(1, 2);
        area = -area;
    }
    let x0 = (p.iter().map(|q| q.0).fold(f32::MAX, f32::min).floor() as i32).max(clip.x0);
    let x1 = (p.iter().map(|q| q.0).fold(f32::MIN, f32::max).ceil() as i32).min(clip.x1);
    let y0 = (p.iter().map(|q| q.1).fold(f32::MAX, f32::min).floor() as i32).max(clip.y0);
    let y1 = (p.iter().map(|q| q.1).fold(f32::MIN, f32::max).ceil() as i32).min(clip.y1);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    // Edge i is opposite vertex i: E_i(x, y) = a*x + b*y + c, >= 0 inside.
    let lin = |a: (f32, f32), b: (f32, f32)| {
        let (ea, eb) = (-(b.1 - a.1), b.0 - a.0);
        (ea, eb, -ea * a.0 - eb * a.1, owns(a, b))
    };
    let e = [lin(p[1], p[2]), lin(p[2], p[0]), lin(p[0], p[1])];
    let inv = 1.0 / area;
    let col = |i: usize| {
        let c = v[i].color;
        [c.r() as f32, c.g() as f32, c.b() as f32, c.a() as f32]
    };
    let c = [col(0), col(1), col(2)];
    let flat_color = v[0].color == v[1].color && v[1].color == v[2].color;
    let (tw, th) = tex.map_or((1, 1), |t| (t.w, t.h));
    let uvs = [v[0].uv, v[1].uv, v[2].uv];
    let flat_uv = uvs[0] == uvs[1] && uvs[1] == uvs[2];
    let texel = |u: f32, t: f32| -> [f32; 4] {
        let Some(tx) = tex else { return [255.0; 4] };
        let x = ((u * tw as f32) as isize).clamp(0, tw as isize - 1) as usize;
        let y = ((t * th as f32) as isize).clamp(0, th as isize - 1) as usize;
        let s = tx.px[y * tw + x];
        [s.r() as f32, s.g() as f32, s.b() as f32, s.a() as f32]
    };
    let to_src = |vc: [f32; 4], tc: [f32; 4]| -> [u32; 4] {
        std::array::from_fn(|k| (vc[k] * tc[k] * (1.0 / 255.0)).round().clamp(0.0, 255.0) as u32)
    };
    let flat = (flat_color && flat_uv).then(|| to_src(c[0], texel(uvs[0].x, uvs[0].y)));
    if flat.is_some_and(|s| s == [0; 4]) {
        return;
    }
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        // Per-row span from the three half-planes, widened by 1 px; the exact test below decides edges.
        let (mut lo, mut hi) = (x0 as f32, x1 as f32);
        let mut empty = false;
        let r: [f32; 3] = std::array::from_fn(|i| e[i].1 * py + e[i].2);
        for i in 0..3 {
            let a = e[i].0;
            if a > 0.0 {
                lo = lo.max(-r[i] / a - 0.5 - 1.0);
            } else if a < 0.0 {
                hi = hi.min(-r[i] / a - 0.5 + 2.0);
            } else if r[i] < 0.0 || (r[i] == 0.0 && !e[i].3) {
                empty = true;
            }
        }
        if empty || lo >= hi {
            continue;
        }
        let (xs, xe) = ((lo.floor() as i32).max(x0), (hi.ceil() as i32).min(x1));
        let inside = |x: i32| {
            let px = x as f32 + 0.5;
            (0..3).all(|i| {
                let ev = e[i].0 * px + r[i];
                ev > 0.0 || (ev == 0.0 && e[i].3)
            })
        };
        // A triangle/row intersection is one interval: trim the widened span, then fill without tests.
        let (mut a, mut b) = (xs, xe);
        while a < b && !inside(a) {
            a += 1;
        }
        while b > a && !inside(b - 1) {
            b -= 1;
        }
        if a >= b {
            continue;
        }
        let row = y as usize * w;
        let span = &mut buf[row + a as usize..row + b as usize];
        match flat {
            Some(s) if s[3] == 255 => span.fill(s[0] << 16 | s[1] << 8 | s[2]),
            Some(s) => span.iter_mut().for_each(|d| *d = blend(*d, s)),
            None => {
                for (d, x) in span.iter_mut().zip(a..b) {
                    let px = x as f32 + 0.5;
                    let l: [f32; 3] = std::array::from_fn(|i| (e[i].0 * px + r[i]) * inv);
                    let vc = if flat_color {
                        c[0]
                    } else {
                        std::array::from_fn(|k| l[0] * c[0][k] + l[1] * c[1][k] + l[2] * c[2][k])
                    };
                    let tc = texel(
                        l[0] * uvs[0].x + l[1] * uvs[1].x + l[2] * uvs[2].x,
                        l[0] * uvs[0].y + l[1] * uvs[1].y + l[2] * uvs[2].y,
                    );
                    let s = to_src(vc, tc);
                    *d = if s[3] == 255 { s[0] << 16 | s[1] << 8 | s[2] } else { blend(*d, s) };
                }
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{ClippedPrimitive, Mesh};
    use egui::{pos2, Rect};

    #[test]
    fn shared_edges_blend_once() {
        let r = Raster::default();
        let (w, h) = (16, 16);
        for rect in [Rect::from_min_max(pos2(2.0, 2.0), pos2(10.0, 10.0)), Rect::from_min_max(pos2(1.5, 0.0), pos2(13.5, 7.0))] {
            let mut m = Mesh::default();
            m.add_colored_rect(rect, Color32::from_white_alpha(128));
            let prim = ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: Primitive::Mesh(m) };
            let mut buf = vec![0u32; w * h];
            r.render(&mut buf, w, h, &[prim], 1.0, Color32::BLACK);
            let lit: Vec<u32> = buf.iter().copied().filter(|&p| p != 0).collect();
            let expect = (rect.width().round() as usize) * (rect.height().round() as usize);
            assert_eq!(lit.len(), expect, "{rect:?}");
            assert!(lit.iter().all(|&p| p == lit[0]), "{rect:?}: uneven coverage");
        }
    }

    struct Rng(u64);
    impl Rng {
        fn n(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    /// Reference: every pixel of the clip tested on its own, in f64.
    fn reference(buf: &mut [u32], w: usize, clip: [i64; 4], v: [Vertex; 3], ppp: f32) {
        let mut v = v;
        let pt = |v: &Vertex| (f64::from(v.pos.x * ppp), f64::from(v.pos.y * ppp));
        let e = |a: (f64, f64), b: (f64, f64), p: (f64, f64)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        let mut area = e(pt(&v[0]), pt(&v[1]), pt(&v[2]));
        if area == 0.0 {
            return;
        }
        if area < 0.0 {
            v.swap(1, 2);
            area = -area;
        }
        let p = [pt(&v[0]), pt(&v[1]), pt(&v[2])];
        for y in clip[1]..clip[3] {
            for x in clip[0]..clip[2] {
                let c = (x as f64 + 0.5, y as f64 + 0.5);
                let w3 = [e(p[1], p[2], c), e(p[2], p[0], c), e(p[0], p[1], c)];
                let edges = [(p[1], p[2]), (p[2], p[0]), (p[0], p[1])];
                let inside = (0..3).all(|i| {
                    let (a, b) = edges[i];
                    w3[i] > 0.0 || (w3[i] == 0.0 && (b.1 > a.1 || (b.1 == a.1 && b.0 > a.0)))
                });
                if !inside {
                    continue;
                }
                let s: [u32; 4] = std::array::from_fn(|k| {
                    (0..3).map(|i| w3[i] / area * f64::from(v[i].color.to_array()[k])).sum::<f64>().round().clamp(0.0, 255.0) as u32
                });
                let d = &mut buf[y as usize * w + x as usize];
                *d = [16, 8, 0].iter().enumerate().fold(0, |acc, (k, &sh)| {
                    let under = (f64::from((*d >> sh) & 0xff) * f64::from(255 - s[3]) / 255.0).round() as u32;
                    acc | (s[k] + under).min(255) << sh
                });
            }
        }
    }

    fn prim(clip_rect: Rect, v: [Vertex; 3]) -> ClippedPrimitive {
        let mesh = Mesh { indices: vec![0, 1, 2], vertices: v.to_vec(), ..Mesh::default() };
        ClippedPrimitive { clip_rect, primitive: Primitive::Mesh(mesh) }
    }

    #[test]
    fn random_triangles_match_a_reference_rasterizer() {
        let (w, h) = (37usize, 29usize);
        let r = Raster::default();
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for case in 0..3000 {
            let ppp = [1.0f32, 1.25, 1.5, 1.75, 2.0][rng.n(5) as usize];
            // Quarter-point grid reaching past every edge: exact in f32 at every scale, so both agree on which side a centre is.
            let coord = |rng: &mut Rng| (rng.n(320) as f32 - 120.0) / 4.0;
            let flat = rng.n(2) == 0;
            let color = |rng: &mut Rng| {
                let a = if rng.n(2) == 0 { 255 } else { rng.n(256) as u8 };
                let mut c = || (rng.n(u64::from(a) + 1)) as u8;
                Color32::from_rgba_premultiplied(c(), c(), c(), a)
            };
            let first = color(&mut rng);
            let v: [Vertex; 3] = std::array::from_fn(|_| {
                let c = if flat { first } else { color(&mut rng) };
                Vertex { pos: pos2(coord(&mut rng), coord(&mut rng)), uv: pos2(0.0, 0.0), color: c }
            });
            let (a, b) = (pos2(coord(&mut rng), coord(&mut rng)), pos2(coord(&mut rng), coord(&mut rng)));
            let clip_rect = Rect::from_two_pos(a, b);
            let px = |v: f32, max: usize| (v * ppp).round().clamp(0.0, max as f32) as i64;
            let clip = [px(clip_rect.min.x, w), px(clip_rect.min.y, h), px(clip_rect.max.x, w), px(clip_rect.max.y, h)];
            let mut want = vec![0x00204060u32; w * h];
            let mut got = want.clone();
            reference(&mut want, w, clip, v, ppp);
            r.render(&mut got, w, h, &[prim(clip_rect, v)], ppp, Color32::from_rgb(0x20, 0x40, 0x60));
            for (i, (&g, &e)) in got.iter().zip(&want).enumerate() {
                let near = [16, 8, 0].iter().all(|sh| ((g >> sh) & 0xff).abs_diff((e >> sh) & 0xff) <= 1);
                assert!(near, "case {case} ppp {ppp} pixel {},{}: {g:06x} != {e:06x} {v:?} {clip_rect:?}", i % w, i / w);
            }
        }
    }

    #[test]
    fn hostile_geometry_stays_inside_the_buffer() {
        let (w, h) = (19usize, 11usize);
        let mut r = Raster::default();
        let tex = egui::ColorImage::new([4, 4], vec![Color32::from_white_alpha(200); 16]);
        let mut set = TexturesDelta::default();
        set.push(TextureId::default(), egui::epaint::ImageDelta::full(tex, Default::default()));
        r.set_textures(&set);
        set.clear();
        let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN, 1e9, -1e9, 0.0, -0.0, 5.5, 18.5, 11.0];
        let mut rng = Rng(42);
        for _ in 0..20_000 {
            let mut f = || odd[rng.n(odd.len() as u64) as usize];
            let v: [Vertex; 3] = std::array::from_fn(|i| Vertex {
                pos: pos2(f(), f()),
                uv: pos2(f().max(0.0), f().max(0.0)),
                color: Color32::from_white_alpha(if i == 0 { 255 } else { 90 }),
            });
            let clip = Rect::from_min_max(pos2(f(), f()), pos2(f(), f()));
            let ppp = [1.0, 1.25, 1.75, f32::NAN][rng.n(4) as usize];
            let mut buf = vec![0u32; w * h];
            r.render(&mut buf, w, h, &[prim(clip, v)], ppp, Color32::BLACK);
        }
    }
}
