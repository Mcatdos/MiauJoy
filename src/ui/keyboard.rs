//! Teclado visual al 100 % (distribución ISO) para elegir las teclas de un atajo,
//! con un panel lateral de F13–F24 y una fila de teclas multimedia/adicionales.

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Ui};

#[derive(Clone, Copy, PartialEq)]
enum Cat {
    Typing,
    Function,
    Number,
    Editing,
    Arrow,
    Numpad,
    Extra,
}

impl Cat {
    fn color(self) -> Color32 {
        match self {
            Cat::Typing => Color32::from_rgb(240, 140, 150),
            Cat::Function => Color32::from_rgb(242, 232, 150),
            Cat::Number => Color32::from_rgb(250, 196, 150),
            Cat::Editing => Color32::from_rgb(160, 218, 226),
            Cat::Arrow => Color32::from_rgb(140, 182, 236),
            Cat::Numpad => Color32::from_rgb(160, 218, 180),
            Cat::Extra => Color32::from_rgb(196, 168, 240),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Cat::Typing => "Escritura y control",
            Cat::Function => "Teclas de función",
            Cat::Number => "Números",
            Cat::Editing => "Edición",
            Cat::Arrow => "Flechas",
            Cat::Numpad => "Teclado numérico",
            Cat::Extra => "Adicionales",
        }
    }
}

struct K {
    code: &'static str,
    label: &'static str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    cat: Cat,
}

const fn k(code: &'static str, label: &'static str, x: f32, y: f32, w: f32, h: f32, cat: Cat) -> K {
    K { code, label, x, y, w, h, cat }
}

pub const MODIFIER_CODES: [&str; 8] = [
    "KEY_LEFTCTRL",
    "KEY_RIGHTCTRL",
    "KEY_LEFTSHIFT",
    "KEY_RIGHTSHIFT",
    "KEY_LEFTALT",
    "KEY_RIGHTALT",
    "KEY_LEFTMETA",
    "KEY_RIGHTMETA",
];

pub fn is_modifier(code: &str) -> bool {
    MODIFIER_CODES.contains(&code)
}

use Cat::*;

