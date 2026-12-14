---
description: "Build clients on podbox — the CLI as a stable contract: name handling, JSON output, errors, exit codes, streaming, and what is proposed next."
---

# Building clients

podbox has no daemon, so there is no API to call. The CLI is the API. A bar
widget, a TUI, a GTK app or a script all talk to podbox the same way: run a
command, read its output, check its exit code.

This page is the contract those clients can rely on. Each item is marked:

| Tag | Meaning |
|-----|---------|
| **Today** | Works in the current release. |
| **Proposed** | Not implemented yet. Clients must tolerate it being absent. |

!!! warning ""
    Anything not listed here is not part of the contract and may change
    between releases, including human-readable output.

## Ground rules

1. **Always pass the name.** Never depend on the active context (`podbox use`).
   Use a positional `NAME` or `-C NAME`. **Today**
2. **Use argv arrays, never a shell string.** Spawn `podbox` directly with
   an argument list. No `sh -c`, no string interpolation. **Today**
3. **Read JSON, not text.** Use `--output json` wherever it exists. Only
   JSON output is covered by the stability promise. **Today**
4. **Treat unknown fields as ignorable and known-optional fields as
   optional.** Only the fields listed as required below are guaranteed.
   **Today**
5. **Check the exit code first.** Then parse stdout. **Today**
6. **Preview with `--dry-run`.** Most commands accept it; read-only commands
   treat it as a no-op, and `export` (except `export list`) refuses it
   because it writes host files directly. **Today**

## Name resolution

Most commands resolve their target in the same order:

1. an explicit `--config <PATH>`
2. positional `NAME`
3. `-C NAME`
4. `$PODBOX_CONTAINER`
5. active context
6. a project `.podbox.toml` enclosing the current directory
7. the single config in the config directory (an interactive choice when several exist, or a refusal for non-interactive runs)

Exceptions: `publish` takes image keys and reads a manifest; `config
get|set|validate` and the `export` subcommands take the target only via
`-C`, `$PODBOX_CONTAINER`, or the active context, because their positionals
are the key or item.

Clients should use `--config` or a positional/`-C` name (rungs 1–3).

Two namespaces: the config file stem is the *lookup key* (`-C`, `use`,
completion); `container.name` is the *runtime name* shown by `list` and
`status` and used for units, containers, and exports. They match when the
config is created normally and diverge only if hand-edited — clients
should always display the runtime name.

The name rule is `^[A-Za-z0-9][A-Za-z0-9_.-]{0,62}$` (1 to 63 bytes, first
character alphanumeric), enforced for container, profile, cache and
snapshot-tag names. **Today** Clients can validate against the same
pattern.

## Reading state

All of these print only JSON on stdout when `--output json` is given.

### `podbox list --output json` **Today**

```json
{"schema": 1, "containers": [{"name": "myenv", "status": "running", "autostart": true, "active": false}]}
```

| Field | Required | Notes |
|-------|----------|-------|
| `name` | yes | Environment name. |
| `status` | yes | `running`, `stopped`, `failed` or `unbuilt`. |
| `autostart` | no | Whether the unit starts on login. |
| `active` | no | Whether this is the active context. |
| `project` | no | Additive, project rows only: `{"root","file","orphaned"}` — where the `.podbox.toml` lives and whether it (or its root) has moved away. |

### `podbox status NAME --output json` **Today**

```json
{"schema": 1, "name": "myenv", "status": "running", "installed": true}
```

`installed` says whether Quadlet files exist, which matters for `unbuilt`
environments.

Optional enrichment, so a client needs one call, not four. **Today**
Each field is present when readable, absent otherwise:

| Field | Meaning |
|-------|---------|
| `base_image` | The image the environment is built from, or the prebuilt reference. |
| `project` | Additive, project rows only: `{"root","file","orphaned"}` (same object as `list`). |
| `started_at` | Last-start timestamp as reported by `podman inspect`. |
| `cpu_percent` | Current CPU use (running containers only). |
| `memory_bytes` | Current memory use (running containers only). |
| `memory_limit_bytes` | Configured limit, or absent. |
| `pids` | Number of processes (running containers only). |

### Other readers **Today**

