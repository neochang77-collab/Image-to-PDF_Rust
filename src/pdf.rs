//! Minimal streaming PDF 1.5 writer: binary streams, no per-page overhead, shared ICC profiles.
//! std-only (callers hand in already-compressed data).
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::{self, Write};

#[derive(Clone)]
pub enum Cs {
    Gray,
    Rgb,
    Cmyk,
    /// zlib-compressed ICC profile + component count
    Icc(Vec<u8>, u8),
    /// highest index + 1 entries, RGB palette bytes (3 * n)
    Indexed(usize, Vec<u8>),
}

pub struct ImageData {
    pub w: u32,
    pub h: u32,
    pub cs: Cs,
    pub bpc: u8,
    /// e.g. "/FlateDecode", "/DCTDecode", "[/FlateDecode/DCTDecode]"
    pub filter: &'static str,
    /// DecodeParms dictionary including << >>, or empty
    pub parms: String,
    /// extra dictionary entries, e.g. "/Decode[1 0 1 0 1 0 1 0]"
    pub extra: String,
    pub data: Vec<u8>,
}

pub struct Pdf<W: Write> {
    w: W,
    pos: u64,
    off: Vec<u64>, // index = object id
    next: usize,
    kids: Vec<usize>,
    icc: HashMap<(u64, usize, u8), usize>,
    creator: String,
}

