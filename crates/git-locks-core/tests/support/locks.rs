//! Stored locks for the planner tables: `claims.rs` and `lifecycles.rs` both
//! build their fixture roots from these rows.

/// A stored lock: `jobs/<job>` and a `paths/` entry per path name its record.
pub struct Lock {
    pub job: &'static str,
    pub holder: &'static str,
    pub expires: u64,
    pub parent: Option<&'static str>,
    pub note: Option<&'static str>,
    pub paths: &'static [&'static str],
}

impl Lock {
    /// The record, claimed at 1 with acquisition `a-<job>` and no `family`.
    pub fn text(&self) -> String {
        let parent = self
            .parent
            .map_or_else(String::new, |parent| format!("parent: {parent}\n"));
        let note = self
            .note
            .map_or_else(String::new, |note| format!("note: {note}\n"));
        format!(
            "schema: git-locks/1\njob: {}\nholder: {}\nclaimed: 1\nexpires: {}\n{parent}acquisition: a-{}\n{note}paths:\n{}\n",
            self.job,
            self.holder,
            self.expires,
            self.job,
            self.paths.join("\n")
        )
    }
}

/// The `(entry, record)` rows that store `locks`; `hash` names a path's
/// `paths/` entry.
pub fn rows(locks: &[Lock], hash: impl Fn(&str) -> String) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for lock in locks {
        let text = lock.text();
        rows.push((format!("jobs/{}", lock.job), text.clone()));
        for path in lock.paths {
            rows.push((format!("paths/{}", hash(path)), text.clone()));
        }
    }
    rows
}
