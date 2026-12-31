//! Chama as funções internas de `steamclient64.dll`. As posições nas tabelas
//! vêm do Steam Achievement Manager original (SAM.API/Interfaces).

use std::ffi::{CStr, CString, c_char, c_void};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};

use crate::steam::{Steam, SteamError, SteamEvent};

type Object = *mut c_void;

#[repr(C)]
struct CallbackMessage {
    user: i32,
    id: i32,
    param: *const u8,
    size: i32,
}

type CreateInterface = unsafe extern "system" fn(*const c_char, *mut i32) -> Object;
type GetCallback = unsafe extern "system" fn(i32, *mut CallbackMessage, *mut i32) -> u8;
type FreeCallback = unsafe extern "system" fn(i32) -> u8;

/// Chama a função na posição `$slot` da tabela virtual de `$object`.
macro_rules! vcall {
    ($object:expr, $slot:expr, ($($ty:ty),*) -> $ret:ty; $($arg:expr),*) => {{
        let object: Object = $object;
        let table = *(object as *const *const *const c_void);
        let function: unsafe extern "system" fn(Object $(, $ty)*) -> $ret =
            std::mem::transmute(*table.add($slot));
        function(object $(, $arg)*)
    }};
}

pub struct RealSteam {
    root: PathBuf,
    get_callback: GetCallback,
    free_callback: FreeCallback,
    pipe: i32,
    user: i32,
    client: Object,
    steam_user: Object,
    stats: Object,
    apps1: Object,
    apps8: Object,
    // Nunca é descarregada: a DLL mantém threads próprias.
    _library: ManuallyDrop<Library>,
}

impl RealSteam {
    /// Para abrir um jogo, `SteamAppId` já deve estar no ambiente do processo.
    pub fn connect(app: Option<u32>) -> Result<Self, SteamError> {
        let root = install_path().ok_or(SteamError::NotInstalled)?;
        // SAFETY: assinaturas e posições são as da biblioteca da Steam; cada
        // ponteiro recebido é conferido antes do uso.
        unsafe {
            let library = ManuallyDrop::new(
                Library::load_with_flags(root.join("steamclient64.dll"), LOAD_WITH_ALTERED_SEARCH_PATH)
                    .map_err(|_| SteamError::LoadFailed)?,
            );
            let load = |_| SteamError::LoadFailed;
            let create: CreateInterface = *library.get(b"CreateInterface\0").map_err(load)?;
            let get_callback: GetCallback = *library.get(b"Steam_BGetCallback\0").map_err(load)?;
            let free_callback: FreeCallback =
                *library.get(b"Steam_FreeLastCallback\0").map_err(load)?;

            let client = found(create(c"SteamClient018".as_ptr(), null_mut()), "SteamClient018")?;
            let pipe = vcall!(client, 0, () -> i32;);
            if pipe == 0 {
                return Err(SteamError::NotRunning);
            }
            // Criado já aqui para que Drop libere o pipe se algo abaixo falhar.
            let mut steam = Self {
                root,
                get_callback,
                free_callback,
                pipe,
                user: 0,
                client,
                steam_user: null_mut(),
                stats: null_mut(),
                apps1: null_mut(),
                apps8: null_mut(),
                _library: library,
            };
            steam.user = vcall!(client, 2, (i32) -> i32; pipe);
            if steam.user == 0 {
                return Err(SteamError::NotRunning);
            }
            let utils = found(
                vcall!(client, 9, (i32, *const c_char) -> Object; pipe, c"SteamUtils005".as_ptr()),
                "SteamUtils005",
            )?;
            if let Some(app) = app
                && vcall!(utils, 9, () -> u32;) != app
            {
                return Err(SteamError::WrongApp);
            }
            let interface = |slot: usize, name: &CStr, label| {
                found(
                    vcall!(client, slot, (i32, i32, *const c_char) -> Object;
                        steam.user, pipe, name.as_ptr()),
                    label,
                )
            };
            let steam_user = interface(5, c"SteamUser012", "SteamUser012")?;
            let stats = interface(13, c"STEAMUSERSTATS_INTERFACE_VERSION013", "SteamUserStats013")?;
            let apps1 = interface(15, c"STEAMAPPS_INTERFACE_VERSION001", "SteamApps001")?;
            let apps8 = interface(15, c"STEAMAPPS_INTERFACE_VERSION008", "SteamApps008")?;
            steam.steam_user = steam_user;
            steam.stats = stats;
            steam.apps1 = apps1;
            steam.apps8 = apps8;
            Ok(steam)
        }
    }
}

impl Drop for RealSteam {
    fn drop(&mut self) {
        // SAFETY: pipe e usuário vieram desta mesma conexão.
        unsafe {
            if self.user != 0 {
                vcall!(self.client, 4, (i32, i32) -> (); self.pipe, self.user);
            }
            vcall!(self.client, 1, (i32) -> u8; self.pipe);
        }
    }
}

// SAFETY em todos os métodos: os objetos foram conferidos em `connect` e vivem
// enquanto o pipe existir; textos terminam em zero e duram toda a chamada.
impl Steam for RealSteam {
    fn owns(&self, app: u32) -> bool {
        unsafe { vcall!(self.apps8, 6, (u32) -> u8; app) != 0 }
    }

    fn app_data(&self, app: u32, key: &str) -> Option<String> {
        let key = CString::new(key).ok()?;
        let mut buffer = [0u8; 1024];
        let written = unsafe {
            vcall!(self.apps1, 0, (u32, *const c_char, *mut u8, i32) -> i32;
                app, key.as_ptr(), buffer.as_mut_ptr(), buffer.len() as i32)
        };
        if written == 0 {
            return None;
        }
        let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
        let text = String::from_utf8_lossy(&buffer[..end]).into_owned();
        (!text.is_empty()).then_some(text)
    }

