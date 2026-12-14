---
description: podbox CLI reference — every command grouped by workflow, container name resolution, exit codes, JSON output, and shell completion.
---

# CLI reference

## Command groups

| Group | Commands |
|-------|----------|
| Get started | `create`, `init`, `profile` |
| Day to day | `enter` (alias `shell`), `exec`, `run`, `start`, `stop`, `restart`, `up`, `down`, `list` (alias `ls`), `status` |
| Project trust | `trust` |
| Change | `edit`, `config get`, `config set`, `config validate`, `build`, `enable`, `disable`, `update`, `rollback`, `pull`, `diff` |
| Inspect | `logs`, `inspect`, `stats`, `top`, `doctor`, `history`, `find-definition`, `info`, `watch`, `debug`, `events` |
| Copy / backup | `clone`, `snapshot`, `restore`, `export` |
| Remove | `remove` (alias `rm`) |
| Context | `use` |
| Dotfiles | `dotfiles sync`, `dotfiles status` |
| Provision | `provision sync`, `provision status` |
| Storage | `cache list`, `cache prune` |
| Publish | `publish` |

`serve`, `compositor`, and `internal-stdin-watchdog` are hidden systemd
plumbing — callable, but not for daily use.

## Help and examples

Every command page ends with runnable examples, including nested commands:

```bash
podbox create --help          # profiles, images, packages, imports
podbox profile export --help  # stdout or --output
podbox config set --help      # dotted keys and TOML values
```

The `__usage_spec__` KDL carries the same examples for documentation and
completion tooling.

## Interactive setup

`podbox init -i` walks through base profile/image, name, a setup
**posture** (`isolated` / `desktop` / `dev` / `custom` — a wizard-time
preset overlay, never a config key), shell and packages, then a section
menu (Container, Desktop, Network, Workflow, Hardware, Lifecycle) where
each section can be edited any number of times before Finish. Host
prompts that cannot apply (no Wayland session, no `/dev/dri`, no
`xdg-dbus-proxy`, no agent socket, …) are skipped with a `skipped:`
line, and a "This container CAN reach …" summary precedes the TOML
review. Profile values become the prompt defaults. Inside a git repo
the wizard first asks project (`.podbox.toml`, trust recorded) vs a
global profile; interrupted runs leave a resumable draft at
`~/.local/state/podbox/wizard-draft.toml`. Without a TTY the wizard
refuses — use the non-interactive forms below instead.

| `init` flag | What it does |
|------|--------------|
| `-i`, `--interactive` | Run the wizard (requires a TTY). |
| `--yes` | Non-interactive: write from the profile/`--base`/positional image (default `fedora:44`) without prompting. Queries an omitted `--name` from the base. |
| `--base <image>` | Flagged spelling of the positional image; both together must agree. |
| `--name <name>` | Container/profile name (validated like everywhere else). |
| `--posture <isolated\|desktop\|dev\|custom>` | Apply a posture overlay without prompting (also honoured by `--local`). |
| `--answers <FILE>` | Merge a config TOML fragment over the `--profile`/embedded base and write it without prompting (scalars override, lists union). |
| `--from-link <URL>` | Import a Studio share URL (`#c=` payload) as a named profile. |
| `--from-studio-hash <HASH>` | Same, from the bare `#c=` payload. |
| `--local` | Write `.podbox.toml` in the cwd instead of the profiles dir (honours `--yes`/`--posture`/`--answers`/`--from-*`). |
| `--ephemeral` | Print the generated config (or the would-be project file) without writing. |
| `--print-url` | Print the Studio share link instead of offering to open it. |

At the end the wizard offers the optional web Studio, defaulting to no. The
link carries the generated config in the same `#c=` share payload the Studio's
Share button produces, so the page opens preloaded. Add `--print-url` to print
the link without prompting, or answer no — the config is already written
either way.

`--ephemeral` builds and prints the config without writing it to disk. It is
meant for trying the wizard and the share link; nothing is persisted.

## Naming a container

Most commands resolve their target the same way:

