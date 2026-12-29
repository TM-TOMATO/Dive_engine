//! Reads Aseprite files (.aseprite, .ase) directly, so a look.json sprite can name the file an
//! artist saves: no export step, and saving in Aseprite shows in the open game window.
//!
//! What is read: every frame, composed from its visible layers (cel and layer opacity, normal
//! blending), in RGBA, grayscale or indexed colour; frame durations; tags (with their direction).
//! What is not: other blend modes (drawn as normal), tilemap layers and slices (skipped).
//!
//! The format: https://github.com/aseprite/aseprite/blob/main/docs/ase-file-specs.md

use std::collections::BTreeMap;
use std::io::Read;

/// A frame range with a name ("walk", "idle"), as tagged on Aseprite's timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    /// frame numbers in playing order (a ping-pong tag goes there and back)
    pub frames: Vec<u32>,
    /// from the frames' durations
    pub fps: f32,
}

#[derive(Clone, Debug)]
pub struct Ase {
    pub size: [u32; 2],
    /// each frame: size[0] * size[1] * 4 bytes, RGBA (not premultiplied)
    pub frames: Vec<Vec<u8>>,
    /// milliseconds each frame shows
    pub durations: Vec<u32>,
    pub tags: BTreeMap<String, Tag>,
}

pub const EXTENSIONS: [&str; 2] = ["aseprite", "ase"];

pub fn is_ase(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    EXTENSIONS.iter().any(|e| p.ends_with(&format!(".{e}")))
}

/// The most pixels a file may hold in all its frames (a sheet of them becomes one texture).
const MAX_SHEET: u64 = 8192;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

