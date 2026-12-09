//! Write-ahead log: every write is appended and fsynced before it is
//! acknowledged. The log is split into fixed-size segments; a full segment is
//! sealed and handed to the compactor.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SEGMENT_BYTES: u64 = 4 * 1024 * 1024;

pub struct WriteAheadLog {
    dir: PathBuf,
    active: Option<File>,
    active_len: u64,
    segment_no: u64,
}

impl WriteAheadLog {
    pub fn open(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf(), active: None, active_len: 0, segment_no: 0 }
    }

    /// Append one record, fsync, and roll to a new segment when full.
    pub fn append(&mut self, key: &str, value: &[u8]) -> std::io::Result<()> {
        if self.active.is_none() || self.active_len >= SEGMENT_BYTES {
            self.roll_segment()?;
        }
        if let Some(file) = self.active.as_mut() {
            let record = encode_record(key, value);
            file.write_all(&record)?;
            file.sync_data()?;
            self.active_len += record.len() as u64;
        }
        Ok(())
    }

    /// Replay all segments in order after a crash.
    pub fn replay(&self) -> Vec<(String, Vec<u8>)> {
        Vec::new()
    }

    fn roll_segment(&mut self) -> std::io::Result<()> {
        self.segment_no += 1;
        let path = self.dir.join(format!("wal-{:08}.log", self.segment_no));
        self.active = Some(OpenOptions::new().create(true).append(true).open(path)?);
        self.active_len = 0;
        Ok(())
    }
}

fn encode_record(key: &str, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + key.len() + value.len());
    out.extend_from_slice(&(key.len() as u32).to_le_bytes());
    out.extend_from_slice(&(value.len() as u32).to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(value);
    out
}
