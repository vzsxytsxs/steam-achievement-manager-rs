//! O que as duas telas têm em comum.

use std::time::Duration;

use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};

use crate::fake::{FakeSteam, LIST};
use crate::ffi::RealSteam;
use crate::images::{self, Pixels};
use crate::steam::{Steam, SteamError};
use crate::worker::Config;

slint::include_modules!();

const TINTS: [u32; 8] =
    [0x285e68, 0x75602b, 0x454b7c, 0x73432f, 0x51635e, 0x87375c, 0x3d653c, 0x4a4f50];

pub fn tint(id: u32) -> Color {
    // As lojas numeram em dezenas; dividir espalha as cores.
    Color::from_argb_encoded(0xff00_0000 | TINTS[(id / 10) as usize % TINTS.len()])
}

pub fn image(pixels: &Pixels) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &pixels.rgba,
        pixels.width,
        pixels.height,
    ))
}

pub fn connect(app: Option<u32>, demo: bool) -> Result<Box<dyn Steam>, SteamError> {
    if demo {
        return Ok(Box::new(FakeSteam::demo(app.unwrap_or(0))));
    }
    Ok(Box::new(RealSteam::connect(app)?))
}

pub fn config(app: Option<u32>, demo: bool) -> Config {
    let list = if demo { || Some(LIST.to_string()) } else { images::game_list };
    Config { app, timeout: Duration::from_secs(10), list }
}

pub fn connect_error_text(error: SteamError) -> String {
    match error {
        SteamError::NotInstalled => "Não encontrei a Steam neste computador.".into(),
        SteamError::NotRunning => "Abra a Steam e entre na sua conta.".into(),
        SteamError::WrongApp => "A Steam não aceitou abrir este jogo.".into(),
        SteamError::LoadFailed => "Não foi possível carregar a Steam.".into(),
        SteamError::MissingInterface(name) => {
            format!("Esta versão da Steam não é compatível com o programa ({name}).")
        }
    }
}
