//! Dibujo vectorial de los Joy-Con (Switch 1 y Switch 2) y del visor del stick.

use crate::config::StickCalib;
use crate::model::{pressed, Btn, Gen, InputState, Side};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};

pub const HL: Color32 = Color32::from_rgb(255, 214, 64);
const LED_ON: Color32 = Color32::from_rgb(120, 255, 140);
const LED_OFF: Color32 = Color32::from_rgb(40, 52, 44);

fn c32(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn darker(c: Color32, f: f32) -> Color32 {
    Color32::from_rgb((c.r() as f32 * f) as u8, (c.g() as f32 * f) as u8, (c.b() as f32 * f) as u8)
}

pub struct JoyconLook {
    pub gen: Gen,
    pub side: Side,
    pub color: [u8; 3],
}

/// Tamaño recomendado (ancho, alto) para un Joy-Con dibujado con altura `h`.
pub fn joycon_size(h: f32) -> Vec2 {
    vec2(h * 0.52, h)
}

/// Dibuja un Joy-Con dentro de `area`. El Joy-Con 2 se dibuja algo más grande que el 1,
/// con cuerpo oscuro y acentos de color; el 1 con el cuerpo completo de color.
pub fn joycon(p: &Painter, area: Rect, look: &JoyconLook, st: Option<&InputState>, leds: u8, surface: bool) {
    let jc2 = look.gen == Gen::Jc2;
    // Proporciones: los Joy-Con 2 son más grandes.
    let scale = if jc2 { 1.0 } else { 0.9 };
    let aspect = if jc2 { 2.35 } else { 2.6 };
    let mut h = area.height() * 0.86 * scale;
    let mut w = h / aspect;
    if w > area.width() * 0.8 {
        w = area.width() * 0.8;
        h = w * aspect;
    }
    let top = area.top() + area.height() * 0.12 + (area.height() * 0.86 - h) * 0.5;
    let body = Rect::from_min_size(pos2(area.center().x - w * 0.5, top), vec2(w, h));
    let left = look.side == Side::Left;
    // u: 0 = lado exterior, 1 = lado del riel
    let at = |u: f32, v: f32| -> Pos2 {
        let x = if left { body.left() + u * w } else { body.right() - u * w };
        pos2(x, body.top() + v * h)
    };
    let btn = st.map(|s| s.buttons).unwrap_or(0);
    let on = |b: Btn| pressed(btn, b);

    let accent = c32(look.color);
    let body_col = if jc2 { Color32::from_rgb(44, 46, 54) } else { accent };
    let edge = if jc2 { darker(accent, 0.8) } else { darker(accent, 0.55) };
    let big = (w * 0.5).min(255.0) as u8;
    let small = (w * 0.08).min(255.0) as u8;
    let cr = if left {
        CornerRadius { nw: big, sw: big, ne: small, se: small }
    } else {
        CornerRadius { ne: big, se: big, nw: small, sw: small }
    };

    // Gatillos (L/ZL o R/ZR) sobre el borde superior exterior
    let (sh, zsh) = if left { (Btn::L, Btn::ZL) } else { (Btn::R, Btn::ZR) };
    let shoulder = |u0: f32, u1: f32, y0: f32, y1: f32| {
        let a = at(u0, 0.0);
        let b = at(u1, 0.0);
        Rect::from_min_max(pos2(a.x.min(b.x), body.top() + y0 * h), pos2(a.x.max(b.x), body.top() + y1 * h))
    };
    let zr = shoulder(0.12, 0.62, -0.085, -0.035);
    let lr = shoulder(0.05, 0.75, -0.04, 0.02);
    let scr = CornerRadius::same((w * 0.06) as u8);
    p.rect_filled(zr, scr, if on(zsh) { HL } else { darker(body_col, 0.7) });
    p.rect_filled(lr, scr, if on(sh) { HL } else { darker(body_col, 0.85) });
    let fs = (w * 0.13).max(8.0);
    let label_col = if jc2 { Color32::from_gray(200) } else { Color32::from_gray(30) };
    p.text(zr.center(), Align2::CENTER_CENTER, zsh.label(), FontId::proportional(fs * 0.8), label_col);

    // Cuerpo
    p.rect_filled(body, cr, body_col);
    p.rect_stroke(body, cr, Stroke::new(1.5, edge), StrokeKind::Inside);

    // Riel
    let rail_w = w * 0.13;
    let rail = if left {
        Rect::from_min_max(pos2(body.right() - rail_w, body.top() + h * 0.02), pos2(body.right() - 1.0, body.bottom() - h * 0.02))
    } else {
        Rect::from_min_max(pos2(body.left() + 1.0, body.top() + h * 0.02), pos2(body.left() + rail_w, body.bottom() - h * 0.02))
    };
    let rail_col = if jc2 { accent } else { Color32::from_rgb(52, 54, 60) };
    p.rect_filled(rail, CornerRadius::same(small), rail_col);
    // SL / SR en el riel (izq: SL arriba; der: SR arriba)
    let (top_b, bot_b) = if left { (Btn::SL, Btn::SR) } else { (Btn::SR, Btn::SL) };
    for (b, v) in [(top_b, 0.14), (bot_b, 0.80)] {
        let r = Rect::from_center_size(pos2(rail.center().x, body.top() + v * h), vec2(rail_w * 0.7, h * 0.07));
        p.rect_filled(r, CornerRadius::same((rail_w * 0.3) as u8), if on(b) { HL } else { Color32::from_gray(25) });
        p.text(r.center(), Align2::CENTER_CENTER, b.label(), FontId::proportional((rail_w * 0.38).max(6.0)), if on(b) { Color32::BLACK } else { Color32::from_gray(190) });
    }
    // LEDs de jugador
    for i in 0..4 {
        let c = pos2(rail.center().x, body.top() + (0.32 + i as f32 * 0.075) * h);
        let lit = leds & (1 << i) != 0;
        p.rect_filled(Rect::from_center_size(c, vec2(rail_w * 0.42, rail_w * 0.42)), CornerRadius::same(2), if lit { LED_ON } else { LED_OFF });
        if lit {
            p.circle_stroke(c, rail_w * 0.45, Stroke::new(1.0, LED_ON.gamma_multiply(0.4)));
        }
    }
    // Sensor óptico del Joy-Con 2 (mouse)
    if jc2 {
        let c = pos2(rail.center().x, body.top() + 0.66 * h);
        let col = if surface { HL } else { Color32::from_gray(20) };
        p.rect_filled(Rect::from_center_size(c, vec2(rail_w * 0.5, h * 0.05)), CornerRadius::same(4), col);
    }

    let face_col = if jc2 { Color32::from_gray(25) } else { Color32::from_gray(35) };
    let txt = Color32::from_gray(225);
    let r_btn = w * 0.1;
    let round_btn = |c: Pos2, b: Btn, label: &str| {
        let pr = on(b);
        p.circle_filled(c, r_btn, if pr { HL } else { face_col });
        p.circle_stroke(c, r_btn, Stroke::new(1.0, Color32::from_gray(10)));
        if !label.is_empty() {
            p.text(c, Align2::CENTER_CENTER, label, FontId::proportional(r_btn * 1.1), if pr { Color32::BLACK } else { txt });
        }
    };
    let stick = |c: Pos2, b: Btn| {
        let rb = w * 0.18;
        if jc2 {
            p.circle_stroke(c, rb + 2.5, Stroke::new(2.5, accent));
        }
        p.circle_filled(c, rb, Color32::from_gray(18));
        let s = st.map(|s| s.stick).unwrap_or([0.0, 0.0]);
        let cap = c + vec2(s[0].clamp(-1.0, 1.0), -s[1].clamp(-1.0, 1.0)) * (w * 0.07);
        p.circle_filled(cap, w * 0.13, if on(b) { HL } else { Color32::from_gray(48) });
        p.circle_stroke(cap, w * 0.13, Stroke::new(1.0, Color32::from_gray(80)));
    };
    let small_btn = |c: Pos2, b: Btn, label: &str, square: bool| {
        let pr = on(b);
        let col = if pr { HL } else { face_col };
        if square {
            p.rect_filled(Rect::from_center_size(c, vec2(w * 0.13, w * 0.13)), CornerRadius::same(3), col);
        } else {
            p.circle_filled(c, w * 0.075, col);
        }
        p.text(c, Align2::CENTER_CENTER, label, FontId::proportional(w * 0.1), if pr { Color32::BLACK } else { txt });
    };
    let dir = if left { 1.0 } else { -1.0 }; // +x hacia el riel
    let d = w * 0.21;
    match look.side {
        Side::Left => {
            small_btn(at(0.68, 0.085), Btn::Minus, "-", false);
            stick(at(0.46, 0.27), Btn::LStick);
            let c = at(0.46, 0.53);
            // Cruceta: flechas dibujadas
            for (b, off) in [(Btn::Up, vec2(0.0, -d)), (Btn::Down, vec2(0.0, d)), (Btn::Left, vec2(-d * dir, 0.0)), (Btn::Right, vec2(d * dir, 0.0))] {
                let bc = c + off;
                round_btn(bc, b, "");
                let a = off.normalized() * (r_btn * 0.5);
                let perp = vec2(-a.y, a.x);
                let col = if on(b) { Color32::BLACK } else { txt };
                p.add(Shape::convex_polygon(vec![bc + a, bc - a * 0.6 + perp, bc - a * 0.6 - perp], col, Stroke::NONE));
            }
            small_btn(at(0.6, 0.76), Btn::Capture, "", true);
            p.circle_filled(at(0.6, 0.76), w * 0.04, if on(Btn::Capture) { Color32::BLACK } else { txt });
        }
        Side::Right => {
            small_btn(at(0.68, 0.085), Btn::Plus, "+", false);
            let c = at(0.46, 0.29);
            round_btn(c + vec2(0.0, -d), Btn::X, "X");
            round_btn(c + vec2(0.0, d), Btn::B, "B");
            round_btn(c + vec2(-d * dir, 0.0), Btn::A, "A");
            round_btn(c + vec2(d * dir, 0.0), Btn::Y, "Y");
            stick(at(0.46, 0.56), Btn::RStick);
            small_btn(at(0.6, 0.76), Btn::Home, "", false);
            {
                // Casita de HOME
                let c = at(0.6, 0.76);
                let s = w * 0.04;
                let col = if on(Btn::Home) { Color32::BLACK } else { txt };
                p.add(Shape::convex_polygon(vec![c + vec2(0.0, -s * 1.3), c + vec2(s * 1.2, -s * 0.1), c + vec2(-s * 1.2, -s * 0.1)], col, Stroke::NONE));
                p.rect_filled(Rect::from_min_max(c + vec2(-s * 0.8, -s * 0.1), c + vec2(s * 0.8, s * 1.0)), CornerRadius::ZERO, col);
            }
            if jc2 {
                small_btn(at(0.6, 0.86), Btn::C, "C", false);
            }
        }
    }
    // Marca de generación
    let badge = at(0.3, 0.93);
    p.text(
        badge,
        Align2::CENTER_CENTER,
        if jc2 { "2" } else { "1" },
        FontId::proportional(w * 0.16),
        if jc2 { accent } else { darker(accent, 0.45) },
    );
}

/// Widget: Joy-Con con su leyenda debajo.
pub fn joycon_card(ui: &mut Ui, height: f32, look: &JoyconLook, st: Option<&InputState>, leds: u8, surface: bool, caption: &str) -> egui::Response {
    let mut size = joycon_size(height) + vec2(10.0, 22.0);
    size.x = size.x.max(150.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let draw = Rect::from_min_size(rect.min, vec2(size.x, height));
    joycon(ui.painter(), draw, look, st, leds, surface);
    ui.painter().text(
        pos2(rect.center().x, rect.bottom() - 9.0),
        Align2::CENTER_CENTER,
        caption,
        FontId::proportional(12.0),
        ui.visuals().text_color(),
    );
    resp
}

/// Fila de 4 LEDs (para los editores).
pub fn leds_row(ui: &mut Ui, pattern: u8, size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size * 4.6, size), Sense::click());
    for i in 0..4 {
        let c = pos2(rect.left() + size * 0.5 + i as f32 * size * 1.2, rect.center().y);
        let lit = pattern & (1 << i) != 0;
        ui.painter().rect_filled(Rect::from_center_size(c, vec2(size * 0.8, size * 0.8)), CornerRadius::same(3), if lit { LED_ON } else { LED_OFF });
    }
    resp
}