struct Rd<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("the file ends early")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn i16(&mut self) -> Result<i16, String> {
        Ok(self.u16()? as i16)
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn string(&mut self) -> Result<String, String> {
        let n = self.u16()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

struct Layer {
    visible: bool,
    /// an image layer (not a group, not a tilemap)
    image: bool,
    background: bool,
    opacity: u8,
    /// hidden because a group above it is hidden
    level: u16,
}

struct Cel {
    layer: usize,
    x: i32,
    y: i32,
    opacity: u8,
    z: i16,
    w: u32,
    h: u32,
    /// RGBA
    px: Vec<u8>,
}

pub fn parse(bytes: &[u8]) -> Result<Ase, String> {
    let mut r = Rd { b: bytes, at: 0 };
    let _size = r.u32()?;
    if r.u16()? != 0xA5E0 {
        return Err("not an Aseprite file".into());
    }
    let n_frames = r.u16()? as usize;
    let (w, h) = (r.u16()? as u32, r.u16()? as u32);
    let depth = r.u16()?;
    let flags = r.u32()?;
    let _speed = r.u16()?;
    r.take(8)?;
    let clear_index = r.u8()?;
    r.take(3)?;
    let _colours = r.u16()?;
    r.at = 128;
    if !matches!(depth, 8 | 16 | 32) {
        return Err(format!("colour depth {depth} is not 8, 16 or 32"));
    }
    if w == 0 || h == 0 || n_frames == 0 {
        return Err("no frames or no size".into());
    }
    if w as u64 * n_frames as u64 > MAX_SHEET || h as u64 > MAX_SHEET || w as u64 * h as u64 * n_frames as u64 > MAX_PIXELS {
        return Err(format!("{n_frames} frames of {w}x{h} are too many pixels for one sheet ({MAX_SHEET} across at most)"));
    }
    let layer_opacity = flags & 1 != 0;
    let bpp = (depth / 8) as usize;

    let mut layers: Vec<Layer> = Vec::new();
    let mut palette: Vec<[u8; 4]> = vec![[0, 0, 0, 255]; 256];
    let mut new_palette = false;
    let mut tags_raw: Vec<(String, u32, u32, u8)> = Vec::new();
    let mut cel_bytes = 0u64;
    let mut durations = Vec::with_capacity(n_frames);
    // per frame: the cels, or a link (layer -> frame) to another frame's cel
    let mut cels: Vec<Vec<Cel>> = Vec::with_capacity(n_frames);
    let mut links: Vec<Vec<(usize, usize, i32, i32, u8, i16)>> = Vec::with_capacity(n_frames);

    for _ in 0..n_frames {
        let start = r.at;
        let frame_bytes = r.u32()? as usize;
        if r.u16()? != 0xF1FA {
            return Err("a frame does not start where it should".into());
        }
        let old_chunks = r.u16()? as u32;
        durations.push(r.u16()? as u32);
        r.take(2)?;
        let new_chunks = r.u32()?;
        let n_chunks = if new_chunks != 0 { new_chunks } else { old_chunks };
        let (mut f_cels, mut f_links) = (Vec::new(), Vec::new());
        for _ in 0..n_chunks {
            let c_start = r.at;
            let c_size = r.u32()? as usize;
            let kind = r.u16()?;
            if c_size < 6 {
                return Err("a chunk is smaller than its own header".into());
            }
            let body = r.take(c_size - 6)?;
            let mut c = Rd { b: body, at: 0 };
            match kind {
                0x2004 => {
                    let lf = c.u16()?;
                    let lt = c.u16()?;
                    let level = c.u16()?;
                    c.take(4)?;
                    let _blend = c.u16()?;
                    let op = c.u8()?;
                    // a reference layer (64) is a picture to draw from, not part of the sprite
                    layers.push(Layer { visible: lf & 1 != 0 && lf & 64 == 0, image: lt == 0, background: lf & 8 != 0,
                                        opacity: if layer_opacity { op } else { 255 }, level });
                }
                0x2005 => {
                    let layer = c.u16()? as usize;
                    let (x, y) = (c.i16()? as i32, c.i16()? as i32);
                    let opacity = c.u8()?;
                    let ct = c.u16()?;
                    let z = c.i16()?;
                    c.take(5)?;
                    match ct {
                        0 | 2 => {
                            let (cw, ch) = (c.u16()? as u32, c.u16()? as u32);
                            if cw as u64 > MAX_SHEET || ch as u64 > MAX_SHEET || cw as u64 * ch as u64 > MAX_PIXELS {
                                return Err(format!("a cel of {cw}x{ch} is too large"));
                            }
                            let want = cw as usize * ch as usize * bpp;
                            // all cels together: a small canvas with many huge cels must not eat the memory
                            cel_bytes += want as u64;
                            if cel_bytes > MAX_PIXELS * 8 {
                                return Err("the cels hold too many pixels".into());
                            }
                            let raw: Vec<u8> = if ct == 0 {
                                c.take(want)?.to_vec()
                            } else {
                                let mut out = Vec::new();
                                flate2::read::ZlibDecoder::new(&body[c.at..]).take(want as u64 + 1).read_to_end(&mut out)
                                    .map_err(|e| format!("a cel's pixels do not unpack: {e}"))?;
                                out
                            };
                            if raw.len() != want {
                                return Err(format!("a cel of {cw}x{ch} has {} bytes, not {want}", raw.len()));
                            }
                            f_cels.push(Cel { layer, x, y, opacity, z, w: cw, h: ch, px: raw });
                        }
                        1 => f_links.push((layer, c.u16()? as usize, x, y, opacity, z)),
                        _ => {} // a tilemap cel: skipped
                    }
                }
                0x2019 => {
                    new_palette = true;
                    let _n = c.u32()?;
                    let (first, last) = (c.u32()? as usize, c.u32()? as usize);
                    c.take(8)?;
                    for i in first..=last {
                        let ef = c.u16()?;
                        let rgba = [c.u8()?, c.u8()?, c.u8()?, c.u8()?];
                        if ef & 1 != 0 {
                            c.string()?;
                        }
                        if i < 256 {
                            palette[i] = rgba;
                        }
                    }
                }
                0x0004 if !new_palette => {
                    let packets = c.u16()?;
                    let mut i = 0usize;
                    for _ in 0..packets {
                        i += c.u8()? as usize;
                        let n = match c.u8()? { 0 => 256, n => n as usize };
                        for _ in 0..n {
                            let rgb = [c.u8()?, c.u8()?, c.u8()?, 255];
                            if i < 256 {
                                palette[i] = rgb;
                            }
                            i += 1;
                        }
                    }
                }
                0x2018 => {
                    let n = c.u16()?;
                    c.take(8)?;
                    for _ in 0..n {
                        let (from, to) = (c.u16()? as u32, c.u16()? as u32);
                        let dir = c.u8()?;
                        c.take(2 + 6 + 3 + 1)?;
                        tags_raw.push((c.string()?, from, to, dir));
                    }
                }
                _ => {}
            }
            r.at = c_start + c_size;
        }
        cels.push(f_cels);
        links.push(f_links);
        r.at = (start + frame_bytes.max(16)).max(r.at); // never back over what was read
    }

    // a layer under a hidden group is hidden too
    let mut shown = vec![true; layers.len()];
    let mut hidden_above: Vec<bool> = Vec::new(); // by child level: is that ancestor hidden
    for (i, l) in layers.iter().enumerate() {
        hidden_above.truncate(l.level as usize);
        shown[i] = l.visible && !hidden_above.iter().any(|h| *h);
        hidden_above.push(!l.visible);
    }

    // every cel as RGBA
    let to_rgba = |c: &Cel, background: bool| -> Vec<u8> {
        match bpp {
            4 => c.px.clone(),
            2 => c.px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            _ => c.px.iter().flat_map(|&i| {
                if i == clear_index && !background { [0, 0, 0, 0] } else { palette[i as usize] }
            }).collect(),
        }
    };
    let mut frames = Vec::with_capacity(n_frames);
    for f in 0..n_frames {
        // (layer, z, x, y, opacity, w, h, pixels)
        let mut parts: Vec<(usize, i16, i32, i32, u8, u32, u32, Vec<u8>)> = Vec::new();
        for c in &cels[f] {
            let bg = layers.get(c.layer).is_some_and(|l| l.background);
            parts.push((c.layer, c.z, c.x, c.y, c.opacity, c.w, c.h, to_rgba(c, bg)));
        }
        for &(layer, from, x, y, opacity, z) in &links[f] {
            if let Some(c) = cels.get(from).and_then(|cs| cs.iter().find(|c| c.layer == layer)) {
                let bg = layers.get(layer).is_some_and(|l| l.background);
                // a linked cel has the other frame's picture and place
                let _ = (x, y);
                parts.push((layer, z, c.x, c.y, opacity, c.w, c.h, to_rgba(c, bg)));
            }
        }
        // bottom layer first; the z-index moves a cel among the layers
        parts.sort_by_key(|p| (p.0 as i32 + p.1 as i32, p.1));
        let mut out = vec![0u8; (w * h * 4) as usize];
        for (layer, _, cx, cy, cel_op, cw, ch, px) in parts {
            let Some(l) = layers.get(layer) else { continue };
            if !shown[layer] || !l.image {
                continue;
            }
            let op = cel_op as u32 * l.opacity as u32 / 255;
            for yy in 0..ch as i32 {
                let ty = cy + yy;
                if ty < 0 || ty >= h as i32 {
                    continue;
                }
                for xx in 0..cw as i32 {
                    let tx = cx + xx;
                    if tx < 0 || tx >= w as i32 {
                        continue;
                    }
                    let s = &px[((yy as u32 * cw + xx as u32) * 4) as usize..][..4];
                    let sa = s[3] as u32 * op / 255;
                    if sa == 0 {
                        continue;
                    }
                    let d = &mut out[((ty as u32 * w + tx as u32) * 4) as usize..][..4];
                    let da = d[3] as u32;
                    // "over", not premultiplied
                    let oa = sa + da * (255 - sa) / 255;
                    for k in 0..3 {
                        d[k] = ((s[k] as u32 * sa + d[k] as u32 * da * (255 - sa) / 255) / oa.max(1)) as u8;
                    }
                    d[3] = oa as u8;
                }
            }
        }
        frames.push(out);
    }

    let mut tags = BTreeMap::new();
    for (name, from, to, dir) in tags_raw {
        if from > to || to as usize >= n_frames {
            continue;
        }
        let fwd: Vec<u32> = (from..=to).collect();
        let order: Vec<u32> = match dir {
            1 => fwd.iter().rev().copied().collect(),
            2 if fwd.len() > 2 => fwd.iter().copied().chain(fwd[1..fwd.len() - 1].iter().rev().copied()).collect(),
            3 if fwd.len() > 2 => fwd.iter().rev().copied().chain(fwd[1..fwd.len() - 1].iter().copied()).collect(),
            _ => fwd,
        };
        let ms: u32 = order.iter().map(|&f| durations[f as usize].max(1)).sum();
        tags.insert(name, Tag { fps: order.len() as f32 * 1000.0 / ms as f32, frames: order });
    }
    Ok(Ase { size: [w, h], frames, durations, tags })
}

impl Ase {
    /// All frames side by side, left to right: [width, height] and RGBA pixels. A look.json
    /// sprite's "frame" is then the file's own size and frame n is Aseprite's frame n + 1.
    pub fn sheet(&self) -> ([usize; 2], Vec<u8>) {
        let (w, h, n) = (self.size[0] as usize, self.size[1] as usize, self.frames.len());
        let mut out = vec![0u8; w * n * h * 4];
        for (i, f) in self.frames.iter().enumerate() {
            for y in 0..h {
                let to = (y * w * n + i * w) * 4;
                out[to..to + w * 4].copy_from_slice(&f[y * w * 4..(y + 1) * w * 4]);
            }
        }
        ([w * n, h], out)
    }

    /// Frames per second of the whole file, from its durations.
    pub fn fps(&self) -> f32 {
        let ms: u32 = self.durations.iter().map(|d| (*d).max(1)).sum();
        self.durations.len() as f32 * 1000.0 / ms as f32
    }
}

pub fn load(path: &std::path::Path) -> Result<Ase, String> {
    let bytes = crate::pack::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn chunk(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 6) as u32).to_le_bytes().to_vec();
        v.extend(kind.to_le_bytes());
        v.extend(body);
        v
    }