| Command | Output |
|---------|--------|
| `podbox stats NAME --no-stream --output json` | `{"schema":1,"stats":[...],"samples":[...]}`; the legacy `stats` key keeps podman's raw rows, `samples` is the additive structured form (fields below). Podman field names inside `stats` are informational. |
| `podbox stats NAME --output ndjson` | One compact enveloped sample object per line (`{"schema":1,"name":...,"cpu_percent":...}`); also the tick format of `stats --watch --output json`. |
| `podbox list --stats --output json` | Additive `"stats"` object per running row (same structured sample shape as `stats` samples); absent otherwise. |
| `podbox debug [NAME] --output json` | `{"schema":1,"name":...,"sections":{...},"redacted":[...]}`; sections are `versions`, `cgroup`, `subuid`, `config`, `units`, `state`, `inspect`, `socket`, `journal`, `exposure`, `env`, `last-error`. With `--bundle FILE`, plus `"bundle"` and `"written": true`. |
| `podbox history [NAME] --output json` | `{"history": [{"timestamp","name","action","detail"}]}` |
| `podbox snapshot list NAME --output json` | `{"snapshots": [{"tag","created","image"}]}` |
| `podbox provision status NAME --output json` | `{"steps": [{"name","state","applied_at","updated_at"}]}`; timestamp fields are omitted when absent. |
| `podbox inspect NAME --toml` | The resolved config. |

!!! note ""
    `stats` rows come from podman. The envelope is stable; the fields
    inside each row follow the installed podman version.

## Acting on an environment

| Action | Command | Status |
|--------|---------|--------|
| Start | `podbox start NAME` | **Today** |
| Stop | `podbox stop NAME` | **Today** |
| Restart | `podbox restart NAME` | **Today** |
| Enter a shell | `podbox enter NAME` (starts it if needed) | **Today** |
| Run a command | `podbox exec NAME -- CMD` | **Today** |
| Open the config | `podbox edit NAME` | **Today** |
| Build | `podbox build NAME` | **Today** |
| Up (build-if-stale + start + enter) | `podbox up [NAME] [--no-enter]` | **Today** |
| Down (stop; `--rm` removes) | `podbox down [NAME] [--rm]` | **Today** |
| Trust a project definition | `podbox trust [PATH]` / `--list` / `--revoke` | **Today** |
| Remove | `podbox remove NAME` | **Today** |

Project-origin definitions refuse acting commands with
`project_untrusted` (exit 2) until `podbox trust` records their risk
surface; clients should surface that code, not retry. Read-only
commands and `--dry-run` are unaffected.

Removal runs on definitions that fail validation (a validation error is
demoted to a warning); only structural breaks — unknown keys, a newer
schema — refuse, because guessing around those is not safe for a
destructive verb.

### Interactive commands

`enter`, `exec`, `edit`, `logs -f` and `init -i` need a terminal. A GUI client
should not embed one. Launch the user's own terminal and run the command in
it.

### Mutating commands in JSON mode

**Proposed:** `start`, `stop`, `create`, `build` and `export` accept
`--output json` and print the resulting state:

```json
{"ok": true, "name": "myenv", "status": "running"}
```

They never prompt when `--output json` or `--yes` is given.

## Exports

| Action | Command | Status |
|--------|---------|--------|
| Export an app | `podbox -C NAME export app ITEM` | **Today** |
| Export a command | `podbox -C NAME export bin ITEM` | **Today** |
| Remove everything exported | `podbox -C NAME export clean` | **Today** |
| List exportable items and what is exported | `podbox -C NAME export list --output json` | **Today** |
| Remove one item | `podbox -C NAME export remove app\|bin ITEM` | **Today** |

App export reads the `.desktop` file with `podman exec`, so the environment
must be running.

`export list` reports the union of declared (`[integration.export]`) items
and what is actually on the host:

```json
{"schema": 1,
 "apps": [{"id": "gedit", "name": "Text Editor (myenv)", "exported": true}],
 "bins": [{"name": "rg", "path": "/usr/bin/rg", "exported": true}]}
```

`name` is the desktop file's display name; `path` is the in-container
absolute path. Both are absent when they cannot be resolved (missing
export, stopped box), while `exported` tells the two states apart.

## Creating and configuring

`podbox create PROFILE --name NAME --yes` never prompts. **Today** Without
`--name`, `--yes` derives the container name from a raw image reference
instead of stopping with a suggestion.

`podbox config get KEY` prints one effective value (defaults and `extends`
applied): scalars print raw, tables and arrays print as JSON. **Today**

`podbox config set KEY VALUE` edits the file with `toml_edit`, so comments
and formatting survive. **Today** Values parse as TOML (`4`, `true`,
`["a"]`); anything else becomes a string. The edit is verified before it
lands — unknown keys and invalid values fail without touching the file.
Setting a key under `image.` reports that a rebuild is needed. Array
indices (`provision[0]`) are not addressable yet.

`podbox config validate --output json` returns the verdict with line
numbers. **Today**