pub fn num(v: f64) -> String {
    let s = format!("{:.4}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.to_string() }
}

impl<W: Write> Pdf<W> {
    pub fn new(mut w: W, creator: &str) -> io::Result<Self> {
        let head = b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n";
        w.write_all(head)?;
        Ok(Pdf { w, pos: head.len() as u64, off: vec![0; 4], next: 4, kids: vec![], icc: HashMap::new(), creator: creator.to_string() })
    }

    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.w.write_all(b)?;
        self.pos += b.len() as u64;
        Ok(())
    }

    fn alloc(&mut self) -> usize {
        let i = self.next;
        self.next += 1;
        if self.off.len() <= i { self.off.resize(i + 1, 0); }
        i
    }

    fn obj(&mut self, id: Option<usize>, dict: &str, stream: Option<&[u8]>) -> io::Result<usize> {
        let id = id.unwrap_or_else(|| self.alloc());
        self.off[id] = self.pos;
        match stream {
            None => self.put(format!("{} 0 obj\n{}\nendobj\n", id, dict).as_bytes())?,
            Some(s) => {
                self.put(format!("{} 0 obj\n<<{}/Length {}>>\nstream\n", id, dict, s.len()).as_bytes())?;
                self.put(s)?;
                self.put(b"\nendstream\nendobj\n")?;
            }
        }
        Ok(id)
    }

    fn icc_obj(&mut self, z: &[u8], n: u8) -> io::Result<usize> {
        let mut h = DefaultHasher::new();
        z.hash(&mut h);
        let key = (h.finish(), z.len(), n);
        if let Some(&id) = self.icc.get(&key) { return Ok(id); }
        let id = self.obj(None, &format!("/N {}/Filter/FlateDecode", n), Some(z))?;
        self.icc.insert(key, id);
        Ok(id)
    }

    pub fn image(&mut self, im: &ImageData) -> io::Result<usize> {
        let cs = match &im.cs {
            Cs::Gray => "/DeviceGray".to_string(),
            Cs::Rgb => "/DeviceRGB".to_string(),
            Cs::Cmyk => "/DeviceCMYK".to_string(),
            Cs::Icc(z, n) => format!("[/ICCBased {} 0 R]", self.icc_obj(z, *n)?),
            Cs::Indexed(n, pal) => {
                let mut hex = String::with_capacity(pal.len() * 2);
                for b in pal { hex.push_str(&format!("{:02x}", b)); }
                format!("[/Indexed/DeviceRGB {}<{}>]", n - 1, hex)
            }
        };
        let parms = if im.parms.is_empty() { String::new() } else { format!("/DecodeParms{}", im.parms) };
        let d = format!(
            "/Type/XObject/Subtype/Image/Width {}/Height {}/ColorSpace{}/BitsPerComponent {}/Filter{}{}{}",
            im.w, im.h, cs, im.bpc, im.filter, parms, im.extra
        );
        self.obj(None, &d, Some(&im.data))
    }

    /// matrix = [a b c d e f] placing the unit-square image on the page.
    pub fn page(&mut self, w_pt: f64, h_pt: f64, xobj: usize, m: [f64; 6]) -> io::Result<()> {
        let content = format!("q {} cm /I Do Q", m.iter().map(|v| num(*v)).collect::<Vec<_>>().join(" "));
        let cid = self.obj(None, "", Some(content.as_bytes()))?;
        let pid = self.obj(None, &format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 {} {}]/Contents {} 0 R/Resources<</XObject<</I {} 0 R>>>>>>",
            num(w_pt), num(h_pt), cid, xobj), None)?;
        self.kids.push(pid);
        Ok(())
    }

    pub fn close(mut self) -> io::Result<()> {
        let kids = self.kids.iter().map(|k| format!("{} 0 R", k)).collect::<Vec<_>>().join(" ");
        let pages = format!("<</Type/Pages/Count {}/Kids[{}]>>", self.kids.len(), kids);
        self.obj(Some(2), &pages, None)?;
        self.obj(Some(1), "<</Type/Catalog/Pages 2 0 R>>", None)?;
        let info = format!("<</Creator({c})/Producer({c})>>", c = self.creator);
        self.obj(Some(3), &info, None)?;
        let x = self.pos;
        let size = self.next;
        let mut t = format!("xref\n0 {}\n0000000000 65535 f \n", size);
        for i in 1..size { t.push_str(&format!("{:010} 00000 n \n", self.off[i])); }
        t.push_str(&format!("trailer\n<</Size {}/Root 1 0 R/Info 3 0 R>>\nstartxref\n{}\n%%EOF\n", size, x));
        self.put(t.as_bytes())?;
        self.w.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray_img() -> ImageData {
        ImageData { w: 2, h: 2, cs: Cs::Gray, bpc: 8, filter: "/FlateDecode", parms: "<</Predictor 15/Colors 1/BitsPerComponent 8/Columns 2>>".into(), extra: String::new(), data: vec![1, 2, 3, 4] }
    }

    #[test]
    fn num_format() {
        assert_eq!(num(612.0), "612");
        assert_eq!(num(0.5), "0.5");
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(1.23456), "1.2346");
    }

    #[test]
    fn xref_offsets_point_at_objects_and_icc_is_shared() {
        let mut buf = Vec::new();
        {
            let mut p = Pdf::new(&mut buf, "Test").unwrap();
            for _ in 0..3 {
                let mut im = gray_img();
                im.cs = Cs::Icc(vec![9; 10], 1);
                let id = p.image(&im).unwrap();
                p.page(612.0, 792.0, id, [612.0, 0.0, 0.0, 792.0, 0.0, 0.0]).unwrap();
            }
            p.close().unwrap();
        }
        let s: String = buf.iter().map(|&b| if b < 128 { b as char } else { '?' }).collect(); // 1 byte -> 1 char
        assert_eq!(s.matches("/ICCBased").count(), 3);
        assert_eq!(s.matches("/N 1/Filter/FlateDecode").count(), 1, "ICC profile must be stored once");
        // parse xref and verify every offset begins with "<id> 0 obj"
        let sx = s.rfind("startxref\n").unwrap();
        let xoff: usize = s[sx + 10..].lines().next().unwrap().parse().unwrap();
        assert!(buf[xoff..].starts_with(b"xref\n"));
        let mut lines = s[xoff..].lines();
        lines.next();
        let size: usize = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        lines.next(); // free entry
        for id in 1..size {
            let off: usize = lines.next().unwrap()[..10].parse().unwrap();
            let want = format!("{} 0 obj", id);
            assert!(buf[off..].starts_with(want.as_bytes()), "object {} at {}", id, off);
        }
        assert!(s.contains("/Count 3"));
        assert!(s.ends_with("%%EOF\n"));
    }
}
