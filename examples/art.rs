//! Draws CloneCraft's own pencil-sketch sheep and icons into assets/. Run: cargo run --example art
use tiny_skia::*;

type P = (f32, f32);
const S: f32 = 2.0; // drawn at 2x a 1024 page

struct Rng(u64);
impl Rng {
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn r(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
}

/// Points along a smooth curve through `p`.
fn curve(p: &[P], closed: bool) -> Vec<P> {
    let n = p.len() as i32;
    let at = |i: i32| if closed { p[i.rem_euclid(n) as usize] } else { p[i.clamp(0, n - 1) as usize] };
    let mut v = vec![];
    for i in 0..(if closed { n } else { n - 1 }) {
        let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for k in 0..14 {
            let t = k as f32 / 14.0;
            let q = |a: f32, b: f32, c: f32, d: f32| 0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t);
            v.push((q(a.0, b.0, c.0, d.0), q(a.1, b.1, c.1, d.1)));
        }
    }
    if !closed {
        v.push(p[p.len() - 1]);
    }
    v
}

fn path(p: &[P], closed: bool) -> Option<Path> {
    let mut b = PathBuilder::new();
    b.move_to(p[0].0 * S, p[0].1 * S);
    for q in &p[1..] {
        b.line_to(q.0 * S, q.1 * S);
    }
    if closed {
        b.close();
    }
    b.finish()
}

