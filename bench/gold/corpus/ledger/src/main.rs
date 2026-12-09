mod api;
mod auth;
mod config;
mod storage;

fn main() {
    let settings = config::Settings::load();
    let wal = storage::wal::WriteAheadLog::open(&settings.data_dir);
    api::routes::serve(&settings, wal);
}
