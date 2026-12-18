//! Page layout maths (port of engine.layout / Options). std-only.

pub const UNITS: [(&str, f64); 3] = [("inches", 1.0), ("cm", 1.0 / 2.54), ("mm", 1.0 / 25.4)];

#[derive(Clone, Debug)]
pub struct Options {
    pub match_size: bool,
    pub page_w: f64,
    pub page_h: f64,
    pub shrink: bool,
    pub enlarge: bool,
    /// top, left, bottom, right (inches)
    pub margins: [f64; 4],
    pub out_folder: String,
    pub single: bool,
    pub single_name: String,
    pub keep_ext: bool,
    pub centered: bool,
    pub exif: bool,
    pub convert: bool,
    pub convert_bw: bool,
    pub limit_dpi: bool,
    pub dpi: u32,
    pub quality: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            match_size: true, page_w: 8.5, page_h: 11.0, shrink: true, enlarge: true,
            margins: [0.0; 4], out_folder: String::new(), single: true,
            single_name: "output".into(), keep_ext: true, centered: true, exif: true,
            convert: false, convert_bw: false, limit_dpi: false, dpi: 300, quality: 100,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub page_w: f64,
    pub page_h: f64,
    pub x: f64,
    pub y_top: f64,
    pub draw_w: f64,
    pub draw_h: f64,
}

/// iw/ih = image size in inches.
pub fn layout(iw: f64, ih: f64, o: &Options) -> Layout {
    let [t, l, b, r] = o.margins;
    if o.match_size {
        return Layout { page_w: iw + l + r, page_h: ih + t + b, x: l, y_top: t, draw_w: iw, draw_h: ih };
    }
    let (pw, ph) = (o.page_w, o.page_h);
    let aw = (pw - l - r).max(0.01);
    let ah = (ph - t - b).max(0.01);
    let mut s = 1.0;
    if (iw > aw || ih > ah) && o.shrink {
        s = (aw / iw).min(ah / ih);
    } else if iw < aw && ih < ah && o.enlarge {
        s = (aw / iw).min(ah / ih);
    }
    let (dw, dh) = (iw * s, ih * s);
    if o.centered {
        Layout { page_w: pw, page_h: ph, x: l + (aw - dw) / 2.0, y_top: t + (ah - dh) / 2.0, draw_w: dw, draw_h: dh }
    } else {
        Layout { page_w: pw, page_h: ph, x: l, y_top: t, draw_w: dw, draw_h: dh }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: f64, b: f64) -> bool { (a - b).abs() < 1e-9 }

    #[test]
    fn match_size_adds_margins() {
        let mut o = Options::default();
        o.margins = [0.5, 0.25, 0.75, 1.0];
        let l = layout(4.0, 3.0, &o);
        assert!(close(l.page_w, 5.25) && close(l.page_h, 4.25) && close(l.x, 0.25) && close(l.y_top, 0.5));
    }
    #[test]
    fn shrink_and_center() {
        let mut o = Options::default();
        o.match_size = false;
        let l = layout(17.0, 11.0, &o); // twice-wide image on letter
        assert!(close(l.draw_w, 8.5) && close(l.draw_h, 5.5) && close(l.x, 0.0) && close(l.y_top, (11.0 - 5.5) / 2.0));
    }
    #[test]
    fn enlarge_small_and_no_enlarge() {
        let mut o = Options::default();
        o.match_size = false;
        let l = layout(2.0, 2.0, &o);
        assert!(close(l.draw_w, 8.5) && close(l.draw_h, 8.5));
        o.enlarge = false;
        let l = layout(2.0, 2.0, &o);
        assert!(close(l.draw_w, 2.0));
        o.centered = false;
        let l = layout(2.0, 2.0, &o);
        assert!(close(l.x, 0.0) && close(l.y_top, 0.0));
    }
}