    fn frame(ms: u16, chunks: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = chunks.concat();
        let mut v = ((body.len() + 16) as u32).to_le_bytes().to_vec();
        v.extend(0xF1FAu16.to_le_bytes());
        v.extend((chunks.len() as u16).to_le_bytes());
        v.extend(ms.to_le_bytes());
        v.extend([0, 0]);
        v.extend((chunks.len() as u32).to_le_bytes());
        v.extend(body);
        v
    }

    fn file(w: u16, h: u16, depth: u16, clear: u8, frames: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = frames.concat();
        let mut v = ((body.len() + 128) as u32).to_le_bytes().to_vec();
        v.extend(0xA5E0u16.to_le_bytes());
        v.extend((frames.len() as u16).to_le_bytes());
        v.extend(w.to_le_bytes());
        v.extend(h.to_le_bytes());
        v.extend(depth.to_le_bytes());
        v.extend(1u32.to_le_bytes()); // layer opacity is valid
        v.extend(100u16.to_le_bytes());
        v.extend([0; 8]);
        v.push(clear);
        v.resize(128, 0);
        v.extend(body);
        v
    }

    fn layer(flags: u16, kind: u16, level: u16, opacity: u8, name: &str) -> Vec<u8> {
        let mut b = flags.to_le_bytes().to_vec();
        b.extend(kind.to_le_bytes());
        b.extend(level.to_le_bytes());
        b.extend([0; 4]);
        b.extend(0u16.to_le_bytes());
        b.push(opacity);
        b.extend([0; 3]);
        b.extend((name.len() as u16).to_le_bytes());
        b.extend(name.as_bytes());
        chunk(0x2004, &b)
    }

