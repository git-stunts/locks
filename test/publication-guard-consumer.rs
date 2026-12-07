//! An external consumer of the packaged, public PublicationGuard API.

use std::{env, path::Path};

use git_locks_core::{GuardAcquireError, PublicationGuard, PublicationOutcome, PublicationRefEdit};

fn main() {
    let mut args = env::args_os().skip(1);
    let repository = args.next().expect("repository path");
    let claim = PublicationGuard::acquire(Path::new(&repository), "test-consumer");
    if let Some(oid) = args.next() {
        let edit = PublicationRefEdit::create("refs/test/consumer", oid.into_string().unwrap());
        assert_eq!(
            claim.expect("publication guard").publish(&[edit], || true),
            PublicationOutcome::Committed
        );
    } else {
        assert!(matches!(claim, Err(GuardAcquireError::Unsupported)));
    }
}
