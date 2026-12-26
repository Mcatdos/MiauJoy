//! Páginas de la interfaz.

use super::draw::{self, joycon_card, leds_row, signed_bar, stick_plot};
use super::{action_text, hint, keyboard, section, App, EditBinding, Page, MOUSE_NAMES};
use crate::bt::BtCmd;
use crate::config::{self, Action, LedEffect, LedMode, MouseMode, MouseSource, PadType, PlayMode, PlayerStyle, Role, StickAction};
use crate::engine::{SamplerKind, UiCmd};
use crate::model::{pressed, Btn, DevView, Gen, Side, SlotKind, Verdict};
use crate::setup::{self, Status};
use eframe::egui::{self, Color32, RichText};

fn verdict_color(v: Verdict) -> Color32 {
    match v {
        Verdict::Good => Color32::from_rgb(110, 220, 120),
        Verdict::Warn => Color32::from_rgb(255, 200, 80),
        Verdict::Bad => Color32::from_rgb(255, 100, 100),
        Verdict::Info => Color32::from_rgb(140, 180, 255),
    }
}

fn battery_text(d: &DevView) -> String {
    match d.state.battery {
        Some(b) => format!("{b}%{}", if d.state.charging { " (cargando)" } else { "" }),
        None => "batería: –".into(),
    }
}

impl App {
    fn dev_view(&self, id: Option<u32>) -> Option<DevView> {
        id.and_then(|i| self.h.shared.read().devices.get(&i).cloned())
    }

    // ================================================================ Dispositivos

