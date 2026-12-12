# Provisional adjudication

Case: locks-pr-512-54fd3c1-r1
Head: 54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20

## Mapping

| Global | Local | Mechanism |
| --- | --- | --- |
| F-1 | H-F-1, M-F-1 | Nested ruff.toml can ignore rules without a root reason |
| F-2 | H-F-2, M-F-4 | noqa reasons are not checked by the new policy guard |
| F-3 | H-F-3, M-F-2 | extend can inherit undocumented ignores |
| F-4 | H-F-4, M-F-3 | gitignore can exclude Python files from lint |
| F-5 | M-F-5 | Root .ruff.toml is not the file the checker reads |
| F-6 | H-F-5 | Reason comments need not sit beside the setting |
| F-7 | W-F-1 | Pull-request description cites verification for an earlier head |
| F-8 | W-F-2 | Docs do not describe --quiet diagnostic behaviour |

## Proposed dispositions

F-1 through F-5: CONFIRMED residual gaps. The recorded contract guards root `ruff.toml` ignores, exclusions, and named selection keys. These paths are outside that file or, for noqa, outside the new checker's stated subject. Current tree has only root `ruff.toml` and noqa lines that already carry reasons. Severity LOW. Disposition FOLLOW_UP. Not REQUIRED_REPAIR: they do not show a current violation of the root `ruff.toml` contract, and they do not remove essential intended use of the guarded lint.

F-6: CONFIRMED. INFORMATIONAL. A distant comment still documents the reason. FOLLOW_UP at most; no adverse consequence requiring repair.

F-7: CONFIRMED as a description mismatch. INFORMATIONAL for this Baker Street decision, which examines the sealed code rather than merge-gate receipt currency. FOLLOW_UP.

F-8: WITHDRAWN as a defect. `--quiet` help and the host probe show diagnostics remain visible. The documentation omission does not cause a wrong operator action on the examined behaviour.

No REQUIRED_REPAIR findings proposed. Draft decision: READY, subject to checker review.
