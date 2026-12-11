# Integration metadata cache

**Integration metadata cache** is enabled by default and can be disabled in
Settings. The GUI and CLI share the active application's cache directory and
opt-out marker (`integration-mod-cache-disabled`). The previous opt-in marker
is no longer used: existing installations also default to enabled. The environment variable
`MINTFIXED_DISABLE_INTEGRATION_CACHE=1` overrides the setting; `MINTFIXED_ENABLE_INTEGRATION_CACHE=1`
can enable it for benchmarks without changing settings. The Clear button deletes
only disposable metadata, including the superseded v1 JSONL file.

Each binary entry is keyed by the executable SHA-256 and entire source archive
SHA-256 already calculated for `mint-key`. Successful per-package Blueprint scans
and registry root names/classes are serialized with postcard. No downloaded mods,
ZIP contents, cooked assets or merged registry/guard results are cached. Current
PAK indexes and package paths are validated even on hits. Mod order, dependency
checks, merged registry tags, generated PAK entries and crash attribution still
run normally. A miss or unreadable cache entry falls back to the original parser.
An unchanged installation still uses the complete-PAK shortcut only when the
current package-ownership reuse validation permits it. A missing or invalid
required ownership manifest still forces a rebuild. Asset-conflict diagnostics
and effective package ownership are recalculated by the normal rebuild path.

With the cache enabled, the hash pass retains the actual source handles and the
prepass reads from those handles. Windows denies write/delete sharing; Unix
checks size, modification time, device/inode and ctime before and after archive
reads and aborts a changing-source integration. These checks cover ordinary
edits/replacements, not hostile concurrent filesystem manipulation. Verified
handles remain open until publication; source metadata is checked again before
committing the output. If retaining verified handles fails, the ordinary
uncached fingerprint is retried.

The `integration-mod-cache-v2` directory is bounded to 32 MiB of completed cache
entries (across builds and profiles), plus an empty lock file and optional disable marker.
Atomic replacement can temporarily require space for one extra entry. A shared
OS file lock serializes eviction and publication, not parsing, serialization or
cache lookups. Clear fails promptly if another process is updating the cache.
Independent cache files prevent one instance discarding another's unrelated
entries. Hits update the file's modification time for persistent LRU; eviction
is best effort when recency cannot be written or several processes race. Cache
maintenance failures are warnings, not installation failures. Abandoned temporary
files are removed on the next maintenance pass.

## Benchmark

1. With the game closed, use Settings > Integration metadata cache > Clear.
2. Enable caching and install a large profile. Record `Integration fingerprint timing`,
   `Integration metadata prepass timing`, `Integration metadata cache persistence`,
   and `Integration assembly timing (includes cache persistence)` in mint.log.
3. Toggle one mod and install again. Warm prepass hits should correspond to the
   unchanged source archives. Repeat toggling in both directions several times.
4. Disable caching (or set the disable environment variable), then repeat the same
   profile transitions. Avoid identical installs: mint-key bypasses the rebuild.
5. Compare complete install wall time, prepass timings, storage consumption, and
   logical PAK outputs: paths and decompressed contents, registry semantics,
   Blueprint guard decisions and crash attribution. Raw archive hash/order need not
   match. Include changed ZIPs, local PAKs, priorities and multiple profiles.

Performance depends on the profile and storage device. If a profile performs
worse with caching enabled, disable it in Settings. Direct public `integrate` callers without an
application cache root retain the uncached path. No new dependencies are required.
