# Portable release caches

Frigg can move its local repository index between checkout paths without operating a remote
database. `frigg cache make` creates a consistent `frigg-cache.zip`; `frigg cache load` validates
and installs that archive in another checkout. Follow a load with `frigg index --changed` so Frigg
quickly reconciles an older release snapshot with the checked-out source.

The archive contains a SQLite online-backup snapshot, including any semantic rows, and regular
files from `.frigg/scip/` when present. It does **not** include `.frigg/precise.json` or built-in
resolver directories such as `.frigg/rust/` and `.frigg/jvm/`. The next `frigg index --changed`
can build missing navigation indexes even when it reports `changed=0`.

The manifest records the source checkout's Git `HEAD`, exact Frigg version,
storage schema and compatibility fingerprint, source repository partition, semantic
provider/model partitions, payload sizes, and a BLAKE3 digest for every payload. On load, Frigg
rebases the source partition to the destination checkout's stable identity so independently loaded
workspaces do not collide. It compares content hashes so `index --changed` can reuse matching
files even when their timestamps differ. Frigg does not package SQLite sidecars, context
logs, model caches or the Frigg binary. Keep unrelated files out of `.frigg/scip/`:
`cache make` copies regular files there regardless of extension.

## Commands

Use one workspace root at a time. Run `frigg index` in the source checkout before making the
archive. Load it only from a trusted publisher: the digests verify integrity, not authorship.
Loading replaces the destination database and `.frigg/scip/`, even if the archive contains no
SCIP files. Preserve any locally supplied artifacts you still need.

```sh
frigg cache make                 # writes frigg-cache.zip
frigg cache load                 # reads frigg-cache.zip
frigg cache make custom.zip      # optional positional path
frigg cache load custom.zip
```

Loading requires the exact Frigg version that created the archive. Frigg bounds and
validates every ZIP entry, checks SQLite integrity, relational invariants, and semantic vector
membership, then installs the database through SQLite's online-backup API. A checksum, compatibility, schema,
integrity, or version mismatch fails before current database and SCIP state are replaced. Frigg
attempts to roll back installation errors; the two replacements are not crash-atomic.

## Publish one cache with each GitHub Release

Build the cache in a clean, trusted checkout of the release commit with the released Frigg
binary. Check that the indexed content can be shared with everyone who can download the asset.
The following steps assume `frigg` is on `PATH`:

```yaml
- name: Build release cache
  env:
    FRIGG_SEMANTIC_RUNTIME_ENABLED: "false"
  run: |
    frigg index
    frigg cache make

- name: Attach release cache
  uses: softprops/action-gh-release@v3
  with:
    files: frigg-cache.zip
```

Frigg's own release workflow is the complete working example:
[`.github/workflows/release.yml`](../.github/workflows/release.yml). It builds a cache with embeddings off,
loads it in a different checkout path, runs `index --changed`, and uses one final publishing job to
attach exactly one `frigg-cache.zip` asset per release. Projects that enable semantic indexing can
use their existing `FRIGG_SEMANTIC_RUNTIME_*` environment variables; remote providers require their
API secret in the trusted release job, while the local provider does not.

## Seed a fresh environment or Amp orb

Install the Frigg version used to publish the cache. Download the **project's** release asset,
not Frigg's own index. From a fresh checkout:

```sh
curl -fsSL \
  https://github.com/OWNER/REPOSITORY/releases/latest/download/frigg-cache.zip \
  -o frigg-cache.zip
frigg cache load
rm -f frigg-cache.zip
frigg index --changed
```

If you automate this in `.agents/setup`, handle a missing asset or incompatible version as a
cache miss and run `frigg index --changed` without the seed. Check restored external SCIP files
against the current revision: they can override [built-in navigation](operator-runbook.md#navigation-coverage).
When enabling embeddings or changing provider or model, use a full `frigg index` instead.