    fn cel_head(layer: u16, x: i16, y: i16, opacity: u8, kind: u16) -> Vec<u8> {
        let mut b = layer.to_le_bytes().to_vec();
        b.extend(x.to_le_bytes());
        b.extend(y.to_le_bytes());
        b.push(opacity);
        b.extend(kind.to_le_bytes());
        b.extend([0; 7]);
        b
    }

    fn cel(layer: u16, x: i16, y: i16, opacity: u8, w: u16, h: u16, px: &[u8], packed: bool) -> Vec<u8> {
        let mut b = cel_head(layer, x, y, opacity, if packed { 2 } else { 0 });
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        if packed {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(px).unwrap();
            b.extend(z.finish().unwrap());
        } else {
            b.extend(px);
        }
        chunk(0x2005, &b)
    }

    fn tags(list: &[(&str, u16, u16, u8)]) -> Vec<u8> {
        let mut b = (list.len() as u16).to_le_bytes().to_vec();
        b.extend([0; 8]);
        for (name, from, to, dir) in list {
            b.extend(from.to_le_bytes());
            b.extend(to.to_le_bytes());
            b.push(*dir);
            b.extend([0; 12]);
            b.extend((name.len() as u16).to_le_bytes());
            b.extend(name.as_bytes());
        }
        chunk(0x2018, &b)
    }