```json
{"schema": 1, "valid": false,
 "errors": [{"field": "container.memory", "line": 12, "col": null,
             "message": "'bogus' is not a valid memory limit"}]}
```

Target the config with `-C NAME`, the active context, or `--config PATH`
(`KEY` is positional, so config subcommands take no positional `NAME`).

## Errors and exit codes

Exit codes are part of the contract. **Today**

| Code | Meaning |
|------|---------|
| 0 | Success |
| 1 | Any other error, including a `publish` run where one or more images failed (`publish_failed`) |
| 2 | Definition file missing or unreadable, including an explicit `--config` path that does not exist (`config_missing`), an untrusted project definition (`project_untrusted` — run `podbox trust`), an invalid build-context file name (`containerfile_name_invalid`), or an out-of-range option value (`invalid_option_value`) |
| 3 | Container or config not found (`container_missing`) |
| 4 | Build failure or inspect failure |
| 5 | podman not installed (`podman_missing`), or no registry probe tool for `publish` (`registry_probe_unavailable`) |
| 6 | Image pull or tag failure, or a `publish` registry probe or push failure (`registry_probe_failed`, `push_failed`) |
| 64 | Invalid name: a container, profile or snapshot tag that fails the name rule (`invalid_name`). Clap argument-parse errors still exit 2 |
| child's status | `enter`, `run`, `logs`: the child's own exit status, or 128+n for signal n (`child_exit`) |

`child_exit` has no fixed number: it is whatever the child exited with. These
commands take no `--output`, so there is no JSON envelope for it. Read the
exit status.

Data goes to stdout. Diagnostics go to stderr. A client should show stderr to
the user, and should not parse it.

In JSON mode, failures also print a structured error on stdout with the
same exit code. **Today** (except argument-parse errors, which Usage reports
on stderr with exit code 2):

```json
{"schema": 1, "error": {"code": "container_missing", "message": "No environment named 'dev'."}}
```

Codes are stable lowercase identifiers. Messages are for people: `message`
is the short one-line summary (not the whole error chain), and the envelope
gains additive fields — `"hint"` when the failure carries an actionable
next step, and `"detail"` (raw systemctl/podman stderr) only when the
command ran in the debug tier (`-v`, `--debug`, or `PODBOX_DEBUG=1`).
Clients must tolerate the extra fields and their absence.

Beyond podbox's own errors, recognised systemd/podman failures are
classified into these codes. Classification rides the existing exit codes
above (mostly `1`); it never remaps them:

| Code | Meaning |
|------|---------|
| `user_session_missing` | No systemd user session/bus available (e.g. SSH without a login session) |
| `unit_missing` | The systemd unit is not installed; reinstall with `podbox enable` |
| `unit_failed` | The unit's start job failed or hit its start limit; see `podbox logs` |
| `access_denied` | systemd/podman refused the operation (polkit/permission) |
| `image_unresolved` | A short image name did not resolve to a registry reference |
| `subuid_missing` | No subordinate UID/GID ranges configured (`newuidmap`/`subuid`) |
| `network_helper_missing` | `netavark`/`pasta` not found |
| `port_allocated` | A mapped host port is already in use |
| `disk_full` | No space left on device |
| `cgroup_v1_unsupported` | cgroup v1 is unsupported by this podman/systemd combination |
| `oci_runtime_failed` | The OCI runtime (e.g. `crun`) reported an error |

`container_missing` is reused for podman's `no such object` (inspect/start
of a missing container).

Two readers print their full JSON report and then fail only for the exit
status: `doctor` with failing checks (`checks_failed`) and `provision
status --check` with pending steps (`steps_pending`). Those print no second
envelope, so stdout stays a single JSON document — read the report.

## Staying up to date without polling

A client that wants live state has two options.

1. **Poll `list`.** Every 5 to 10 seconds is enough for a status indicator.
   Never run two overlapping polls of the same command. **Today**
2. **Subscribe: `podbox watch`.** **Today** Runs in the foreground and
   prints the current state once, then one compact JSON line per change:

   ```json
   {"schema": 1, "event": "status", "name": "myenv", "status": "running"}
   ```

   The client spawns it as a child process and stops it when it is done.
   Nothing runs in the background, so the no-daemon promise holds. Filter
   with a positional `NAME`, pace with `--interval SECONDS` (default 2),
   render human transitions with `--output text`. `--dry-run` prints the
   poll plan.

Builds can be slow. `podbox build --output ndjson` prints
progress events, ending with a `done` line. **Today** (`--dry-run` always
prints the human plan):

