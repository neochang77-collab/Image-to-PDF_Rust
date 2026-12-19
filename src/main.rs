#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]
#![allow(deprecated)]
//! Image to PDF - Rust edition. Same features as the Python/Qt build, native speed, single exe.
mod engine;
mod jpeg;
mod layout;
mod natural;
mod pdf;

use eframe::egui::{self, Align, Color32, Layout, RichText, Rounding, Sense, Stroke, Vec2};
use layout::{Options, UNITS};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

// Fluent dark tokens
const BG: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
const LAYER: Color32 = Color32::from_rgb(0x27, 0x27, 0x27);
const CARD: Color32 = Color32::from_rgb(0x2B, 0x2B, 0x2B);
const WELL: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
const STROKE: Color32 = Color32::from_rgb(0x35, 0x35, 0x35);
const CTL: Color32 = Color32::from_rgb(0x38, 0x38, 0x38);
const CTL_HOVER: Color32 = Color32::from_rgb(0x3E, 0x3E, 0x3E);
const CTL_PRESS: Color32 = Color32::from_rgb(0x32, 0x32, 0x32);
const CTL_STROKE: Color32 = Color32::from_rgb(0x47, 0x47, 0x47);
const ACCENT: Color32 = Color32::from_rgb(0x60, 0xCD, 0xFF);
const TEXT2: Color32 = Color32::from_rgb(0xC8, 0xC8, 0xC8);
const TEXT3: Color32 = Color32::from_rgb(0x9D, 0x9D, 0x9D);

const UNIT_NAMES: [&str; 3] = ["inches", "cm", "mm"];
const UNIT_SUFFIX: [&str; 3] = [" in", " cm", " mm"];

enum Msg { Progress(usize, usize), Done(Vec<PathBuf>), Failed(String) }

#[derive(Clone, Copy, PartialEq)]
enum Sev { Success, Error, Warning }

struct Info { sev: Sev, title: String, msg: String, folder: Option<PathBuf> }

enum Act { Add, SelectAll, SortAz, SortZa, Reverse, RemoveSel, Clear, Up, Down }

struct App {
    files: Vec<PathBuf>,
    sel: Vec<bool>,
    anchor: usize,
    unit: usize,
    // page
    match_size: bool, page_w: f64, page_h: f64, shrink: bool, enlarge: bool,
    margins: [f64; 4],
    centered: bool, exif: bool,
    convert: bool, convert_bw: bool, limit_dpi: bool, dpi: u32, quality: u32,
    use_folder: bool, folder: String,
    single: bool, single_name: String, keep_ext: bool,
    // run state
    rx: Option<Receiver<Msg>>,
    progress: (usize, usize),
    info: Option<Info>,
    logo: egui::TextureHandle,
    titlebar_done: bool,
}

fn desktop() -> String {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    PathBuf::from(home).join("Desktop").to_string_lossy().to_string()
}

// ---------------------------------------------------------------- logo (rasterised once, crisp at any size)
fn point_in_poly(p: (f32, f32), poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 { inside = !inside; }
        j = i;
    }
    inside
}

fn logo_image(size: usize) -> egui::ColorImage {
    let s = size as f32;
    let lerp = |a: u8, b: u8, t: f32| (a as f32 + (b as f32 - a as f32) * t) as u8;
    let (x0, x1, y0, y1, f) = (0.27f32, 0.73f32, 0.17f32, 0.83f32, 0.15f32);
    let page = [(x0, y0), (x1 - f, y0), (x1, y0 + f), (x1, y1), (x0, y1)];
    let fold = [(x1 - f, y0), (x1 - f, y0 + f), (x1, y0 + f)];
    let mtn1 = [(0.31, 0.76), (0.46, 0.52), (0.61, 0.76)];
    let mtn2 = [(0.50, 0.76), (0.60, 0.62), (0.69, 0.76)];
    let mut px = vec![Color32::TRANSPARENT; size * size];
    let ss = 3;
    for y in 0..size {
        for x in 0..size {
            let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..ss {
                for sx in 0..ss {
                    let u = (x as f32 + (sx as f32 + 0.5) / ss as f32) / s;
                    let v = (y as f32 + (sy as f32 + 0.5) / ss as f32) / s;
                    // rounded tile
                    let rad = 0.22f32;
                    let (cx, cy) = (u.clamp(rad, 1.0 - rad), v.clamp(rad, 1.0 - rad));
                    if (u - cx).hypot(v - cy) > rad { continue; }
                    let mut c = [lerp(0x7C, 0x3F, v), lerp(0xD8, 0xA9, v), lerp(0xFF, 0xEA, v)];
                    let pt = (u, v);
                    if point_in_poly(pt, &page) { c = [255, 255, 255]; }
                    if point_in_poly(pt, &fold) { c = [0xBF, 0xE6, 0xFA]; }
                    if (u - 0.42).hypot(v - 0.42) < 0.05 { c = [0x3F, 0xA9, 0xEA]; }
                    if point_in_poly(pt, &mtn1) { c = [0x1B, 0x7F, 0xB8]; }
                    if point_in_poly(pt, &mtn2) { c = [0x3F, 0xA9, 0xEA]; }
                    r += c[0] as u32; g += c[1] as u32; b += c[2] as u32; a += 255;
                }
            }
            let n = (ss * ss) as u32;
            if a > 0 {
                let cov = a / n;
                let cnt = a / 255;
                px[y * size + x] = Color32::from_rgba_unmultiplied((r / cnt) as u8, (g / cnt) as u8, (b / cnt) as u8, cov as u8);
            }
        }
    }
    egui::ColorImage { size: [size, size], pixels: px }
}

fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = Color32::from_rgb(0x2C, 0x2C, 0x2C);
    v.extreme_bg_color = Color32::from_rgb(0x1F, 0x1F, 0x1F);
    v.faint_bg_color = CARD;
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::BLACK);
    v.hyperlink_color = ACCENT;
    let r = Rounding::same(4.0);
    for (w, fill) in [(&mut v.widgets.inactive, CTL), (&mut v.widgets.hovered, CTL_HOVER), (&mut v.widgets.active, CTL_PRESS)] {
        w.bg_fill = fill; w.weak_bg_fill = fill; w.rounding = r;
        w.bg_stroke = Stroke::new(1.0_f32, CTL_STROKE);
    }
    v.widgets.noninteractive.rounding = r;
    v.widgets.open.rounding = r;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.button_padding = Vec2::new(14.0, 5.0);
    });
}

// ---------------------------------------------------------------- fonts / icons
fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontFamily};
    let mut fonts = egui::FontDefinitions::default();
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let load = |n: &str| std::fs::read(format!("{}\\Fonts\\{}", dir, n)).ok();
    let base = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(r) = load("segoeui.ttf") {
        fonts.font_data.insert("ui".into(), FontData::from_owned(r).into());
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "ui".into());
    }
    let mut bold_fam = base.clone();
    if let Some(b) = load("segoeuib.ttf") {
        fonts.font_data.insert("ui-bold".into(), FontData::from_owned(b).into());
        bold_fam.insert(0, "ui-bold".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), bold_fam); // falls back to regular if Segoe is missing
    ctx.set_fonts(fonts);
}

fn bold(t: &str, size: f32) -> RichText {
    RichText::new(t).font(egui::FontId::new(size, egui::FontFamily::Name("bold".into())))
}

#[derive(Clone, Copy)]
enum Icon { Up, Down, Cross }

fn icon_button(ui: &mut egui::Ui, icon: Icon, enabled: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(rect, 4.0, Color32::from_white_alpha(if resp.is_pointer_button_down_on() { 8 } else { 18 }));
    }
    let col = if enabled { Color32::WHITE } else { Color32::from_rgb(0x6E, 0x6E, 0x6E) };
    let c = rect.center();
    match icon {
        Icon::Up => { p.add(egui::Shape::convex_polygon(vec![c + egui::vec2(0.0, -5.0), c + egui::vec2(6.0, 4.0), c + egui::vec2(-6.0, 4.0)], col, Stroke::NONE)); }
        Icon::Down => { p.add(egui::Shape::convex_polygon(vec![c + egui::vec2(0.0, 5.0), c + egui::vec2(-6.0, -4.0), c + egui::vec2(6.0, -4.0)], col, Stroke::NONE)); }
        Icon::Cross => {
            let s = Stroke::new(1.8_f32, col);
            p.line_segment([c + egui::vec2(-5.0, -5.0), c + egui::vec2(5.0, 5.0)], s);
            p.line_segment([c + egui::vec2(-5.0, 5.0), c + egui::vec2(5.0, -5.0)], s);
        }
    }
    resp.on_hover_text(tip)
}

fn info_badge(ui: &mut egui::Ui, col: Color32, icon: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let v = egui::vec2;
    let s = Stroke::new(1.8_f32, Color32::BLACK);
    p.circle_filled(c, 10.0, col);
    match icon {
        "\u{2713}" => { p.line_segment([c + v(-4.0, 0.5), c + v(-1.0, 3.5)], s); p.line_segment([c + v(-1.0, 3.5), c + v(4.5, -3.5)], s); }
        "\u{2715}" => { p.line_segment([c + v(-3.5, -3.5), c + v(3.5, 3.5)], s); p.line_segment([c + v(-3.5, 3.5), c + v(3.5, -3.5)], s); }
        _ => { p.line_segment([c + v(0.0, -5.0), c + v(0.0, 1.5)], s); p.circle_filled(c + v(0.0, 5.0), 1.2, Color32::BLACK); }
    }
}