struct Art {
    px: Pixmap,
    rng: Rng,
}
impl Art {
    fn mask(&self, p: &[P]) -> Mask {
        let mut m = Mask::new(self.px.width(), self.px.height()).unwrap();
        m.fill_path(&path(p, true).unwrap(), FillRule::Winding, true, Transform::identity());
        m
    }
    fn fill(&mut self, p: &[P], grey: u8) {
        let mut pt = Paint::default();
        pt.set_color_rgba8(grey, grey, grey, 255);
        pt.anti_alias = true;
        self.px.fill_path(&path(p, true).unwrap(), &pt, FillRule::Winding, Transform::identity(), None);
    }
    fn line(&mut self, p: &[P], w: f32, alpha: f32, m: Option<&Mask>) {
        let Some(pa) = path(p, false) else { return };
        let mut pt = Paint::default();
        pt.set_color_rgba8(34, 34, 36, (alpha.clamp(0.0, 1.0) * 255.0) as u8);
        pt.anti_alias = true;
        self.px.stroke_path(&pa, &pt, &Stroke { width: w * S, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, Transform::identity(), m);
    }
    /// A hand-drawn line: a few wandering passes of uneven pressure.
    fn sketch(&mut self, p: &[P], w: f32, alpha: f32, m: Option<&Mask>) {
        for pass in 0..3 {
            let (ox, oy) = (self.rng.r(-0.7, 0.7), self.rng.r(-0.7, 0.7));
            let ph = self.rng.r(0.0, 6.0);
            let q: Vec<P> = p.iter().enumerate().map(|(i, a)| (a.0 + ox + (i as f32 * 0.31 + ph).sin() * 0.6, a.1 + oy + (i as f32 * 0.23 + ph).cos() * 0.6)).collect();
            let mut i = 0;
            while i + 1 < q.len() {
                let n = (self.rng.r(5.0, 16.0) as usize).min(q.len() - i - 1);
                let (pw, pa) = (self.rng.r(0.55, 1.15), self.rng.r(0.5, 1.0));
                if pass == 0 || self.rng.f() < 0.6 {
                    self.line(&q[i..=i + n], w * pw, alpha * pa, m);
                }
                i += n;
            }
        }
    }
    /// Pencil shading: strokes land more often where `dark` is higher.
    fn hatch(&mut self, m: &Mask, bx: [f32; 4], n: usize, len: f32, angle: &dyn Fn(f32, f32) -> f32, dark: &dyn Fn(f32, f32) -> f32) {
        for _ in 0..n {
            let (x, y) = (self.rng.r(bx[0], bx[2]), self.rng.r(bx[1], bx[3]));
            let d = dark(x, y);
            if self.rng.f() > d {
                continue;
            }
            let a = angle(x, y) + self.rng.r(-0.18, 0.18);
            let l = len * self.rng.r(0.5, 1.2);
            let bend = self.rng.r(-0.15, 0.25) * l;
            let (dx, dy) = (a.cos() * l / 2.0, a.sin() * l / 2.0);
            let p = curve(&[(x - dx, y - dy), (x - dy / l * bend, y + dx / l * bend), (x + dx, y + dy)], false);
            let (w, al) = (self.rng.r(0.5, 1.1), self.rng.r(0.12, 0.42) * (0.5 + d * 0.6));
            self.line(&p, w, al, Some(m));
        }
    }
    /// Little wool curls.
    fn wool(&mut self, m: &Mask, bx: [f32; 4], n: usize, size: f32, alpha: f32, dark: &dyn Fn(f32, f32) -> f32) {
        for _ in 0..n {
            let (x, y) = (self.rng.r(bx[0], bx[2]), self.rng.r(bx[1], bx[3]));
            let d = dark(x, y);
            if self.rng.f() > 0.25 + d {
                continue;
            }
            let (r, a0) = (size * self.rng.r(0.5, 1.2), self.rng.r(0.1, 1.2));
            let sweep = self.rng.r(1.4, 2.9);
            let p: Vec<P> = (0..12).map(|k| (a0 + sweep * k as f32 / 11.0, 1.0 - 0.25 * k as f32 / 11.0)).map(|(a, k)| (x + a.cos() * r * k * 1.25, y + a.sin() * r * k * 0.8)).collect();
            let (w, al) = (self.rng.r(0.6, 1.2), alpha * self.rng.r(0.4, 1.0) * (0.5 + d * 0.6));
            self.line(&p, w, al, Some(m));
        }
    }
}

/// Bumpy wool edge along a closed outline.
fn woolly(rng: &mut Rng, p: &[P], bump: f32, size: f32) -> Vec<P> {
    let c = curve(p, true);
    let mut v = vec![];
    let (mut run, mut len) = (0.0, rng.r(0.7, 1.4) * size);
    let mut h = rng.r(0.5, 1.2) * bump;
    for i in 0..c.len() {
        let (a, b) = (c[i], c[(i + 1) % c.len()]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let d = (dx * dx + dy * dy).sqrt().max(0.01);
        let steps = (d / 1.5).ceil() as usize;
        for k in 0..steps {
            let t = k as f32 / steps as f32;
            run += d / steps as f32;
            if run > len {
                run = 0.0;
                len = rng.r(0.7, 1.4) * size;
                h = rng.r(0.5, 1.2) * bump;
            }
            let o = (run / len * std::f32::consts::PI).sin().abs().sqrt() * h;
            v.push((a.0 + dx * t + dy / d * o, a.1 + dy * t - dx / d * o));
        }
    }
    v
}

fn blob(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    (-((x - cx) / rx).powi(2) - ((y - cy) / ry).powi(2)).exp()
}

fn bounds(p: &[P]) -> [f32; 4] {
    p.iter().fold([1e9, 1e9, -1e9, -1e9], |b, q| [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)])
}

/// One leg from hip to hoof; `pts` are (centre x, y, half width).
fn leg(a: &mut Art, pts: &[(f32, f32, f32)], grey: u8, shade: f32) {
    let l = curve(&pts.iter().map(|p| (p.0 - p.2, p.1)).collect::<Vec<_>>(), false);
    let r = curve(&pts.iter().map(|p| (p.0 + p.2, p.1)).collect::<Vec<_>>(), false);
    let mut o = l.clone();
    o.extend(r.iter().rev());
    a.fill(&o, grey);
    let m = a.mask(&o);
    let mid = |y: f32| pts.windows(2).find(|w| y <= w[1].1).map_or(pts[pts.len() - 1].0, |w| w[0].0 + (w[1].0 - w[0].0) * (y - w[0].1) / (w[1].1 - w[0].1));
    let b = bounds(&o);
    let half = (b[2] - b[0]) / 3.0;
    let top = b[1];
    a.hatch(&m, b, 1100, 17.0, &|_, _| 1.35, &|x, y| (shade + ((x - mid(y)) / half).max(0.0) * 0.55 + (1.0 - (y - top) / 60.0).max(0.0) * 0.7).min(1.0));
    // knee
    let k = pts[2];
    a.hatch(&m, [k.0 - k.2, k.1 - 14.0, k.0 + k.2, k.1 + 14.0], 160, 8.0, &|_, _| 0.5, &|x, y| blob(x, y, k.0, k.1, k.2 * 0.8, 11.0));
    a.sketch(&l, 2.0, 0.85, None);
    a.sketch(&r, 2.2, 0.9, None);
    // cloven hoof
    let (x, y, w) = *pts.last().unwrap();
    for (sx, sw) in [(-0.52f32, 0.62f32), (0.52, 0.62)] {
        let c = x + sx * w * 1.1;
        let h = curve(&[(c - w * sw * 0.8, y - 5.0), (c, y - 8.0), (c + w * sw * 0.8, y - 5.0), (c + w * sw + sx * 3.0, y + 13.0), (c, y + 16.0), (c - w * sw + sx * 3.0, y + 13.0)], true);
        a.fill(&h, 190);
        let hm = a.mask(&h);
        a.hatch(&hm, bounds(&h), 170, 9.0, &|_, _| 1.2, &|_, _| 0.75);
        a.sketch(&h, 1.9, 0.95, None);
    }
}

fn sheep() -> Pixmap {
    let mut a = Art { px: Pixmap::new((360.0 * S) as u32, (560.0 * S) as u32).unwrap(), rng: Rng(0x5EED_5EE9) };
    // Coordinates on a 360 x 560 page, the sheep facing us with its body to the left.
    leg(&mut a, &[(142., 350., 22.), (140., 400., 17.), (150., 430., 12.), (153., 470., 10.), (160., 500., 11.)], 178, 0.5);
    leg(&mut a, &[(62., 330., 30.), (62., 385., 20.), (66., 425., 12.), (66., 475., 11.), (70., 512., 13.)], 240, 0.12);

    // Body, seen at an angle behind the chest.
    let body = woolly(&mut a.rng, &[(170., 142.), (110., 138.), (58., 154.), (26., 196.), (14., 250.), (20., 310.), (34., 362.), (70., 384.), (130., 398.), (200., 392.), (240., 300.), (230., 190.)], 2.5, 15.0);
    a.fill(&body, 238);
    let m = a.mask(&body);
    let b = bounds(&body);
    a.hatch(&m, b, 7500, 26.0, &|x, y| 1.9 - (x - 60.0) * 0.004 + (y - 260.0) * 0.001, &|x, y| {
        0.1 + blob(x, y, 150., 330., 48., 95.) * 0.85 + blob(x, y, 110., 400., 110., 32.) * 0.9 + blob(x, y, 40., 360., 26., 55.) * 0.5 + blob(x, y, 160., 190., 34., 50.) * 0.35 + blob(x, y, 50., 220., 22., 40.) * 0.25
    });
    a.wool(&m, b, 170, 13.0, 0.32, &|x, y| blob(x, y, 110., 260., 90., 110.) * 0.4);
    for p in [&[(40., 210.), (30., 260.), (40., 320.), (62., 360.)][..], &[(96., 170.), (74., 220.), (76., 280.), (100., 340.)], &[(140., 160.), (120., 200.), (112., 250.)], &[(58., 380.), (48., 340.), (52., 300.)]] {
        let c = curve(p, false);
        a.sketch(&c, 1.2, 0.4, Some(&m));
    }
    a.sketch(&body, 2.2, 0.8, None);

    leg(&mut a, &[(258., 350., 30.), (256., 395., 21.), (252., 440., 14.), (246., 490., 12.), (252., 536., 15.)], 244, 0.08);
    leg(&mut a, &[(178., 360., 32.), (180., 405., 22.), (180., 448., 16.), (176., 500., 13.), (180., 546., 17.)], 246, 0.08);

    // Chest wool.
    let chest = woolly(&mut a.rng, &[(160., 150.), (136., 210.), (112., 280.), (116., 340.), (140., 382.), (186., 400.), (230., 392.), (284., 380.), (312., 340.), (322., 280.), (308., 210.), (286., 150.), (222., 120.)], 5.0, 16.0);
    a.fill(&chest, 241);
    let m = a.mask(&chest);
    let b = bounds(&chest);
    let dark = |x: f32, y: f32| blob(x, y, 222., 205., 58., 34.) * 1.0 + blob(x, y, 200., 396., 90., 26.) * 0.9 + blob(x, y, 124., 330., 22., 60.) * 0.65 + blob(x, y, 312., 310., 18., 70.) * 0.55 + blob(x, y, 250., 340., 22., 40.) * 0.35;
    a.hatch(&m, b, 5200, 20.0, &|x, _| 1.57 + (222.0 - x) * 0.006, &|x, y| 0.07 + dark(x, y) * 0.85);
    a.wool(&m, b, 900, 12.0, 0.75, &|x, y| 0.12 + dark(x, y) * 0.6);
    for (y, w, s) in [(228., 66., 26.), (258., 80., 30.), (290., 84., 34.), (322., 76., 34.), (352., 62., 28.)] {
        // Folds of fleece, hanging like swags.
        let mut p = vec![];
        for k in 0..=26 {
            let t = k as f32 / 13.0 - 1.0;
            p.push((220. + t * w + a.rng.r(-1., 1.), y + (1. - t * t) * s - s + (k as f32 * 1.35).sin() * 4.0));
        }
        let c = curve(&p, false);
        a.sketch(&c, 1.5, 0.5, Some(&m));
        let bx = [220. - w, y - s, 220. + w, y + 16.];
        a.hatch(&m, bx, 420, 13.0, &|x, _| 1.57 + (220. - x) * 0.012, &|x, yy| { let t = (x - 220.) / w; let l = y - s * t * t; blob(x, yy, x, l + 6.0, 1.0, 8.0) * 0.6 });
    }
    a.sketch(&chest, 2.3, 0.85, None);

    // Ruff round the face.
    let ruff = woolly(&mut a.rng, &[(222., 52.), (176., 68.), (158., 110.), (150., 156.), (162., 190.), (190., 212.), (222., 220.), (256., 212.), (284., 190.), (296., 152.), (288., 108.), (268., 66.)], 5.0, 13.0);
    a.fill(&ruff, 238);
    let m = a.mask(&ruff);
    let b = bounds(&ruff);
    let dark = |x: f32, y: f32| blob(x, y, 222., 200., 48., 24.) + blob(x, y, 172., 130., 16., 50.) * 0.6 + blob(x, y, 274., 130., 16., 50.) * 0.6;
    a.hatch(&m, b, 2600, 15.0, &|x, _| 1.57 + (222.0 - x) * 0.013, &|x, y| 0.1 + dark(x, y) * 0.9);
    a.wool(&m, b, 520, 9.0, 0.85, &|x, y| 0.2 + dark(x, y) * 0.6);
    a.sketch(&ruff, 2.0, 0.85, None);

    // Ears.
    for f in [-1.0f32, 1.0] {
        let q = |x: f32, y: f32| (223. + f * x, y);
        let ear = curve(&[q(44., 64.), q(72., 46.), q(104., 48.), q(114., 54.), q(102., 72.), q(76., 86.), q(50., 86.)], true);
        a.fill(&ear, 240);
        let em = a.mask(&ear);
        let inner = curve(&[q(50., 74.), q(72., 56.), q(100., 55.), q(88., 70.), q(66., 82.)], true);
        let im = a.mask(&inner);
        a.hatch(&im, bounds(&inner), 560, 15.0, &|_, _| if f < 0.0 { 0.25 } else { -0.25 }, &|_, _| 0.85);
        a.hatch(&em, bounds(&ear), 160, 10.0, &|_, _| 0.1, &|_, y| ((y - 60.) / 40.).max(0.0));
        a.sketch(&inner, 1.1, 0.5, None);
        a.sketch(&ear, 2.2, 0.95, None);
    }

    // Face.
    let face = curve(&[(223., 60.), (194., 64.), (172., 84.), (173., 112.), (182., 138.), (191., 164.), (202., 180.), (223., 187.), (244., 180.), (255., 164.), (264., 138.), (273., 112.), (274., 84.), (252., 64.)], true);
    a.fill(&face, 247);
    let m = a.mask(&face);
    let b = bounds(&face);
    a.hatch(&m, b, 1700, 14.0, &|x, _| 1.57 + (x - 223.0) * 0.006, &|x, y| {
        0.03 + blob(x, y, 184., 128., 9., 40.) * 0.8 + blob(x, y, 262., 128., 9., 40.) * 0.8 + blob(x, y, 223., 180., 26., 10.) * 0.7 + blob(x, y, 223., 68., 46., 12.) * 0.6 + blob(x, y, 208., 120., 6., 32.) * 0.25 + blob(x, y, 238., 120., 6., 32.) * 0.25
    });
    a.sketch(&face, 1.9, 0.85, None);
    for f in [-1.0f32, 1.0] {
        let q = |x: f32, y: f32| (223. + f * x, y);
        // Eye, lid and lashes.
        let eye = curve(&[q(49., 93.), q(43., 86.), q(35., 87.), q(31., 95.), q(37., 100.), q(45., 99.)], true);
        a.fill(&eye, 40);
        a.sketch(&eye, 1.6, 0.9, None);
        let (cx, cy) = q(39.5, 90.5);
        let dot: Vec<P> = (0..10).map(|i| i as f32 * 0.628).map(|t| (cx + t.cos() * 1.9, cy + t.sin() * 1.7)).collect();
        a.fill(&dot, 245);
        let lid = curve(&[q(52., 88.), q(44., 80.), q(34., 81.), q(27., 91.)], false);
        a.sketch(&lid, 1.4, 0.8, None);
        let bag = curve(&[q(48., 104.), q(39., 107.), q(30., 103.), q(26., 112.)], false);
        a.sketch(&bag, 0.9, 0.5, None);
        // Nostril and mouth.
        let nos = curve(&[q(2., 160.), q(8., 153.), q(16., 150.), q(17., 155.), q(9., 161.)], true);
        a.fill(&nos, 60);
        a.sketch(&nos, 1.3, 0.9, None);
        let mouth = curve(&[q(0., 174.), q(8., 177.), q(17., 174.), q(22., 168.)], false);
        a.sketch(&mouth, 1.7, 0.9, None);
        let cheek = curve(&[q(20., 146.), q(24., 130.), q(22., 112.)], false);
        a.sketch(&cheek, 0.9, 0.35, None);
    }
    let nose = curve(&[(206., 150.), (214., 147.), (223., 149.), (232., 147.), (240., 150.), (232., 163.), (223., 167.), (214., 163.)], true);
    let nm = a.mask(&nose);
    a.hatch(&nm, bounds(&nose), 260, 8.0, &|_, _| 0.3, &|_, _| 0.8);
    a.sketch(&nose, 1.2, 0.7, None);
    a.sketch(&curve(&[(223., 164.), (223., 175.)], false), 1.5, 0.9, None);

    // Topknot.
    let top = woolly(&mut a.rng, &[(223., 24.), (194., 30.), (170., 46.), (168., 64.), (186., 72.), (206., 70.), (223., 76.), (242., 70.), (262., 72.), (278., 62.), (274., 44.), (250., 29.)], 5.0, 12.0);
    a.fill(&top, 244);
    let m = a.mask(&top);
    let b = bounds(&top);
    a.hatch(&m, b, 500, 10.0, &|x, _| 1.57 + (223. - x) * 0.012, &|_, y| ((y - 52.) / 26.).clamp(0.0, 0.7));
    a.wool(&m, b, 260, 8.0, 0.8, &|_, y| 0.25 + ((y - 50.) / 40.).max(0.0));
    a.sketch(&top, 2.0, 0.85, None);
    a.px
}

fn rounded(size: f32, r: f32) -> Path {
    let mut b = PathBuilder::new();
    let k = r * 0.45;
    b.move_to(r, 0.);
    b.line_to(size - r, 0.);
    b.cubic_to(size - k, 0., size, k, size, r);
    b.line_to(size, size - r);
    b.cubic_to(size, size - k, size - k, size, size - r, size);
    b.line_to(r, size);
    b.cubic_to(k, size, 0., size - k, 0., size - r);
    b.line_to(0., r);
    b.cubic_to(0., k, k, 0., r, 0.);
    b.close();
    b.finish().unwrap()
}

fn icon(sheep: &Pixmap, size: u32) -> Pixmap {
    // Drawn large, then halved step by step so it stays crisp.
    let big = 1024u32;
    let mut px = Pixmap::new(big, big).unwrap();
    let mut pt = Paint::default();
    pt.set_color_rgba8(49, 143, 76, 255);
    pt.anti_alias = true;
    px.fill_path(&rounded(big as f32, 200.), &pt, FillRule::Winding, Transform::identity(), None);
    let q = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    // Small icons show the heads only.
    let (k, y) = if size <= 64 { (0.98, 250.0) } else { (0.66, 145.0) };
    let w = sheep.width() as f32 * k;
    let (lx, rx) = if size <= 64 { (512. - w + 60., 512. + w - 60.) } else { (512. - w + 15., 512. + w - 15.) };
    let mut m = Mask::new(big, big).unwrap();
    m.fill_path(&rounded(big as f32, 200.), FillRule::Winding, true, Transform::identity());
    px.draw_pixmap(0, 0, sheep.as_ref(), &q, Transform::from_row(k, 0., 0., k, lx, y), Some(&m));
    px.draw_pixmap(0, 0, sheep.as_ref(), &q, Transform::from_row(-k, 0., 0., k, rx, y), Some(&m));
    let mut cur = px;
    while cur.width() > size {
        let n = (cur.width() / 2).max(size);
        let mut next = Pixmap::new(n, n).unwrap();
        let s = n as f32 / cur.width() as f32;
        next.draw_pixmap(0, 0, cur.as_ref(), &PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() }, Transform::from_scale(s, s), None);
        cur = next;
    }
    cur
}