    #[test]
    fn layers_frames_links_and_tags() {
        const R: [u8; 4] = [255, 0, 0, 255];
        const G: [u8; 4] = [0, 255, 0, 255];
        const B: [u8; 4] = [0, 0, 255, 255];
        let f0 = frame(100, &[
            layer(1, 0, 0, 255, "back"),
            layer(1, 0, 0, 128, "half"),
            layer(0, 0, 0, 255, "hidden"),
            layer(0, 1, 0, 255, "hidden group"),
            layer(1, 0, 1, 255, "inside it"),
            tags(&[("walk", 0, 2, 0), ("back", 0, 2, 1), ("swing", 0, 2, 2), ("one", 1, 1, 0)]),
            cel(0, 0, 0, 255, 2, 2, &[R, R, R, R].concat(), true),
            cel(1, 1, 0, 255, 1, 1, &G, false),
            cel(2, 0, 0, 255, 2, 2, &[B, B, B, B].concat(), true),
            cel(4, 0, 0, 255, 2, 2, &[B, B, B, B].concat(), true),
        ]);
        // frame 1: the back layer again (linked), and a cel partly off the canvas
        let mut link = cel_head(0, 0, 0, 255, 1);
        link.extend(0u16.to_le_bytes());
        let f1 = frame(50, &[chunk(0x2005, &link), cel(1, -1, 1, 255, 2, 1, &[B, B].concat(), true)]);
        let f2 = frame(50, &[]);
        let a = parse(&file(2, 2, 32, 0, &[f0, f1, f2])).unwrap();
        assert_eq!((a.size, a.frames.len(), a.durations.clone()), ([2, 2], 3, vec![100, 50, 50]));
        // red, with green at half strength over the top-right pixel; hidden layers add nothing
        assert_eq!(&a.frames[0][0..4], &R);
        assert_eq!(&a.frames[0][4..8], &[127, 128, 0, 255]);
        assert_eq!(&a.frames[0][8..16], &[R, R].concat()[..]);
        // the linked red, and half blue only where the cel is on the canvas (bottom-left)
        assert_eq!(&a.frames[1][0..8], &[R, R].concat()[..]);
        assert_eq!(&a.frames[1][8..12], &[127, 0, 128, 255]);
        assert_eq!(&a.frames[1][12..16], &R);
        assert!(a.frames[2].iter().all(|v| *v == 0), "an empty frame is clear");
        assert_eq!(a.tags["walk"], Tag { frames: vec![0, 1, 2], fps: 15.0 });
        assert_eq!(a.tags["back"].frames, vec![2, 1, 0]);
        assert_eq!(a.tags["swing"], Tag { frames: vec![0, 1, 2, 1], fps: 16.0 });
        assert_eq!(a.tags["one"], Tag { frames: vec![1], fps: 20.0 });
        let (size, px) = a.sheet();
        assert_eq!(size, [6, 2]);
        assert_eq!((&px[0..4], &px[8..12], &px[16..20]), (&R[..], &R[..], &[0u8; 4][..]));
        assert_eq!(a.fps(), 15.0);
    }

    #[test]
    fn indexed_and_grayscale() {
        // palette: 0 clear index, 1 red, 2 half blue
        let mut pal = 3u32.to_le_bytes().to_vec();
        pal.extend(0u32.to_le_bytes());
        pal.extend(2u32.to_le_bytes());
        pal.extend([0; 8]);
        for c in [[9u8, 9, 9, 255], [255, 0, 0, 255], [0, 0, 255, 128]] {
            pal.extend(0u16.to_le_bytes());
            pal.extend(c);
        }
        let f = frame(100, &[chunk(0x2019, &pal), layer(1, 0, 0, 255, "a"), cel(0, 0, 0, 255, 3, 1, &[0, 1, 2], true)]);
        let a = parse(&file(3, 1, 8, 0, &[f])).unwrap();
        assert_eq!(a.frames[0], [[0, 0, 0, 0], [255, 0, 0, 255], [0, 0, 255, 128]].concat());

        let f = frame(100, &[layer(1, 0, 0, 255, "a"), cel(0, 0, 0, 255, 2, 1, &[200, 255, 10, 0], false)]);
        let a = parse(&file(2, 1, 16, 0, &[f])).unwrap();
        assert_eq!(a.frames[0], [[200, 200, 200, 255], [0, 0, 0, 0]].concat());
    }

    #[test]
    fn broken_files_are_refused_not_crashed_on() {
        assert!(parse(b"not a sprite").unwrap_err().contains("ends early") || parse(b"not a sprite").is_err());
        assert!(parse(&[0u8; 200]).unwrap_err().contains("not an Aseprite file"));
        let good = file(2, 2, 32, 0, &[frame(100, &[layer(1, 0, 0, 255, "a"), cel(0, 0, 0, 255, 2, 2, &[7; 16], true)])]);
        assert!(parse(&good).is_ok());
        // cut anywhere: an error, never a panic
        for n in 0..good.len() {
            let _ = parse(&good[..n]);
        }
        // a cel that says it is larger than its pixels
        let bad = file(2, 2, 32, 0, &[frame(100, &[layer(1, 0, 0, 255, "a"), cel(0, 0, 0, 255, 9, 9, &[7; 16], true)])]);
        assert!(parse(&bad).unwrap_err().contains("bytes"));
        let huge = file(9000, 2, 32, 0, &[frame(100, &[])]);
        assert!(parse(&huge).unwrap_err().contains("too many pixels"));
    }
}