1. an explicit `--config <PATH>`
2. positional `NAME`
3. `-C NAME`
4. `$PODBOX_CONTAINER`
5. active context (`podbox use`)
6. a project `.podbox.toml` enclosing the current directory
7. the single config in the config dir (an interactive choice when several exist, or a refusal for non-interactive runs)

Exceptions: `config get|set|validate` and the `export` subcommands take the
target only through `-C`, `$PODBOX_CONTAINER` or the active context because
their positionals are the key or item. `publish` takes image keys and reads
a manifest instead of one definition.

A leading name works podman-style too (`podbox exec myenv ls`), but only
for a known config with more arguments after it. Explicit `-C` always wins.

| Flag | What it does |
|------|--------------|
| `--here` (`enter`, `exec`) | Start in the container-side twin of your current dir. Only for already-mounted paths — otherwise the error tells you which mount to add. Never sneaks a mount into a running container. |
| `-e KEY=VALUE` (repeatable; `enter`, `exec`, `run`) | Override env. Host vars cross over only when `[container.env].forward` names them; explicit `-e` wins over both. |

Two settings have no per-command override:

- `network.offline = true` is container-wide and persistent.
- With `[lifecycle].auto_checkpoint = true`, `update` and `build --rebuild`
  tag the current image as `checkpoint-prev` first; `podbox rollback [NAME]`
  points the Quadlet back at it. Home dir and config untouched.

## Project definitions: `trust`, `up`, `down`

Bare commands inside a directory tree pick up its `.podbox.toml`
(precedence rung 6). Acting on a project file — building, starting,
entering, enabling, exporting, `up` — requires its risk surface to be
trusted (`podbox trust`, or choose *always* at the `[y]es/[a]lways/[n]o/[d]iff`
prompt); untrusted refusals are `project_untrusted` (exit 2).
Read-only commands and any `--dry-run` always work. `PODBOX_TRUST=all|none`
overrides prompting for CI (`all` records nothing).

```bash
podbox trust               # trust the enclosing project
podbox trust --list        # trusted paths + surface hashes
podbox trust --revoke      # withdraw trust
podbox up                  # build if stale -> start -> enter
podbox up --no-enter       # build + start only
podbox down                # stop
podbox down --rm           # stop + remove container and registry entry
podbox init --local        # scaffold .podbox.toml here (see docs/config.md)
```

`list`/`status` JSON gain an additive `"project": {"root","file","orphaned"}`
object on project rows only.

## Global flags and error verbosity

Errors render in tiers (stderr, never hidden by `--quiet`):

- **Default**: `Error: <summary>`, then `Hint: <hint>` when the failure has
  an actionable next step, then — only when raw detail was captured — one
  line `Details: re-run with --debug`.
- **Debug** (`-v`, `--debug`, or `PODBOX_DEBUG=1`): additionally prints the
  raw detail — the `Caused by:` anyhow chain, journal tail, or systemctl /
  podman stderr that the default tier hides.
- **Trace** (`-vv`): currently renders errors like the debug tier.

`--debug` is a global flag and an alias of `-v` for error reporting (it
also raises the log level to debug). Every failure also writes a redacted
debug log to `$XDG_STATE_HOME/podbox/last-error.log` (mode `0600`, capped
at 64 KiB) with the timestamp, podbox/podman versions, the failing command
name, and the full detail, whether or not `--debug` was given.

Raw `systemctl` / `podman` stderr is classified into stable error codes
(below) the same way `podbox`'s own errors are; the classification never
changes exit codes.

| Code | Meaning |
|------|---------|
| `user_session_missing` | No systemd user session/bus available (e.g. SSH without a login session); enable linger or re-login |
| `unit_missing` | The systemd unit is not installed; run `podbox enable` (or `podbox build` first) |
| `unit_failed` | The unit's start job failed / start limit hit; see `podbox logs` |
| `access_denied` | systemd/podman refused the operation (polkit/permission) |
| `image_unresolved` | A short image name did not resolve to a registry reference; use a fully-qualified name |
| `subuid_missing` | No subordinate UID/GID ranges configured (`newuidmap`/`subuid`) |
| `network_helper_missing` | `netavark`/`pasta` not found |
| `port_allocated` | A mapped host port is already in use |
| `disk_full` | No space left on device |
| `cgroup_v1_unsupported` | cgroup v1 is unsupported by this podman/systemd combination |
| `oci_runtime_failed` | The OCI runtime (e.g. `crun`) reported an error |