fn main() {
    let s = sheep();
    s.save_png("assets/sheep.png").unwrap();
    icon(&s, 1024).save_png("assets/icon-1024.png").unwrap();
    icon(&s, 256).save_png("assets/icon-256.png").unwrap();
    // .ico holding PNGs
    let pngs: Vec<(u32, Vec<u8>)> = [16, 32, 48, 64, 128, 256].iter().map(|&n| (n, icon(&s, n).encode_png().unwrap())).collect();
    let mut f = vec![0, 0, 1, 0, pngs.len() as u8, 0];
    let mut off = 6 + 16 * pngs.len() as u32;
    for (n, d) in &pngs {
        let b = if *n == 256 { 0 } else { *n as u8 };
        f.extend([b, b, 0, 0, 1, 0, 32, 0]);
        f.extend((d.len() as u32).to_le_bytes());
        f.extend(off.to_le_bytes());
        off += d.len() as u32;
    }
    for (_, d) in &pngs {
        f.extend(d);
    }
    std::fs::write("assets/icon.ico", f).unwrap();
    // A preview on green, for looking at.
    let mut p = Pixmap::new(1024, 1024).unwrap();
    p.fill(Color::from_rgba8(49, 143, 76, 255));
    let q = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    p.draw_pixmap(0, 0, s.as_ref(), &q, Transform::from_row(0.47, 0., 0., 0.47, 170., 250.), None);
    p.draw_pixmap(0, 0, s.as_ref(), &q, Transform::from_row(-0.47, 0., 0., 0.47, 854., 250.), None);
    std::fs::create_dir_all("shots").unwrap();
    p.save_png("shots/art.png").unwrap();
}
