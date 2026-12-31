//! Baixa capas e ícones sem travar a tela.

use std::io::Cursor;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_LIST_BYTES: u64 = 50 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;

pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Quatro downloads por vez; `done` recebe a URL pedida e a imagem, se deu certo.
pub fn spawn(done: impl Fn(String, Option<Pixels>) + Send + Clone + 'static) -> Sender<String> {
    let (sender, urls) = channel::<String>();
    let urls = Arc::new(Mutex::new(urls));
    for _ in 0..4 {
        let (urls, done) = (urls.clone(), done.clone());
        std::thread::spawn(move || {
            loop {
                let next = urls.lock().unwrap().recv();
                let Ok(url) = next else { return };
                let pixels = get(&url, MAX_BYTES).and_then(|bytes| decode(&bytes));
                done(url, pixels);
            }
        });
    }
    sender
}

pub fn game_list() -> Option<String> {
    String::from_utf8(get("https://gib.me/sam/games.xml", MAX_LIST_BYTES)?).ok()
}

pub fn icon_url(app: u32, file: &str) -> String {
    format!("https://cdn.steamstatic.com/steamcommunity/public/images/apps/{app}/{file}")
}

fn get(url: &str, limit: u64) -> Option<Vec<u8>> {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).build().into();
    agent.get(url).call().ok()?.body_mut().with_config().limit(limit).read_to_vec().ok()
}

fn decode(bytes: &[u8]) -> Option<Pixels> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    Some(Pixels { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_image_is_none() {
        assert!(decode(b"").is_none());
        assert!(decode(b"<html>erro</html>").is_none());
        assert!(decode(b"\x89PNG\r\n\x1a\n").is_none());
    }

    #[test]
    fn good_image_becomes_rgba() {
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::new(3, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let pixels = decode(png.get_ref()).unwrap();
        assert_eq!((pixels.width, pixels.height, pixels.rgba.len()), (3, 2, 24));
    }
}
