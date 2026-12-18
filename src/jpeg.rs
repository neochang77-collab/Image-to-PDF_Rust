//! JPEG cleaner: keep only what decoding needs (tables, frame, scans, Adobe marker),
//! dropping EXIF/XMP/thumbnails/comments and trailing data. std-only.
use std::collections::BTreeMap;

pub struct Cleaned {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub ncomp: u8,
    pub icc: Option<Vec<u8>>,
    /// DPI from the JFIF header, if present.
    pub dpi: Option<(f64, f64)>,
}

fn sos_end(data: &[u8], start: usize) -> usize {
    let n = data.len();
    let mut i = start;
    while i + 1 < n {
        if data[i] == 0xFF {
            let b = data[i + 1];
            if (0x01..=0xCF).contains(&b) || (0xD8..=0xFE).contains(&b) {
                return i;
            }
        }
        i += 1;
    }
    n
}

/// Returns None if this is not a plain 8-bit DCT JPEG PDF viewers can take as-is.
pub fn clean(data: &[u8]) -> Option<Cleaned> {
    let n = data.len();
    if n < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut out: Vec<u8> = Vec::with_capacity(n);
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut pos = 2usize;
    let mut sof: Option<(u32, u32, u8)> = None;
    let mut icc: BTreeMap<u8, Vec<u8>> = BTreeMap::new();
    let mut dpi = None;
    while pos + 4 <= n {
        if data[pos] != 0xFF {
            return None;
        }
        let m = data[pos + 1];
        if m == 0xFF { pos += 1; continue; }
        if m == 0xD9 { break; }
        if m == 0x01 || (0xD0..=0xD7).contains(&m) { pos += 2; continue; }
        let ln = ((data[pos + 2] as usize) << 8) | data[pos + 3] as usize;
        if ln < 2 || pos + 2 + ln > n {
            return None;
        }
        let seg = &data[pos..pos + 2 + ln];
        match m {
            0xC0 | 0xC1 | 0xC2 => {
                if seg.len() < 10 || seg[4] != 8 { return None; } // 12-bit unsupported by viewers
                sof = Some((((seg[7] as u32) << 8) | seg[8] as u32, ((seg[5] as u32) << 8) | seg[6] as u32, seg[9]));
                out.extend_from_slice(seg);
            }
            0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF => return None,
            0xE2 if seg.len() >= 18 && &seg[4..16] == b"ICC_PROFILE\0" => {
                icc.insert(seg[16], seg[18..].to_vec());
            }
            0xE0 => {
                if seg.len() >= 16 && &seg[4..9] == b"JFIF\0" {
                    let xd = ((seg[12] as f64) * 256.0) + seg[13] as f64;
                    let yd = ((seg[14] as f64) * 256.0) + seg[15] as f64;
                    match seg[11] {
                        1 if xd > 0.0 && yd > 0.0 => dpi = Some((xd, yd)),
                        2 if xd > 0.0 && yd > 0.0 => dpi = Some((xd * 2.54, yd * 2.54)),
                        _ => {}
                    }
                }
            }
            0xEE => {
                if seg.len() >= 9 && &seg[4..9] == b"Adobe" { out.extend_from_slice(seg); }
            }
            0xE1..=0xEF | 0xFE => {}
            0xDA => {
                out.extend_from_slice(seg);
                let st = pos + 2 + ln;
                let e = sos_end(data, st);
                out.extend_from_slice(&data[st..e]);
                pos = e;
                continue;
            }
            _ => out.extend_from_slice(seg),
        }
        pos += 2 + ln;
    }
    let (w, h, nc) = sof?;
    out.extend_from_slice(&[0xFF, 0xD9]);
    let icc = if icc.is_empty() { None } else { Some(icc.into_values().flatten().collect()) };
    Some(Cleaned { data: out, width: w, height: h, ncomp: nc, icc, dpi })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(m: u8, body: &[u8]) -> Vec<u8> {
        let ln = body.len() + 2;
        let mut v = vec![0xFF, m, (ln >> 8) as u8, ln as u8];
        v.extend_from_slice(body);
        v
    }

    fn sample() -> Vec<u8> {
        let mut j = vec![0xFF, 0xD8];
        j.extend(seg(0xE0, b"JFIF\0\x01\x01\x01\x00\x48\x00\x48\x00\x00")); // 72 dpi
        j.extend(seg(0xE1, b"Exif\0\0secret-metadata"));
        j.extend(seg(0xFE, b"a comment"));
        j.extend(seg(0xDB, &[0u8; 65]));
        j.extend(seg(0xC0, &[8, 0, 20, 0, 30, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1])); // h=20 w=30 nc=3
        j.extend(seg(0xC4, &[0u8; 20]));
        j.extend(seg(0xDA, &[3, 1, 0, 2, 0x11, 3, 0x11, 0, 63, 0]));
        j.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56]); // entropy data w/ stuffing + RST
        j.extend_from_slice(&[0xFF, 0xD9]);
        j.extend_from_slice(b"TRAILING-GAIN-MAP");
        j
    }

    #[test]
    fn strips_metadata_and_trailer() {
        let r = clean(&sample()).expect("valid");
        assert_eq!((r.width, r.height, r.ncomp), (30, 20, 3));
        assert_eq!(r.dpi, Some((72.0, 72.0)));
        let s = String::from_utf8_lossy(&r.data);
        assert!(!s.contains("secret-metadata") && !s.contains("a comment") && !s.contains("TRAILING"));
        assert_eq!(&r.data[r.data.len() - 2..], &[0xFF, 0xD9]);
        // entropy-coded bytes (incl. stuffing and RST) survive intact
        assert!(r.data.windows(7).any(|w| w == [0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56]));
    }

    #[test]
    fn rejects_garbage_and_truncated() {
        assert!(clean(b"not a jpeg").is_none());
        let s = sample();
        assert!(clean(&s[..40]).is_none());
    }
}