/// Visor del stick: datos crudos, salida procesada, zona muerta, rastro y alcance por sector.
pub fn stick_plot(ui: &mut Ui, size: f32, st: &InputState, out: [f32; 2], cal: &StickCalib, trail: &std::collections::VecDeque<[f32; 2]>, sectors: &[f32; 32]) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter_at(rect);
    let c = rect.center();
    let r = size * 0.42;
    let to = |v: [f32; 2]| pos2(c.x + v[0] * r, c.y - v[1] * r);
    p.rect_filled(rect, CornerRadius::same(8), Color32::from_gray(22));
    p.circle_stroke(c, r, Stroke::new(1.0, Color32::from_gray(90)));
    p.line_segment([pos2(rect.left(), c.y), pos2(rect.right(), c.y)], Stroke::new(0.5, Color32::from_gray(60)));
    p.line_segment([pos2(c.x, rect.top()), pos2(c.x, rect.bottom())], Stroke::new(0.5, Color32::from_gray(60)));
    // Alcance medido por sector
    let mut poly = Vec::new();
    for (i, s) in sectors.iter().enumerate() {
        if *s > 0.0 {
            let a = (i as f32 + 0.5) / 32.0 * std::f32::consts::TAU - std::f32::consts::PI;
            poly.push(to([a.cos() * s, a.sin() * s]));
        }
    }
    if poly.len() > 2 {
        p.add(Shape::closed_line(poly, Stroke::new(1.0, Color32::from_rgb(90, 140, 255))));
    }
    // Zona muerta (en el espacio crudo, alrededor del centro calibrado)
    let half = ((cal.xmax - cal.xmin) + (cal.ymax - cal.ymin)) * 0.25;
    let ctr = to([cal.cx, cal.cy]);
    p.circle_filled(ctr, cal.deadzone * half * r, Color32::from_rgba_unmultiplied(255, 80, 80, 40));
    p.circle_stroke(ctr, cal.deadzone * half * r, Stroke::new(1.0, Color32::from_rgb(255, 90, 90)));
    // Rastro
    if trail.len() > 1 {
        let pts: Vec<Pos2> = trail.iter().map(|v| to(*v)).collect();
        p.add(Shape::line(pts, Stroke::new(1.0, Color32::from_gray(110))));
    }
    p.circle_filled(to(st.stick), 5.0, Color32::from_rgb(110, 170, 255));
    p.circle_filled(to(out), 4.0, Color32::from_rgb(120, 255, 140));
    for (i, (t, c)) in [("crudo", Color32::from_rgb(110, 170, 255)), ("salida", Color32::from_rgb(120, 255, 140)), ("zona muerta", Color32::from_rgb(255, 110, 110))].into_iter().enumerate() {
        let y = rect.top() + 10.0 + i as f32 * 14.0;
        p.circle_filled(pos2(rect.left() + 10.0, y), 4.0, c);
        p.text(pos2(rect.left() + 18.0, y), Align2::LEFT_CENTER, t, FontId::proportional(11.0), c);
    }
}

/// Barra horizontal centrada para valores con signo (IMU).
pub fn signed_bar(ui: &mut Ui, label: &str, v: f32, max: f32) {
    ui.horizontal(|ui| {
        ui.add_sized([70.0, 16.0], egui::Label::new(label));
        let (rect, _) = ui.allocate_exact_size(vec2(180.0, 12.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), Color32::from_gray(30));
        let mid = rect.center().x;
        let f = (v / max).clamp(-1.0, 1.0);
        let x = mid + f * rect.width() * 0.5;
        let bar = Rect::from_min_max(pos2(mid.min(x), rect.top()), pos2(mid.max(x), rect.bottom()));
        p.rect_filled(bar, CornerRadius::same(3), Color32::from_rgb(110, 170, 255));
        ui.label(format!("{v:+.1}"));
    });
}