#[rustfmt::skip]
const KEYS: &[K] = &[
    // --- fila de función
    k("KEY_ESC", "Esc", 0.0, 0.0, 1.0, 1.0, Typing),
    k("KEY_F1", "F1", 2.0, 0.0, 1.0, 1.0, Function), k("KEY_F2", "F2", 3.0, 0.0, 1.0, 1.0, Function),
    k("KEY_F3", "F3", 4.0, 0.0, 1.0, 1.0, Function), k("KEY_F4", "F4", 5.0, 0.0, 1.0, 1.0, Function),
    k("KEY_F5", "F5", 6.5, 0.0, 1.0, 1.0, Function), k("KEY_F6", "F6", 7.5, 0.0, 1.0, 1.0, Function),
    k("KEY_F7", "F7", 8.5, 0.0, 1.0, 1.0, Function), k("KEY_F8", "F8", 9.5, 0.0, 1.0, 1.0, Function),
    k("KEY_F9", "F9", 11.0, 0.0, 1.0, 1.0, Function), k("KEY_F10", "F10", 12.0, 0.0, 1.0, 1.0, Function),
    k("KEY_F11", "F11", 13.0, 0.0, 1.0, 1.0, Function), k("KEY_F12", "F12", 14.0, 0.0, 1.0, 1.0, Function),
    k("KEY_SYSRQ", "Impr\nPant", 15.5, 0.0, 1.0, 1.0, Editing), k("KEY_SCROLLLOCK", "Bloq\nDespl", 16.5, 0.0, 1.0, 1.0, Editing),
    k("KEY_PAUSE", "Pausa", 17.5, 0.0, 1.0, 1.0, Editing),
    // --- fila de números
    k("KEY_GRAVE", "¬\n`", 0.0, 1.5, 1.0, 1.0, Number),
    k("KEY_1", "!\n1", 1.0, 1.5, 1.0, 1.0, Number), k("KEY_2", "\"\n2", 2.0, 1.5, 1.0, 1.0, Number),
    k("KEY_3", "£\n3", 3.0, 1.5, 1.0, 1.0, Number), k("KEY_4", "$\n4 €", 4.0, 1.5, 1.0, 1.0, Number),
    k("KEY_5", "%\n5", 5.0, 1.5, 1.0, 1.0, Number), k("KEY_6", "^\n6", 6.0, 1.5, 1.0, 1.0, Number),
    k("KEY_7", "&\n7", 7.0, 1.5, 1.0, 1.0, Number), k("KEY_8", "*\n8", 8.0, 1.5, 1.0, 1.0, Number),
    k("KEY_9", "(\n9", 9.0, 1.5, 1.0, 1.0, Number), k("KEY_0", ")\n0", 10.0, 1.5, 1.0, 1.0, Number),
    k("KEY_MINUS", "_\n-", 11.0, 1.5, 1.0, 1.0, Number), k("KEY_EQUAL", "+\n=", 12.0, 1.5, 1.0, 1.0, Number),
    k("KEY_BACKSPACE", "Retroceso", 13.0, 1.5, 2.0, 1.0, Typing),
    // --- QWERTY
    k("KEY_TAB", "Tab", 0.0, 2.5, 1.5, 1.0, Typing),
    k("KEY_Q", "Q", 1.5, 2.5, 1.0, 1.0, Typing), k("KEY_W", "W", 2.5, 2.5, 1.0, 1.0, Typing),
    k("KEY_E", "E", 3.5, 2.5, 1.0, 1.0, Typing), k("KEY_R", "R", 4.5, 2.5, 1.0, 1.0, Typing),
    k("KEY_T", "T", 5.5, 2.5, 1.0, 1.0, Typing), k("KEY_Y", "Y", 6.5, 2.5, 1.0, 1.0, Typing),
    k("KEY_U", "U", 7.5, 2.5, 1.0, 1.0, Typing), k("KEY_I", "I", 8.5, 2.5, 1.0, 1.0, Typing),
    k("KEY_O", "O", 9.5, 2.5, 1.0, 1.0, Typing), k("KEY_P", "P", 10.5, 2.5, 1.0, 1.0, Typing),
    k("KEY_LEFTBRACE", "{\n[", 11.5, 2.5, 1.0, 1.0, Typing), k("KEY_RIGHTBRACE", "}\n]", 12.5, 2.5, 1.0, 1.0, Typing),
    k("KEY_ENTER", "Intro", 13.75, 2.5, 1.25, 2.0, Typing),
    // --- fila central
    k("KEY_CAPSLOCK", "Bloq\nMayús", 0.0, 3.5, 1.75, 1.0, Typing),
    k("KEY_A", "A", 1.75, 3.5, 1.0, 1.0, Typing), k("KEY_S", "S", 2.75, 3.5, 1.0, 1.0, Typing),
    k("KEY_D", "D", 3.75, 3.5, 1.0, 1.0, Typing), k("KEY_F", "F", 4.75, 3.5, 1.0, 1.0, Typing),
    k("KEY_G", "G", 5.75, 3.5, 1.0, 1.0, Typing), k("KEY_H", "H", 6.75, 3.5, 1.0, 1.0, Typing),
    k("KEY_J", "J", 7.75, 3.5, 1.0, 1.0, Typing), k("KEY_K", "K", 8.75, 3.5, 1.0, 1.0, Typing),
    k("KEY_L", "L", 9.75, 3.5, 1.0, 1.0, Typing), k("KEY_SEMICOLON", ":\n;", 10.75, 3.5, 1.0, 1.0, Typing),
    k("KEY_APOSTROPHE", "@\n'", 11.75, 3.5, 1.0, 1.0, Typing), k("KEY_BACKSLASH", "~\n#", 12.75, 3.5, 1.0, 1.0, Typing),
    // --- fila inferior
    k("KEY_LEFTSHIFT", "Mayús", 0.0, 4.5, 1.25, 1.0, Typing), k("KEY_102ND", "|\n\\", 1.25, 4.5, 1.0, 1.0, Typing),
    k("KEY_Z", "Z", 2.25, 4.5, 1.0, 1.0, Typing), k("KEY_X", "X", 3.25, 4.5, 1.0, 1.0, Typing),
    k("KEY_C", "C", 4.25, 4.5, 1.0, 1.0, Typing), k("KEY_V", "V", 5.25, 4.5, 1.0, 1.0, Typing),
    k("KEY_B", "B", 6.25, 4.5, 1.0, 1.0, Typing), k("KEY_N", "N", 7.25, 4.5, 1.0, 1.0, Typing),
    k("KEY_M", "M", 8.25, 4.5, 1.0, 1.0, Typing), k("KEY_COMMA", "<\n,", 9.25, 4.5, 1.0, 1.0, Typing),
    k("KEY_DOT", ">\n.", 10.25, 4.5, 1.0, 1.0, Typing), k("KEY_SLASH", "?\n/", 11.25, 4.5, 1.0, 1.0, Typing),
    k("KEY_RIGHTSHIFT", "Mayús der.", 12.25, 4.5, 2.75, 1.0, Typing),
    // --- fila de espacio
    k("KEY_LEFTCTRL", "Ctrl", 0.0, 5.5, 1.25, 1.0, Typing), k("KEY_LEFTMETA", "Super", 1.25, 5.5, 1.25, 1.0, Typing),
    k("KEY_LEFTALT", "Alt", 2.5, 5.5, 1.25, 1.0, Typing), k("KEY_SPACE", "Espacio", 3.75, 5.5, 6.25, 1.0, Typing),
    k("KEY_RIGHTALT", "Alt Gr", 10.0, 5.5, 1.25, 1.0, Typing), k("KEY_RIGHTMETA", "Super\nder.", 11.25, 5.5, 1.25, 1.0, Typing),
    k("KEY_COMPOSE", "Menú", 12.5, 5.5, 1.25, 1.0, Typing), k("KEY_RIGHTCTRL", "Ctrl der.", 13.75, 5.5, 1.25, 1.0, Typing),
    // --- edición y flechas
    k("KEY_INSERT", "Insert", 15.5, 1.5, 1.0, 1.0, Editing), k("KEY_HOME", "Inicio", 16.5, 1.5, 1.0, 1.0, Editing),
    k("KEY_PAGEUP", "Re\nPág", 17.5, 1.5, 1.0, 1.0, Editing),
    k("KEY_DELETE", "Supr", 15.5, 2.5, 1.0, 1.0, Editing), k("KEY_END", "Fin", 16.5, 2.5, 1.0, 1.0, Editing),
    k("KEY_PAGEDOWN", "Av\nPág", 17.5, 2.5, 1.0, 1.0, Editing),
    k("KEY_UP", "Arriba", 16.5, 4.5, 1.0, 1.0, Arrow),
    k("KEY_LEFT", "Izq.", 15.5, 5.5, 1.0, 1.0, Arrow), k("KEY_DOWN", "Abajo", 16.5, 5.5, 1.0, 1.0, Arrow),
    k("KEY_RIGHT", "Der.", 17.5, 5.5, 1.0, 1.0, Arrow),
    // --- teclado numérico
    k("KEY_NUMLOCK", "Bloq\nNum", 19.0, 1.5, 1.0, 1.0, Numpad), k("KEY_KPSLASH", "÷", 20.0, 1.5, 1.0, 1.0, Numpad),
    k("KEY_KPASTERISK", "×", 21.0, 1.5, 1.0, 1.0, Numpad), k("KEY_KPMINUS", "−", 22.0, 1.5, 1.0, 1.0, Numpad),
    k("KEY_KP7", "7", 19.0, 2.5, 1.0, 1.0, Numpad), k("KEY_KP8", "8", 20.0, 2.5, 1.0, 1.0, Numpad),
    k("KEY_KP9", "9", 21.0, 2.5, 1.0, 1.0, Numpad), k("KEY_KPPLUS", "+", 22.0, 2.5, 1.0, 2.0, Numpad),
    k("KEY_KP4", "4", 19.0, 3.5, 1.0, 1.0, Numpad), k("KEY_KP5", "5", 20.0, 3.5, 1.0, 1.0, Numpad),
    k("KEY_KP6", "6", 21.0, 3.5, 1.0, 1.0, Numpad),
    k("KEY_KP1", "1", 19.0, 4.5, 1.0, 1.0, Numpad), k("KEY_KP2", "2", 20.0, 4.5, 1.0, 1.0, Numpad),
    k("KEY_KP3", "3", 21.0, 4.5, 1.0, 1.0, Numpad), k("KEY_KPENTER", "Intro", 22.0, 4.5, 1.0, 2.0, Numpad),
    k("KEY_KP0", "0", 19.0, 5.5, 2.0, 1.0, Numpad), k("KEY_KPDOT", ".", 21.0, 5.5, 1.0, 1.0, Numpad),
    // --- F13–F24 al lado del teclado
    k("KEY_F13", "F13", 23.5, 0.0, 1.4, 1.0, Function), k("KEY_F14", "F14", 24.9, 0.0, 1.4, 1.0, Function),
    k("KEY_F15", "F15", 23.5, 1.5, 1.4, 1.0, Function), k("KEY_F16", "F16", 24.9, 1.5, 1.4, 1.0, Function),
    k("KEY_F17", "F17", 23.5, 2.5, 1.4, 1.0, Function), k("KEY_F18", "F18", 24.9, 2.5, 1.4, 1.0, Function),
    k("KEY_F19", "F19", 23.5, 3.5, 1.4, 1.0, Function), k("KEY_F20", "F20", 24.9, 3.5, 1.4, 1.0, Function),
    k("KEY_F21", "F21", 23.5, 4.5, 1.4, 1.0, Function), k("KEY_F22", "F22", 24.9, 4.5, 1.4, 1.0, Function),
    k("KEY_F23", "F23", 23.5, 5.5, 1.4, 1.0, Function), k("KEY_F24", "F24", 24.9, 5.5, 1.4, 1.0, Function),
    // --- teclas multimedia y adicionales
    k("KEY_MUTE", "Silenciar", 0.0, 7.0, 1.6, 1.0, Extra), k("KEY_VOLUMEDOWN", "Vol −", 1.6, 7.0, 1.6, 1.0, Extra),
    k("KEY_VOLUMEUP", "Vol +", 3.2, 7.0, 1.6, 1.0, Extra), k("KEY_PREVIOUSSONG", "Anterior", 4.8, 7.0, 1.6, 1.0, Extra),
    k("KEY_PLAYPAUSE", "Play /\nPausa", 6.4, 7.0, 1.6, 1.0, Extra), k("KEY_STOPCD", "Detener", 8.0, 7.0, 1.6, 1.0, Extra),
    k("KEY_NEXTSONG", "Siguiente", 9.6, 7.0, 1.6, 1.0, Extra), k("KEY_BRIGHTNESSDOWN", "Brillo −", 11.2, 7.0, 1.6, 1.0, Extra),
    k("KEY_BRIGHTNESSUP", "Brillo +", 12.8, 7.0, 1.6, 1.0, Extra), k("KEY_BACK", "Nav.\natrás", 15.5, 7.0, 1.5, 1.0, Extra),
    k("KEY_FORWARD", "Nav.\nadelante", 17.0, 7.0, 1.5, 1.0, Extra), k("KEY_REFRESH", "Recargar", 18.5, 7.0, 1.5, 1.0, Extra),
    k("KEY_HOMEPAGE", "Página\ninicio", 20.0, 7.0, 1.5, 1.0, Extra), k("KEY_SEARCH", "Buscar", 21.5, 7.0, 1.5, 1.0, Extra),
    k("KEY_CALC", "Calcu-\nladora", 23.0, 7.0, 1.5, 1.0, Extra), k("KEY_MAIL", "Correo", 24.5, 7.0, 1.5, 1.0, Extra),
    k("KEY_ZOOMIN", "Zoom +", 0.0, 8.0, 1.6, 1.0, Extra), k("KEY_ZOOMOUT", "Zoom −", 1.6, 8.0, 1.6, 1.0, Extra),
    k("KEY_UNDO", "Deshacer", 3.2, 8.0, 1.6, 1.0, Extra), k("KEY_REDO", "Rehacer", 4.8, 8.0, 1.6, 1.0, Extra),
    k("KEY_COPY", "Copiar", 6.4, 8.0, 1.6, 1.0, Extra), k("KEY_PASTE", "Pegar", 8.0, 8.0, 1.6, 1.0, Extra),
    k("KEY_CUT", "Cortar", 9.6, 8.0, 1.6, 1.0, Extra), k("KEY_FIND", "Buscar\n(app)", 11.2, 8.0, 1.6, 1.0, Extra),
    k("KEY_HELP", "Ayuda", 12.8, 8.0, 1.6, 1.0, Extra), k("KEY_MICMUTE", "Silenciar\nmicro", 15.5, 8.0, 1.5, 1.0, Extra),
    k("KEY_SLEEP", "Suspender", 17.0, 8.0, 1.5, 1.0, Extra), k("KEY_WWW", "Navegador", 18.5, 8.0, 1.5, 1.0, Extra),
    k("KEY_FILE", "Archivos", 20.0, 8.0, 1.5, 1.0, Extra), k("KEY_CONFIG", "Ajustes", 21.5, 8.0, 1.5, 1.0, Extra),
    k("KEY_PROG1", "Prog 1", 23.0, 8.0, 1.5, 1.0, Extra), k("KEY_PROG2", "Prog 2", 24.5, 8.0, 1.5, 1.0, Extra),
];

