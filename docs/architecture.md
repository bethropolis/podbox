---
description: How podbox works — codegen pipeline, generated Containerfile and Quadlet units, host-guest socket protocol, UID mapping, and project structure.
---

# Architecture

## How It Works

A definition TOML is the single source of truth. Everything podbox generates —
Containerfiles, Quadlet systemd units, lock files, desktop entries — derives
from this one file. The user never writes a raw Containerfile or systemd unit
manually.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/how_it_works.svg">
    <img src="assets/how_it_works.svg" alt="How podbox Works" width="100%" style="max-width: 820px;">
  </picture>
</p>

## Codegen Pipeline

`podbox build` runs these steps in order. Each codegen step is a **pure function**:
data in, string out, no I/O. Orchestration (file writes, podman invocations) is
separate.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/codegen_pipeline.svg">
    <img src="assets/codegen_pipeline.svg" alt="Codegen Pipeline" width="100%" style="max-width: 820px;">
  </picture>
</p>

## Generated Containerfile

```dockerfile
FROM fedora:44

# [image.packages] — the package cache is a BuildKit cache mount, so a
# package-list change re-uses downloads instead of re-fetching them
RUN --mount=type=cache,target=/var/cache/dnf,sharing=locked --mount=type=cache,target=/var/cache/libdnf5,sharing=locked dnf install -y git gcc ripgrep

# [image.run] custom steps
RUN dnf clean all

# podbox integration layer — always last
COPY podbox-guest /usr/local/bin/podbox-guest
RUN chmod +x /usr/local/bin/podbox-guest

ENV PODBOX_CONTAINER=myenv
ENV PODBOX_HOST_VERSION=0.10.0
ENV LANG=en_US.UTF-8
ENTRYPOINT ["/usr/local/bin/podbox-guest", "--entry"]
CMD ["/usr/bin/fish"]
```

### Build Context Layout

```
~/.local/share/podbox/<name>/
├── Containerfile
├── podbox-guest          # static musl binary from host
```

## Generated Quadlet Files

Quadlet files (`.build`, `.container`) are written to
`~/.config/containers/systemd/`; the companion `.socket` and `-host.service`
units go to `~/.config/systemd/user/`:

### `myenv.build`

```ini
[Build]
ImageTag=localhost/podbox-myenv:latest
File=/home/user/.local/share/podbox/myenv/Containerfile
```

The `.build` unit makes `myenv.service` depend on the build. Images are only
rebuilt when the Containerfile changes.

### `myenv.socket`

```ini
[Unit]
Description=podbox host-guest socket — myenv

[Socket]
ListenStream=%t/podbox/myenv.sock
Service=myenv-host.service
SocketMode=0600
DirectoryMode=0700

[Install]
WantedBy=sockets.target
```

`%t` is systemd's specifier for `$XDG_RUNTIME_DIR`. The socket is created
before the container starts and persists across restarts.

### `myenv.container`

Key Quadlet settings (see [quadlet.md](quadlet.md) for full list):

| Setting | Value | Purpose |
|---------|-------|---------|
| `UserNS` | `keep-id` | Maps host UID/GID into container |
| `User` | `root` | Run as root (UID mapped via UserNS) |
| `SecurityLabelDisable` | `true` | Required for Wayland socket access |
| `NoNewPrivileges` | `true` | Block setuid escalation (sudo, su) |
| `RunInit` | `true` | catatonit as PID 1 (zombie reaping) |
| `StopTimeout` | `10` | Container stop grace period |
| `WorkingDir` | `/home/%u` | Default working directory |
| `Volume` | `<context>/.flatpak-info:/.flatpak-info:ro` | Sandbox detection marker (portals) |
| `Volume` | `%h/containers/<name>:/home/%u:Z` | Isolated home (never the host home) |
| `Volume` | Host terminfo database → `/usr/share/terminfo:ro` | Terminal capability definitions |
| `Volume` | `%t/podbox/<name>.sock:%t/podbox/<name>.sock` | Host-guest socket |
| `Environment` | `HOST_USER`, `HOST_UID`, `HOST_GID` | Host identity injected |
| `Environment` | `PATH=/run/podbox/bin:…` | Interceptor directory prepended |
| `Restart` | `on-failure` | Auto-restart on crash |

