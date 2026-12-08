# Signed Rust candidate rehearsal

The candidate workflow on main staged Git Locks 0.9.0 from commit
`9529fc365bbc8855ece60387218a2cb5a41a0e66`. Both target builds passed the
complete command-set check. The staging job used the established GitHub
Actions signing identity and uploaded a test asset set. Target runtime
parity is tracked in [#153](https://github.com/git-stunts/locks/issues/153).

- [Main dispatch and target builds](https://github.com/git-stunts/locks/actions/runs/47966928808)
- [Signing and verification job](https://github.com/git-stunts/locks/actions/runs/47966928808/job/147148530274)
- [Combined artifact, expires 2026-12-15 at 02:11 UTC](https://github.com/git-stunts/locks/actions/runs/47966928808/artifacts/16126866626)
- [Linux build artifact](https://github.com/git-stunts/locks/actions/runs/47966928808/artifacts/16127025653)
- [Apple silicon build artifact](https://github.com/git-stunts/locks/actions/runs/47966928808/artifacts/16127250232)

## Independent consumer verification

I downloaded and extracted the combined artifact into a clean directory on
Apple silicon. I used Cosign v3.1.6 and the verifier extracted from the
[README at the staged source commit](https://github.com/git-stunts/locks/blob/9529fc365bbc8855ece60387218a2cb5a41a0e66/README.md#verify-a-download).
The expected certificate identity was
`https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main`
and the issuer was `https://token.actions.githubusercontent.com`.

The manifest's Rust entries were identical to the separately downloaded
native build metadata. Both binaries matched the native artifacts byte for
byte. Both records named `rustc 1.96.0 (ac68faa20 2026-05-25)` and
the staged commit's `Cargo.lock` SHA-256
`c34c6962041f5bff244cf758b78ef9c0abe51a2dd69df648c021fdee84800e9b`.
The recorded build command was
`cargo build --release --locked --bin git-locks-preview --target <target>`.

| Consumer check | Exit | Observed result |
| --- | ---: | --- |
| Clean combined download | 0 | `Verified OK` and `Verified git-locks v0.9.0 from 9529fc365bbc8855ece60387218a2cb5a41a0e66` |
| Flip one byte in the Linux candidate | 1 | `Verified OK`, then `release checksum mismatch` |
| Flip one byte in the Apple silicon candidate | 1 | `Verified OK`, then `release checksum mismatch` |
| Remove the Linux candidate | 1 | `FileNotFoundError` names `git-locks-preview-x86_64-unknown-linux-gnu` |
| Remove the Apple silicon candidate | 1 | `FileNotFoundError` names `git-locks-preview-aarch64-apple-darwin` |
| Supply an identity ending in `refs/heads/wrong` | 1 | Cosign reports a certificate identity mismatch |

The signed inventory was

~~~text
f7cb12c545c101ae5e773de0bb7a3c8b83d05878f166ddae50eac2e325850656  git-locks
0a209804406e351b111b25d0bf6a8a8e78f8802b3bb9386b15a00c7af289d1b4  git-locks.schema.json
9496a5a852f2e76b420b64d9f8182119ad24bd66b587164b8eba0251033bf7cf  release-manifest.json
d374dedf4d90962813c756aab325cb5d44e34ce09536531b12aa247965acd27d  git-locks-preview-x86_64-unknown-linux-gnu
2ffb99257253234704938ad54b159a6f71f2350e6bad1c888692835a481f3cb8  git-locks-preview-aarch64-apple-darwin
~~~

The signature bundle's SHA-256 was
`51cdf373e6cfe657f180f1b78659e28e59d4f92c162cbcf5cedf655fa061ae08`.

## Packaging controls

[The staging prerequisite](https://github.com/git-stunts/locks/pull/368) ran
a guarded Linux dry run with `recover` removed from the actual Rust command
table and the preview rebuilt. The complete executable passed the gate. The
modified executable was refused, and the gate created no staged directory.

~~~text
Complete Rust CLI passed the command-set gate
stage-rust-candidate: incomplete command set: recover
No staged directory was created
~~~

The guarded release fixture also preserves Bash-only verification and checks
refusal of undeclared platforms and incorrect candidate names.
[Release verification tests at the staged commit](https://github.com/git-stunts/locks/blob/9529fc365bbc8855ece60387218a2cb5a41a0e66/test/release-verify.py)