const WIDTH_U: f32 = 26.3;
const HEIGHT_U: f32 = 9.0;

/// Nombre corto de una tecla para mostrar en la tabla de atajos.
pub fn label(code: &str) -> String {
    let named = match code {
        "KEY_LEFTCTRL" => Some("Ctrl"),
        "KEY_RIGHTCTRL" => Some("Ctrl der."),
        "KEY_LEFTSHIFT" => Some("Mayús"),
        "KEY_RIGHTSHIFT" => Some("Mayús der."),
        "KEY_LEFTALT" => Some("Alt"),
        "KEY_RIGHTALT" => Some("Alt Gr"),
        "KEY_LEFTMETA" => Some("Super"),
        "KEY_RIGHTMETA" => Some("Super der."),
        _ => None,
    };
    if let Some(n) = named {
        return n.into();
    }
    if let Some(kp) = code.strip_prefix("KEY_KP") {
        if kp.len() == 1 {
            return format!("Num {kp}");
        }
    }
    match KEYS.iter().find(|x| x.code == code) {
        Some(x) => {
            let base = x.label.rsplit('\n').next().unwrap_or(x.label);
            if x.cat == Numpad && !code.starts_with("KEY_NUMLOCK") {
                format!("Num {base}")
            } else if x.label.contains('\n') && x.cat != Extra && x.cat != Editing && base.chars().count() <= 3 {
                base.split(' ').next().unwrap_or(base).to_string()
            } else {
                x.label.replace('\n', " ")
            }
        }
        None => code.trim_start_matches("KEY_").to_string(),
    }
}