// ---------------------------------------------------------------- WinUI 3 style controls
const ACCENT_HOVER: Color32 = Color32::from_rgb(0x5B, 0xBD, 0xEA);
const ACCENT_PRESS: Color32 = Color32::from_rgb(0x55, 0xAD, 0xD5);
const ACCENT_OFF: Color32 = Color32::from_rgb(0x43, 0x43, 0x43);
const ON_ACCENT_OFF: Color32 = Color32::from_rgb(0x8D, 0x8D, 0x8D);
const DISABLED: Color32 = Color32::from_rgb(0x6E, 0x6E, 0x6E);

/// WinUI CheckBox / RadioButton: accent fill with check or dot when on, subtle outlined box when off.
fn toggle_widget(ui: &mut egui::Ui, on: bool, radio: bool, label: &str) -> egui::Response {
    let en = ui.is_enabled();
    let tcol = if en { Color32::WHITE } else { DISABLED };
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(14.0), tcol);
    let size = Vec2::new(30.0 + galley.size().x + 6.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = if en { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let (hov, dn) = (en && resp.hovered(), en && resp.is_pointer_button_down_on());
    let p = ui.painter();
    let bx = egui::Rect::from_min_size(egui::pos2(rect.left() + 0.5, rect.center().y - 9.5), Vec2::splat(19.0));
    if on {
        let fill = if !en { ACCENT_OFF } else if dn { ACCENT_PRESS } else if hov { ACCENT_HOVER } else { ACCENT };
        let mark = if en { Color32::BLACK } else { ON_ACCENT_OFF };
        if radio {
            p.circle_filled(bx.center(), 9.5, fill);
            p.circle_filled(bx.center(), if dn { 3.5 } else { 4.5 }, mark);
        } else {
            p.rect_filled(bx, 4.0, fill);
            let o = bx.min;
            p.add(egui::Shape::line(vec![o + egui::vec2(5.0, 9.8), o + egui::vec2(8.0, 12.8), o + egui::vec2(14.2, 6.0)], Stroke::new(1.8_f32, mark)));
        }
    } else {
        let fill = Color32::from_white_alpha(if !en { 0 } else if dn { 8 } else if hov { 21 } else { 11 });
        let stroke = Stroke::new(1.0_f32, if en { Color32::from_rgb(0x9A, 0x9A, 0x9A) } else { Color32::from_rgb(0x5C, 0x5C, 0x5C) });
        if radio { p.circle(bx.center(), 9.5, fill, stroke); } else { p.rect(bx, 4.0, fill, stroke); }
    }
    p.galley(egui::pos2(rect.left() + 30.0, rect.center().y - galley.size().y / 2.0), galley, tcol);
    resp
}

fn fcheck(ui: &mut egui::Ui, v: &mut bool, label: &str) {
    if toggle_widget(ui, *v, false, label).clicked() { *v = !*v; }
}

fn fradio<T: PartialEq>(ui: &mut egui::Ui, cur: &mut T, val: T, label: &str) {
    if toggle_widget(ui, *cur == val, true, label).clicked() { *cur = val; }
}

/// Windows 11: dark caption matching the page, rounded corners. Returns true once applied (window exists).
#[cfg(windows)]
fn style_titlebar() -> bool {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let title: Vec<u16> = "Image to PDF\0".encode_utf16().collect();
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if hwnd as usize == 0 { return false; }
        let set = |attr: u32, v: i32| DwmSetWindowAttribute(hwnd, attr, &v as *const i32 as *const core::ffi::c_void, 4);
        if set(20, 1) != 0 { set(19, 1); } // dark title bar (Win10 1809-1909 used id 19)
        set(35, 0x0020_2020); // caption colour = page background (Win11)
        set(36, 0x00FF_FFFF); // caption text
        set(33, 2);           // rounded corners
    }
    true
}
#[cfg(not(windows))]
fn style_titlebar() -> bool { true }

fn card<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::none().fill(CARD).stroke(Stroke::new(1.0_f32, STROKE)).rounding(8.0)
        .inner_margin(egui::Margin { left: 16.0, right: 16.0, top: 14.0, bottom: 16.0 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(bold(title, 15.0));
            ui.add_space(2.0);
            add(ui)
        }).inner
}

fn caption(ui: &mut egui::Ui, t: &str) { ui.label(RichText::new(t).color(TEXT2).size(12.0)); }

