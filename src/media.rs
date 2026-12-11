//! Running time and picture size, read straight from MP4/MOV and MKV/WebM headers.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Info {
    pub secs: Option<f64>,
    pub dims: Option<(u32, u32)>,
}

pub fn probe(p: &Path) -> Info {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut i = Info::default();
    if let Ok(mut f) = File::open(p) {
        let _ = match ext.as_str() {
            "mp4" | "m4v" | "mov" | "3gp" => mp4(&mut f, &mut i),
            "mkv" | "webm" => mkv(&mut f, &mut i),
            _ => Ok(()),
        };
    }
    i
}

type R<T> = std::io::Result<T>;
fn be(b: &[u8]) -> u64 {
    b.iter().take(8).fold(0, |a, &x| a << 8 | x as u64)
}

fn mp4(f: &mut File, out: &mut Info) -> R<()> {
    let end = f.metadata()?.len();
    let mut pos = 0u64;
    for _ in 0..4096 {
        if pos + 8 > end {
            break;
        }
        f.seek(SeekFrom::Start(pos))?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8])?;
        let (mut size, mut head) = (be(&h[..4]), 8);
        if size == 1 {
            f.read_exact(&mut h[8..])?;
            size = be(&h[8..]);
            head = 16;
        }
        if size == 0 {
            size = end - pos;
        }
        if size < head {
            break;
        }
        if &h[4..8] == b"moov" {
            if size > 64 << 20 {
                break;
            }
            let mut b = vec![0; (size - head) as usize];
            f.read_exact(&mut b)?;
            boxes(&b, out, 0);
            break;
        }
        match pos.checked_add(size) {
            Some(p) => pos = p,
            None => break,
        }
    }
    Ok(())
}

fn boxes(b: &[u8], out: &mut Info, depth: u8) {
    let mut p = 0;
    while p + 8 <= b.len() && depth < 6 {
        let size = be(&b[p..p + 4]) as usize;
        if size < 8 || size > b.len() - p {
            break;
        }
        let d = &b[p + 8..p + size];
        match &b[p + 4..p + 8] {
            b"trak" => boxes(d, out, depth + 1),
            b"mvhd" if d.len() >= 32 => {
                let (scale, dur) = if d[0] == 1 { (be(&d[20..24]), be(&d[24..32])) } else { (be(&d[12..16]), be(&d[16..20])) };
                if scale > 0 && dur > 0 {
                    out.secs = Some(dur as f64 / scale as f64);
                }
            }
            b"tkhd" => {
                let o = if d.first() == Some(&1) { 88 } else { 76 };
                if d.len() >= o + 8 {
                    let (w, h) = ((be(&d[o..o + 4]) >> 16) as u32, (be(&d[o + 4..o + 8]) >> 16) as u32);
                    if w > 0 && h > 0 && out.dims.is_none_or(|(ow, _)| w > ow) {
                        out.dims = Some((w, h));
                    }
                }
            }
            _ => {}
        }
        p += size;
    }
}

/// EBML number; ids keep the marker bit. None for an unknown size.
fn vint(f: &mut File, id: bool) -> R<(Option<u64>, u64)> {
    let mut b = [0u8; 1];
    f.read_exact(&mut b)?;
    let n = b[0].leading_zeros() as usize + 1;
    if n > 8 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut r = [0u8; 8];
    f.read_exact(&mut r[..n - 1])?;
    let first = if id { b[0] as u64 } else { b[0] as u64 & ((1u64 << (8 - n)) - 1) };
    let v = r[..n - 1].iter().fold(first, |a, &x| a << 8 | x as u64);
    let unknown = !id && v == (1u64 << (7 * n)) - 1;
    Ok((if unknown { None } else { Some(v) }, n as u64))
}

struct Mkv {
    scale: u64,
    dur: Option<f64>,
}

fn mkv(f: &mut File, out: &mut Info) -> R<()> {
    let end = f.metadata()?.len();
    let mut m = Mkv { scale: 1_000_000, dur: None };
    let r = walk(f, 0, end, &mut m, out, 0);
    if let Some(d) = m.dur.filter(|d| *d > 0.0) {
        out.secs = Some(d * m.scale as f64 / 1e9);
    }
    r.map(|_| ())
}

fn walk(f: &mut File, mut pos: u64, end: u64, m: &mut Mkv, out: &mut Info, depth: u8) -> R<bool> {
    let mut n = 0;
    while pos < end && n < 2000 {
        n += 1;
        f.seek(SeekFrom::Start(pos))?;
        let (id, a) = vint(f, true)?;
        let (size, b) = vint(f, false)?;
        let start = pos + a + b;
        let stop = size.and_then(|s| start.checked_add(s)).unwrap_or(end).min(end).max(start);
        match id.unwrap_or(0) {
            // Segment, Info, Tracks, TrackEntry, Video
            0x18538067 | 0x1549A966 | 0x1654AE6B | 0xAE | 0xE0 if depth < 6 => {
                if walk(f, start, stop, m, out, depth + 1)? {
                    return Ok(true);
                }
            }
            // First cluster: headers are over.
            0x1F43B675 => return Ok(true),
            x @ (0x2AD7B1 | 0x4489 | 0xB0 | 0xBA) if stop - start <= 8 => {
                let mut v = vec![0; (stop - start) as usize];
                f.read_exact(&mut v)?;
                let d = out.dims.unwrap_or((0, 0));
                match x {
                    0x2AD7B1 => m.scale = be(&v),
                    0x4489 if v.len() == 4 => m.dur = Some(f32::from_bits(be(&v) as u32) as f64),
                    0x4489 if v.len() == 8 => m.dur = Some(f64::from_bits(be(&v))),
                    0xB0 => out.dims = Some((be(&v) as u32, d.1)),
                    0xBA => out.dims = Some((d.0, be(&v) as u32)),
                    _ => {}
                }
            }
            _ => {}
        }
        pos = stop;
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_mkv_and_mp4() {
        let d = tempfile::tempdir().unwrap();
        let mut b = vec![0x1A, 0x45, 0xDF, 0xA3, 0x80];
        let info = [&[0x2A, 0xD7, 0xB1, 0x83, 0x0F, 0x42, 0x40, 0x44, 0x89, 0x84][..], &60000f32.to_be_bytes()].concat();
        let vid = [0xE0, 0x88, 0xB0, 0x82, 0x07, 0x80, 0xBA, 0x82, 0x04, 0x38];
        let tracks = [&[0xAE, 0x80 | vid.len() as u8][..], &vid].concat();
        b.extend([0x18, 0x53, 0x80, 0x67, 0xFF]);
        b.extend([0x15, 0x49, 0xA9, 0x66, 0x80 | info.len() as u8]);
        b.extend(&info);
        b.extend([0x16, 0x54, 0xAE, 0x6B, 0x80 | tracks.len() as u8]);
        b.extend(&tracks);
        let p = d.path().join("a.mkv");
        std::fs::write(&p, b).unwrap();
        assert_eq!(probe(&p), Info { secs: Some(60.0), dims: Some((1920, 1080)) });
        let mut mv = vec![0u8; 100];
        mv[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mv[16..20].copy_from_slice(&5000u32.to_be_bytes());
        let mvhd = [&108u32.to_be_bytes()[..], b"mvhd", &mv].concat();
        let moov = [&116u32.to_be_bytes()[..], b"moov", &mvhd].concat();
        let p = d.path().join("a.mp4");
        std::fs::write(&p, moov).unwrap();
        assert_eq!(probe(&p).secs, Some(5.0));
        std::fs::write(&p, b"junk").unwrap();
        assert_eq!(probe(&p), Info::default());
    }
}