Volumes for Wayland, audio, D-Bus, XDG dirs, GPU devices, and theme/icon/font
sync are added conditionally based on the config.

## Host-Guest Socket Protocol

The guest daemon connects to a Unix socket on the host to bridge container
capabilities. Messages are length-prefixed JSON (see [protocol.md](protocol.md)
for the wire format).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/socket_protocol.svg">
    <img src="assets/socket_protocol.svg" alt="Host-Guest Socket Protocol" width="100%" style="max-width: 820px;">
  </picture>
</p>

## Guest Daemon (podbox-guest)

The guest binary is embedded into the host binary and baked into every image
the host builds. Release builds use a static musl guest; local
`scripts/install.sh` builds use the host target by default (add `--musl` to
match releases, needed for Alpine images without gcompat). Its behavior is
determined by `argv[0]`:

| Invoked as | Mode |
|-----------|------|
| `podbox-guest --entry` | Fork daemon, exec user shell/command |
| `podbox-guest --daemon` | Event loop, interceptor setup |
| `notify-send` (symlink) | Parse args, forward to daemon |
| `xdg-open` (symlink) | Parse args, forward to daemon |
| `podbox-clipboard` (symlink) | Read stdin / write stdout for clipboard |
| `host-exec` (symlink) | Execute command on host, relay output |

### Daemon startup sequence

1. Read `PODBOX_CONTAINER` env → derive socket paths
2. Create `/run/podbox/bin/` directory
3. Check version drift — compare `PODBOX_HOST_VERSION` against podbox-guest version
4. Connect to host socket (3 retries × 500ms)
5. Handshake: send capabilities, receive accepted list and idle timeout
6. Install interceptor symlinks in `/run/podbox/bin/` for accepted capabilities
7. Prepend `/run/podbox/bin` to `$PATH` via `/etc/profile.d/podbox.sh` and `/etc/fish/conf.d/podbox.fish`
8. Enter event loop (poll + pidfd-based, 0% CPU when idle, configurable idle timeout)

If the socket is absent at startup, the daemon logs a warning and exits cleanly.
The container continues running without integration — this is intentional.

### Idle shutdown sequence

Idle shutdown is guest-driven end to end (the host never probes; the
deprecated `check_idle` host message is unused):

```
guest daemon            host (podbox serve)              systemd
     |                        |                            |
  idle timer fires,           |                            |
  /proc scan + confirm        |                            |
  find no user processes      |                            |
     |--- IdleTimeout ------->|  (negotiated, timeout > 0) |
     |                        |--- systemctl stop name --->|
     |                        |    unit + container stop   |
     |  exits (Shutdown)      |                            |
     |                        |  socket-activated only:    |
     |                        |  SIGTERM to self           |
     |                        |  accept loop sees flag,    |
     |                        |  drops listener, joins     |
     |                        |  connection threads        |
     |                        |  run() returns -> exit 0   |--- next connection
     |                        |                            |    re-activates host
```

A manually bound host (not socket-activated) skips the self-termination
step and stays resident — it has no re-launch mechanism. The host signals
itself rather than exiting from the connection thread, so the accept loop
drains connections before the process ends.

## UID Mapping

`UserNS=keep-id` maps your host IDs to the same numbers inside the container:
host UID 1000 is UID 1000 again. `User=root` is separate — the entrypoint runs
as root to create the runtime account, then drops to it. Container root is
not your host user; it is an unprivileged subuid, so files written as root
inside the container are foreign-owned and unwritable by the runtime user.

The entrypoint reads the actual home owner, chmods the home to 755, and
repairs foreign-owned entries under it. Bind-mounted host directories are
never chowned, since their ownership belongs to the host. Podman-managed
volumes under the home are the exception: podbox owns them, so the sweep
descends into them and restores ownership to the runtime user.

## Runtime Flow (Full Sequence)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/runtime_flow.svg">
    <img src="assets/runtime_flow.svg" alt="Runtime Flow Sequence" width="100%" style="max-width: 820px;">
  </picture>
</p>

## Project Structure

