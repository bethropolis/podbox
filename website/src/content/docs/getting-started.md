---
description: Get started with podbox — prebuilt profiles, custom builds, and daily usage.
---

# Getting Started

## Installation

```bash
curl -fsSL https://bethropolis.github.io/podbox/install.sh | sh
```

<details>
<summary>Other install options</summary>

**mise**

```bash
# Install as a mise tool (Linux only)
mise use -g github:bethropolis/podbox
```

**Homebrew**

```bash
# Homebrew (Linux only)
brew install bethropolis/homebrew-tap/podbox
```

**Arch Linux**, via AUR

```bash
# Arch Linux, via AUR (binary, fast)
paru -S podbox-bin

# ...or build from source
paru -S podbox
```

**From crates.io** (supports prebuilt images only)

```bash
# From crates.io (supports prebuilt images only)
cargo install podbox-cli
```

**Source install** (builds CLI and guest daemon)

```bash
# Source install (builds CLI & guest daemon)
git clone https://github.com/bethropolis/podbox
cd podbox && scripts/install.sh   # installs to ~/.local/bin
```

The local script builds a fast, dynamically linked guest by default. Add
`--musl` to embed the static guest used by releases, which is slower but
needed when testing Alpine/musl containers.

The crates.io build supports prebuilt images only. Custom image builds need a full source build.

</details>

## Before you start

podbox needs three things:

- **Podman 5.5 or newer.** Use 5.6+ if you want SSH agent passthrough.
- **A systemd user session.** podbox hands the container lifecycle to systemd.
- **Linux with a Wayland compositor.** X11 apps still work through Xwayland.

Optionally, install `xdg-dbus-proxy` to get filtered D-Bus access instead of an open session bus.

For X11 applications, also install the host dependencies `xwayland-satellite`
and `Xwayland`. Enable them per container with `integration.x11 = true`.

If any of that is missing, `podbox doctor` will tell you.

## Two Ways to Create a Container

podbox supports two workflows depending on how much control you need:

| Method | Use case | How it works |
|--------|----------|-------------|
| **Prebuilt** | Trying things out, gaming | Pull a ready-made image. Everything is baked in — just create and enter. |
| **Custom** | Your own packages and setup | Start from a distro image and declare the rest in TOML. podbox generates the build. |

## Prebuilt (Quick Start)

Prebuilt profiles come with Wayland, audio, GPU, and common packages ready to go.
They're the fastest way to get a working container.

### Available profiles

| Profile | Base | Use case |
|---------|------|----------|
| `cachy` | CachyOS (Arch-based) | Gaming, general purpose |
| `fedora` | Fedora | Development, general purpose |
| `dev` | Fedora | Development tooling, focused toolset |

Run `podbox profile list` to see the full list.

### Non-interactive

```bash
# Create a gaming-ready container
podbox create cachy

# Or a Fedora-based one with a custom name
podbox create fedora --name dev
```

### Interactive

```bash
# Launch the wizard and pick a profile
podbox init -i

# After the wizard finishes, create the container
podbox create dev
```

The wizard walks: base image/profile → name → **posture** → shell and
packages → sections on demand, and ends with a *reach summary* ("This
container CAN reach: …") before the TOML review. Prompts that cannot
apply on your host (no Wayland session, no `/dev/dri`, no
`xdg-dbus-proxy`, …) are skipped with a one-line `skipped:` note instead
of being asked. Risky choices (D-Bus, host-exec, agent sockets) carry a
dim consequence line, and isolation-reducing menu rows are marked `!`.

**Postures** pre-answer the integration surface in one choice (posture
is a wizard-time preset, never a config key):

| Posture | What it sets |
|---------|--------------|
| `isolated` | Wayland, X11, audio, GPU, D-Bus, clipboard, agents, host-exec, XDG dirs, hardware — all off |
| `desktop` | Wayland, audio, GPU auto, notifications, clipboard, xdg-open, theme/icon/font sync, shared XDG dirs |
| `dev` | Desktop plus D-Bus, ssh/gpg agents, git identity, shared caches (cargo/npm/pip/uv), host-exec presets (git, podman, make) |
| `custom` | No overlay; walk every section yourself |

The web Studio's Presets menu offers the same postures (applied to your
current configuration) from the same definitions.