    pub fn page_devices(&mut self, ui: &mut egui::Ui) {
        let (adapter, scanning, devices, scan, connecting) = {
            let s = self.h.shared.read();
            (s.adapter.clone(), s.scanning, s.devices.values().cloned().collect::<Vec<_>>(), s.scan.clone(), s.connecting.clone())
        };
        ui.horizontal(|ui| {
            ui.heading("Dispositivos");
            ui.add_space(20.0);
            if adapter.present {
                ui.label(
                    RichText::new(format!("Bluetooth: {} {} {}", adapter.name, adapter.address, if adapter.powered { "· encendido" } else { "· APAGADO" }))
                        .color(if adapter.powered { Color32::from_gray(170) } else { Color32::from_rgb(255, 140, 90) }),
                );
            } else {
                ui.colored_label(Color32::from_rgb(255, 140, 90), adapter.error.clone().map(|e| e.chars().take(90).collect::<String>()).unwrap_or_else(|| "Esperando a BlueZ…".into()));
            }
        });
        ui.horizontal(|ui| {
            let txt = if scanning { "Detener búsqueda" } else { "Buscar Joy-Con" };
            if ui.add(egui::Button::new(RichText::new(txt).size(15.0)).min_size(egui::vec2(180.0, 32.0))).clicked() {
                self.bt(if scanning { BtCmd::StopScan } else { BtCmd::StartScan });
            }
            if scanning {
                ui.spinner();
                ui.label("Mantén presionado el botón de sincronización (el pequeño del riel) hasta que las luces corran.");
            }
        });
        hint(ui, "Solo se muestran Joy-Con 2 (Switch 2) y Joy-Con (Switch 1). Cualquier otro dispositivo se ignora.");

        section(ui, "Conectados");
        if devices.is_empty() {
            ui.label("Ningún Joy-Con conectado todavía.");
        } else {
            let mut devs = devices.clone();
            devs.sort_by_key(|d| (d.player.unwrap_or(99), d.info.side as u8));
            ui.horizontal_wrapped(|ui| {
                for d in &devs {
                    let look = self.look(&d.info.key, d.info.gen, d.info.side);
                    ui.group(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(170.0);
                            let caption = d.info.model();
                            joycon_card(ui, 230.0, &look, Some(&d.state), d.led, d.state.coveredness <= 0xf0 && d.state.has_optical, &caption);
                            ui.label(RichText::new(match d.player {
                                Some(p) => format!("Jugador {p}"),
                                None => "Panel de atajos".into(),
                            }).strong());
                            ui.label(battery_text(d));
                            if d.mouse_active {
                                ui.colored_label(draw::HL, "modo mouse activo");
                            }
                            if let Some(f) = &d.info.firmware {
                                hint(ui, &format!("firmware {f}"));
                            }
                            ui.horizontal(|ui| {
                                if ui.small_button("Probar").clicked() {
                                    self.sel = Some(d.info.key.clone());
                                    self.page = Page::Test;
                                }
                                if ui.small_button("Desconectar").clicked() {
                                    self.send(UiCmd::Disconnect(d.info.id));
                                }
                            });
                        });
                    });
                }
            });
        }

        let connected_keys: Vec<String> = devices.iter().map(|d| d.info.key.clone()).collect();
        let near: Vec<_> = scan.iter().filter(|s| !connected_keys.contains(&s.address)).cloned().collect();
        section(ui, "Encontrados cerca");
        if near.is_empty() {
            hint(ui, if scanning { "Buscando…" } else { "Pulsa «Buscar Joy-Con» para ver los que están en modo de sincronización." });
        }
        for it in &near {
            ui.horizontal(|ui| {
                let look = self.look(&it.address, it.gen, it.side);
                let (rect, _) = ui.allocate_exact_size(draw::joycon_size(70.0), egui::Sense::hover());
                draw::joycon(ui.painter(), rect, &look, None, 0, false);
                ui.vertical(|ui| {
                    ui.label(RichText::new(crate::model::model_name(it.gen, it.side)).strong());
                    ui.label(format!(
                        "{}  ·  señal {}{}{}",
                        it.address,
                        it.rssi.map(|r| format!("{r} dBm")).unwrap_or_else(|| "–".into()),
                        if it.paired { " · vinculado" } else { "" },
                        if it.known { " · recordado" } else { "" }
                    ));
                    let busy = connecting.contains(&it.address);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!busy, egui::Button::new(if busy { "Conectando…" } else { "Conectar" })).clicked() {
                            self.bt(BtCmd::Connect(it.address.clone()));
                        }
                        if busy {
                            ui.spinner();
                        }
                    });
                });
            });
        }

        let remembered: Vec<(String, Gen, Side, String)> = {
            let cfg = self.h.cfg.read();
            cfg.devices
                .iter()
                .filter(|(k, _)| !connected_keys.contains(k) && !near.iter().any(|n| &n.address == *k))
                .map(|(k, c)| (k.clone(), c.gen, c.side, c.nickname.clone()))
                .collect()
        };
        section(ui, "Recordados");
        if remembered.is_empty() {
            hint(ui, "Los Joy-Con que conectes se recuerdan con su calibración, luces, vibración y atajos.");
        }
        for (k, gen, side, nick) in remembered {
            ui.horizontal(|ui| {
                let look = self.look(&k, gen, side);
                let (rect, _) = ui.allocate_exact_size(draw::joycon_size(56.0), egui::Sense::hover());
                draw::joycon(ui.painter(), rect, &look, None, 0, false);
                ui.vertical(|ui| {
                    ui.label(format!("{}{}", crate::model::model_name(gen, side), if nick.is_empty() { String::new() } else { format!(" «{nick}»") }));
                    hint(ui, &format!(
                        "{k} · {}",
                        if gen == Gen::Jc2 {
                            "se reconecta solo cuando se anuncia (pulsa sincronización)"
                        } else {
                            "pulsa cualquier botón para reconectar"
                        }
                    ));
                    ui.horizontal(|ui| {
                        if ui.small_button("Conectar").clicked() {
                            self.bt(BtCmd::StartScan);
                            self.bt(BtCmd::Connect(k.clone()));
                        }
                        if ui.small_button("Reparar").on_hover_text("Borra la vinculación y la caché GATT en BlueZ. Después vuelve a sincronizar.").clicked() {
                            self.bt(BtCmd::Repair(k.clone()));
                        }
                        if ui.small_button("Olvidar").clicked() {
                            self.send(UiCmd::Forget(k.clone()));
                        }
                    });
                });
            });
        }
    }

    // ================================================================ Jugadores

    pub fn page_players(&mut self, ui: &mut egui::Ui) {
        ui.heading("Jugadores");
        let mut g = self.h.cfg.read().global.clone();
        let orig = g.clone();
        ui.horizontal(|ui| {
            ui.radio_value(&mut g.play_mode, PlayMode::AutoPair, "Par automático (L + R = un control)");
            ui.radio_value(&mut g.play_mode, PlayMode::Independent, "Independientes (cada Joy-Con es un jugador, en horizontal)");
        });
        ui.checkbox(&mut g.gestures, "Gestos como en Switch: mantener SL+SR separa el Joy-Con; pulsar L y R a la vez en dos sueltos los une");
        ui.horizontal(|ui| {
            ui.label("Los juegos ven:");
            ui.radio_value(&mut g.pad_type, PadType::Xbox360, "Control de Xbox 360");
            ui.radio_value(&mut g.pad_type, PadType::SwitchPro, "Switch Pro Controller");
            ui.radio_value(&mut g.pad_type, PadType::JoyCon, "Joy-Con (L+R)");
        });
        hint(ui, match g.pad_type {
            PadType::Xbox360 => "El más compatible: Steam y casi todos los juegos lo reconocen sin configurar nada.",
            PadType::SwitchPro => "Los juegos que lo soportan muestran los íconos de Switch y reciben Captura.",
            PadType::JoyCon => "Íconos de Switch, Captura, y SL/SR como botones traseros en los juegos con SDL 3.4 o posterior.",
        });
        ui.checkbox(&mut g.positional_layout, "Botones por posición (B de Nintendo = A de Xbox, el de abajo). Desactivado: se respeta la letra");
        ui.checkbox(&mut g.hide_originals, "Ocultar los dispositivos originales de Joy-Con 1 (evita entradas dobles en juegos)");
        if g != orig {
            let mode_changed = g.play_mode != orig.play_mode;
            self.h.cfg.write().global = g;
            self.send(if mode_changed { UiCmd::PlayModeChanged } else { UiCmd::GlobalChanged });
        }
        hint(ui, "Cada jugador aparece en los juegos como un control virtual llamado «MiauJoy … P#». Si cambias el tipo con un juego abierto, puede que tengas que reabrirlo.");

        let (slots, devs) = {
            let s = self.h.shared.read();
            (s.slots.clone(), s.devices.clone())
        };
        if slots.is_empty() {
            ui.add_space(20.0);
            ui.label("Sin jugadores: conecta un Joy-Con en modo control.");
        }
        let singles: Vec<(u32, Side, String)> = slots
            .iter()
            .filter_map(|s| match s.kind {
                SlotKind::Single(id) => devs.get(&id).map(|d| (id, d.info.side, d.info.model())),
                _ => None,
            })
            .collect();
        let max_player = slots.iter().map(|s| s.player).max().unwrap_or(1);
        for s in &slots {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(130.0);
                        ui.label(RichText::new(format!("Jugador {}", s.player)).size(20.0).strong());
                        ui.label(match s.kind {
                            SlotKind::Pair { left: Some(_), right: Some(_) } => "Par completo",
                            SlotKind::Pair { left: None, right: None } => "Esperando a que vuelva",
                            SlotKind::Single(id) if !devs.contains_key(&id) => "Esperando a que vuelva",
                            SlotKind::Pair { .. } => "Medio par (vertical)",
                            SlotKind::Single(_) => "Independiente (horizontal)",
                        });
                        ui.horizontal(|ui| {
                            if s.player > 1 && ui.small_button("Subir").on_hover_text("Subir de número").clicked() {
                                self.send(UiCmd::SwapPlayers(s.player, s.player - 1));
                            }
                            if s.player < max_player && ui.small_button("Bajar").on_hover_text("Bajar de número").clicked() {
                                self.send(UiCmd::SwapPlayers(s.player, s.player + 1));
                            }
                        });
                    });
                    let ids: Vec<u32> = match s.kind {
                        SlotKind::Pair { left, right } => [left, right].into_iter().flatten().collect(),
                        SlotKind::Single(id) => vec![id],
                    };
                    for id in ids {
                        if let Some(d) = devs.get(&id) {
                            ui.vertical(|ui| {
                                let look = self.look(&d.info.key, d.info.gen, d.info.side);
                                joycon_card(ui, 170.0, &look, Some(&d.state), d.led, false, &d.info.model());
                                match s.kind {
                                    SlotKind::Pair { left: Some(_), right: Some(_) } => {
                                        if ui.small_button("Separar").clicked() {
                                            self.send(UiCmd::Split(id));
                                        }
                                    }
                                    SlotKind::Single(_) => {
                                        let partners: Vec<_> = singles.iter().filter(|(pid, side, _)| *pid != id && *side != d.info.side).collect();
                                        if !partners.is_empty() {
                                            egui::ComboBox::from_id_salt(("join", id)).selected_text("Unir con…").show_ui(ui, |ui| {
                                                for (pid, _, name) in partners {
                                                    if ui.selectable_label(false, name).clicked() {
                                                        self.send(UiCmd::Pair(id, *pid));
                                                    }
                                                }
                                            });
                                        }
                                    }
                                    _ => {}
                                }
                            });
                        }
                    }
                    for m in &s.missing {
                        ui.vertical(|ui| {
                            ui.add_space(60.0);
                            ui.weak(format!("esperando a\n{m}"));
                        });
                    }
                });
            });
        }
    }

    // ================================================================ Probar

    pub fn page_test(&mut self, ui: &mut egui::Ui) {
        ui.heading("Probar Joy-Con");
        let Some(e) = self.selector(ui, true) else { return };
        let Some(d) = self.dev_view(e.id) else { return };
        let cal = self.h.cfg.read().devices.get(&e.key).map(|c| c.calib).unwrap_or_default();
        let look = self.look(&e.key, e.gen, e.side);
        ui.horizontal(|ui| {
            joycon_card(ui, 300.0, &look, Some(&d.state), d.led, d.state.has_optical && d.state.coveredness <= 0xf0, &d.info.model());
            ui.vertical(|ui| {
                ui.label(RichText::new("Stick").strong());
                stick_plot(ui, 240.0, &d.state, d.stick_out, &cal, &d.test.trail, &d.test.sector_max);
                ui.label(format!("crudo  X {:+.3}  Y {:+.3}", d.state.stick[0], d.state.stick[1]));
                ui.label(format!("salida X {:+.3}  Y {:+.3}", d.stick_out[0], d.stick_out[1]));
            });
            ui.vertical(|ui| {
                ui.label(RichText::new("Estado").strong());
                ui.label(format!("Reportes: {:.0} por segundo", d.test.rate_hz));
                ui.label(format!("Mayor pausa entre reportes: {:.0} ms", d.test.gap_ms));
                ui.label(battery_text(&d));
                if let Some(f) = &d.info.firmware {
                    ui.label(format!("Firmware {f}"));
                }
                if d.state.has_imu {
                    ui.add_space(4.0);
                    ui.label("Giroscopio (°/s)");
                    signed_bar(ui, "X", d.state.gyro[0], 500.0);
                    signed_bar(ui, "Y", d.state.gyro[1], 500.0);
                    signed_bar(ui, "Z", d.state.gyro[2], 500.0);
                    ui.label("Acelerómetro (g)");
                    signed_bar(ui, "X", d.state.accel[0], 2.0);
                    signed_bar(ui, "Y", d.state.accel[1], 2.0);
                    signed_bar(ui, "Z", d.state.accel[2], 2.0);
                }
                if d.state.has_optical {
                    ui.add_space(4.0);
                    ui.label(format!(
                        "Sensor óptico: {} (cobertura {:#04x})",
                        if d.state.coveredness <= 0xf0 { "sobre superficie" } else { "en el aire" },
                        d.state.coveredness
                    ));
                }
            });
        });

        section(ui, "Botones");
        hint(ui, "Pulsa cada botón: se marca en verde. «Rebotes» cuenta pulsaciones dobles en menos de 25 ms (contacto sucio o gastado).");
        egui::Grid::new("btn_grid").striped(true).num_columns(8).show(ui, |ui| {
            for (n, b) in Btn::for_device(e.gen, e.side).into_iter().enumerate() {
                let i = Btn::ALL.iter().position(|x| *x == b).unwrap();
                let count = d.test.press_counts[i];
                let ch = d.test.chatter[i];
                let now = pressed(d.state.buttons, b);
                let col = if now {
                    draw::HL
                } else if count > 0 {
                    Color32::from_rgb(110, 220, 120)
                } else {
                    Color32::from_gray(140)
                };
                ui.label(RichText::new(format!("{} {}", if count > 0 { "[x]" } else { "[ ]" }, b.label())).color(col));
                ui.label(format!("×{count}{}", if ch > 0 { format!("  ! {ch} rebotes") } else { String::new() }));
                if n % 4 == 3 {
                    ui.end_row();
                }
            }
        });
        ui.horizontal(|ui| {
            let total = Btn::for_device(e.gen, e.side).len();
            let ok = Btn::for_device(e.gen, e.side)
                .iter()
                .filter(|b| d.test.press_counts[Btn::ALL.iter().position(|x| x == *b).unwrap()] > 0)
                .count();
            ui.label(format!("{ok}/{total} botones comprobados"));
            if ui.button("Reiniciar contadores").clicked() {
                self.send(UiCmd::ResetTest(e.id.unwrap()));
            }
        });

        section(ui, "Pruebas del stick (zona muerta y drift)");
        ui.horizontal(|ui| {
            let busy = d.test.sampler.is_some();
            if ui.add_enabled(!busy, egui::Button::new("Prueba de drift (3 s)")).on_hover_text("Suelta el stick: mide si se mueve solo").clicked() {
                self.send(UiCmd::Sampler(e.id.unwrap(), SamplerKind::Drift));
            }
            if ui.add_enabled(!busy, egui::Button::new("Prueba de rango (6 s)")).on_hover_text("Gira el stick por el borde: mide alcance y circularidad").clicked() {
                self.send(UiCmd::Sampler(e.id.unwrap(), SamplerKind::Range));
            }
        });
        if let Some((label, f)) = &d.test.sampler {
            ui.label(label);
            ui.add(egui::ProgressBar::new(*f).desired_width(320.0));
        }
        if let Some(r) = &d.test.last_result {
            ui.group(|ui| {
                ui.label(RichText::new(&r.kind).strong());
                egui::Grid::new("res").num_columns(2).show(ui, |ui| {
                    for (k, v, verdict) in &r.lines {
                        ui.label(k);
                        ui.colored_label(verdict_color(*verdict), v);
                        ui.end_row();
                    }
                });
                if let Some(dz) = r.recommended_deadzone {
                    if ui.button(format!("Aplicar zona muerta recomendada ({:.0} %)", dz * 100.0)).clicked() {
                        self.edit_device(&e.key, |c| c.calib.deadzone = dz);
                    }
                }
            });
        }

        section(ui, "Vibración y luces");
        ui.horizontal(|ui| {
            let id = e.id.unwrap();
            if ui.button("Suave").clicked() {
                self.send(UiCmd::TestRumble(id, 0.3, 0.3, 200));
            }
            if ui.button("Fuerte").clicked() {
                self.send(UiCmd::TestRumble(id, 1.0, 0.8, 400));
            }
            if ui.button("Grave").clicked() {
                self.send(UiCmd::TestRumble(id, 1.0, 0.05, 400));
            }
            if ui.button("Aguda").clicked() {
                self.send(UiCmd::TestRumble(id, 0.05, 1.0, 400));
            }
            ui.separator();
            for (i, p) in [0x01u8, 0x02, 0x04, 0x08, 0x0f].iter().enumerate() {
                if ui.button(if i < 4 { format!("LED {}", i + 1) } else { "Todas".into() }).clicked() {
                    self.send(UiCmd::TestLed(id, *p));
                }
            }
        });
    }

    // ================================================================ Calibrar

    pub fn page_calib(&mut self, ui: &mut egui::Ui) {
        ui.heading("Calibración");
        let Some(e) = self.selector(ui, false) else { return };
        let d = self.dev_view(e.id);
        let Some(dc) = self.h.cfg.read().devices.get(&e.key).cloned() else { return };
        ui.horizontal(|ui| {
            if let Some(d) = &d {
                stick_plot(ui, 260.0, &d.state, d.stick_out, &dc.calib, &d.test.trail, &d.test.sector_max);
            }
            ui.vertical(|ui| {
                section(ui, "Asistente del stick");
                hint(ui, "La calibración de fábrica se lee del propio Joy-Con. Este asistente la corrige si tu stick está desgastado.");
                let busy = d.as_ref().map(|d| d.test.sampler.is_some()).unwrap_or(true);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy && e.id.is_some(), egui::Button::new("1 · Calibrar centro")).clicked() {
                        self.send(UiCmd::Sampler(e.id.unwrap(), SamplerKind::CalCenter));
                    }
                    if ui.add_enabled(!busy && e.id.is_some(), egui::Button::new("2 · Calibrar rango")).clicked() {
                        self.send(UiCmd::Sampler(e.id.unwrap(), SamplerKind::CalRange));
                    }
                });
                if let Some(d) = &d {
                    if let Some((label, f)) = &d.test.sampler {
                        ui.label(label);
                        ui.add(egui::ProgressBar::new(*f).desired_width(300.0));
                    }
                    if let Some(r) = &d.test.last_result {
                        for (k, v, verdict) in &r.lines {
                            ui.horizontal(|ui| {
                                ui.label(k);
                                ui.colored_label(verdict_color(*verdict), v);
                            });
                        }
                    }
                }
                section(ui, "Respuesta del stick");
                let key = e.key.clone();
                let mut c = dc.calib;
                ui.add(egui::Slider::new(&mut c.deadzone, 0.0..=0.4).text("Zona muerta interior").custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
                ui.add(egui::Slider::new(&mut c.outer, 0.6..=1.0).text("Borde (zona muerta exterior)").custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
                ui.add(egui::Slider::new(&mut c.curve, 0.5..=3.0).text("Curva (1 = lineal, más = preciso al centro)"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut c.invert_x, "Invertir X");
                    ui.checkbox(&mut c.invert_y, "Invertir Y");
                });
                if ui.button("Restablecer calibración del usuario").clicked() {
                    c = config::StickCalib::default();
                }
                if c != dc.calib {
                    self.edit_device(&key, |x| x.calib = c);
                }
            });
        });
        section(ui, "Giroscopio");
        hint(ui, "Quita el desvío del giroscopio (útil para el modo mouse por movimiento). Deja el Joy-Con quieto sobre la mesa.");
        ui.horizontal(|ui| {
            let busy = d.as_ref().map(|d| d.test.sampler.is_some()).unwrap_or(true);
            if ui.add_enabled(!busy && e.id.is_some(), egui::Button::new("Calibrar giroscopio (2 s)")).clicked() {
                self.send(UiCmd::Sampler(e.id.unwrap(), SamplerKind::GyroBias));
            }
            ui.label(format!("Desvío guardado: {:+.2} {:+.2} {:+.2} °/s", dc.gyro_bias[0], dc.gyro_bias[1], dc.gyro_bias[2]));
        });
        section(ui, "Apariencia");
        let mut col = dc.color;
        let mut nick = dc.nickname.clone();
        ui.horizontal(|ui| {
            ui.label("Color en pantalla:");
            ui.color_edit_button_srgb(&mut col);
            ui.label("Apodo:");
            ui.add(egui::TextEdit::singleline(&mut nick).desired_width(160.0));
        });
        if col != dc.color || nick != dc.nickname {
            self.edit_device(&e.key, |x| {
                x.color = col;
                x.nickname = nick;
            });
        }
    }

    // ================================================================ Luces

    pub fn page_leds(&mut self, ui: &mut egui::Ui) {
        ui.heading("Luces de jugador");
        let Some(e) = self.selector(ui, false) else { return };
        let Some(dc) = self.h.cfg.read().devices.get(&e.key).cloned() else { return };
        let d = self.dev_view(e.id);
        let mut l = dc.led.clone();
        ui.horizontal(|ui| {
            if let Some(d) = &d {
                ui.label("Ahora:");
                leds_row(ui, d.led, 18.0);
            }
            if e.gen == Gen::Jc1 {
                hint(ui, "Joy-Con 1: las luces se controlan por el driver del kernel (requiere la regla udev de «Sistema»).");
            }
        });
        section(ui, "Qué mostrar");
        ui.horizontal(|ui| {
            ui.radio_value(&mut l.mode, LedMode::Player, "Número de jugador");
            ui.radio_value(&mut l.mode, LedMode::Custom, "Patrón fijo personalizado");
            ui.radio_value(&mut l.mode, LedMode::Battery, "Nivel de batería");
            ui.radio_value(&mut l.mode, LedMode::Off, "Apagadas");
        });
        if l.mode == LedMode::Player {
            ui.horizontal(|ui| {
                ui.label("Estilo:");
                ui.radio_value(&mut l.style, PlayerStyle::Progressive, "Progresivo (como Switch)");
                ui.radio_value(&mut l.style, PlayerStyle::Position, "Una luz por jugador");
                ui.radio_value(&mut l.style, PlayerStyle::Custom, "Elijo las luces de cada jugador");
            });
            egui::Grid::new("pp").num_columns(3).show(ui, |ui| {
                for p in 1..=8usize {
                    ui.label(format!("Jugador {p}"));
                    let pat = l.player_pattern(p);
                    if l.style == PlayerStyle::Custom {
                        ui.horizontal(|ui| {
                            for i in 0..4 {
                                let mut on = l.player_patterns[p - 1] & (1 << i) != 0;
                                if ui.checkbox(&mut on, format!("{}", i + 1)).changed() {
                                    l.player_patterns[p - 1] ^= 1 << i;
                                }
                            }
                        });
                    } else {
                        ui.label("");
                    }
                    leds_row(ui, pat, 14.0);
                    ui.end_row();
                }
            });
        }
        if l.mode == LedMode::Custom || (l.mode == LedMode::Player && d.as_ref().map(|d| d.player.is_none()).unwrap_or(false)) {
            ui.horizontal(|ui| {
                ui.label(if l.mode == LedMode::Custom { "Luces encendidas:" } else { "Sin jugador (panel de atajos):" });
                for i in 0..4 {
                    let mut on = l.custom & (1 << i) != 0;
                    if ui.checkbox(&mut on, format!("{}", i + 1)).changed() {
                        l.custom ^= 1 << i;
                    }
                }
                leds_row(ui, l.custom, 14.0);
            });
        }
        section(ui, "Efecto");
        ui.horizontal(|ui| {
            ui.radio_value(&mut l.effect, LedEffect::Fixed, "Fijas");
            ui.radio_value(&mut l.effect, LedEffect::Blink, "Parpadeo");
            ui.radio_value(&mut l.effect, LedEffect::Chase, "Recorrido en el orden de abajo");
        });
        if l.effect != LedEffect::Fixed {
            ui.add(egui::Slider::new(&mut l.blink_ms, 100..=1500).text("Velocidad (ms)"));
        }
        ui.checkbox(&mut l.low_battery_blink, "Parpadear con batería baja (15 % o menos)");

        section(ui, "Orden de encendido");
        ui.checkbox(&mut l.connect_anim, "Animación al conectar (llenado y barrido en este orden)");
        ui.horizontal(|ui| {
            for pos in 0..4 {
                egui::ComboBox::from_id_salt(("ord", pos))
                    .width(60.0)
                    .selected_text(format!("Luz {}", l.order[pos] + 1))
                    .show_ui(ui, |ui| {
                        for v in 0..4u8 {
                            if ui.selectable_label(l.order[pos] == v, format!("Luz {}", v + 1)).clicked() {
                                // Intercambia para mantener cada luz una sola vez
                                if let Some(other) = l.order.iter().position(|x| *x == v) {
                                    l.order.swap(pos, other);
                                }
                            }
                        }
                    });
                if pos < 3 {
                    ui.label(">");
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.small_button("1 > 4").clicked() {
                l.order = [0, 1, 2, 3];
            }
            if ui.small_button("4 > 1").clicked() {
                l.order = [3, 2, 1, 0];
            }
            if ui.small_button("Del centro hacia afuera").clicked() {
                l.order = [1, 2, 0, 3];
            }
            if ui.small_button("De afuera hacia el centro").clicked() {
                l.order = [0, 3, 1, 2];
            }
        });
        if l != dc.led {
            self.edit_device(&e.key, |x| x.led = l);
        }
    }

    // ================================================================ Vibración

    pub fn page_rumble(&mut self, ui: &mut egui::Ui) {
        ui.heading("Vibración");
        let mut master = self.h.cfg.read().global.rumble_master;
        if ui.add(egui::Slider::new(&mut master, 0.0..=1.0).text("Intensidad general").custom_formatter(|v, _| format!("{:.0} %", v * 100.0))).changed() {
            self.h.cfg.write().global.rumble_master = master;
            self.send(UiCmd::GlobalChanged);
        }
        let Some(e) = self.selector(ui, false) else { return };
        let Some(dc) = self.h.cfg.read().devices.get(&e.key).cloned() else { return };
        let mut r = dc.rumble.clone();
        ui.add(egui::Slider::new(&mut r.intensity, 0.0..=1.0).text("Intensidad de este Joy-Con").custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
        section(ui, "Cuándo vibra");
        ui.checkbox(&mut r.from_games, "Cuando el juego lo pide (vibración del control virtual)");
        ui.checkbox(&mut r.on_connect, "Al conectarse");
        ui.checkbox(&mut r.on_player_change, "Al cambiar de jugador / unir / separar");
        ui.checkbox(&mut r.on_mode_change, "Al entrar o salir del modo mouse");
        ui.checkbox(&mut r.on_button, "Clic háptico al usar un atajo (modo panel de atajos)");
        ui.checkbox(&mut r.low_battery, "Aviso de batería baja");
        hint(ui, "En pares, el motor «fuerte» del juego va al Joy-Con izquierdo y el «débil» al derecho, como en la consola.");
        if let Some(id) = e.id {
            section(ui, "Probar");
            ui.horizontal(|ui| {
                if ui.button("Toque").clicked() {
                    self.send(UiCmd::TestRumble(id, 0.4, 0.8, 40));
                }
                if ui.button("Suave").clicked() {
                    self.send(UiCmd::TestRumble(id, 0.3, 0.3, 250));
                }
                if ui.button("Media").clicked() {
                    self.send(UiCmd::TestRumble(id, 0.6, 0.5, 300));
                }
                if ui.button("Fuerte").clicked() {
                    self.send(UiCmd::TestRumble(id, 1.0, 0.9, 500));
                }
                if ui.button("Detener").clicked() {
                    self.send(UiCmd::TestRumble(id, 0.0, 0.0, 0));
                }
            });
        }
        if r != dc.rumble {
            self.edit_device(&e.key, |x| x.rumble = r);
        }
    }

    // ================================================================ Mouse

    pub fn page_mouse(&mut self, ui: &mut egui::Ui) {
        ui.heading("Modo mouse");
        let Some(e) = self.selector(ui, false) else { return };
        let Some(dc) = self.h.cfg.read().devices.get(&e.key).cloned() else { return };
        let d = self.dev_view(e.id);
        let mut m = dc.mouse.clone();
        if dc.shortcuts.no_mouse {
            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(255, 200, 80), "El modo mouse está desactivado para este Joy-Con.");
                if ui.button("Volver a activarlo").clicked() {
                    self.edit_device(&e.key, |x| x.shortcuts.no_mouse = false);
                }
            });
        }
        let toggle_name = match (e.side, e.gen) {
            (Side::Left, _) => "Captura",
            (Side::Right, Gen::Jc2) => "C",
            (Side::Right, Gen::Jc1) => "HOME",
        };
        section(ui, "Activación");
        ui.radio_value(&mut m.mode, MouseMode::Off, "Desactivado");
        ui.radio_value(
            &mut m.mode,
            MouseMode::Auto,
            if e.gen == Gen::Jc2 {
                "Automático: se activa al apoyar el Joy-Con 2 sobre la mesa (sensor óptico)".to_string()
            } else {
                format!("Automático (Joy-Con 1 no tiene sensor óptico: funciona como manual con {toggle_name})")
            },
        );
        ui.radio_value(&mut m.mode, MouseMode::Manual, format!("Manual: mantén «{toggle_name}» 0.7 s para activarlo o desactivarlo"));
        ui.radio_value(&mut m.mode, MouseMode::Always, "Siempre activo");
        section(ui, "Movimiento");
        ui.horizontal(|ui| {
            ui.add_enabled_ui(e.gen == Gen::Jc2, |ui| {
                ui.radio_value(&mut m.source, MouseSource::Optical, "Sensor óptico (Joy-Con 2)");
            });
            ui.radio_value(&mut m.source, MouseSource::Gyro, "Giroscopio (apuntar)");
            ui.radio_value(&mut m.source, MouseSource::Stick, "Stick");
        });
        ui.add(egui::Slider::new(&mut m.sensitivity, 0.1..=5.0).logarithmic(true).text("Sensibilidad"));
        ui.add(egui::Slider::new(&mut m.scroll_speed, 0.2..=4.0).text("Velocidad de la rueda (stick)"));
        ui.horizontal(|ui| {
            ui.checkbox(&mut m.invert_x, "Invertir X");
            ui.checkbox(&mut m.invert_y, "Invertir Y");
            ui.checkbox(&mut m.invert_scroll, "Invertir rueda");
            ui.checkbox(&mut m.swap_buttons, "Intercambiar clic izq./der.");
        });
        hint(ui, "En modo mouse: L/R = clic izquierdo, ZL/ZR = clic derecho, clic del stick = clic central, stick = rueda. Esos botones dejan de enviarse al control virtual mientras dura.");
        if let (Some(d), Some(id)) = (&d, e.id) {
            ui.horizontal(|ui| {
                ui.label(if d.mouse_active { RichText::new("Activo ahora").color(draw::HL) } else { RichText::new("Inactivo") });
                if ui.button("Alternar ahora").clicked() {
                    self.send(UiCmd::ToggleMouse(id));
                }
            });
        }
        if m != dc.mouse {
            self.edit_device(&e.key, |x| x.mouse = m);
        }
    }

    // ================================================================ Atajos

    pub fn page_shortcuts(&mut self, ui: &mut egui::Ui) {
        ui.heading("Panel de atajos");
        hint(ui, "Convierte el Joy-Con en un «mouse de muchos botones»: cada botón envía un botón de mouse (1–8) o una combinación de teclas. Ideal para Blender, Krita, edición de video…");
        let Some(e) = self.selector(ui, false) else { return };
        let Some(dc) = self.h.cfg.read().devices.get(&e.key).cloned() else { return };
        let mut sc = dc.shortcuts.clone();
        let mut role = dc.role;
        ui.horizontal(|ui| {
            ui.label("Este Joy-Con funciona como:");
            ui.radio_value(&mut role, Role::Gamepad, "Control de juego");
            ui.radio_value(&mut role, Role::Shortcuts, "Panel de atajos");
        });
        let mut all_no_mouse = None;
        ui.horizontal(|ui| {
            ui.checkbox(&mut sc.no_mouse, "Desactivar el modo mouse de este Joy-Con")
                .on_hover_text("El sensor óptico y el giroscopio dejan de mover el puntero y el Joy-Con no entra en modo mouse al apoyarlo ni al mantener Captura/C/HOME. Las acciones del stick (rueda, orbitar, mover) siguen funcionando.");
            if ui.small_button("Desactivar en todos").clicked() {
                all_no_mouse = Some(true);
            }
            if ui.small_button("Activar en todos").clicked() {
                all_no_mouse = Some(false);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Plantillas:");
            if ui.button("Blender").clicked() {
                sc = config::blender_preset(e.side);
            }
            if ui.button("F13–F24 (para asignar en cualquier app)").clicked() {
                sc = config::function_key_preset(e.gen, e.side);
            }
            if ui.button("Vaciar").clicked() {
                sc.bindings.clear();
                sc.layer2.clear();
            }
        });
        let btns = Btn::for_device(e.gen, e.side);
        ui.horizontal(|ui| {
            ui.label("Botón de capa 2 (mantener):");
            let cur = sc.layer_button.as_deref().and_then(Btn::from_key).map(|b| b.label()).unwrap_or("Ninguno");
            egui::ComboBox::from_id_salt("layerbtn").selected_text(cur).show_ui(ui, |ui| {
                if ui.selectable_label(sc.layer_button.is_none(), "Ninguno").clicked() {
                    sc.layer_button = None;
                }
                for b in &btns {
                    if ui.selectable_label(sc.layer_button.as_deref() == Some(b.key()), b.label()).clicked() {
                        sc.layer_button = Some(b.key().to_string());
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label("Stick:");
            egui::ComboBox::from_id_salt("stickact")
                .selected_text(match sc.stick {
                    StickAction::None => "Nada",
                    StickAction::Scroll => "Rueda del mouse",
                    StickAction::MouseMove => "Mover el puntero",
                    StickAction::Orbit => "Orbitar (mantener botón + mover)",
                    StickAction::Arrows => "Flechas del teclado",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut sc.stick, StickAction::None, "Nada");
                    ui.selectable_value(&mut sc.stick, StickAction::Scroll, "Rueda del mouse");
                    ui.selectable_value(&mut sc.stick, StickAction::MouseMove, "Mover el puntero");
                    ui.selectable_value(&mut sc.stick, StickAction::Orbit, "Orbitar (mantener botón + mover)");
                    ui.selectable_value(&mut sc.stick, StickAction::Arrows, "Flechas del teclado");
                });
            ui.add(egui::Slider::new(&mut sc.stick_speed, 0.2..=4.0).text("velocidad"));
        });
        if sc.stick == StickAction::Orbit {
            ui.horizontal(|ui| {
                ui.label("Botón que se mantiene al orbitar:");
                egui::ComboBox::from_id_salt("orbitbtn")
                    .selected_text(MOUSE_NAMES[(sc.orbit_button.clamp(1, 8) - 1) as usize])
                    .show_ui(ui, |ui| {
                        for (i, n) in MOUSE_NAMES.iter().enumerate() {
                            ui.selectable_value(&mut sc.orbit_button, (i + 1) as u8, *n);
                        }
                    });
            });
            hint(ui, "Usa el mismo botón que tienes configurado en Blender para orbitar (por ejemplo un botón lateral del mouse).");
        }
        let layer = sc.layer_button.clone();
        egui::Grid::new("binds").striped(true).num_columns(3).min_col_width(150.0).show(ui, |ui| {
            ui.label(RichText::new("Botón").strong());
            ui.label(RichText::new("Acción").strong());
            ui.label(RichText::new("Con la capa 2").strong());
            ui.end_row();
            for b in &btns {
                ui.label(b.label());
                if layer.as_deref() == Some(b.key()) {
                    ui.weak("(botón de capa)");
                    ui.label("");
                    ui.end_row();
                    continue;
                }
                let a = sc.bindings.get(b.key()).cloned().unwrap_or(Action::None);
                if ui.button(action_text(&a)).clicked() {
                    self.edit = Some(EditBinding { key: e.key.clone(), btn: *b, layer2: false, action: a, capturing: false });
                }
                let a2 = sc.layer2.get(b.key()).cloned().unwrap_or(Action::None);
                if layer.is_some() {
                    if ui.button(action_text(&a2)).clicked() {
                        self.edit = Some(EditBinding { key: e.key.clone(), btn: *b, layer2: true, action: a2, capturing: false });
                    }
                } else {
                    ui.weak("—");
                }
                ui.end_row();
            }
        });
        hint(ui, "Consejo para Blender: en Preferencias > Mapa de teclas puedes asignar F13–F24 y los botones de mouse 4–7 a cualquier operador. Con un Joy-Con 2 apoyado en la mesa, el sensor óptico también mueve el puntero (salvo que desactives el modo mouse).");
        if let Some(v) = all_no_mouse {
            sc.no_mouse = v;
            let keys: Vec<String> = self.h.cfg.read().devices.keys().cloned().collect();
            for k in keys.into_iter().filter(|k| *k != e.key) {
                self.edit_device(&k, |x| x.shortcuts.no_mouse = v);
            }
        }
        if sc != dc.shortcuts || role != dc.role {
            self.edit_device(&e.key, |x| {
                x.shortcuts = sc;
                x.role = role;
            });
        }
    }

    /// Ventana para editar un atajo.
    pub fn binding_window(&mut self, ctx: &egui::Context) {
        let Some(mut ed) = self.edit.take() else { return };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new(format!("Atajo para «{}»{}", ed.btn.label(), if ed.layer2 { " (capa 2)" } else { "" }))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.radio(matches!(ed.action, Action::None), "Nada").clicked() {
                        ed.action = Action::None;
                    }
                    if ui.radio(matches!(ed.action, Action::Mouse { .. }), "Botón de mouse").clicked() {
                        ed.action = Action::Mouse { button: 1 };
                    }
                    if ui.radio(matches!(ed.action, Action::Keys { .. }), "Teclas").clicked() && !matches!(ed.action, Action::Keys { .. }) {
                        ed.action = Action::Keys { keys: vec![] };
                    }
                });
                match &mut ed.action {
                    Action::None => {}
                    Action::Mouse { button } => {
                        for (i, n) in MOUSE_NAMES.iter().enumerate() {
                            ui.radio_value(button, (i + 1) as u8, *n);
                        }
                    }
                    Action::Keys { keys } => {
                        ui.horizontal(|ui| {
                            hint(ui, "Clic en una tecla para elegirla. Ctrl, Mayús, Alt y Super se combinan con ella (o úsalos solos para mantenerlos presionados).");
                            let txt = if ed.capturing { "Pulsa una tecla…" } else { "Capturar con mi teclado" };
                            if ui.button(txt).clicked() {
                                ed.capturing = !ed.capturing;
                            }
                            if ui.button("Limpiar").clicked() {
                                keys.clear();
                            }
                        });
                        keyboard::legend(ui);
                        keyboard::keyboard(ui, keys);
                        if ed.capturing {
                            let got = ui.input(|i| {
                                i.events.iter().find_map(|ev| match ev {
                                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                                    _ => None,
                                })
                            });
                            if let Some((k, m)) = got {
                                if let Some(name) = super::egui_key_to_evdev(k) {
                                    keys.clear();
                                    if m.ctrl {
                                        keys.push("KEY_LEFTCTRL".into());
                                    }
                                    if m.shift {
                                        keys.push("KEY_LEFTSHIFT".into());
                                    }
                                    if m.alt {
                                        keys.push("KEY_LEFTALT".into());
                                    }
                                    keys.push(name);
                                    keyboard::normalize(keys);
                                    ed.capturing = false;
                                }
                            }
                        }
                    }
                }
                ui.separator();
                ui.label(format!("Resultado: {}", action_text(&ed.action)));
                ui.horizontal(|ui| {
                    if ui.button("Guardar").clicked() {
                        save = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            let (key, btn, layer2, action) = (ed.key.clone(), ed.btn, ed.layer2, ed.action.clone());
            self.edit_device(&key, |x| {
                let map = if layer2 { &mut x.shortcuts.layer2 } else { &mut x.shortcuts.bindings };
                if action == Action::None {
                    map.remove(btn.key());
                } else {
                    map.insert(btn.key().to_string(), action);
                }
            });
            return;
        }
        if open && !cancel {
            self.edit = Some(ed);
        }
    }

    // ================================================================ Sistema

    pub fn page_system(&mut self, ui: &mut egui::Ui) {
        ui.heading("Sistema");
        let report = self.h.shared.read().setup.clone();
        section(ui, "Comprobación del sistema");
        match &report {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Comprobando…");
                });
            }
            Some(r) => {
                egui::Grid::new("checks").striped(true).num_columns(3).show(ui, |ui| {
                    for c in &r.checks {
                        let (icon, col) = match c.status {
                            Status::Ok => ("OK", Color32::from_rgb(110, 220, 120)),
                            Status::Warn => ("Aviso", Color32::from_rgb(255, 200, 80)),
                            Status::Missing => ("Falta", Color32::from_rgb(255, 100, 100)),
                            Status::Info => ("Info", Color32::from_rgb(140, 180, 255)),
                        };
                        ui.colored_label(col, icon);
                        ui.label(RichText::new(&c.title).strong());
                        ui.label(&c.detail);
                        ui.end_row();
                    }
                });
                let busy = self.setup_job.is_some();
                ui.horizontal(|ui| {
                    let needs = r.needs_fix();
                    if ui
                        .add_enabled(needs && !busy, egui::Button::new(RichText::new("Configurar todo automáticamente").size(15.0)))
                        .on_hover_text("Instala lo que falte y aplica la configuración (pide tu contraseña una vez)")
                        .clicked()
                    {
                        let rep = r.clone();
                        self.start_job(move || setup::run_fix(&rep, false).map(|_| "Sistema configurado".into()));
                    }
                    if ui.add_enabled(!busy, egui::Button::new("Volver a comprobar")).clicked() {
                        self.start_job(|| Ok("Comprobación actualizada".into()));
                    }
                    if busy {
                        ui.spinner();
                    }
                    if !needs {
                        ui.colored_label(Color32::from_rgb(110, 220, 120), "Todo listo");
                    }
                });
                egui::CollapsingHeader::new("Ver los comandos que se ejecutarán").show(ui, |ui| {
                    let mut s = setup::build_fix_script(r);
                    ui.add(egui::TextEdit::multiline(&mut s).code_editor().desired_rows(8).desired_width(f32::INFINITY).interactive(false));
                });
            }
        }
        if let Some((ok, msg)) = &self.setup_msg {
            ui.colored_label(if *ok { Color32::from_rgb(110, 220, 120) } else { Color32::from_rgb(255, 120, 100) }, msg.lines().last().unwrap_or(""));
        }

        section(ui, "Solución de problemas de conexión");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Reiniciar adaptador Bluetooth").clicked() {
                self.bt(BtCmd::ResetAdapter);
            }
            let idle = self.setup_job.is_none();
            if ui.add_enabled(idle, egui::Button::new("Reiniciar servicio bluetooth")).clicked() {
                self.start_job(setup::restart_bluetooth);
            }
            if ui.add_enabled(idle, egui::Button::new("Recargar driver hid-nintendo")).clicked() {
                self.start_job(setup::reload_hid_nintendo);
            }
        });
        let adapters = self.h.shared.read().adapter.all.clone();
        if adapters.len() > 1 {
            ui.horizontal(|ui| {
                ui.label("Adaptador Bluetooth:");
                let cur = self.h.cfg.read().global.adapter.clone();
                let mut sel = cur.clone();
                egui::ComboBox::from_id_salt("adapter")
                    .selected_text(if cur.is_empty() { "Automático" } else { cur.as_str() })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut sel, String::new(), "Automático");
                        for a in &adapters {
                            ui.selectable_value(&mut sel, a.clone(), a);
                        }
                    });
                if sel != cur {
                    self.h.cfg.write().global.adapter = sel;
                    self.send(UiCmd::GlobalChanged);
                    self.bt(BtCmd::ReselectAdapter);
                }
            });
        }
        egui::CollapsingHeader::new("Guía rápida de problemas").default_open(false).show(ui, |ui| {
            for (q, a) in [
                ("El Joy-Con 2 no aparece al buscar", "Mantén el botón de sincronización (pequeño, en el riel) hasta que las luces corran. Si estaba vinculado a la Switch 2 cerca, apágala o aléjala: el control se reconecta a ella primero."),
                ("Conecta y se desconecta enseguida", "Pulsa «Reparar» en Dispositivos > Recordados (borra la caché GATT de BlueZ) y vuelve a sincronizar. MiauJoy reintenta solo y vigila que lleguen datos; si dejan de llegar, vuelve a suscribirse y, a los 3 s, reconecta."),
                ("La entrada llega con retraso", "Aplica «Latencia de Joy-Con 2» en la comprobación de arriba (intervalo de 7.5 ms) y evita conectar muchos dispositivos Bluetooth a la vez."),
                ("Un Joy-Con 1 se vincula pero no aparece", "Revisa que hid-nintendo esté disponible y pulsa «Recargar driver hid-nintendo». Si joycond está activo, desactívalo."),
                ("Los juegos ven el control dos veces", "Activa «Ocultar los dispositivos originales» en Jugadores."),
                ("No se crean los controles virtuales", "Falta permiso en /dev/uinput: pulsa «Configurar todo». El control aparece solo, sin reabrir."),
            ] {
                ui.label(RichText::new(q).strong());
                ui.label(a);
                ui.add_space(4.0);
            }
        });

        section(ui, "Opciones");
        let mut g = self.h.cfg.read().global.clone();
        let orig = g.clone();
        ui.checkbox(&mut g.auto_reconnect, "Reconexión automática de Joy-Con 2 recordados (búsqueda en segundo plano)");
        ui.checkbox(&mut g.nintendo_pairing, "Vinculación estilo Switch (experimental): el Joy-Con 2 llama a esta PC al pulsar cualquier botón");
        hint(ui, "Ojo: con la vinculación estilo Switch, el Joy-Con deja de estar vinculado a tu consola; para volver a usarlo en ella hay que acoplarlo o sincronizarlo otra vez.");
        ui.checkbox(&mut g.auto_update, "Actualizar MiauJoy automáticamente al abrirlo");
        ui.checkbox(&mut g.tray, "Seguir en la bandeja del sistema al cerrar la ventana");
        ui.checkbox(&mut g.start_hidden, "Iniciar oculto en la bandeja");
        if g != orig {
            self.h.cfg.write().global = g;
            self.send(UiCmd::GlobalChanged);
        }
        let mut auto = self.autostart;
        if ui.checkbox(&mut auto, "Iniciar MiauJoy con la sesión").changed() {
            if setup::set_autostart(auto).is_ok() {
                self.autostart = auto;
            }
        }

        section(ui, "Versión");
        ui.horizontal(|ui| {
            ui.label(format!("MiauJoy {}", env!("CARGO_PKG_VERSION")));
            if ui.add_enabled(self.update_job.is_none(), egui::Button::new("Buscar actualizaciones")).clicked() {
                self.update_msg = None;
                self.update_job = Some(std::thread::spawn(|| crate::update::check(setup::appimage().as_deref())));
            }
            if self.update_job.is_some() {
                ui.spinner();
            }
            if let Some((ok, m)) = &self.update_msg {
                ui.colored_label(if *ok { Color32::from_rgb(110, 220, 120) } else { Color32::from_rgb(255, 120, 100) }, m);
            }
            if setup::needs_install() && ui.add_enabled(self.setup_job.is_none(), egui::Button::new("Instalar en el menú")).clicked() {
                self.start_job(setup::install_user);
            }
        });

        section(ui, "Registro");
        let log: Vec<String> = self.h.shared.read().log.iter().cloned().collect();
        if ui.small_button("Copiar registro").clicked() {
            ui.ctx().copy_text(log.join("\n"));
        }
        egui::ScrollArea::vertical().id_salt("log").max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
            for l in &log {
                ui.label(RichText::new(l).monospace().size(11.5));
            }
        });
    }
}
