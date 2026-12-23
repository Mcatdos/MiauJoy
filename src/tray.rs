//! Icono en la bandeja del sistema (StatusNotifierItem, funciona en KDE Plasma).

use crate::bt::BtCmd;
use crate::model::Shared;
use crate::AppEvent;
use crossbeam_channel::Sender;
use ksni::TrayMethods;
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

struct MiauTray {
    app: Sender<AppEvent>,
    shared: Arc<RwLock<Shared>>,
    bt: UnboundedSender<BtCmd>,
}

impl ksni::Tray for MiauTray {
    fn id(&self) -> String {
        "miaujoy".into()
    }
    fn title(&self) -> String {
        "MiauJoy".into()
    }
    fn icon_name(&self) -> String {
        "input-gaming".into()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        let s = self.shared.read();
        let n = s.devices.len();
        ksni::ToolTip {
            title: "MiauJoy".into(),
            description: format!("{n} Joy-Con conectado(s)"),
            ..Default::default()
        }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.app.send(AppEvent::Show);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let mut items: Vec<ksni::MenuItem<Self>> = vec![StandardItem {
            label: "Abrir MiauJoy".into(),
            activate: Box::new(|t: &mut Self| {
                let _ = t.app.send(AppEvent::Show);
            }),
            ..Default::default()
        }
        .into()];
        items.push(MenuItem::Separator);
        {
            let s = self.shared.read();
            if s.devices.is_empty() {
                items.push(
                    StandardItem {
                        label: "Sin Joy-Con conectados".into(),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            }
            for d in s.devices.values() {
                let bat = d.state.battery.map(|b| format!(" · {b}%")).unwrap_or_default();
                let p = d.player.map(|p| format!(" · J{p}")).unwrap_or_default();
                items.push(
                    StandardItem {
                        label: format!("{}{p}{bat}", d.info.model()),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            }
        }
        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: "Buscar Joy-Con".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.bt.send(BtCmd::StartScan);
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Salir".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.app.send(AppEvent::Quit);
                }),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

pub async fn spawn(
    app: Sender<AppEvent>,
    shared: Arc<RwLock<Shared>>,
    bt: UnboundedSender<BtCmd>,
    ok: Arc<AtomicBool>,
) {
    let tray = MiauTray { app, shared, bt };
    match tray.spawn().await {
        Ok(handle) => {
            ok.store(true, Ordering::Relaxed);
            // Refrescar el menú (baterías, dispositivos) de vez en cuando.
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                if handle.update(|_| {}).await.is_none() {
                    break;
                }
            }
            ok.store(false, Ordering::Relaxed);
        }
        Err(e) => eprintln!("bandeja del sistema no disponible: {e}"),
    }
}
