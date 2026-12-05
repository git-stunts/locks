//! `migrate --offline`: import a legacy per-ref store into one state root,
//! as `cmd_migrate` (`lib/185-migrate.sh`) does.
//!
//! `--offline` is the operator's assertion that every old reader and writer
//! is stopped; the parser refuses the command without it before any store
//! is selected. The store is selected (and created when missing) as for
//! every command, then read once with legacy refs allowed: a root beside
//! legacy refs, or a store Git cannot read, is `store-read`. `doctor` runs
//! on that read, and any finding refuses the migration with its whole
//! output; then every record and relation is validated as a writer
//! validates a root. A store that already has a root is reported with that
//! root and left alone. Otherwise one transaction creates the root holding
//! exactly the legacy entries and deletes every legacy ref at the object ID
//! it was read at, so the store never holds both.

use std::path::Path;

use git_locks_core::{Edit, GitCli, Migration, STATE_REF, Store};

use crate::claim::{Traced, test_gate};
use crate::decision::{Decision, Reason, Stream};
use crate::doctor;
use crate::environment::{self, Environment};
use crate::maintenance::validated;
use crate::text::display;

/// Run `migrate --offline` against the store at `path`.
pub(crate) fn run(environment: &Environment, path: &Path) -> Decision {
    migrate(environment, path).unwrap_or_else(|refusal| refusal)
}

fn migrate(environment: &Environment, path: &Path) -> Result<Decision, Decision> {
    let store = Store::with_environment(path, environment.variables().iter().cloned());
    let snapshot = Traced::new(&store, environment)
        .read_legacy_state()
        .map_err(|error| Decision::error(Reason::StoreRead, &error.to_string()))?;
    test_gate(environment, "GIT_LOCKS_PAUSE_AFTER_READ");
    let report = doctor::report(environment, path, &store, &snapshot)?;
    if report.exit != 0 {
        let diagnostic: Vec<&str> = report
            .lines
            .iter()
            .filter(|(stream, _)| *stream == Stream::Stdout)
            .map(|(_, line)| line.as_str())
            .collect();
        let diagnostic = diagnostic.join("\n");
        // Clients 0.3.0 to 0.7.x reject a root, so the old-client route
        // applies only to a legacy per-ref store.
        let detail = if snapshot.root.is_none() {
            format!(
                "legacy state is unhealthy; repair with the old client before migration: {diagnostic}"
            )
        } else {
            format!(
                "state is unhealthy; run git locks doctor, then git locks recover --offline --backup <dir>, or restore the store: {diagnostic}"
            )
        };
        return Err(Decision::error(Reason::StoreRead, &detail));
    }
    let now = environment::clocks(environment)?.lease;
    validated(&store, &snapshot, now)
        .map_err(|error| Decision::error(Reason::StoreRead, &error.to_string()))?;
    let root = if let Some(root) = &snapshot.root {
        root.clone()
    } else {
        let entries: Vec<Edit> = snapshot
            .entries
            .iter()
            .map(|entry| Edit::Put {
                path: display(&entry.name),
                blob: entry.oid.clone(),
            })
            .collect();
        let namespace = &STATE_REF[..STATE_REF.len() - "state".len()];
        let legacy: Vec<(String, String)> = snapshot
            .entries
            .iter()
            .map(|entry| {
                (
                    format!("{namespace}{}", display(&entry.name)),
                    entry.oid.clone(),
                )
            })
            .collect();
        GitCli::new(&store)
            .migrate(&entries, &legacy)
            .map_err(|failure| match failure {
                Migration::Tree(detail) => Decision::error(
                    Reason::StoreWrite,
                    &format!("could not build the migrated state tree: {detail}"),
                ),
                Migration::Transaction(detail) => Decision::error(
                    Reason::StoreWrite,
                    &format!("offline migration failed: {detail}"),
                ),
                Migration::Uncertain(detail) => Decision::error(
                    Reason::StoreWrite,
                    &format!(
                        "offline migration may have published; run git locks doctor: {detail}"
                    ),
                ),
            })?
    };
    Ok(Decision::output(format!(
        "{{\"event\":\"migrated\",\"format\":\"git-locks-state/1\",\"root\":\"{root}\",\"entries\":{}}}",
        snapshot.entries.len()
    )))
}
