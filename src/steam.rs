#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamError {
    NotInstalled,
    LoadFailed,
    NotRunning,
    WrongApp,
    MissingInterface(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamEvent {
    AppData(u32),
    StatsReceived { game: u64, result: i32 },
    StatsStored { game: u64, result: i32 },
}

pub trait Steam {
    fn owns(&self, app: u32) -> bool;
    fn app_data(&self, app: u32, key: &str) -> Option<String>;
    fn language(&self) -> String;
    fn request_stats(&self) -> bool;
    fn poll(&self) -> Vec<SteamEvent>;
    fn schema_bytes(&self, app: u32) -> std::io::Result<Vec<u8>>;
    fn achievement(&self, id: &str) -> Option<(bool, u32)>;
    fn stat_int(&self, id: &str) -> Option<i32>;
    fn stat_float(&self, id: &str) -> Option<f32>;
    fn set_achievement(&self, id: &str, on: bool) -> bool;
    fn set_stat_int(&self, id: &str, value: i32) -> bool;
    fn set_stat_float(&self, id: &str, value: f32) -> bool;
    fn store(&self) -> bool;
    fn reset(&self, achievements_too: bool) -> bool;
}