/// Dibuja el teclado. Clic en un modificador lo alterna; clic en otra tecla la elige
/// (o la quita si ya estaba). Devuelve true si cambió algo.
pub fn keyboard(ui: &mut Ui, keys: &mut Vec<String>) -> bool {
    let u = ((ui.ctx().content_rect().width() - 70.0) / WIDTH_U).clamp(22.0, 38.0);
    let (area, _) = ui.allocate_exact_size(vec2(WIDTH_U * u, HEIGHT_U * u), Sense::hover());
    let gap = (u * 0.07).max(2.0);
    let mut changed = false;
    let p = ui.painter_at(area.expand(2.0));
    // Títulos de los bloques adicionales
    p.text(
        pos2(area.left(), area.top() + 6.75 * u),
        Align2::LEFT_CENTER,
        "Multimedia y adicionales",
        FontId::proportional(u * 0.3),
        Color32::from_gray(150),
    );
    for key in KEYS {
        let r = Rect::from_min_size(
            pos2(area.left() + key.x * u + gap * 0.5, area.top() + key.y * u + gap * 0.5),
            vec2(key.w * u - gap, key.h * u - gap),
        );
        let id = ui.scope_id().with(("kb", key.code));
        let resp = ui.interact(r, id, Sense::click());
        let selected = keys.iter().any(|k| k == key.code);
        let base = key.cat.color();
        let fill = if selected {
            base
        } else if resp.hovered() {
            base.gamma_multiply(0.55)
        } else {
            base.gamma_multiply(0.32)
        };
        let cr = CornerRadius::same((u * 0.12) as u8);
        p.rect_filled(r, cr, fill);
        if selected {
            p.rect_stroke(r, cr, Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside);
        }
        let text_col = if selected { Color32::from_gray(20) } else { Color32::from_gray(235) };
        let lines = key.label.lines().count().max(1) as f32;
        let fs = if key.label.chars().count() > 7 || lines > 1.0 { u * 0.26 } else { u * 0.33 };
        p.text(r.center(), Align2::CENTER_CENTER, key.label, FontId::proportional(fs), text_col);
        let resp = resp.on_hover_text(format!(
            "{}{}",
            key.code,
            if is_modifier(key.code) { "  ·  modificador: se combina con otra tecla" } else { "" }
        ));
        if resp.clicked() {
            changed = true;
            if is_modifier(key.code) {
                if selected {
                    keys.retain(|k| k != key.code);
                } else {
                    keys.push(key.code.to_string());
                }
            } else {
                let was = selected;
                keys.retain(|k| is_modifier(k));
                if !was {
                    keys.push(key.code.to_string());
                }
            }
            normalize(keys);
        }
    }
    changed
}

