//! An atomically replaced offline recovery receipt and its matching stdout
//! line. Pending is visible before any permitted store mutation.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use crate::decision::{Decision, Reason};
use crate::text::{display, json_string};

use super::backup::{BackupPaths, Proof};

pub(super) struct Receipt<'a> {
    pub(super) physical: &'a Path,
    pub(super) backup: &'a BackupPaths,
    pub(super) before: Option<&'a str>,
    pub(super) proof: &'a Proof,
}

pub(super) enum Status {
    Pending,
    Refused,
    Failed,
    Repaired,
}

impl Receipt<'_> {
    pub(super) fn write(
        &self,
        status: Status,
        repaired_root: Option<Option<&str>>,
    ) -> Result<(), Decision> {
        let status = match status {
            Status::Pending => "pending",
            Status::Refused => "refused",
            Status::Failed => "failed",
            Status::Repaired => "repaired",
        };
        let path_json = |path: &Path| json_string(&display(path.as_os_str().as_bytes()));
        let root_json = |root: Option<&str>| root.map_or_else(|| "null".to_owned(), json_string);
        let store = path_json(self.physical);
        let backup = path_json(&self.backup.directory);
        let receipt = path_json(&self.backup.receipt);
        let root = root_json(self.before);
        let files = self.proof.files;
        let bytes = self.proof.bytes;
        let manifest = json_string(&self.proof.digest);
        let repaired = repaired_root.map_or_else(String::new, |root| {
            format!(",\"repaired_root\":{}", root_json(root))
        });
        let row = format!(
            "{{\"event\":\"recovery\",\"status\":\"{status}\",\"store\":{store},\"backup\":{backup},\"receipt\":{receipt},\"root\":{root},\"files\":{files},\"bytes\":{bytes},\"manifest\":{manifest},\"classes\":[\"lock-residue\"]{repaired}}}"
        );
        replace(&self.backup.receipt, &row).map_err(|_| {
            Decision::error(
                Reason::StoreWrite,
                &format!("cannot write the receipt {}", self.backup.receipt.display()),
            )
        })?;
        let mut stdout = io::stdout().lock();
        let _ = writeln!(stdout, "{row}");
        let _ = stdout.flush();
        Ok(())
    }
}

fn replace(path: &Path, row: &str) -> io::Result<()> {
    let mut temp = path.as_os_str().to_os_string();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = Path::new(&temp);
    let mut file = OpenOptions::new().write(true).create_new(true).open(temp)?;
    let replaced = writeln!(file, "{row}")
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(temp, path));
    if replaced.is_err() {
        let _ = fs::remove_file(temp);
    }
    replaced
}
