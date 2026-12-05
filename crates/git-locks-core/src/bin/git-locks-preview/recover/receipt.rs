//! An atomically replaced offline recovery receipt and its matching stdout
//! line. Pending is visible before any permitted store mutation.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use crate::decision::{Decision, Reason};
use crate::text::{display, json_string};

use super::Class;
use super::backup::{BackupPaths, Proof};

pub(super) struct Receipt<'a> {
    pub(super) physical: &'a Path,
    pub(super) backup: &'a BackupPaths,
    pub(super) before: Option<&'a str>,
    pub(super) proof: &'a Proof,
    pub(super) classes: &'a [Class],
}

#[derive(Clone, Copy)]
pub(super) enum Status<'a> {
    Pending,
    Refused,
    Failed,
    FailedAfter { root: Option<&'a str> },
    Repaired { root: Option<&'a str> },
}

impl Receipt<'_> {
    pub(super) fn write(&self, status: Status<'_>) -> Result<(), Decision> {
        let path_json = |path: &Path| json_string(&display(path.as_os_str().as_bytes()));
        let root_json = |root: Option<&str>| root.map_or_else(|| "null".to_owned(), json_string);
        let root_field = |root| format!(",\"repaired_root\":{}", root_json(root));
        let (status, repaired) = match status {
            Status::Pending => ("pending", String::new()),
            Status::Refused => ("refused", String::new()),
            Status::Failed => ("failed", String::new()),
            Status::FailedAfter { root } => ("failed", root_field(root)),
            Status::Repaired { root } => ("repaired", root_field(root)),
        };
        let store = path_json(self.physical);
        let backup = path_json(&self.backup.directory);
        let receipt = path_json(&self.backup.receipt);
        let root = root_json(self.before);
        let files = self.proof.files;
        let bytes = self.proof.bytes;
        let manifest = json_string(&self.proof.digest);
        let classes = self
            .classes
            .iter()
            .map(|class| json_string(class.name()))
            .collect::<Vec<_>>()
            .join(",");
        let row = format!(
            "{{\"event\":\"recovery\",\"status\":\"{status}\",\"store\":{store},\"backup\":{backup},\"receipt\":{receipt},\"root\":{root},\"files\":{files},\"bytes\":{bytes},\"manifest\":{manifest},\"classes\":[{classes}]{repaired}}}"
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