/// Modificadores primero (en orden fijo) y la tecla principal al final.
pub fn normalize(keys: &mut Vec<String>) {
    let mut out: Vec<String> = MODIFIER_CODES.iter().filter(|m| keys.iter().any(|k| k == *m)).map(|m| m.to_string()).collect();
    if let Some(main) = keys.iter().rev().find(|k| !is_modifier(k)) {
        out.push(main.clone());
    }
    *keys = out;
}

/// Leyenda de colores (como la imagen de referencia).
pub fn legend(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        for c in [Typing, Function, Number, Editing, Arrow, Numpad, Extra] {
            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(3), c.color());
            ui.label(egui::RichText::new(c.name()).size(12.0));
            ui.add_space(6.0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_codes_valid_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for k in KEYS {
            assert!(k.code.parse::<evdev::KeyCode>().is_ok(), "{}", k.code);
            assert!(seen.insert(k.code), "duplicada {}", k.code);
            let c = k.code.parse::<evdev::KeyCode>().unwrap().0;
            assert!(c <= 0xff || (0x160..=0x2ff).contains(&c), "{} fuera del teclado virtual", k.code);
        }
        for m in MODIFIER_CODES {
            assert!(seen.contains(m), "falta {m}");
        }
    }

    #[test]
    fn combo_order() {
        let mut v = vec!["KEY_Z".to_string(), "KEY_LEFTSHIFT".into(), "KEY_LEFTCTRL".into()];
        normalize(&mut v);
        assert_eq!(v, vec!["KEY_LEFTCTRL", "KEY_LEFTSHIFT", "KEY_Z"]);
        assert_eq!(label("KEY_KP7"), "Num 7");
        assert_eq!(label("KEY_2"), "2");
        assert_eq!(label("KEY_F13"), "F13");
    }
}
