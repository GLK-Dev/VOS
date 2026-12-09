# Architecture

Writes enter through the HTTP API, are appended to the write-ahead log (WAL)
and acknowledged after fsync. A background compactor merges sealed WAL
segments into immutable snapshot files and deletes the merged segments.

Authentication uses HMAC-SHA256 signed tokens. Each token carries a session id;
revoking a session invalidates every token issued for it.
