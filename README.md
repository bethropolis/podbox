<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/podbox-logo.svg">
    <img src="docs/assets/podbox-logo.svg" alt="podbox">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/bethropolis/podbox/releases"><img src="https://img.shields.io/github/v/tag/bethropolis/podbox?label=Version&style=for-the-badge&logo=github&color=b4befe&labelColor=181825&logoColor=cdd6f4" alt="Version"></a>
  <a href="https://github.com/bethropolis/podbox/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/bethropolis/podbox/ci.yml?label=CI&style=for-the-badge&logo=githubactions&color=b4befe&labelColor=181825&logoColor=cdd6f4" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-cba6f7?style=for-the-badge&logo=opensourceinitiative&labelColor=181825&logoColor=cdd6f4" alt="License"></a>
  <img src="https://img.shields.io/badge/Platform-Linux-89b4fa?style=for-the-badge&logo=linux&labelColor=181825&logoColor=cdd6f4" alt="Platform">
</p>

<p align="center">
  <em>Define once. Run on Linux. No host daemon.</em>
</p>

podbox is a declarative container environment manager for Linux. You write a TOML file, podbox turns it into an OCI image and a set of systemd Quadlet units, and from then on systemd owns the lifecycle: autostart, restart, socket activation, all of it. No background service of podbox's own running on your machine.

Think distrobox, but the environment is a file you can commit to git instead of a sequence of flags you ran once and forgot.

## What it does

Each environment is one TOML file: image, packages, config, and how it should run. `podbox build` turns that into an OCI image and the matching systemd Quadlet units, nothing hand-edited.

The container gets its own home directory by default. Extra folders, devices, GPU, and the Wayland socket are all opt-in. Notifications, clipboard, opening links, and running a command on the host all work, routed through a small guest interceptor rather than a raw bind mount.

systemd owns the lifecycle from there: autostart, restarts, socket activation. There's no podbox process running in the background.

## What the container can't do

The home is an isolated volume; host folders are not mounted unless the TOML asks
for them (podbox still mounts its own socket and a sandbox marker). Hardware
devices, XDG directories, SSH/GPG agents and host-exec are off by default; GPU
detection (`gpu = "auto"`) is the exception. D-Bus is off by default and, when
enabled, goes through `xdg-dbus-proxy` unless you opt out (`preset = "none"` with
no rules or capabilities). With the default proxy rules, portal access is limited
to notifications and OpenURI, so screenshot, screencast and file chooser are
denied. With Wayland enabled, the firewall blocks screen capture, virtual input,
input methods and window listing by default. Host-exec runs only allowlisted
binaries with no shell, but an allowlisted binary keeps its full host powers.
`xdg-open` accepts only `http`, `https` and `mailto` until you widen the list.
`no_new_privileges` is on by default, blocking setuid escalation.

## vs distrobox

Distrobox mounts your home directory and session bus by default and gets out of the way after that, which is the right approach if you want a container that feels like the host. podbox defaults to the opposite: nothing is shared unless it's in the TOML, and the environment is reproducible from that file rather than whatever state the container happened to drift into.

It's not a replacement for distrobox, it solves a different problem.

| | podbox | Distrobox / Toolbox | Raw `podman run` |
|---|---|---|---|
| **Home directory** | Isolated volume, opt-in sharing | Full `$HOME` mounted by default | Manual `-v` flags |
| **Config** | Declarative TOML, version-controllable | Imperative CLI flags | Shell flags per run |
| **Lifecycle** | systemd Quadlet units | Shell shims | Manual |
| **D-Bus** | Filtered via `xdg-dbus-proxy` | Unfiltered session bus | Unfiltered |
| **Wayland / audio** | Opt-in | Always on | Manual |
| **GPU** | `auto` / `nvidia` / off | `--nvidia` flag | Manual device flags |
| **Notifications** | Guest interceptor → host | Via shared D-Bus | Not supported |
| **Clipboard** | Guest interceptor → host | Via shared home | Not supported |
| **Host commands** | `host-exec` interceptor | `distrobox-host-exec` | Not supported |
| **SSH agent** | Socket forward (opt-in) | Auto-mounted | Not supported |
| **Baked images** | Yes: packages in image, not runtime | No: packages reinstalled on rebuild | N/A |
| **Reproducibility** | Full: TOML → image → unit | Partial: image only | None |
| **Runtime** | Podman only | Podman / Docker / lilipod | Any OCI runtime |

## Quick start