`container_missing` is also reused for a podman's `no such object` (inspect
of a missing container).

## Debugging and stats

`-v` (debug level) also prints an xtrace line per spawned child —
`+ podman inspect … (12 ms, exit 0)` — on stderr; secret-looking
`KEY=VALUE` arguments are redacted in that rendering. `PODBOX_TIMING=1`
additionally prints a small timing table on stderr at exit (total time,
child-spawn count and time). These are diagnostics: `--output json`
stdout stays a single JSON document.

`podbox debug [NAME]` collects a redacted evidence dump (doctor is
checks + fixes; debug is evidence). Sections, in order: `versions`,
`cgroup`, `subuid`, `config` (resolved TOML, origin, `extends` chain),
`units`, `state`, `inspect`, `socket`, `journal`, `exposure`, `env`,
`last-error`. Filter with `--only SECTION` / `--skip SECTION`
(repeatable or comma-separated).

```bash
podbox debug                        # human-readable sections
podbox debug dev --only versions,inspect
podbox debug dev --bundle podbox-debug.tar.gz   # redacted tar.gz bundle
podbox debug last                   # the captured last-error.log (12/E3)
podbox debug --output json          # schema 1 envelope, sections as fields
```

The bundle holds `debug.txt` (summary + what was redacted, also printed
to stderr) plus one text file per section and the generated unit files.
Secret values and the home path (`~`) are redacted; clipboard contents
are never collected. `--no-redact-paths` keeps home paths verbatim.
`podbox exec NAME -- podbox-guest --diagnose` prints the guest-side
handshake/caps, interceptor symlinks, `/run/podbox/path`, and daemon
processes.

