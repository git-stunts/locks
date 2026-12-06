//! The rejection table: `tests/decode.rs` runs it through the decoder, and
//! `tests/read_state.rs` runs it through the Bash reference, so the two cannot
//! drift apart unnoticed.

use git_locks_core::RecordClass;

/// One rejection per message that `validate_record` and the per-entry checks of
/// `validate_snapshot` (`lib/055-record-validation.sh`) produce, with the Bash
/// reference's `store_error` detail for it. The decoder's error renders the
/// same detail, with `OID` replaced by the record's object ID.
pub const REJECTIONS: &[(&str, &[u8], &str, RecordClass)] = &[
    // (entry, record, Bash detail after `refs/locks/<entry>: `, class)
    (
        "jobs/j",
        b"schema: git-locks/2\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: expected schema git-locks/1",
        RecordClass::UnsupportedFormat,
    ),
    (
        "jobs/j",
        b"job: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: expected schema git-locks/1",
        RecordClass::UnsupportedFormat,
    ),
    (
        "sem/s/meta",
        b"schema: git-locks-slot/1\nsemaphore: s\ncapacity: 1\ncreated: 1",
        "record OID: expected schema git-locks-sem/1",
        RecordClass::UnsupportedFormat,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/3\nsemaphore: s\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a",
        "record OID: expected schema git-locks-slot/1",
        RecordClass::UnsupportedFormat,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1x\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: invalid claimed",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nacquisition: a\npaths:\np",
        "record OID: invalid expires",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nfamily: \nacquisition: a\npaths:\np",
        "record OID: invalid family",
        RecordClass::Malformed,
    ),
    (
        "sem/s/meta",
        b"schema: git-locks-sem/1\nsemaphore: s\ncapacity: -1\ncreated: 1",
        "record OID: invalid capacity",
        RecordClass::Malformed,
    ),
    (
        "sem/s/meta",
        b"schema: git-locks-sem/1\nsemaphore: s\ncapacity: 000\ncreated: 1",
        "record OID: capacity must be positive",
        RecordClass::Malformed,
    ),
    (
        "sem/s/meta",
        b"schema: git-locks-sem/1\nsemaphore: s\ncapacity: 1\ncreated: 9223372036854775808",
        "record OID: invalid created",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/2\nsemaphore: s\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a",
        "record OID: invalid count",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/2\nsemaphore: s\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\ncount: 1",
        "record OID: invalid weighted slot count",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/2\nsemaphore: s\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\ncount: 4294967296",
        "record OID: invalid weighted slot count",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/1\nsemaphore: s\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\ncount: 2",
        "record OID: an unweighted slot record declares a count",
        RecordClass::Malformed,
    ),
    (
        "sem/s/meta",
        b"schema: git-locks-sem/1\nsemaphore: -s\ncapacity: 1\ncreated: 1",
        "record OID: invalid semaphore",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a",
        "record OID: invalid semaphore",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j/k\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: invalid job",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/1\nsemaphore: s\njob: .j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a",
        "record OID: invalid job",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: \nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: invalid holder",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\r\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: invalid holder",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\npaths:\np",
        "record OID: invalid acquisition",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/1\nsemaphore: s\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\r",
        "record OID: invalid acquisition",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nparent: a b\nacquisition: a\npaths:\np",
        "record OID: invalid parent",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\nnote: x\ry\npaths:\np",
        "record OID: invalid note",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\n",
        "record OID: no paths",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a",
        "record OID: no paths",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np\n\nq",
        "record OID: empty stored path",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np\n\n",
        "record OID: empty stored path",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\n/abs",
        "record OID: invalid stored path",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\na//b",
        "record OID: invalid stored path",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\na//",
        "record OID: invalid stored path",
        RecordClass::Malformed,
    ),
    (
        "paths/x",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\na/./b",
        "record OID: invalid stored path",
        RecordClass::Malformed,
    ),
    (
        "paths/x",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\n..",
        "record OID: invalid stored path",
        RecordClass::Malformed,
    ),
    (
        "sem/s/meta",
        b"schema: git-locks-sem/1\nsemaphore: s\ncapacity: 1\ncreated: 1\npaths:\np",
        "record OID: unexpected paths",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/1\nsemaphore: s\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: unexpected paths",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: k\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record names a different job",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/1\nsemaphore: s\njob: k\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a",
        "record names a different job",
        RecordClass::Malformed,
    ),
    (
        "sem/s/meta",
        b"schema: git-locks-sem/1\nsemaphore: t\ncapacity: 1\ncreated: 1",
        "record names a different semaphore",
        RecordClass::Malformed,
    ),
    (
        "sem/s/slots/j",
        b"schema: git-locks-slot/1\nsemaphore: t\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a",
        "record names a different semaphore",
        RecordClass::Malformed,
    ),
    (
        "locks/j",
        b"anything",
        "unknown state entry",
        RecordClass::UnsupportedFormat,
    ),
    (
        "jobs",
        b"anything",
        "unknown state entry",
        RecordClass::UnsupportedFormat,
    ),
    (
        "sem/s/other",
        b"anything",
        "unknown semaphore entry",
        RecordClass::UnsupportedFormat,
    ),
    (
        "sem/s/slots",
        b"anything",
        "unknown semaphore entry",
        RecordClass::UnsupportedFormat,
    ),
    (
        "sem/s/x/meta",
        b"anything",
        "unknown semaphore entry",
        RecordClass::UnsupportedFormat,
    ),
    // Structural errors from `parse_record`, which `validate_record` reports first.
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: \xff\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: record is not valid UTF-8",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: duplicate field job",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\nfree text\npaths:\np",
        "record OID: invalid header line",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\n\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: invalid header line",
        RecordClass::Malformed,
    ),
    (
        "jobs/j",
        b"schema: git-locks/1\nholder: h\nholder: h\nbad\njob: j\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        "record OID: invalid header line",
        RecordClass::Malformed,
    ),
    (
        "sem/s/meta",
        b"schema: git-locks-sem/1\nsemaphore: s\ncapacity:1\ncreated: 1",
        "record OID: invalid header line",
        RecordClass::Malformed,
    ),
];
