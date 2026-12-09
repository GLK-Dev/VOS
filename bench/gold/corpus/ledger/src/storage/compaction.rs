//! Background compaction: merge sealed WAL segments into a snapshot, keep
//! only the newest value per key, then delete the merged segments to
//! reclaim disk space.

use std::collections::BTreeMap;
use std::path::PathBuf;

pub struct CompactionPlan {
    pub segments: Vec<PathBuf>,
    pub snapshot: PathBuf,
}

/// Decide whether enough sealed segments exist to compact.
pub fn should_compact(sealed_segments: usize, threshold: usize) -> bool {
    sealed_segments >= threshold
}

/// Merge records so the latest write for each key wins.
pub fn merge_segments(records: Vec<(String, Vec<u8>)>) -> BTreeMap<String, Vec<u8>> {
    let mut merged = BTreeMap::new();
    for (key, value) in records {
        merged.insert(key, value);
    }
    merged
}

/// Remove segment files that are now covered by the snapshot.
pub fn delete_merged(plan: &CompactionPlan) -> std::io::Result<()> {
    for segment in &plan.segments {
        std::fs::remove_file(segment)?;
    }
    Ok(())
}
