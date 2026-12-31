//! Lê um jogo da Steam sem alterar nada: `cargo run --example probe -- 480`.

use std::time::{Duration, Instant};

use sam::ffi::RealSteam;
use sam::steam::{Steam, SteamEvent};

fn main() {
    let app: u32 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("informe o ID");
    // SAFETY: nenhuma outra thread existe ainda.
    unsafe { std::env::set_var("SteamAppId", app.to_string()) };
    let steam = match RealSteam::connect(Some(app)) {
        Ok(steam) => steam,
        Err(error) => {
            println!("falhou: {error:?}");
            std::process::exit(1);
        }
    };
    println!("nome={:?} idioma={} pertence={}", steam.app_data(app, "name"), steam.language(), steam.owns(app));
    println!("pedido={}", steam.request_stats());
    let limit = Instant::now() + Duration::from_secs(10);
    while Instant::now() < limit {
        for event in steam.poll() {
            if let SteamEvent::StatsReceived { game, result } = event {
                println!("jogo={game} result={result}");
                println!("arquivo={:?}", steam.schema_bytes(app).map(|b| b.len()));
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("sem resposta em 10 s");
}
