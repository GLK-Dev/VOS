//! HTTP routes: `POST /login`, `POST /logout`, `GET /kv/{key}`, `PUT /kv/{key}`.
//! Every `/kv` route requires a valid bearer token in the Authorization header.

use crate::config::Settings;
use crate::storage::wal::WriteAheadLog;

pub enum Route {
    Login,
    Logout,
    GetValue(String),
    PutValue(String),
    NotFound,
}

/// Map a method and path to a route.
pub fn match_route(method: &str, path: &str) -> Route {
    match (method, path) {
        ("POST", "/login") => Route::Login,
        ("POST", "/logout") => Route::Logout,
        ("GET", p) if p.starts_with("/kv/") => Route::GetValue(p[4..].to_string()),
        ("PUT", p) if p.starts_with("/kv/") => Route::PutValue(p[4..].to_string()),
        _ => Route::NotFound,
    }
}

/// Start the HTTP listener on the configured port.
pub fn serve(settings: &Settings, _wal: WriteAheadLog) {
    let _addr = format!("0.0.0.0:{}", settings.port);
}