fn num_box(ui: &mut egui::Ui, v: &mut f64, suffix: &str, enabled: bool) {
    ui.add_enabled(enabled, egui::DragValue::new(v).clamp_range(0.0..=9999.0).speed(0.01).max_decimals(3).suffix(suffix.to_string()));
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        style(&cc.egui_ctx);
        let logo = cc.egui_ctx.load_texture("logo", logo_image(128), egui::TextureOptions::LINEAR);
        App {
            files: vec![], sel: vec![], anchor: 0, unit: 0,
            match_size: true, page_w: 8.5, page_h: 11.0, shrink: true, enlarge: true, margins: [0.0; 4],
            centered: true, exif: true, convert: false, convert_bw: false, limit_dpi: false, dpi: 300, quality: 100,
            use_folder: false, folder: desktop(), single: true, single_name: "output".into(), keep_ext: true,
            rx: None, progress: (0, 0), info: None, logo, titlebar_done: false,
        }
    }

    fn running(&self) -> bool { self.rx.is_some() }

    fn add(&mut self, mut list: Vec<PathBuf>) {
        // pickers / drag & drop deliver files in click order: always sort the batch naturally (2 < 10 < 100)
        engine::sort_batch(&mut list);
        for f in list {
            if engine::has_image_ext(&f) && !self.files.contains(&f) {
                self.files.push(f);
                self.sel.push(false);
            }
        }
    }

    fn add_dialog(&mut self) {
        let exts: Vec<&str> = engine::EXTS.iter().map(|e| &e[1..]).collect();
        if let Some(p) = rfd::FileDialog::new().set_title("Add images").add_filter("Images", &exts).add_filter("All files", &["*"]).pick_files() {
            self.add(p);
        }
    }

    fn handle_drop(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let mut out = vec![];
        for d in dropped {
            if let Some(p) = d.path {
                if p.is_dir() {
                    let mut v: Vec<PathBuf> = std::fs::read_dir(&p).map(|r| r.filter_map(|x| x.ok()).map(|x| x.path()).filter(|x| x.is_file()).collect()).unwrap_or_default();
                    engine::sort_natural(&mut v, false);
                    out.extend(v);
                } else { out.push(p); }
            }
        }
        if !out.is_empty() { self.add(out); }
    }

    fn reorder(&mut self, order: Vec<PathBuf>, sel: Vec<bool>) { self.files = order; self.sel = sel; }

    fn apply(&mut self, a: Act) {
        let n = self.files.len();
        match a {
            Act::Add => self.add_dialog(),
            Act::SelectAll => self.sel = vec![true; n],
            Act::SortAz | Act::SortZa => {
                let mut v = self.files.clone();
                engine::sort_natural(&mut v, matches!(a, Act::SortZa));
                self.reorder(v, vec![false; n]);
            }
            Act::Reverse => { let v: Vec<_> = self.files.iter().rev().cloned().collect(); self.reorder(v, vec![false; n]); }
            Act::Clear => self.reorder(vec![], vec![]),
            Act::RemoveSel => {
                let (mut f, mut s) = (vec![], vec![]);
                for (i, p) in self.files.iter().enumerate() { if !self.sel[i] { f.push(p.clone()); s.push(false); } }
                self.reorder(f, s);
            }
            Act::Up | Act::Down => {
                let d: isize = if matches!(a, Act::Up) { -1 } else { 1 };
                let mut rows: Vec<usize> = (0..n).filter(|&i| self.sel[i]).collect();
                if rows.is_empty() { return; }
                if d > 0 { rows.reverse(); }
                let mut p = self.files.clone();
                let mut s = self.sel.clone();
                for r in rows {
                    let t = r as isize + d;
                    if t >= 0 && (t as usize) < n && !s[t as usize] {
                        p.swap(r, t as usize); s.swap(r, t as usize);
                    }
                }
                self.reorder(p, s);
            }
        }
    }

    fn change_unit(&mut self, new: usize) {
        if new == self.unit { return; }
        let k = UNITS[self.unit].1 / UNITS[new].1;
        let r = |v: f64| (v * k * 1000.0).round() / 1000.0;
        self.page_w = r(self.page_w); self.page_h = r(self.page_h);
        for m in self.margins.iter_mut() { *m = r(*m); }
        self.unit = new;
    }

    fn options(&self) -> Options {
        let k = UNITS[self.unit].1;
        Options {
            match_size: self.match_size, page_w: self.page_w * k, page_h: self.page_h * k,
            shrink: self.shrink, enlarge: self.enlarge, margins: self.margins.map(|m| m * k),
            out_folder: if self.use_folder { self.folder.clone() } else { String::new() },
            single: self.single, single_name: { let n = self.single_name.trim(); if n.is_empty() { "output".into() } else { n.to_string() } },
            keep_ext: self.keep_ext, centered: self.centered, exif: self.exif,
            convert: self.convert, convert_bw: self.convert_bw, limit_dpi: self.limit_dpi, dpi: self.dpi, quality: self.quality,
        }
    }

    fn run(&mut self, ctx: &egui::Context) {
        if self.files.is_empty() {
            self.info = Some(Info { sev: Sev::Warning, title: "Add some image files first.".into(), msg: String::new(), folder: None });
            return;
        }
        self.info = None;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.progress = (0, self.files.len());
        let (files, opts, ctx) = (self.files.clone(), self.options(), ctx.clone());
        std::thread::spawn(move || {
            let t2 = tx.clone();
            let c2 = ctx.clone();
            let res = engine::build(&files, &opts, &move |a, b| { let _ = t2.send(Msg::Progress(a, b)); c2.request_repaint(); });
            let _ = tx.send(match res { Ok(o) => Msg::Done(o), Err(m) => Msg::Failed(m) });
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let mut finished = false;
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Progress(a, b) => self.progress = (a, b),
                    Msg::Done(outs) => {
                        finished = true;
                        self.info = Some(if outs.is_empty() {
                            Info { sev: Sev::Warning, title: "Nothing was saved.".into(), msg: String::new(), folder: None }
                        } else {
                            let folder = outs[0].parent().map(|p| p.to_path_buf());
                            Info { sev: Sev::Success, title: format!("Saved {} PDF file{}", outs.len(), if outs.len() == 1 { "" } else { "s" }),
                                   msg: if outs.len() == 1 { outs[0].to_string_lossy().into() } else { folder.clone().unwrap_or_default().to_string_lossy().into() }, folder }
                        });
                    }
                    Msg::Failed(m) => {
                        finished = true;
                        self.info = Some(Info { sev: Sev::Error, title: "Couldn't create the PDF".into(), msg: m, folder: None });
                    }
                }
            }
        }
        if finished { self.rx = None; }
    }

    // ------------------------------------------------------------ UI pieces
    fn info_bar(&mut self, ui: &mut egui::Ui) {
        let Some(info) = &self.info else { return };
        let (fill, icon_col, icon) = match info.sev {
            Sev::Success => (Color32::from_rgb(0x39, 0x3D, 0x1B), Color32::from_rgb(0x6C, 0xCB, 0x5F), "✓"),
            Sev::Error => (Color32::from_rgb(0x44, 0x27, 0x26), Color32::from_rgb(0xFF, 0x99, 0xA4), "✕"),
            Sev::Warning => (Color32::from_rgb(0x43, 0x35, 0x19), Color32::from_rgb(0xFC, 0xE1, 0x00), "!"),
        };
        let (title, msg, folder) = (info.title.clone(), info.msg.clone(), info.folder.clone());
        let mut close = false;
        egui::Frame::none().fill(fill).rounding(6.0).stroke(Stroke::new(1.0_f32, Color32::from_white_alpha(18)))
            .inner_margin(egui::Margin { left: 14.0, right: 8.0, top: 10.0, bottom: 10.0 })
            .outer_margin(egui::Margin { left: 24.0, right: 24.0, top: 0.0, bottom: 12.0 })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    info_badge(ui, icon_col, icon);
                    ui.vertical(|ui| {
                        ui.label(bold(&title, 14.0));
                        if !msg.is_empty() { ui.add(egui::Label::new(RichText::new(msg).color(TEXT2)).selectable(true)); }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, Icon::Cross, true, "Dismiss").clicked() { close = true; }
                        if let Some(f) = &folder {
                            if ui.button("Open folder").clicked() { open_folder(f); }
                        }
                    });
                });
            });
        if close { self.info = None; }
    }

    fn files_card(&mut self, ui: &mut egui::Ui, w: f32, h: f32) {
        let mut acts: Vec<Act> = vec![];
        egui::Frame::none().fill(CARD).stroke(Stroke::new(1.0_f32, STROKE)).rounding(8.0).inner_margin(16.0).show(ui, |ui| {
            ui.set_min_size(Vec2::new(w - 34.0, h - 34.0));
            ui.set_max_width(w - 34.0);
            ui.horizontal(|ui| {
                ui.label(bold("Images", 15.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let n = self.files.len();
                    if n > 0 { ui.label(RichText::new(format!("{} file{}", n, if n == 1 { "" } else { "s" })).color(TEXT3).size(12.0)); }
                });
            });
            let any_sel = self.sel.iter().any(|&s| s);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(bold("Add files", 14.0).color(Color32::BLACK)).fill(ACCENT).min_size(Vec2::new(0.0, 32.0))).clicked() { acts.push(Act::Add); }
                ui.add_space(6.0);
                for (ic, tip, a) in [(Icon::Up, "Move up", Act::Up), (Icon::Down, "Move down", Act::Down), (Icon::Cross, "Remove selected (Del)", Act::RemoveSel)] {
                    if icon_button(ui, ic, any_sel, tip).clicked() { acts.push(a); }
                }
            });

            let list_h = ui.available_height();
            let (frame_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), list_h), Sense::hover());
            ui.painter().rect(frame_rect, 6.0, WELL, Stroke::new(1.0_f32, STROKE));
            let mut inner = ui.child_ui(frame_rect.shrink(2.0), Layout::top_down(Align::Min), None);
            let bg = inner.interact(frame_rect, egui::Id::new("list_bg"), Sense::click());
            bg.context_menu(|ui| list_menu(ui, &mut acts));

            let dragging = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
            let mods = ui.ctx().input(|i| i.modifiers);
            let mut clicked: Option<usize> = None;
            let mut right_clicked = false;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut inner, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, p) in self.files.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::click());
                    let r = rect.shrink2(Vec2::new(4.0, 2.0));
                    let sel = self.sel[i];
                    if sel {
                        ui.painter().rect(r, 4.0, Color32::from_rgba_unmultiplied(96, 205, 255, 48), Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(96, 205, 255, 140)));
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 4.0, Color32::from_white_alpha(12));
                    }
                    if sel { ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(r.left() + 1.0, r.center().y - 9.0), Vec2::new(3.0, 18.0)), 1.5, ACCENT); }
                    ui.painter().text(egui::pos2(r.left() + 23.0, r.center().y), egui::Align2::CENTER_CENTER, (i + 1).to_string(), egui::FontId::proportional(12.0), TEXT3);
                    let x = r.left() + 46.0;
                    let tw = (r.right() - 12.0 - x).max(10.0);
                    let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                    let dir = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                    for (txt, y, font, col) in [(name, r.top() + 7.0, 14.0, if sel { ACCENT } else { Color32::WHITE }), (dir, r.center().y + 3.0, 12.0, TEXT3)] {
                        let mut job = egui::text::LayoutJob::simple(txt, egui::FontId::proportional(font), col, tw);
                        job.wrap.max_rows = 1; job.wrap.break_anywhere = true;
                        let g = ui.fonts(|f| f.layout_job(job));
                        ui.painter().galley(egui::pos2(x, y), g, col);
                    }
                    resp.clone().on_hover_text(p.to_string_lossy());
                    if resp.clicked() { clicked = Some(i); }
                    if resp.secondary_clicked() { right_clicked = true; if !self.sel[i] { clicked = Some(i); } }
                    resp.context_menu(|ui| list_menu(ui, &mut acts));
                }
            });
            if self.files.is_empty() {
                let c = frame_rect.center();
                ui.painter().text(c - Vec2::new(0.0, 8.0), egui::Align2::CENTER_CENTER, "Drag & drop images or folders here", egui::FontId::proportional(14.0), Color32::WHITE);
                ui.painter().text(c + Vec2::new(0.0, 14.0), egui::Align2::CENTER_CENTER, "or use Add files  ·  right-click for more", egui::FontId::proportional(12.0), TEXT3);
            }
            if self.files.is_empty() || dragging {
                let r = frame_rect.shrink(8.0);
                let (col, fill) = if dragging { (ACCENT, Color32::from_rgba_unmultiplied(96, 205, 255, 22)) } else { (Color32::from_white_alpha(46), Color32::TRANSPARENT) };
                ui.painter().rect_filled(r, 6.0, fill);
                ui.painter().add(egui::Shape::dashed_line(&[r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()], Stroke::new(1.5_f32, col), 6.0, 4.0));
            }
            let _ = right_clicked;
            if let Some(i) = clicked {
                if mods.shift {
                    let (a, b) = (self.anchor.min(i), self.anchor.max(i));
                    for k in 0..self.sel.len() { self.sel[k] = k >= a && k <= b; }
                } else if mods.command || mods.ctrl {
                    self.sel[i] = !self.sel[i]; self.anchor = i;
                } else {
                    for k in 0..self.sel.len() { self.sel[k] = k == i; }
                    self.anchor = i;
                }
            }
        });
        for a in acts { self.apply(a); }
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        let two = ui.available_width() >= 640.0;
        if two {
            ui.columns(2, |c| {
                self.card_output(&mut c[0]); c[0].add_space(16.0); self.card_page(&mut c[0]);
                self.card_position(&mut c[1]); c[1].add_space(16.0); self.card_color(&mut c[1]); c[1].add_space(16.0);
                self.card_margins(&mut c[1]); c[1].add_space(16.0); self.card_units(&mut c[1]);
            });
        } else {
            self.card_output(ui); ui.add_space(16.0); self.card_page(ui); ui.add_space(16.0);
            self.card_position(ui); ui.add_space(16.0); self.card_color(ui); ui.add_space(16.0);
            self.card_margins(ui); ui.add_space(16.0); self.card_units(ui);
        }
    }

    fn card_output(&mut self, ui: &mut egui::Ui) {
        card(ui, "Output", |ui| {
            fradio(ui, &mut self.use_folder, false, "Use folder of first image");
            fradio(ui, &mut self.use_folder, true, "Write files to folder:");
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add_enabled(self.use_folder, egui::TextEdit::singleline(&mut self.folder).interactive(false).desired_width((ui.available_width() - 110.0).max(60.0)));
                if ui.add_enabled(self.use_folder, egui::Button::new("Browse…")).clicked() {
                    if let Some(d) = rfd::FileDialog::new().set_title("Output folder").set_directory(&self.folder).pick_folder() { self.folder = d.to_string_lossy().to_string(); }
                }
            });
            ui.separator();
            fradio(ui, &mut self.single, true, "Single PDF named:");
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add_enabled(self.single, egui::TextEdit::singleline(&mut self.single_name).desired_width((ui.available_width() - 50.0).max(60.0)));
                ui.label(".pdf");
            });
            fradio(ui, &mut self.single, false, "One PDF per image");
            ui.horizontal(|ui| { ui.add_space(14.0); ui.add_enabled_ui(!self.single, |ui| fcheck(ui, &mut self.keep_ext, "Include original extension in name")); });
        });
    }

    fn card_page(&mut self, ui: &mut egui::Ui) {
        card(ui, "Page size", |ui| {
            fradio(ui, &mut self.match_size, true, "Match image size (+ margins)");
            fradio(ui, &mut self.match_size, false, "Specify page size");
            let sp = !self.match_size;
            let sfx = UNIT_SUFFIX[self.unit];
            ui.horizontal(|ui| {
                ui.vertical(|ui| { caption(ui, "Width"); num_box(ui, &mut self.page_w, sfx, sp); });
                ui.vertical(|ui| { caption(ui, "Height"); num_box(ui, &mut self.page_h, sfx, sp); });
            });
            ui.add_enabled_ui(sp, |ui| fcheck(ui, &mut self.shrink, "Shrink over-sized images to page"));
            ui.add_enabled_ui(sp, |ui| fcheck(ui, &mut self.enlarge, "Enlarge small images to page"));
        });
    }

    fn card_position(&mut self, ui: &mut egui::Ui) {
        card(ui, "Image position on page", |ui| {
            ui.horizontal(|ui| {
                fradio(ui, &mut self.centered, true, "Centered");
                fradio(ui, &mut self.centered, false, "Top-left corner");
            });
            fcheck(ui, &mut self.exif, "Use EXIF rotation if present");
        });
    }

    fn card_color(&mut self, ui: &mut egui::Ui) {
        card(ui, "Color and quality", |ui| {
            fcheck(ui, &mut self.convert, "Convert colors");
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add_enabled_ui(self.convert, |ui| {
                    fradio(ui, &mut self.convert_bw, false, "CMYK");
                    fradio(ui, &mut self.convert_bw, true, "Black + white");
                });
            });
            fcheck(ui, &mut self.limit_dpi, "Limit color image DPI");
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add_enabled(self.limit_dpi, egui::DragValue::new(&mut self.dpi).clamp_range(36..=2400).suffix(" DPI"));
            });
            caption(ui, "Color image quality");
            ui.add(egui::DragValue::new(&mut self.quality).clamp_range(1..=100).suffix(" %"));
        });
    }

    fn card_margins(&mut self, ui: &mut egui::Ui) {
        card(ui, "Margins", |ui| {
            let sfx = UNIT_SUFFIX[self.unit];
            egui::Grid::new("margins").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
                for (row, (a, b)) in [(0usize, 2usize), (1, 3)].iter().enumerate() {
                    let _ = row;
                    let (la, lb) = (["Top", "Left", "Bottom", "Right"][*a], ["Top", "Left", "Bottom", "Right"][*b]);
                    ui.vertical(|ui| { caption(ui, la); num_box(ui, &mut self.margins[*a], sfx, true); });
                    ui.vertical(|ui| { caption(ui, lb); num_box(ui, &mut self.margins[*b], sfx, true); });
                    ui.end_row();
                }
            });
        });
    }

    fn card_units(&mut self, ui: &mut egui::Ui) {
        card(ui, "Units and format", |ui| {
            caption(ui, "Unit of measure");
            let mut u = self.unit;
            ui.horizontal(|ui| { for (i, n) in UNIT_NAMES.iter().enumerate() { fradio(ui, &mut u, i, *n); } });
            self.change_unit(u);
            caption(ui, "Output file type");
            ui.horizontal(|ui| {
                let mut f = 0;
                fradio(ui, &mut f, 0, "PDF");
                ui.add_enabled_ui(false, |ui| { let mut g = 1; fradio(ui, &mut g, 0, "XPS"); }).response.on_disabled_hover_text("XPS output is not available in this build");
            });
        });
    }
}