```bash
# Grab the binary
curl -fsSL https://bethropolis.github.io/podbox/install.sh | sh

# Spin up a Fedora container and hop in
podbox create fedora
podbox enter fedora
```

That's a prebuilt environment with no config file needed. For anything custom, see the [Getting Started Guide](docs/getting-started.md).

<details>
<summary>Other install options</summary>

**mise (Linux only):**
```bash
mise use -g github:bethropolis/podbox
```

**Homebrew (Linux only):**
```bash
brew install bethropolis/homebrew-tap/podbox
```

**Arch Linux, via AUR:**
```bash
paru -S podbox-bin
```

**From crates.io (prebuilt images only):**
```bash
cargo install podbox-cli
```
> Note: the crates.io build supports **prebuilt images only** (`image.image`
> in your config, or `podbox create ghcr.io/bethropolis/podbox:<tag>`).
> Custom image builds (a `[image] base = "..."` in the TOML) need a full
> source build from the workspace, where the guest daemon is embedded at
> compile time.

**Source install (clone + build):**
```bash
git clone https://github.com/bethropolis/podbox
cd podbox && scripts/install.sh   # installs to ~/.local/bin
```
The local script embeds a dynamic guest for fast builds; add `--musl` to match
the release's static guest when testing Alpine images.
</details>

## How it works

You write one TOML file. `podbox build` turns it into an OCI image plus the systemd Quadlet units that run it: no hand-edited Containerfile, no manually written unit files.

<p align="center"><strong>Build</strong></p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/architecture-build.svg">
    <img src="docs/assets/architecture-build.svg" alt="podbox build-time architecture" width="100%" style="max-width: 820px;">
  </picture>
</p>

<p align="center"><strong>Runtime</strong></p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/architecture-runtime.svg">
    <img src="docs/assets/architecture-runtime.svg" alt="podbox runtime architecture" width="100%" style="max-width: 820px;">
  </picture>
</p>

---

## Configuration

Configs live in `~/.config/podbox/profiles/<name>.toml`. A command with no
explicit target picks its definition in this order: `--config`, a
positional name or `-C`, `$PODBOX_CONTAINER`, the active context
(`podbox use`), a project `.podbox.toml` enclosing the current directory,
then the single config in the config directory. Every key is documented in
the [config reference](docs/config.md).

## Using it day to day

**Prebuilt environments, ready in seconds:**
```bash
podbox create cachy
podbox create fedora --name dev
```

**Building from a base image instead:**
```bash
# Scaffold a config you can edit
podbox init fedora:44 --name myenv

# Build it, enable it, start it
podbox create myenv
```

**Or just point it at any OCI image:**
```bash
podbox create ubuntu:26.04 --name dev
podbox create ghcr.io/user/img --name myenv
```

**Not sure what you want? There's a wizard:**
```bash
podbox init -i
```

**Tired of typing the env name every time?** Set an active context and bare commands target it:
```bash
podbox use myenv

podbox status
podbox logs
podbox exec -- htop
```

**Getting in and running things:**
```bash
podbox enter myenv
podbox exec -- htop
podbox run firefox
```

**Pulling apps and binaries out to your host:**
```bash
podbox export app firefox
podbox export bin rg
```

**Snapshots, restores, clones:**
```bash
podbox snapshot create myenv --tag <tag>
podbox restore <tag> myenv
podbox clone work dev
```

**Peeking under the hood:**
```bash
podbox inspect myenv
podbox inspect myenv --quadlet
```

## What you'll need

**Required:**
- Podman ≥ 5.5 (5.6+ if you want SSH agent passthrough)
- A systemd user session
- Linux with a Wayland compositor (X11 apps via xwayland-satellite)

**Nice to have:**
- `xdg-dbus-proxy`, for filtered D-Bus access. Usually already on your system if you've got Flatpak installed.

## Something not working?

Run `podbox doctor` first. It catches most of the common setup issues on its own. If that doesn't sort it out, the [Troubleshooting Guide](docs/troubleshooting.md) covers specific problems in more depth.

Most commands also take `--dry-run` if you want to see what they'd do before acting. `export` (except `export list`) refuses because it writes host files directly.

## Full command reference

See [Commands at a Glance](docs/getting-started.md#commands-at-a-glance) or the [Quick Reference](docs/index.md#quick-reference) for the complete list.

---

Contributions welcome! See [CONTRIBUTING.md](CONTRIBUTING.md). MIT licensed.
