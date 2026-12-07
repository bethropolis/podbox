---
description: podbox CLI reference — every command grouped by workflow, container name resolution, exit codes, JSON output, and shell completion.
---

# CLI reference

## Command groups

| Group | Commands |
|-------|----------|
| Get started | `create`, `init`, `profile` |
| Day to day | `enter` (alias `shell`), `exec`, `run`, `start`, `stop`, `restart`, `list` (alias `ls`), `status` |
| Change | `edit`, `config get`, `config set`, `config validate`, `build`, `enable`, `disable`, `update`, `rollback`, `pull`, `diff` |
| Inspect | `logs`, `inspect`, `stats`, `doctor`, `history`, `find-definition`, `info`, `watch` |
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

`podbox init -i` walks through the container, desktop integration, network,
workflow options (host-exec allowlist, shared caches, forwarded env, exports),
hardware passthrough, and lifecycle. Profile values become the prompt
defaults; declining "Customize" keeps a named profile untouched.

At the end the wizard offers the optional web Studio, defaulting to no. The
link carries the generated config in the same `#c=` share payload the Studio's
Share button produces, so the page opens preloaded. Add `--print-url` to print
the link without prompting, or answer no — the config is already written
either way.

`--ephemeral` builds and prints the config without writing it to disk. It is
meant for trying the wizard and the share link; nothing is persisted.

## Naming a container

Most commands resolve their target the same way:

1. positional `NAME`
2. `-C NAME`
3. `$PODBOX_CONTAINER`
4. active context (`podbox use`)
5. single config in the config dir / local `.podbox.toml`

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

## Exit codes

| Code | Meaning |
|------|---------|
| 0 | success |
| 1 | anything else, including a `publish` run where one or more images failed (`publish_failed`) |
| 2 | definition file missing / unreadable: includes `find-definition NAME` miss, an explicit `--config PATH` that does not exist (`config_missing`), an invalid build-context file name (`containerfile_name_invalid`), and an out-of-range option value (`invalid_option_value`) |
| 3 | container/config not found for the requested operation (`container_missing`) |
| 4 | build failure or podman inspect failure |
| 5 | podman not installed, or no registry probe tool for `publish` (`registry_probe_unavailable`) |
| 6 | image pull/tag failure, or a `publish` registry probe/push failure |
| 64 | invalid name: a container, profile or snapshot tag that fails the name rule (`invalid_name`). Clap argument-parse errors still exit 2 |
| child's status | `enter`, `run` and `logs` exit with the child process's own status; 128+n when it was killed by signal n. No JSON envelope (these take no `--output`) |

A missing `--config` never falls back to a default box. Destructive commands
stop before touching anything.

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
- `stats`: `{"stats": [...]}` (podman's JSON rows, enveloped)
- `publish`: `{"ok":true,"images":[...],"pushed":N,"skipped":N,"failed":N}` (`--output json`)
  or one compact `{"event":"image",...}` per line plus `{"event":"done",...}` (`--output ndjson`).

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
