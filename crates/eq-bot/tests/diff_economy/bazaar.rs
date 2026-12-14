use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};

use super::Window;

pub fn seed_sql(_kind: &str, _p: &str, _name: &str) -> Vec<String> {
    vec![]
}

pub async fn prepare(_c: &mut mysql_async::Conn) -> Result<(), String> {
    Ok(())
}

pub async fn step(
    _kind: &str,
    _bot: &mut Bot,
    _cap: &Capture,
    _cfg_b: Config,
    _spec: &CharSpec,
) -> Result<Vec<Window>, (Vec<Window>, String)> {
    Err((vec![], "todo".into()))
}