```json
{"schema": 1, "event": "step", "index": 2, "total": 3, "text": "Building image ..."}
{"schema": 1, "event": "done", "ok": true, "cached": false}
```

A failure terminates the stream with the compact error object instead of
`done`. A no-op rebuild ends immediately with `"cached": true`.

`podbox publish --output ndjson` streams the same way: one
`{"schema":1,"event":"image",...}` per planned image (never one per
platform), then a `done` line. The image event always carries
`key`, `ref`, `tags`, `pushed` and `skipped`; `digest` appears on pushed
images — the manifest-list digest when several platforms were published —
and on skipped images (the digest the remote already had); `first_push`
appears on pushed images and is `true` only when no image existed at the
ref before the run. A failed image carries `error` and `error_code` on
its event instead of a terminal error, so one bad image does not hide
the rest. Unknown fields are additive and ignorable, as everywhere.

## Version and capability checks

`podbox info --output json` needs no config and never fails for a missing
box. **Today**

```json
{"schema": 1, "podbox": "0.9.6", "build": "v0.9.6", "podman": "5.6.0", "features": ["export_list", "restart", "info_build"]}
```

`podbox` is a bare semver. `build` is the git-describe string and may carry
a commit count or `-dirty` suffix; show it for diagnostics, do not parse it
as semver. `podman` is null when podman is not installed. `features` is
additive: probe for the flags you need, tolerate unknown ones. New fields
and new commands never bump `schema`; only a breaking change does.

Every podbox-owned JSON payload carries `"schema": 1`. Clients should
refuse to run against a higher schema than they know.

`stats --output json` is enveloped like the other readers:
`{"schema": 1, "stats": [...], "samples": [...]}`. The `stats` key is
the historical podman-cast payload and keeps working for podman-sourced
data (podman field names inside it are informational, not contractual);
`samples` is the additive structured form, one object per box, read
from the box's cgroup with a podman fallback:

| Field | Meaning |
|-------|---------|
| `name` | Runtime name. |
| `cpu_percent` | CPU use over the command's own sampling window (percent of one core). |
| `memory_bytes` / `memory_limit_bytes` / `memory_peak_bytes` | Current use, limit (`null` = unlimited/unreadable), peak. |
| `pids` / `pids_max` | Process count and limit. |
| `oom_kills` | `memory.events` `oom_kill` count. |
| `nr_throttled` | `cpu.stat` throttled-period count. |
| `restarts` | systemd unit `NRestarts` (best-effort). |
| `uptime_s` | Seconds since the unit became active (best-effort). |
| `io_read_bytes` / `io_write_bytes` | `io.stat` sums over devices. |
| `cpu_pressure` / `memory_pressure` / `io_pressure` | PSI `some`/`full` averages, or `null`. |
| `source` | `cgroup`, `podman` (fallback), or `none`. |

Unreadable fields are `null`, never a failed read. `--output ndjson`
emits the same sample objects one per line (each enveloped with
`"schema": 1`); `--record FILE.ndjson` appends the bare sample objects
while the command runs and keeps nothing after it exits.

`debug --output json` is enveloped the same way (`{"schema": 1, ...}`);
`sections` and `redacted` are additive and section contents follow the
installed podman/systemd versions, so treat them as informational
evidence, not a stable schema beyond the envelope and the section
names listed above.

## Safety

- Validate environment and item names before passing them to any command.
- Treat all text from podbox and from container files as untrusted. Do not
  render it as markup.
- Time out reads after a few seconds and show a quiet error instead of
  freezing the interface.
- If `podbox` is not installed (exit code 5, or not found on `PATH`), do not
  retry on every poll. Check again when the user opens the client.

## Testing against the contract

podbox keeps golden JSON fixtures in `crates/podbox/tests/fixtures/golden/`
for every sandbox-runnable reader above, and `cargo test -p podbox-cli
--test golden` fails when an output shape changes. (`diff` is excluded: it
needs a running container.) Clients can copy these fixtures to build their
own tests without a running container. **Today**

## Checklist for maintainers

In priority order:

1. ~~Document this page's **Today** items and the `stats` shape.~~ Page written; `stats` documented as an enveloped reader.
2. ~~Extend `status --output json` with the optional fields.~~ Done.
3. ~~Add `export list --output json` and per-item removal.~~ Done.
4. ~~Add `restart`.~~ Done.
5. ~~Add `"schema": 1` to every JSON payload and the structured error format.~~ Done.
6. ~~Add `info`, `config get|set|validate`, and non-interactive `create`.~~ Done.
7. ~~Add `watch` and `build --output ndjson`.~~ Done.
8. ~~Add the golden fixtures.~~ Done.