```
podbox/
├── Cargo.toml                    # workspace root
├── crates/
│   ├── podbox/                   # host CLI (lib `podbox` + thin bin)
│   │   └── src/
│   │       ├── main.rs           # thin binary shim -> podbox::app::main_entry
│   │       ├── lib.rs / cli.rs   # library root; argument parsing
│   │       ├── app/              # entry, dispatch, config resolution, last-error
│   │       ├── codegen/          # pure string generators (Containerfile, Quadlet)
│   │       ├── commands/         # one module per subcommand (in the lib, behind `cli`)
│   │       ├── config/           # TOML parsing, types, validation, defaults
│   │       ├── compositor/       # Wayland firewall proxy
│   │       ├── export/           # .desktop + bin shim export
│   │       ├── quadlet_install/  # Quadlet file installation
│   │       ├── socket_host/      # host-side socket server
│   │       ├── systemd/          # systemctl wrappers
│   │       ├── wizard/           # interactive setup wizard
│   │       └── …                # podman, profiles, env, history, xdg, …
│   ├── podbox-guest/             # static musl sidecar (entry, daemon, interceptors)
│   ├── podbox-protocol/          # shared wire-format types
│   └── podbox-wasm/              # pure core compiled for the Studio
├── tests/                        # integration + unit tests
├── scripts/                      # install / uninstall
└── docs/                         # documentation
```

Per-file listings rot on every refactor — this one already did — so the
tree stops at directories. `find crates/<crate>/src -name '*.rs'` fills in
the rest. `main.rs` is a thin shim: CLI behaviour lives in the library
(`podbox::app` and `podbox::commands`, both behind the default `cli`
feature) so unit tests can reach it directly.

<details>
<summary>Contributor notes</summary>

- **Pure codegen:** `codegen::*` functions are pure — data in, string out.
- **X11 companion:** when `[integration].x11 = true`, codegen emits an optional
  host-side `xwayland-satellite` unit that connects to the same Wayland socket
  as native GUI applications and exposes an isolated X socket directory.
  No I/O, no env reads.
- **Boundary separation:** I/O lives in the thin modules (`commands/`,
  `build/`, `quadlet_install/`, `socket_host/`, `export/`, `systemd/`).
- **Visibility:** submodule internals are `pub(crate)`; the parent module
  re-exports the public surface.
- **musl static:** `podbox-guest` must stay statically linkable — no tokio,
  no openssl, nothing glibc-linked. `poll()` + pidfds.
- **TTY:** `shell` and `exec` use `CommandExt::exec()` to replace the
  process, never `spawn_interactive` — preserves readline, Ctrl+L, etc.
- **Single source of truth:** Containerfile, Quadlet units, lock files, and
  desktop entries all derive from one TOML definition.

</details>

## Provision Step States

Each `[[provision]]` step carries a persisted stamp (recipe hash +
outcome) under the container home, and `podbox provision status`
classifies every declared step from the stamps alone — readable with
the container stopped:

| State | Meaning |
|---|---|
| `pending` | No stamp for the step yet. |
| `running` | Stamp says the current recipe started; outcome not recorded. |
| `applied` | Stamp says the current recipe succeeded. |
| `failed` | Stamp says the current recipe failed. |
| `stale` | A stamp exists, but the recipe hash differs from the stamp's — any prior outcome. |
| `orphaned` | A stamp exists for a step no longer declared. |
| `unknown` | The stamp directory exists but cannot be read. |

Transitions while running a step:

```
                 Start            Succeed            Fail
pending/stale/failed/ ────────▶ running ────────▶ applied
applied (--force)                │
                                 └──────────────▶ failed

recipe edit (hash changes) ──▶ applied/running/failed classified stale
```

The run plan follows from the classification: `pending` and `stale`
run, `applied` is skipped (unless `--force` re-runs everything),
`orphaned` never runs, and `--step NAME` restricts to the named steps.
`applied_at` is the stored success time; editing `timeout` or
`on_failure` does not change the hash (they change how a step runs, not
what it produces), so it never makes a step stale.

## Exit Codes

| Code | Meaning |
|------|---------|
| 0 | Success |
| 1 | General error |
| 2 | Configuration error |
| 3 | Container missing |
| 4 | Build or inspect failure |
| 5 | Missing dependency (podman not found) |
| 6 | Pull or tag failure |