fn list_menu(ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let mut item = |ui: &mut egui::Ui, t: &str, a: Act| { if ui.button(t).clicked() { acts.push(a); ui.close_menu(); } };
    item(ui, "Add files…", Act::Add);
    item(ui, "Select all", Act::SelectAll);
    ui.separator();
    item(ui, "Sort by name (A–Z, natural)", Act::SortAz);
    item(ui, "Sort by name (Z–A)", Act::SortZa);
    item(ui, "Reverse order", Act::Reverse);
    ui.separator();
    item(ui, "Remove selected", Act::RemoveSel);
    item(ui, "Clear list", Act::Clear);
}

fn open_folder(p: &PathBuf) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] { [0.125, 0.125, 0.125, 1.0] }

    fn update(&mut self, ctx: &egui::Context, _f: &mut eframe::Frame) {
        if !self.titlebar_done { self.titlebar_done = style_titlebar(); }
        self.poll();
        self.handle_drop(ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::Delete)) && !ctx.wants_keyboard_input() { self.apply(Act::RemoveSel); }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) { self.apply(Act::Add); }

        egui::TopBottomPanel::bottom("footer").frame(egui::Frame::none().fill(LAYER).stroke(Stroke::new(1.0_f32, STROKE)).inner_margin(egui::Margin::symmetric(24.0, 12.0))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let n = self.files.len();
                let status = if n == 0 { "Add images to get started".to_string() } else {
                    format!("{} image{} ready  ·  {}", n, if n == 1 { "" } else { "s" }, if self.single { "1 PDF file".to_string() } else { format!("{} PDF files", n) })
                };
                ui.label(RichText::new(status).color(TEXT2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let go = egui::Button::new(bold("Save output", 15.0).color(Color32::BLACK)).fill(ACCENT).min_size(Vec2::new(150.0, 36.0));
                    if ui.add_enabled(n > 0 && !self.running(), go).clicked() { self.run(ctx); }
                    if self.running() {
                        let (a, b) = self.progress;
                        ui.add(egui::ProgressBar::new(if b > 0 { a as f32 / b as f32 } else { 0.0 }).desired_width(220.0).desired_height(6.0).fill(ACCENT));
                    }
                });
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::none().fill(BG)).show(ctx, |ui| {
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                ui.image((self.logo.id(), Vec2::splat(48.0)));
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    ui.label(bold("Image to PDF", 26.0));
                    ui.label(RichText::new("BMP, GIF, JPG, PNG, TIF, WEBP …").color(TEXT2));
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| { ui.add_space(24.0); ui.label(RichText::new("v6.0 · Rust").color(TEXT2).size(12.0)); });
            });
            ui.add_space(14.0);
            self.info_bar(ui);
            let avail = Vec2::new(ui.available_width() - 48.0, ui.available_height() - 16.0);
            let gap = 16.0;
            let left_w = ((avail.x - gap) * 4.0 / 11.0).max(320.0);
            let right_w = (avail.x - gap - left_w).max(200.0);
            ui.horizontal_top(|ui| {
                ui.add_space(24.0);
                ui.allocate_ui_with_layout(Vec2::new(left_w, avail.y), Layout::top_down(Align::Min), |ui| self.files_card(ui, left_w, avail.y));
                ui.add_space(gap - 8.0);
                ui.allocate_ui_with_layout(Vec2::new(right_w, avail.y), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(right_w);
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| { ui.set_width(right_w - 14.0); self.settings(ui); });
                });
            });
        });
    }
}

fn main() -> eframe::Result<()> {
    let ic = logo_image(64);
    let icon = egui::IconData { rgba: ic.pixels.iter().flat_map(|c| c.to_array()).collect(), width: 64, height: 64 };
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Image to PDF")
            .with_inner_size([1150.0, 760.0])
            .with_min_inner_size([740.0, 540.0])
            .with_icon(Arc::new(icon))
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("Image to PDF", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