`podbox events [-f|--follow] [--since WHEN]` shows the host socket
server's audit events from the journal (`journalctl --user -t
podbox-host -o json`): one event per completed guest request with
`container`, `cap`, `action`, `outcome`, `ms`, and — for host-exec —
the command name only. Payloads are never logged.

`podbox stats [NAME]` samples resources from each box's cgroup v2
directory (plain filesystem reads; no podman fork, with a `podman
stats` fallback per box when no cgroup is readable). With no name it
shows every managed box. `--watch` refreshes in place (json/ndjson
emit one sample per line per tick), `--interval 1s|500ms|2` paces it
(default `1s`), `--output ndjson` streams one sample per line, and
`--record FILE.ndjson` appends samples only while the command runs:

```bash
podbox stats                        # one-shot table, all boxes
podbox stats dev --watch --interval 500ms
podbox stats --output ndjson        # one structured sample per line
podbox stats dev --record samples.ndjson --watch
podbox top dev                      # podman top passthrough
podbox list --stats                 # usage column for running boxes
```

`stats --output json` (one-shot) keeps the legacy
`{"schema": 1, "stats": <podman's raw JSON>}` payload and adds a
structured `"samples"` array beside it; fields that cannot be read are
`null`. Exit codes are unchanged by all of the above.

## Exit codes

| Code | Meaning |
|------|---------|
| 0 | success |
| 1 | anything else, including a `publish` run where one or more images failed (`publish_failed`) |
| 2 | definition file missing / unreadable: includes `find-definition NAME` miss, an explicit `--config PATH` that does not exist (`config_missing`), a project definition that is not trusted yet (`project_untrusted`), an invalid build-context file name (`containerfile_name_invalid`), and an out-of-range option value (`invalid_option_value`) |
| 3 | container/config not found for the requested operation (`container_missing`) |
| 4 | build failure or podman inspect failure |
| 5 | podman not installed, or no registry probe tool for `publish` (`registry_probe_unavailable`) |
| 6 | image pull/tag failure, or a `publish` registry probe/push failure |
| 64 | invalid name: a container, profile or snapshot tag that fails the name rule (`invalid_name`). Clap argument-parse errors still exit 2 |
| child's status | `enter`, `run` and `logs` exit with the child process's own status; 128+n when it was killed by signal n. No JSON envelope (these take no `--output`) |

A missing `--config` never falls back to a default box. Destructive commands
stop before touching anything.

Exit codes are unchanged by error classification: the codes above ride the
existing failure paths (unit start / daemon-reload failures exit `1` as
before; `container_missing` still exits `3` and missing podman still
exits `5`).

Under `--dry-run`, planned actions print as `would: …` lines on **stderr**, so
`--output json` keeps stdout a single JSON document. `export` (except
`export list`) refuses rather than acting because it writes host files
directly.

## JSON output

Read commands take `--output json` and print nothing else on stdout:

- `list`: `{"containers": [{"name","status","autostart","active"}]}`
- `status`: `{"name","status","installed"}`
- `snapshot list`: `{"snapshots": [{"tag","created","image"}]}`
- `history`: `{"history": [{"timestamp","name","action","detail"}]}`
- `stats`: `{"stats": [...], "samples": [...]}` (podman's JSON rows under
  the legacy `stats` key, plus the additive structured `samples`; see
  [Debugging and stats](#debugging-and-stats))
- `debug`: `{"name": ..., "sections": {...}, "redacted": [...]}` (see
  [Debugging and stats](#debugging-and-stats))
- `publish`: `{"ok":true,"images":[...],"pushed":N,"skipped":N,"failed":N}` (`--output json`)
  or one compact `{"event":"image",...}` per line plus `{"event":"done",...}` (`--output ndjson`).
  One image event per planned image carries `key`, `ref`, `tags` (bare tag
  names), `pushed` and `skipped`; `digest` is present on pushed images (the
  manifest-list digest for multi-platform pushes) and on skipped images
  (the digest the remote already had), and `first_push` is present on
  pushed images (`true` when nothing existed at the ref before this run).
  Multi-platform pushes add a `platforms` array; per-image failures carry
  `error`/`error_code` on the same event.

Status values: `running | stopped | failed | unbuilt`. `installed` says
whether Quadlet files exist for an unbuilt container.

## History

Lifecycle commands log to `~/.local/state/podbox/history.log` on success.
Best-effort — logging never fails the command.

```bash
podbox history              # newest first, all containers (default 25)
podbox history myenv        # one container
podbox history --limit 0    # no limit; --output json for scripting
```

Recorded: `create`, `build`, `enable`, `disable`, `start`, `stop`,
`update`, `remove`, `recover`.

## Shell completion

```bash
podbox completions bash > ~/.local/share/bash-completion/completions/podbox
podbox completions zsh  > "${fpath[1]}/_podbox"
podbox completions fish > ~/.config/fish/completions/podbox.fish
```

Names complete after explicit name-taking subcommands and as `-C` values,
for **bash**, **zsh**, and **fish**. `exec` and `run` keep executable
completion for their first positional. No configs, no candidates —
completion never errors.

<details>
<summary>Fish abbreviations</summary>

`podbox completions fish --abbrs` appends opt-in `abbr` shorthand (fish
only — ignored for bash/zsh):

```fish
podbox completions fish --abbrs | source
```

| Token | Expands to | | Token | Expands to |
|-------|------------|--|-------|------------|
| `pb`  | `podbox`   | | `pbs` | `podbox start` |
| `pbb` | `podbox build` | | `pbt` | `podbox stop` |
| `pbc` | `podbox create` | | `pbu` | `podbox update` |
| `pbd` | `podbox doctor` | | `pbv` | `podbox status` |
| `pbe` | `podbox enter` | | `pbx` | `podbox exec --` |
| `pbl` | `podbox list` | | `pbr` | `podbox recover` |

</details>