After the posture you get a **section menu** — Container, Desktop,
Network, Workflow, Hardware, Lifecycle — pick any section to edit it
(repeat freely), or **Finish**. Picking `custom` starts at the Container
basics straight-line and still lands in the same menu. Interrupted runs
save a draft to `~/.local/state/podbox/wizard-draft.toml` (mode 0600);
the next `podbox init -i` offers to resume it. After the write confirm
the wizard can also create the container right away.

Inside a git repository the first question is project vs global:
**Project** writes `.podbox.toml` in the repository root (name derived
from the directory, `[project] mount = "same-path"`, trust recorded for
the file you just authored); **Global** writes a normal profile.

Non-interactive twins of the wizard (CI, scripts, the Studio's "copy
command"):

```bash
podbox init --yes --base fedora:44 --name dev --posture desktop
podbox init --yes --profile cachy --name game --posture isolated
podbox init --answers ./answers.toml --name dev   # config fragment, merged over the base
podbox init --from-link 'https://…/studio/#c=…'   # import a shared Studio config
podbox init --from-studio-hash '…'                # bare #c= payload instead of a URL
```

`--answers` takes a podbox config TOML fragment — the same tables as a
profile file — merged over the `--profile` (or embedded) base: scalars
override, lists union. Set `container.name` in it or pass `--name`.

```toml
# answers.toml
[container]
name = "dev"
memory = "8g"

[integration]
ssh_agent = true
git_identity = true
```

`--print-url` prints the optional web Studio link instead of offering to
open it. The link carries the generated config, so the Studio opens preloaded.
`--ephemeral` prints the config without writing it to disk, which is handy for
trying the wizard. The Studio hand-off is best-effort and never affects the
written config.

### Verify it works

```bash
# List all podbox containers
podbox list

# Check status
podbox status cachy

# Run diagnostics
podbox doctor
```

### What happens

1. `podbox init` creates a config file at `~/.config/podbox/profiles/<name>.toml`
2. `podbox create` pulls the prebuilt image, writes Quadlet systemd files, and starts the container
3. The guest daemon (`podbox-guest`) starts inside and connects to the host for notifications, clipboard, and URI forwarding
4. The container is running and ready — `podbox enter <name>` drops you into a shell

## Custom (Build from Base)

Build a container from a plain distro image with your own packages, shell, and configuration.

### Non-interactive

```bash
# Create a config from a base image
podbox init fedora:44 --name myenv

# Build the image, enable Quadlet, and start
podbox create myenv

# Jump in
podbox enter myenv
```

Or in one step with `create`:

```bash
# podbox create works with any OCI image reference
podbox create myenv
podbox create ubuntu:26.04 --name dev
```

### Interactive

```bash
# Launch the interactive wizard
podbox init -i

# Select "Custom (from scratch)" at the top of the list
# Choose: base image, packages to install, extra RUN commands
# Review: desktop integration, network, workflow, hardware, lifecycle

# Build and start
podbox create myenv
```

### Container naming

When `podbox init <image>` is called without `--name`, the container name is derived from the image tag:

| Image ref | Container name |
|-----------|---------------|
| `fedora:44` | `fedora-44` |
| `fedora:latest` | `fedora` |
| `ubuntu:26.04` | `ubuntu-26-04` |
| `ghcr.io/user/img:v1` | `img-v1` |

This avoids name conflicts when creating containers from different tags of the same base image. Use `--name` to override explicitly.

### Custom config example

```toml
# ~/.config/podbox/myenv.toml
[image]
base = "fedora:44"
name = "myenv"

[image.packages]
install = ["git", "neovim", "gcc", "ripgrep"]

[container]
name = "myenv"
home = "~/containers/myenv"
shell = "/bin/bash"

[integration]
wayland = true
audio = true
gpu = "auto"

[integration.xdg_dirs]
documents = true
downloads = true
projects = true
```

!!! tip ""
    Empty or default sections (`[lifecycle]`, `[dbus]`, `[container.env]`, etc.) are omitted automatically — the generated TOML stays concise.

### Inspect what was generated

```bash
# View the resolved TOML config
podbox inspect myenv --toml

# View the generated Quadlet systemd units
podbox inspect myenv --quadlet

# View the computed environment
podbox inspect myenv --env
```

### Check for drift

After installing packages manually inside the container, see what differs from your config:

```bash
podbox diff myenv
```

Use `--apply` to update the config TOML's install list to match the running container:

```bash
podbox diff myenv --apply
```

### What happens

1. `podbox init` creates a config file at `~/.config/podbox/profiles/<name>.toml`
2. `podbox build` auto-generates a Containerfile from the config, copies in the guest binary (`podbox-guest`), and runs `podman build`
3. `podbox enable` writes Quadlet files (`<name>.container`, `<name>.build`) to `~/.config/containers/systemd/` and custom units (`<name>.socket`, `<name>-host.service`) to `~/.config/systemd/user/`
4. `podbox start` starts the container — the guest daemon connects to the host socket
5. `podbox enter <name>` opens an interactive shell

## Daily Usage

### Active context

Set a default container so bare commands "just work":

```bash
# Set myenv as the active context
podbox use myenv

# All commands now target myenv
podbox status
podbox logs
podbox exec -- htop
```

To target a different container, pass the name explicitly:

```bash
podbox status fedora
podbox enter fedora
```

### Open a shell

```bash
podbox enter myenv
podbox shell myenv
```

Both work. `shell` is an alias for `enter`.

### Run commands

```bash
# Run interactively inside the container
podbox exec -- htop
podbox exec -- cargo build

# Run as root
podbox exec --root -- apt update

# Launch a GUI app (detached)
podbox run firefox
podbox run gedit ~/notes.txt
```

### Export to host

Make container apps and binaries available on the host:

```bash
# Add Firefox to your host launcher
podbox export app firefox

# Make ripgrep available as a host command
podbox export bin rg

# Remove all exports for the current container
podbox export clean
```

!!! tip ""
    Exported `.desktop` files go to `~/.local/share/applications/` and binary shims to `~/.local/bin/`.

### Resource usage

```bash
# Show real-time resource usage
podbox stats

# Single snapshot, no streaming
podbox stats --no-stream

# JSON output for scripting
podbox stats --output json
```

### Snapshots

Commit the current container state and roll back if needed:

```bash
# Tag the current state (defaults to timestamp tag)
podbox snapshot create myenv

# Tag with a custom name
podbox snapshot create myenv --tag before-upgrade

# List snapshots
podbox snapshot list myenv

# Restore to a previous state (tag first, then name)
podbox restore before-upgrade myenv
```

### Path translation

Find the equivalent path between host and container:

```bash
# Host → container
podbox translate-path --to-container ~/Projects/myapp

# Container → host
podbox translate-path --to-host /home/user/Projects/myapp
```

### Troubleshoot

```bash
# Run diagnostics
podbox doctor

# Auto-fix common issues (Wayland socket ownership, etc.)
podbox doctor --fix

# Non-interactive: accept every fix
podbox doctor --fix --yes
```

## Lifecycle Management

### Understanding the chain

podbox uses four stages:

```bash
podbox build    # Build the container image from the TOML config
podbox enable   # Write Quadlet systemd files (~/.config/containers/systemd/)
podbox start    # Start the container
podbox enter    # Open a shell
```

`podbox create` runs all of these in one command.

### Preview without side effects

```bash
# See what would happen without executing anything
podbox build --dry-run
podbox enable --dry-run
```

### Quadlet persistence

When Quadlet is enabled (`[lifecycle] quadlet = true`), systemd manages the
container:

- It starts automatically on login (`WantedBy=default.target`)
- It restarts on crash (`Restart=on-failure`)
- The socket is created before the container and persists across restarts

### Start and stop

```bash
# Start
podbox start myenv

# Stop (container stays, can be started again)
podbox stop myenv

# Disable and remove Quadlet files
podbox disable myenv

# Force-disable without loading the config
podbox disable myenv --force
```

### Remove

```bash
# Remove the container only (config stays)
podbox remove myenv

# Remove container and home directory
podbox remove myenv --home

# Force-remove without confirmation
podbox remove myenv --home --force

# Also delete the TOML config file
podbox remove myenv --remove-config

# Clean up orphaned/failed containers
podbox remove --stale
```

### Update and rebuild

```bash
# Rebuild the image (picks up config changes automatically)
podbox build

# Force a full rebuild from scratch
podbox build --rebuild

# Pull latest image and restart (prebuilt containers)
podbox update myenv

# Pull without restarting
podbox update myenv --no-restart
```

### Edit config interactively

```bash
# Open the config in your editor
podbox edit myenv

# After saving, rebuild if the image config changed
podbox edit myenv --rebuild
```

## Commands at a Glance

### Profiles

| Command | Description |
|---------|-------------|
| `podbox profile list` | List all available profiles (bundled + system + custom, with origin) |
| `podbox profile show <name>` | Show the TOML configuration of a profile |
| `podbox profile export <name>` | Print a profile's TOML (`--output <file>` to write it) |
| `podbox profile import <file>` | Install a TOML file into profiles/ (`--name`, `--force`) |

Your own `profiles/<name>.toml` always wins over a bundled profile of the
same name, so `podbox create dev` builds your file — never the template.

Organizations can ship profiles in `/etc/podbox/profiles/*.toml` (root-owned,
admin-managed). Precedence is **user → system → bundled**: a system profile
shadows a bundled one of the same name, and your own copy still wins over
both. `PODBOX_SYSTEM_PROFILES_DIR` overrides the system directory (staged
fleet profiles, portable installs, tests). `podbox profile list` shows each
profile's origin (`builtin`, `system`, or `user`).

To inherit from a layer you shadowed, extend it by prefix:
`builtin:<name>` (e.g. `extends = "builtin:dev"`) forces the shipped
template and `system:<name>` forces the system profile; plain
`profile:<name>` resolves in the normal user → system → bundled order and
would resolve back to your own file (circular) if that is the shadowing
copy.

### Creating and building

| Command | Description |
|---------|-------------|
| `podbox init` | Scaffold a config from the default base image (`fedora:44`) |
| `podbox profile list` | List available profiles (bundled + custom) |
| `podbox init <image>` | Scaffold a custom config from a base image |
| `podbox init -i` | Interactive wizard (custom or profile) |
| `podbox init -i --print-url` | Wizard, then print the preloaded web Studio link |
| `podbox init -i --ephemeral` | Run the wizard without writing a config |
| `podbox init --profile <name>` | Scaffold from a prebuilt profile |
| `podbox init --yes --posture dev --name dev` | Non-interactive: write a config from the defaults plus a posture overlay |
| `podbox init --answers <file> --name dev` | Non-interactive: write a config-fragment overlay over the base |
| `podbox init --from-link <url>` | Import a Studio share link as a named profile |
| `podbox create <name>` | Init → build → enable → start in one step (on-disk config wins over bundled profile) |
| `podbox create <image> --name <n>` | Pull + create config + enable + start |
| `podbox create --import <file>` | Install a TOML file into profiles/ and create from it |
| `podbox create --edit <name>` | Open the config in your editor first, then create from what you saved |
| `podbox build [<name>]` | Build or rebuild the container image |
| `podbox pull [<image>]` | Pull a prebuilt image without building (target via `-C`/active context) |

### Running and entering

| Command | Description |
|---------|-------------|
| `podbox enter [<name>]` | Enter a running container (auto-starts) |
| `podbox shell [<name>]` | Open an interactive shell |
| `podbox exec -- <cmd>` | Execute a command |
| `podbox run <app>` | Launch a GUI app (detached) |

### Managing state

| Command | Description |
|---------|-------------|
| `podbox enable [<name>]` | Install Quadlet systemd files |
| `podbox disable [<name>] [--force]` | Remove Quadlet files |
| `podbox start [<name>]` | Start the container |
| `podbox stop [<name>]` | Stop the container |
| `podbox remove [<name>] [--home]` | Remove the container (and home with `--home`) |
| `podbox remove --stale` | Clean up orphaned/failed containers |
| `podbox snapshot create [<name>] [--tag <t>]` | Commit container state as an OCI image |
| `podbox snapshot list [<name>]` | List snapshots for a container |
| `podbox snapshot prune [<name>] [--keep N] [--yes]` | Delete old snapshots after confirmation |
| `podbox restore <tag> [<name>]` | Roll back to a previous snapshot |
| `podbox rollback [<name>]` | Restore the image captured before the last update or rebuild |
| `podbox clone <src> <dst>` | Copy a config for a variant |
| `podbox update [<name>]` | Pull latest image and restart |

### Exporting

| Command | Description |
|---------|-------------|
| `podbox export app <name>` | Export a `.desktop` file to the host launcher |
| `podbox export bin <name>` | Create a binary shim in `~/.local/bin` |
| `podbox export clean` | Remove all exported shims and `.desktop` files |

### Diagnostics and utilities

| Command | Description |
|---------|-------------|
| `podbox status [<name>]` | Show container state |
| `podbox logs [<name>] [-f] [--since <time>]` | Show container logs |
| `podbox stats [<name>]` | Show resource usage |
| `podbox diff [<name>]` | Compare installed packages against config |
| `podbox doctor [--fix]` | Diagnose and fix common issues |
| `podbox use [<name>] [--clear]` | Set or show the active context |
| `podbox find-definition [<name>]` | Print path to the matching config TOML |
| `podbox list` | List all podbox-managed containers |
| `podbox inspect [<name>]` | Show resolved config, Quadlet, or environment |
| `podbox edit [<name>]` | Open the config in your editor |
| `podbox translate-path --to-container <path>` | Translate a host path to container path |
| `podbox translate-path --to-host <path>` | Translate a container path to host path |
| `podbox completions <shell>` | Generate shell completions |
| `podbox dotfiles sync [<name>]` | Update dotfiles and rerun their install command |
| `podbox dotfiles status [<name>]` | Show dotfiles provisioning state |
| `podbox provision sync [<name>]` | Run incomplete provisioning steps |
| `podbox provision status [<name>]` | Show the state of each provisioning step |

### Publishing

| Command | Description |
|---------|-------------|
| `podbox publish [<key>...]` | Build definitions from `images.toml` (or `envs/*.toml` / `podbox.toml`) into prebuilt OCI images and optionally push them with `--push` (GHCR by default). Skips images whose inputs haven't changed. Supports `--manifest`, `--dir`, `--registry`, `--containerfile`, `--push`/`--no-push`, `--force`, `--list`, `--dry-run`, `--engine buildx|podman`, `--ci github`, and `--output text|json|ndjson`. |

Most commands support `--dry-run` to preview without side effects.
`export` (except `export list`) refuses because it writes host files
directly.

`podbox publish` resolves base image digests by reading the registry: install
`skopeo` (tested with 1.24.1; `--config` must accept tag and digest refs) or
use `podman`, which is the fallback. With neither probe tool installed it
exits 5 (`registry_probe_unavailable`); a probe failure other than a missing
image exits 6 (`registry_probe_failed`).

Publish manifests may declare `linux/amd64` and/or `linux/arm64` platforms.
Each platform build bakes the matching-architecture guest binary, selected
from the guests embedded in the `podbox` binary at compile time
(`PODBOX_GUEST_ARCHES`); publishing for an architecture that was not
embedded fails before building with the embedded architectures listed.

When a push publishes more than one platform, each platform image is
pushed first and its digest captured, then `podbox publish` assembles an
OCI manifest list referencing every platform digest and pushes it for
each tag (`podman manifest create`/`podman manifest push`, or
`docker buildx imagetools create` with the buildx engine) — so every tag
resolves to the multi-platform list, not whichever platform built last.
`--no-push` builds keep building per platform without creating a list,
and a single-platform push is unchanged. The per-image event still
arrives once per image: its `digest` is the manifest-list digest and an
additive `platforms` field lists the platforms it covers.

#### Build context file name

`podbox publish` writes the generated Containerfile into a temporary build
context and passes it to the engine with an explicit `--file`, so neither
`podman build` nor `docker buildx build` relies on its default. The name is
configurable, resolved in this order (first match wins):

| Priority | Source | Scope |
|---|---|---|
| 1 | `podbox publish --containerfile <NAME>` | every image |
| 2 | `[images.<key>] containerfile = "<NAME>"` | one image |
| 3 | top-level `containerfile = "<NAME>"` in `images.toml` | every image |
| 4 | default `Containerfile` | — |

```toml
# images.toml
containerfile = "Dockerfile"

[images.dev]
config = "envs/dev.toml"
containerfile = "Dockerfile.custom"
```

A name must be a single path component using only letters, digits, `.`, `_`,
`+` or `-` (at most 128 bytes). An invalid name fails with
`containerfile_name_invalid` before any registry probe or build.

## Next Steps

- [Configuration Reference](config.md) — all TOML keys, defaults, and examples
- [Home Setup](setup.md) — dotfiles and one-shot provisioning steps
- [Architecture Overview](architecture.md) — how podbox works end-to-end
- [Desktop Integration](export.md) — exporting apps and binaries
- [Troubleshooting Guide](troubleshooting.md) — common issues and fixes
