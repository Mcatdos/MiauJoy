//! Modo demostración (`--demo`): simula un Joy-Con (L) de Switch 1 y un Joy-Con 2 (R)
//! para ver la interfaz sin hardware.

use crate::engine::EngineMsg;
use crate::model::{next_dev_id, Btn, DeviceInfo, Gen, InputState, Side};
use crossbeam_channel::Sender;
use std::time::{Duration, Instant};

pub fn spawn(engine: Sender<EngineMsg>) {
    std::thread::Builder::new()
        .name("miaujoy-demo".into())
        .spawn(move || {
            let mut rx = Vec::new();
            let mut ids = Vec::new();
            for (gen, side, key) in [(Gen::Jc1, Side::Left, "DE:MO:00:00:00:01"), (Gen::Jc2, Side::Right, "DE:MO:00:00:00:02")] {
                let (tx, r) = tokio::sync::mpsc::unbounded_channel();
                rx.push(r);
                let info = DeviceInfo { id: next_dev_id(), key: key.into(), gen, side, firmware: Some("demo".into()) };
                ids.push((info.id, side, gen));
                let _ = engine.send(EngineMsg::Connected { info, out: tx });
            }
            let t0 = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(16));
                for r in rx.iter_mut() {
                    while r.try_recv().is_ok() {}
                }
                let t = t0.elapsed().as_secs_f32();
                for (id, side, gen) in &ids {
                    let phase = if *side == Side::Left { 0.0 } else { 1.7 };
                    let btns = Btn::for_device(*gen, *side);
                    let idx = ((t * 1.5) as usize) % btns.len();
                    let st = InputState {
                        buttons: btns[idx].bit(),
                        stick: [(t + phase).cos() * 0.8, (t + phase).sin() * 0.8],
                        gyro: [(t * 2.0).sin() * 40.0, (t * 1.3).cos() * 25.0, (t * 0.7).sin() * 60.0],
                        accel: [0.02, -0.01, 1.0],
                        has_imu: true,
                        optical: [0, 0],
                        coveredness: if *gen == Gen::Jc2 { 0xff } else { 0 },
                        has_optical: *gen == Gen::Jc2,
                        battery: Some(if *side == Side::Left { 72 } else { 38 }),
                        charging: false,
                    };
                    let _ = engine.send(EngineMsg::Input { id: *id, state: st, surface: false });
                }
            }
        })
        .expect("hilo demo");
}
