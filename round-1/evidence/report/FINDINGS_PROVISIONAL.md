<!-- case-input-sha256: 7b78d064b8013d63e39b180fe5530b2796bd512bb0e0582446a394a8088b9eb6 -->

# Provisional findings

## Findings

```json
[
  {
    "basis": [
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-1",
    "impact": "A maintainer reading the pull request body for current-head verification uses receipts and reviews for earlier heads and may treat stale evidence as current.",
    "mechanism": "The pull request body cites receipts and reviews for earlier heads, including 90c3550772680dc35b98d5d272600ecd33a82959 and 725c8d5a1fd56d86df1740adf726f166f05e983e, and does not cite verification for 7aa8dc166498c1867a7a2e4e280dc05f882799bd.",
    "notes": "Raised as H-F-1. The body names the earlier SHAs. This does not violate the wrapper contract and does not prevent scoped READY.",
    "origin": "PRE_EXISTING",
    "severity": "LOW",
    "sources": [
      "seal/pr-body.txt",
      "https://github.com/git-stunts/locks/pull/547"
    ],
    "status": "CONFIRMED"
  }
]
```
