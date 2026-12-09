# Operations

## Rotating the signing key

Set `LEDGER_SIGNING_KEY` and restart. Tokens signed with the old key are
rejected after the grace period configured by `auth.key_grace_secs`.

## Disk usage

If the data directory grows, lower `storage.compaction_threshold` so the
compactor runs more often.