    fn language(&self) -> String {
        unsafe {
            let text = vcall!(self.apps8, 4, () -> *const c_char;);
            if text.is_null() {
                return "english".into();
            }
            CStr::from_ptr(text).to_string_lossy().into_owned()
        }
    }

    fn request_stats(&self) -> bool {
        unsafe {
            let mut id = 0u64;
            vcall!(self.steam_user, 2, (*mut u64) -> *mut u64; &mut id);
            vcall!(self.stats, 15, (u64) -> u64; id) != 0
        }
    }

    fn poll(&self) -> Vec<SteamEvent> {
        let mut events = Vec::new();
        unsafe {
            let mut message = CallbackMessage { user: 0, id: 0, param: std::ptr::null(), size: 0 };
            let mut call = 0;
            while (self.get_callback)(self.pipe, &mut message, &mut call) != 0 {
                if !message.param.is_null() && message.size > 0 {
                    let bytes = std::slice::from_raw_parts(message.param, message.size as usize);
                    events.extend(decode(message.id, bytes));
                }
                (self.free_callback)(self.pipe);
            }
        }
        events
    }

    fn schema_bytes(&self, app: u32) -> std::io::Result<Vec<u8>> {
        std::fs::read(schema_path(&self.root, app))
    }

    fn achievement(&self, id: &str) -> Option<(bool, u32)> {
        let id = CString::new(id).ok()?;
        let (mut on, mut time) = (0u8, 0u32);
        let ok = unsafe {
            vcall!(self.stats, 8, (*const c_char, *mut u8, *mut u32) -> u8;
                id.as_ptr(), &mut on, &mut time)
        };
        (ok != 0).then_some((on != 0, time))
    }

    fn stat_int(&self, id: &str) -> Option<i32> {
        let id = CString::new(id).ok()?;
        let mut value = 0i32;
        let ok = unsafe {
            vcall!(self.stats, 1, (*const c_char, *mut i32) -> u8; id.as_ptr(), &mut value)
        };
        (ok != 0).then_some(value)
    }

    fn stat_float(&self, id: &str) -> Option<f32> {
        let id = CString::new(id).ok()?;
        let mut value = 0f32;
        let ok = unsafe {
            vcall!(self.stats, 0, (*const c_char, *mut f32) -> u8; id.as_ptr(), &mut value)
        };
        (ok != 0).then_some(value)
    }

    fn set_achievement(&self, id: &str, on: bool) -> bool {
        let Ok(id) = CString::new(id) else { return false };
        let slot = if on { 6 } else { 7 };
        unsafe { vcall!(self.stats, slot, (*const c_char) -> u8; id.as_ptr()) != 0 }
    }

    fn set_stat_int(&self, id: &str, value: i32) -> bool {
        let Ok(id) = CString::new(id) else { return false };
        unsafe { vcall!(self.stats, 3, (*const c_char, i32) -> u8; id.as_ptr(), value) != 0 }
    }

    fn set_stat_float(&self, id: &str, value: f32) -> bool {
        let Ok(id) = CString::new(id) else { return false };
        unsafe { vcall!(self.stats, 2, (*const c_char, f32) -> u8; id.as_ptr(), value) != 0 }
    }

    fn store(&self) -> bool {
        unsafe { vcall!(self.stats, 9, () -> u8;) != 0 }
    }

    fn reset(&self, achievements_too: bool) -> bool {
        unsafe { vcall!(self.stats, 20, (u8) -> u8; achievements_too as u8) != 0 }
    }
}

fn found(object: Object, name: &'static str) -> Result<Object, SteamError> {
    if object.is_null() { Err(SteamError::MissingInterface(name)) } else { Ok(object) }
}

fn install_path() -> Option<PathBuf> {
    windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\WOW6432Node\Valve\Steam")
        .and_then(|key| key.get_string("InstallPath"))
        .ok()
        .map(PathBuf::from)
}

fn schema_path(root: &Path, app: u32) -> PathBuf {
    root.join("appcache").join("stats").join(format!("UserGameStatsSchema_{app}.bin"))
}

fn decode(id: i32, bytes: &[u8]) -> Option<SteamEvent> {
    let game = || Some(u64::from_le_bytes(*bytes.first_chunk()?));
    let result = || Some(i32::from_le_bytes(*bytes.get(8..)?.first_chunk()?));
    match id {
        1001 => Some(SteamEvent::AppData(u32::from_le_bytes(*bytes.first_chunk()?))),
        1101 => Some(SteamEvent::StatsReceived { game: game()?, result: result()? }),
        1102 => Some(SteamEvent::StatsStored { game: game()?, result: result()? }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_layout() {
        assert_eq!(std::mem::offset_of!(CallbackMessage, param), 8);
        assert_eq!(std::mem::size_of::<CallbackMessage>(), 24);
    }

    #[test]
    fn decodes_known_callbacks() {
        let mut bytes = 480u64.to_le_bytes().to_vec();
        bytes.extend(1i32.to_le_bytes());
        assert_eq!(decode(1101, &bytes), Some(SteamEvent::StatsReceived { game: 480, result: 1 }));
        assert_eq!(decode(1102, &bytes), Some(SteamEvent::StatsStored { game: 480, result: 1 }));
        assert_eq!(decode(1001, &480u32.to_le_bytes()), Some(SteamEvent::AppData(480)));
        assert_eq!(decode(9999, &bytes), None);
    }

    #[test]
    fn short_callback_is_ignored() {
        assert_eq!(decode(1101, &[0; 4]), None);
    }
}
