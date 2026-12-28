---
description: Complete TOML configuration reference for podbox — all keys, defaults, and examples for image, container, integration, lifecycle, and D-Bus settings.
---

# Configuration Reference

`podbox` searches for a definition file in this order:

1. an explicit `--config <PATH>`
2. a positional `NAME` or `-C <NAME>`
3. `$PODBOX_CONTAINER`
4. the active context (`~/.config/podbox/.active`, set via `podbox use <name>`)
5. a project `.podbox.toml` enclosing the current directory — the walk
   stops after `$HOME`, a filesystem root, or a directory containing `.git`
6. the single config in `~/.config/podbox/profiles/*.toml`
7. an interactive choice when several configs exist, or a refusal for
   non-interactive runs

A named target (rungs 2–4) is looked up by config file name; it never
resolves to a project file that happens to declare the same
`container.name`. With no file at any rung, definition-resolving commands
refuse (offering the first-run wizard interactively); the embedded default
(`fedora:44`, name `podbox`) is only the fallback for path-only queries
such as `podbox find-definition`.

## Inheritance (`extends`)

A definition may start from another file with `extends`: a path
(`./base.toml`), a profile (`profile:dev`, or `builtin:dev` / `system:dev`
to force the shipped template or the org-wide system profile even when a
higher layer shadows it), or a sibling name. The parent merges first, then
the child overrides. Tables merge key by key;
scalars are overwritten by the child. Arrays merge by kind:

- Set-like lists (packages, ports, mounts, blocked interfaces, …)
  **union** with deduplication, parent order first.
- Prefix an entry with `!` to **remove** a parent entry instead:
  `install = ["!nano", "vim"]` drops the parent's `nano` and adds `vim`.
- `[image.run].commands` **appends** verbatim — order and repetition
  matter for `RUN` steps, so nothing is deduplicated there.
- `[[provision]]` steps merge **by name**: a child step with the same
  name replaces the parent's step in place; new names append.

Named profile targets resolve in the order **user** (`~/.config/podbox/profiles`)
→ **system** (`/etc/podbox/profiles`, override `PODBOX_SYSTEM_PROFILES_DIR`)
→ **bundled**; `profile:` uses that order, while `builtin:` and `system:`
force one layer so a shadowing file can still extend the copy it replaces.
`builtin:`/`system:`/`profile:` targets are tracked by content hash in the
project trust surface.

## Project-local definitions (`[project]`)

A `.podbox.toml` in a repository is a *project definition*: it is chosen
automatically for bare commands run inside the tree (precedence rung 5
above), and `podbox up` brings its box up in one step. Because a cloned
repository must not silently gain host access, project definitions are
gated by a direnv-style trust step (see [Trust](#project-trust) below).

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `mount` | string | `"same-path"` for project files, `"none"` for profiles | Where the project root is mounted inside the container: `"same-path"` bind-mounts it at the identical absolute path (compiler errors and `file://` links stay valid without translation; the container home is a separate volume, so nothing collides), `"workspace"` mounts it at `/workspace/<directory-name>`, `"none"` does not mount it. The Studio spells the default as `"unset"`, which omits the key. A same-path root that would shadow a system directory (`/usr`, `/etc`, `/proc`, `/sys`, `/dev`, `/run`, `/var`, `/boot`, `/bin`, `/sbin`, `/lib`, `/lib64`, `/`, or `$HOME` itself) is rejected |

If `container.name` is absent in a project file, the runtime name is
derived as `<directory>-<6 hex of sha256(canonical root)>`, so two clones
with the same directory name do not collide. `podbox init --local`
writes an explicit name (and an explicit `mount = "same-path"`).

```toml
[project]
mount = "same-path"   # default for project files; "workspace" | "none"
```

### Project trust

Acting on a project file — `build`, `create` (via `--import`), `start`,
`enter`, `exec`, `run`, `enable`, `install`, `export`, `up`, and the
sync/provision commands that run file-defined commands — requires trust.
Read-only commands (`config get`/`validate`, `inspect`, `diff`,
`doctor`, `list`, `status`, …) and any `--dry-run` work untrusted.

Trust pins the *risk surface*: the resolved values of
`integration.host_exec.*`, the other socket-bearing integration switches
(`dbus`, `ssh_agent`, `gpg_agent`, `wayland`, `x11`, `gpu`, `hardware.*`, …),
`integration.export.*`, `container.mounts.extra`, `container.env.forward`,
`[security]` (capabilities, isolation switches, seccomp/AppArmor profiles,
and every secret entry including host-reading `source`/`path` values),
`[dbus]` and `[wayland]` rules, storage host paths
(`[storage.host_caches]` and custom entries), `dotfiles.source` and
friends, `provision[*].run`, `image.run.commands`, `image.base` /
`image.image`, `network.*`, the `[project].mount` value, plus the
content hash of every `extends` file and of `.podbox.local.toml`.
Cosmetic edits (comments, memory limits) do not change the surface.

```bash
podbox trust              # approve the enclosing project's surface
podbox trust --list       # show trusted paths + surface hashes
podbox trust --revoke     # withdraw trust for the enclosing project
podbox trust ~/work/repo  # approve another project by path
```

On a terminal, a gated command offers
`[y]es once / [a]lways / [n]o / [d]iff`; non-interactively it refuses
with error code `project_untrusted` (exit 2). Approvals live in
`$XDG_STATE_HOME/podbox/trust.json` (mode `0600`). For CI,
`PODBOX_TRUST=all` proceeds for that run only and records nothing;
`PODBOX_TRUST=none` refuses without prompting. Files in
`~/.config/podbox/**` and explicit `--config` paths are trusted by
definition. The host-side `serve` daemon applies the same gate when
started for a project box.

### `.podbox.local.toml` and `init --local`

A sibling `.podbox.local.toml` next to `.podbox.toml` is merged on top
of it (per-machine mounts/devices) and is part of the trust surface.
This merge and the derived runtime name apply to every command that loads
a project definition, including `remove`, `serve`, `compositor`, and
`edit --rebuild`.
It is meant to stay uncommitted: `podbox init --local` writes
`.podbox.toml` in the current directory (with a `#:schema` header and
a base hint from repo markers such as `Cargo.toml` → Rust) and appends
`.podbox.local.toml` to `.git/info/exclude` — never to `.gitignore`.

### `up` / `down`

`podbox up [NAME]` builds when the image fingerprint is stale, installs
Quadlet when missing, starts, and enters (`--no-enter` stops before the
shell). `podbox down [NAME]` stops; `--rm` also removes the container
and its registry entry. Project boxes are recorded in
`~/.local/state/podbox/projects/<runtime-name>.json` at create/up time,
so `list`, `enter <name>` from anywhere, and `remove` all see them; a
moved project shows as `orphaned` in `list`.

## `[image]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `base` | string | *required* | Base container image (e.g. `"fedora:44"`) |
| `name` | string | *required* | Image tag name (e.g. `"myenv"`) |
| `image` | string | — | Prebuilt image reference (e.g. `"ghcr.io/user/myenv:latest"`). When set, podbox uses the registry image instead of building from `base` |
| `pull_retry` | int | `3` | Number of pull retries on failure |
| `pull_retry_delay` | string | `"5s"` | Delay between pull retries |

### `[image.packages]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `install` | string[] | `[]` | Packages to install via the distro package manager |
| `remove` | string[] | `[]` | Packages to remove |
| `manager` | string | auto-detected | Package manager override: `dnf`, `apt`, `pacman`, `apk`, `zypper`. Auto-detected from the base image name when omitted |

### `[image.run]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `commands` | string[] | `[]` | Extra `RUN` commands in the Containerfile |

```toml
[image]
base = "fedora:44"
name = "myenv"

[image.packages]
install = ["git", "gcc", "ripgrep"]
remove = ["vim-minimal"]

[image.run]
commands = ["dnf clean all"]
```

## `[container]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `name` | string | *required* | Container name (used for systemd unit names, socket paths) |
| `home` | string | *required* | Host path for isolated home (`~` expands) |
| `shell` | string | `"bash"` | Default login shell inside the container |
| `memory` | string | — | Memory limit (e.g. `"4G"`, `"2048M"`). Passed as `Memory=` in Quadlet |
| `cpus` | string | — | CPU limit (e.g. `"2.0"`, `"0.5"`). Passed through to Podman as `--cpus` |
| `slice` | string | `"podbox.slice"` | systemd slice for the container service |
| `cpu_weight` | integer | `200` | systemd CPU contention weight (1–10000) |
| `reload_cmd` | string | — | Command run on config reload. Passed as `ReloadCmd=` in Quadlet |

### `[container.mounts]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `extra` | string[] | `[]` | Extra `Volume=` lines (e.g. `"~/Work:/home/user/Work:z"`) |

### `[container.env]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `*` | string | — | Arbitrary environment variables passed to the container; explicit values always win over derived ones below |
| `forward` | string[] | `[]` | Extra host variables to forward for `enter`, `exec`, and `run`; supports exact names and `PREFIX_*` patterns. Terminal identity is forwarded automatically for interactive sessions and `host-exec`. |

Derived variables (engine-set from the rest of the config, no TOML needed):

| Variable | Derived from | Example |
|----------|--------------|---------|
| `SHELL` | `container.shell` (`fish` → `/usr/bin/fish`, `bash` → `/bin/bash`, `zsh` → `/bin/zsh`, full paths verbatim) | `shell = "fish"` ⇒ `SHELL=/usr/bin/fish` |
| `DISPLAY` | `integration.x11` | `x11 = true` ⇒ `DISPLAY=:0` |

Terminal sessions (`enter`, `exec`) also receive the invoking terminal's
identity automatically: `TERM`, `COLORTERM`, `TERM_PROGRAM`,
`TERM_PROGRAM_VERSION`, `VTE_VERSION`, `KONSOLE_VERSION`,
`KITTY_WINDOW_ID`, `WEZTERM_PANE`, `LC_TERMINAL` and related presentation
variables where set. Podbox mounts the host terminfo database read-only so
host-specific values such as `xterm-ghostty` resolve inside the container.
`host-exec` applies the same presentation allowlist to its host child.

Explicit `[container.env]` values and `-e KEY=VALUE` overrides win over the
automatic terminal variables. Do not hardcode `TERM` unless you deliberately
want to override the host terminal; terminal control sockets and multiplexer
state (`KITTY_LISTEN_ON`, `WEZTERM_UNIX_SOCKET`, `TMUX`, `STY`) are never
forwarded automatically.

```toml
[container]
name = "myenv"
home = "~/containers/myenv"
shell = "zsh"

[container.mounts]
extra = ["~/Projects:/home/user/Projects:z"]

[container.env]
EDITOR = "nvim"
PAGER = "less"
forward = ["SSH_AUTH_SOCK", "AWS_*"]

[container.services]
redis = "redis-server /etc/redis/redis.conf"
postgres = { command = "postgres -D /home/user/pgdata", restart = "on-failure" }
```

Services run under the guest daemon (the container's init stays Podman's).
Short form restarts on failure; long form takes `restart = "never"`,
`"on-failure"`, or `"always"`, plus an `env` table. Logs go to
`/run/podbox/services/<name>.log`. Services don't block idle shutdown.

For one-shot setup inside the home — `[dotfiles]` and `[[provision]]` — see
[Home Setup](setup.md). Both keys are documented there with their behaviour.

## `[security]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `apparmor` | string | — | AppArmor profile name. Passed as `AppArmor=` in Quadlet (`"unconfined"` to disable) |
| `seccomp` | string | — | Seccomp profile path, `"default"`, or `"unconfined"`. Passed as `SeccompProfile=` |
| `security_label_disable` | bool | `true` | Disable SELinux process labeling. Emits `SecurityLabelDisable=true` when set |
| `no_new_privileges` | bool | `true` | Block privilege escalation via setuid binaries (`sudo`, `su`, AUR helpers). Emits `NoNewPrivileges=true` in the Quadlet. Set `false` to allow. |
| `read_only_rootfs` | bool | `false` | Make root filesystem read-only. Emits `ReadOnly=true` in Quadlet |
| `userns` | string | — | User namespace mode override. Defaults to `"keep-id"`. Supported: `"keep-id"`, `"nomap"`, `"private"` |
| `cap_preset` | string | `"default"` | Capability preset. Options: `"none"`, `"default"`, `"monitoring"`, `"admin"`. Adds a predefined set of `--cap-add` entries alongside any `cap_add` list below |
| `cap_add` | string[] | `[]` | Extra Linux capabilities to add (e.g. `["SYS_ADMIN"]`). Combined with `cap_preset` caps |
| `secrets` | table[] | `[]` | Secrets passed to the container without baking them into the image (see below) |

### `[security].secrets`

Values the container needs but the image must never contain. Short form
reads a `podman secret` and exposes it as a same-named variable:

```toml
[security]
secrets = ["openai_key"]              # Secret=openai_key,type=env,target=openai_key
```

Use the long form for a different target, a file instead of a variable,
a mode, or a host source:

```toml
[[security.secrets]]
name = "aws_creds"
type = "mount"                        # env (default) or mount
target = "/run/secrets/aws"           # destination inside the container
mode = "0400"
env = "AWS_CREDS_FILE"                # optional (mount): expose the path in this env var

[[security.secrets]]
name = "gh_token"
source = "systemd"                    # podman (default), systemd, file, env, or cmd
target = "GH_TOKEN"                   # Environment=GH_TOKEN=/run/secrets/gh_token
path = "/etc/credstore/gh_token"      # host credential file (required for systemd/file)
# encrypted = true                    # read path with LoadCredentialEncrypted=

[[security.secrets]]
name = "npm_token"
source = "env"                        # read host $NPM_TOKEN on `podbox enable`/create
path = "NPM_TOKEN"                    # host environment variable name (required)

[[security.secrets]]
name = "deploy_key"
source = "file"                       # plain host credential file
path = "/home/you/.config/deploy_key"   # LoadCredential=deploy_key:<path>
encrypted = false

[[security.secrets]]
name = "api_token"
source = "cmd"                        # stdout of a host command, materialized on enable
path = "pass show api/token"          # run with `sh -c`; only for trusted definitions
```

`systemd` and `file` secrets emit `LoadCredential=<name>:<path>` under
`[Service]` (so `%d`/`$CREDENTIALS_DIRECTORY` is populated) and mount the
credential at `type = "env"`'s fixed `/run/secrets/<name>`, or at
`target` for `type = "mount"` (an absolute path, or a bare name under
`/run/secrets/`; default `/run/secrets/<name>`). For `type = "env"` the
target variable points at the container path; `env = "VAR"` on a `mount`
secret exposes the container path in `VAR` without making the value an
env variable itself. The credential name must be a safe filename (no `/`
or `..`).

`env` and `cmd` sources are materialized into the podman secret store by
`podbox enable` and `podbox create` (`podman secret create --replace
<name> -`, value on stdin; never in argv, logs, or the image). Changing
the host variable/command requires re-running `podbox enable`. `cmd`
executes a host command as your user: only configure it in files you
trust — project definitions still require `podbox trust` before anything
runs. `podbox doctor` checks the host side (store membership, `env`
variable set) and warns when secrets are combined with
`network.mode = "host"` or `integration.host_exec.enabled`.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `name` | string | *required* | Secret name to read |
| `type` | string | `"env"` | `env` (environment variable) or `mount` (file in the container) |
| `target` | string | secret name | For `type = "env"`: the variable name. For `type = "mount"`: the destination inside the container (absolute, or a name under `/run/secrets/`) |
| `mode` | string | — | File mode for `mount` secrets |
| `source` | string | `"podman"` | `podman` (existing store entry), `systemd`/`file` (host credential file), `env` (host env variable), `cmd` (host command stdout) |
| `path` | string | — | Source-specific: host credential file for `systemd`/`file`, environment variable name for `env`, or command line for `cmd` (required for those sources) |
| `encrypted` | bool | `false` | Read `path` with `LoadCredentialEncrypted=` instead of `LoadCredential=` (only for `systemd`/`file`) |
| `env` | string | — | For `mount` secrets: also export the container path of the secret in this environment variable |

Don't mix forms: all bare strings, or all tables. `podbox doctor` checks
the named secrets exist.

```toml
[security]
apparmor = "unconfined"
seccomp = "default"
read_only_rootfs = true
userns = "nomap"
cap_preset = "monitoring"
cap_add = ["SYS_ADMIN"]
```

## `[network]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `mode` | string | `"pasta"` | Network mode: `"host"`, `"bridge"`, `"none"`, `"pasta"`, `"slirp4netns"`, `"private"`. Defaults to `"pasta"` (user-space NAT with working networking). `"private"` is loopback only — no host sockets or localhost services. `"host"` shares the host network — choose it deliberately |
| `ports` | string[] | `[]` | Port mappings (`"hostPort:containerPort"`). Emitted as `PublishPort=` in Quadlet (ignored in `host` mode) |

```toml
[network]
mode = "pasta"
ports = ["8080:80", "443:443"]
offline = false
```

`offline = true` forces `Network=none` while keeping your `mode` in the
definition. Container-wide only — no per-command override.

## `[storage.shared_caches]`

Opt-in caches shared between podbox containers. Removing a container keeps
its volumes.

```toml
[storage.shared_caches]
cargo = true
mbx = true
rustup = false

[[storage.shared_caches.custom]]
name = "models"
container_path = "~/.cache/models"
```

| Key | Type | Default | Path shared |
|-----|------|---------|-------------|
| `cargo` | bool | `false` | `~/.cargo/registry`, `~/.cargo/git` |
| `npm` | bool | `false` | `~/.npm` |
| `pnpm` | bool | `false` | `~/.local/share/pnpm/store` |
| `pip` | bool | `false` | `~/.cache/pip` |
| `uv` | bool | `false` | `~/.cache/uv` |
| `yarn` | bool | `false` | `~/.cache/yarn`, `~/.yarn/berry/cache` |
| `bun` | bool | `false` | `~/.bun/install/cache` |
| `composer` | bool | `false` | `~/.cache/composer` |
| `maven` | bool | `false` | `~/.m2/repository` |
| `gradle` | bool | `false` | `~/.gradle/caches` |
| `ccache` | bool | `false` | `~/.cache/ccache` |
| `go` | bool | `false` | `~/go/pkg/mod` |
| `rustup` | bool | `false` | `~/.rustup` |
| `mbx` | bool | `false` | `~/.cache/mbx` |
| `custom[].name` | string | — | Built-in names are reserved |
| `custom[].container_path` | string | — | Destination in the container, `~/…` or absolute |

`cargo` shares only registry + git — `~/.cargo/bin` holds binaries and stays
per-container. `podbox cache list` shows volumes, `podbox cache prune NAME`
removes one.

These volumes serve containers only. To reuse a cache you already keep on
the host, use `[storage.host_caches]` below.

Volumes are not mounted with `:U`. That flag chowns the volume to the
container's `User=` on every container creation; podbox runs as `root` for
setup, so the cache would end up owned by a host subuid and unwritable by
the container user. The guest entrypoint takes ownership instead: it repairs
a cache left root-owned by an earlier podbox version, and the volume stays
owned by your user from then on.

## `[storage.host_caches]`

Same toggles, different source: a directory you already keep on the host,
bind-mounted into the container. Use this when the host owns the cache;
use `shared_caches` when only containers use it.

Same built-ins as `shared_caches` — same relative path on both sides.

A cache whose host directory doesn't exist is skipped with a warning, not
mounted: there is nothing on the host to reuse, and podman refuses to start
a container whose bind source is missing. Create the directory (or run the
tool once on the host) and re-enable to pick it up.

```toml
[storage.host_caches]
npm = true
mbx = true

[[storage.host_caches.custom]]
name = "zig"
host_path = "~/.cache/zig"
container_path = "~/.cache/zig"
```

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `cargo` | bool | `false` | `~/.cargo/registry` and `~/.cargo/git` |
| `npm`, `pnpm`, `pip`, `uv`, `yarn`, `bun`, `composer`, `maven`, `gradle`, `ccache`, `go`, `rustup`, `mbx` | bool | `false` | That tool's cache; see the table above for paths |
| `custom[].name` | string | — | Label used in error messages; built-in names are reserved |
| `custom[].host_path` | string | — | Path on the host, `~/…` or absolute |
| `custom[].container_path` | string | — | Destination in the container, `~/…` or absolute |

`custom` mounts any host dir at any container path:

Mounts stay correct when host and container usernames differ (`%h` on the
host side, `/home/%u` on the container side). There's no ownership remap —
the host dir is already yours, and `keep-id` keeps it that way inside.

<details>
<summary>Three things that bite</summary>

- One directory, two writers: a container can evict host cache entries, and
  any size budget applies to both.
- Share caches, not build state. Two simultaneous builds of the same
  workspace (cargo, mbx, …) collide on target dirs — serialise them.
- A path already in `[container.mounts].extra` is refused. Two mounts for
  one destination would fail inside Podman with an opaque error. A
  hand-written `mounts.extra` entry keeps working unchanged.

</details>

## `[integration]`

Controls which host resources are shared with the container.

Prebuilt images may ship OCI labels (`podbox.integration.audio=true`, …)
suggesting integration defaults. Precedence is: an explicitly set definition
value (including values from `extends` profiles) beats an image label, which
beats the built-in default. Setting `integration.audio = false` therefore
stays off even when the image label says `true`.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `wayland` | bool | `false` | Share Wayland socket for GUI apps |
| `x11` | bool | `false` | Run X11 apps through a per-container `xwayland-satellite` bridge; requires `wayland = true` |
| `audio` | bool | `false` | Share PipeWire/PulseAudio sockets |
| `gpu` | string/bool | `"auto"` | GPU passthrough (`true`, `false`, `"auto"`, `"nvidia"`) |
| `dbus` | bool | `false` | Enable D-Bus session bus access. Talk/own/preset rules without it are rejected; a rules set **without the switch stated** (a pre-0.9.0 file, where the bus defaulted on) revives it with a notice |
| `notify` | bool | `false` | Desktop notification forwarding |
| `xdg_open` | bool or table | `false` | URI opening via host (`xdg-open`). The bool form uses the default allowlist (`http`, `https`, `mailto`); the table form is `{ enabled = bool, allowed_schemes = [string, ...] }`, and naming schemes implies `enabled = true`. An empty stored list means the default list. Schemes must be RFC 3986 lowercase scheme tokens (letters, digits, `+`, `-`, `.`; e.g. `smb`, `mailto`, `steam`); invalid tokens are a parse error. **Widening this list lets container-supplied URIs reach host handlers for those schemes (file managers, editors, mail clients) — add only schemes you understand; see [guest.md](guest.md#xdg-open-scheme-allowlist)** |
| `clipboard` | bool or string | `false` | Clipboard sharing: `false`/`"off"` disables it, `"write-only"` lets the container copy to the host clipboard but not read it back, and `true`/`"full"` enables two-way copy and paste |
| `sync_fonts` | bool | `false` | Bind-mount `~/.fonts` and `~/.local/share/fonts` (read-only) when present on the host |
| `sync_icons` | bool | `false` | Bind-mount `~/.icons` and `~/.local/share/icons` (read-only) when present on the host |
| `sync_themes` | bool | `false` | Bind-mount `~/.themes` and `~/.local/share/themes` (read-only) when present on the host |
| `gpg_agent` | bool | `false` | Forward GPG agent socket (`S.gpg-agent`). Sets `GPG_TTY` and `GNUPGHOME` |
| `git_identity` | bool | `false` | Bridge host Git identity and `safe.directory` into the container. Needs `git` in the image — podbox never installs it, so this is a no-op without it |
| `host_exec` | table | `{ enabled = false }` | Host command execution (see [`[integration.host_exec]`](#integrationhost_exec) below) |
| `ssh_agent` | bool | `false` | Forward SSH agent socket (`$SSH_AUTH_SOCK`). Requires Podman ≥ 5.6 |

### X11 applications

With `x11 = true`, podbox runs one host-side `xwayland-satellite` service for
the container and mounts only that service's X socket directory. Install both
`xwayland-satellite` and `Xwayland` on the host; podbox does not add either to
the image. The service uses the same Wayland socket as native container GUI
applications, so `x11` requires `wayland = true` and is compatible with
`network.offline = true`.

`network.mode = "host"` is rejected with X11 enabled. Host networking would
expose the host network namespace's abstract X socket, allowing `DISPLAY=:0`
to connect to the host X server instead of this container's isolated server.

All X11 clients inside one container share that container's X server and can
observe each other's windows and input. They cannot access X servers belonging
to other containers or the host through this bridge. X selections are bridged
to the Wayland clipboard while an X11 window is focused; this is independent
of `integration.clipboard`, which controls only the podbox clipboard
interceptor.

### `GpuMode` values

| TOML value | Meaning |
|------------|---------|
| `"auto"` (default) | Detect available GPU devices at runtime |
| `true` | Enable `/dev/dri` (Intel/AMD) |
| `false` | Disable all GPU passthrough |
| `"nvidia"` | Enable `/dev/dri` + NVIDIA passthrough: `nvidia.com/gpu=all` when a host CDI spec exists, otherwise all `/dev/nvidia*` nodes (optional each; `doctor` suggests `nvidia-ctk cdi generate` when no CDI spec exists) |

### `[integration.hardware]`

Device passthrough. The container has no devices until you pass them here.
Each becomes an optional `AddDevice=-…` — a host without it skips the device
instead of failing to start.

| Key | Type | Default | Passed through |
|-----|------|---------|----------------|
| `kvm` | bool | `false` | `/dev/kvm` — nested virtualisation, Android emulators |
| `joystick` | bool | `false` | `/dev/input`, `/dev/uinput` — gamepads and joysticks |
| `webcam` | bool | `false` | `/dev/video*`, `/dev/media*` |
| `serial` | bool | `false` | `/dev/ttyUSB*`, `/dev/ttyACM*` — microcontrollers |
| `yubikey` | bool | `false` | `pcscd` socket and `/dev/hidraw*` — smartcards, 2FA |
| `usb` | bool | `false` | `/dev/bus/usb` (bind-mounted, hotplug-aware) — adb, fastboot, flashers, SDR |

```toml
[integration.hardware]
webcam = true
kvm = true
```

`podbox doctor` reports when the host is missing a device these would need.

USB access notes: the box sees exactly the devices your host user may
open, so install the device's udev rules (`android-tools` /
`android-udev` for phones) or join the owning group (`plugdev`,
`dialout`). Only one adb server can claim a device — run
`adb kill-server` on the host if the box sees nothing. With SELinux
enforcing, keep `security.security_label_disable = true` (the default);
otherwise the box is denied the USB device type. This grants the box raw
access to every USB device you can open, including security keys and
storage — wider than `serial`, so enable it deliberately.

### `[integration.host_exec]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `enabled` | bool | `false` | Allow container to execute commands on the host |
| `allowlist` | table | (required when enabled) | Allowed commands as alias → path pairs. Only these commands may run; enabling host-exec without at least one entry is rejected. Each value may also be a detailed table `{ path = "/usr/bin/…", filter = false, shim = true, refuse_home = true, timeout = 30, args = { allow = ["status", "log *"], deny = ["-c", "--exec-path*"] } }` |
| `cwd` | string | `"map"` | What the fd-passing session does with the guest working directory (see [cwd handling](#cwd-handling) below) |
| `approval` | string | `"never"` | `"never"` runs allowlisted requests without prompting; `"first-use"` prompts once per container + command + entry policy and remembers the decision in `$XDG_STATE_HOME/podbox/host_exec_approvals`; `"always"` prompts every request. Approval uses a desktop notification with Allow/Deny actions and **fails closed**: deny, dismissal, timeout, or no notification service refuses the request |

#### cwd handling

The fd-passing session carries the shell's working directory in
`HostExecV2.cwd`; `cwd` decides what the host does with it before the
command runs. The policy applies to tty sessions the same way — an
interactive session can be directed to its host project directory, or
refused, exactly like a piped one:

| Value | Behaviour |
|-------|-----------|
| `"map"` (default) | Translate the guest path through the container's known bind mappings — the home volume, enabled `[integration.xdg_dirs]`, `[storage.host_caches]` and `[container.mounts].extra` binds. A path with no mapping falls back to the host `$HOME` and prints a warning naming the unmapped guest path to stderr, unless the allowlist entry enables `refuse_home` |
| `"home"` | Ignore the guest path and request the host `$HOME`; entries with `refuse_home = true` (the default) refuse instead |
| `"refuse"` | Refuse the request with a typed error naming the guest path; nothing is executed |

Shared cache *volumes* (`[storage.shared_caches]`) are translated only if
their host path is resolvable without talking to podman, which today means
they are not translated. Under `"map"` they would fall back to the host
home, but the default `refuse_home` guard refuses them instead.

**Per-entry host-home refusal**

Every allowlist entry defaults to `refuse_home = true`. For fd-passing
sessions this is a safety guard: if the requested working directory would
start the command in the host `$HOME`, Podbox refuses the request with a
typed `not_allowed` error instead of running it. This includes:

- an unmapped guest path under `cwd = "map"`;
- a request that does not carry a working directory;
- an explicit `cwd = "home"` policy;
- a bind mapping that resolves exactly to the host `$HOME`.

Mapped project directories such as `~/Projects/...` continue to work. To
restore the historical host-home fallback for one trusted command, disable
the guard explicitly:

```toml
[integration.host_exec.allowlist.git]
path = "/usr/bin/git"
refuse_home = false
```

Simple entries such as `git = "/usr/bin/git"` keep the safe default. The
guard also applies to legacy non-fd `HostExec` requests: those carry no
guest working directory, so their effective directory is the host `$HOME`.
They are refused when the entry keeps `refuse_home = true` or when
`integration.host_exec.cwd = "refuse"`; with `refuse_home = false` and any
other cwd policy they run in the host home.

**Per-entry timeouts**

```toml
[integration.host_exec]
enabled = true

[integration.host_exec.allowlist]
git = "/usr/bin/git"

[integration.host_exec.allowlist.compile]
path = "/usr/local/bin/compile"
timeout = 300
```

A configured `timeout` (whole seconds, ≥ 1) kills the command's process
group and reports the death to the guest the way a signal death is always
reported (`128 + signal`, with the signal named in the exit report). A
fd-passing session with no configured timeout is never time-limited; a
legacy non-fd session falls back to the historical 60-second cap when the
entry sets no `timeout` and honours the configured value when it does. TTY
sessions are never time-limited by it: an interactive child outliving its
request is correct behaviour, not a leak.

**Argument policy (`args`)**

Each detailed entry may carry a declarative argument policy that replaces
the legacy substring `filter` blocklist for that entry:

- `deny` patterns are globs checked against every argument; a match
  rejects the request (`*` matches any run of characters, `?` one).
- `allow` patterns: when the list is non-empty the whole argument sequence
  must match at least one pattern. A pattern is whitespace-separated tokens,
  one glob per argument, and a bare `*` token matches zero or more
  arguments — `"log *"` accepts `log` with any tail, `"status"` accepts
  exactly `status`.

```toml
[integration.host_exec.allowlist.git]
path = "/usr/bin/git"
args = { allow = ["status", "log *", "diff *"], deny = ["-c", "-C", "--exec-path*"] }
```

An allowlisted binary still keeps its full host powers for whatever the
policy permits; prefer wrapper scripts that pin arguments.

**Approval**

With `approval = "first-use"` or `"always"`, a host-exec request first
shows a notification through the host notification service
(`org.freedesktop.Notifications`) with **Allow** and **Deny** actions. Only
an explicit Allow runs the command; any other outcome (Deny, timeout,
dismissed notification, no notification daemon) refuses it. `first-use`
records the approved key (`container + command + resolved entry policy`) in
`$XDG_STATE_HOME/podbox/host_exec_approvals` (mode 0600); editing the
entry's path, argument policy, timeout, or home guard changes the key and
asks again. Both the plain and fd-passing host-exec paths enforce the
policy and approval gate before the child is spawned.

**Example — restrict to `git` and `systemctl`:**
```toml
[integration.host_exec]
enabled = true
allowlist = { git = "/usr/bin/git", systemctl = "/usr/bin/systemctl" }
```

**Security note:** no shell is involved (`execve` directly), so shell
injection can't happen. The per-entry argument filter is **off by default**
because the allowlist is already the trust boundary; set `filter = true`
on an entry to reject arguments containing shell metacharacters, globs or
parentheses, or use the declarative `args` policy described above. Either
way, **an allowlisted binary keeps its full host powers**
(`git -C /root …`, `find -exec …`, `python -c …`). Prefer wrapper scripts
that pin the exact arguments over general-purpose tools. Host-exec runs
with your user's full host permissions: combine `approval` with a tight
`args` policy when the allowlist includes an interactive or general tool.

### `[integration.terminal]`

Terminal escape-sequence (OSC) features the guest shell emits inside
interactive sessions — cwd reporting, prompt marks, tab titles,
container badges, a notification fallback. Opt-in: with no section,
nothing is emitted. See [terminal-integration.md](terminal-integration.md).

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `osc` | string[] | `[]` | OSC features to enable. Any decimal OSC code is accepted; `"title"` (`0`) and `"container"` (`777`) are aliases, and `"notify-fallback"` is a behaviour token. Non-numeric typos and duplicates (an alias and its code are one feature) are a validation error. See [terminal-integration.md](terminal-integration.md#generic-emitter) for the generic emitter |
| `path_map` | string | `"auto"` | `"auto"` sends the container→host bind map (`PODBOX_PATH_MAP`, from the home volume, XDG dirs, `[container.mounts].extra` and the `[project]` root) so guest OSC 7 reports host-visible paths; `"off"` reports container paths verbatim |

```toml
[integration.terminal]
osc = ["7", "133", "title", "container", "notify-fallback"]
path_map = "auto"
```

Needs a rebuilt image (the guest snippet ships with the daemon); old
guests ignore the env vars entirely.

### `[integration.xdg_dirs]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `documents` | bool | `false` | Mount host `~/Documents` |
| `downloads` | bool | `false` | Mount host `~/Downloads` |
| `pictures` | bool | `false` | Mount host `~/Pictures` |
| `music` | bool | `false` | Mount host `~/Music` |
| `videos` | bool | `false` | Mount host `~/Videos` |
| `desktop` | bool | `false` | Mount host `~/Desktop` |
| `projects` | bool | `false` | Mount host `~/Projects` |

A directory can be mounted read-write with the detailed form, which is
written compactly under its parent:
`projects = { enabled = true, read_write = true }`.

### `[integration.export]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `apps` | string[] | `[]` | App `.desktop` files to export (without `.desktop` suffix) |
| `bins` | string[] | `[]` | Binary shims to generate in `~/.local/bin` |

```toml
[integration]
wayland    = true
audio      = true
gpu        = "auto"
dbus       = true
notify     = true
xdg_open   = true
clipboard  = true
ssh_agent  = true
sync_fonts = true
sync_icons = true
sync_themes = true

[integration.host_exec]
enabled = true
allowlist = { git = "/usr/bin/git" }

[integration.xdg_dirs]
documents = true
downloads = true
projects = true

[integration.export]
apps = ["gedit", "nautilus"]
bins = ["rg", "gcc"]
```

## `[lifecycle]`

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `quadlet` | bool | `false` | Generate Quadlet systemd files on `podbox enable` |
| `autostart` | bool | `false` | Start container on user login (`WantedBy=default.target`) |
| `on_stop` | string | `"keep"` | Deprecated, no effect: Quadlet containers are always ephemeral (`podman run --rm --replace`); state lives in the home volume and snapshots. Setting it prints a deprecation warning |
| `auto_update` | bool | `false` | Add `Label=io.containers.autoupdate=registry` for auto-updates |
| `auto_checkpoint` | bool | `false` | Tag the current image as `checkpoint-prev` before update or `build --rebuild`; `podbox rollback` restores that image |
| `idle_timeout` | string | `"off"` | Idle timeout before guest daemon exits (`"off"`, `"30s"`, `"5m"`, `"1h") |

```toml
[lifecycle]
quadlet      = true
autostart    = true
auto_update  = true
idle_timeout = "off"
```

## `[systemd]`

Custom systemd unit dependencies for the generated Quadlet.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `requires` | string[] | `[]` | Units that must be active before the container (`Requires=`) |
| `after` | string[] | `[]` | Units the container should start after (`After=`) |

```toml
[systemd]
requires = ["postgres.service", "redis.service"]
after    = ["network-online.target"]
```

## `[dbus]`

D-Bus access control via `xdg-dbus-proxy`. Requires `integration.dbus = true`.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `preset` | string | `"none"` | Preset filling `talk` for you: `"flatpak"`, `"gnome"`, `"kde"`, `"portal"` (adds `org.freedesktop.Notifications` talk). Any preset other than `"none"` implies the proxy — unknown values are a parse error. Portal names are never granted via `talk` — they come through interface-scoped rules for `notify` / `xdg_open` (see [dbus-proxy.md](dbus-proxy.md)) |
| `talk` | string[] | `[]` | D-Bus services the container can call (two-way). Adding a portal-family name re-grants the full portal surface — a warning is printed |
| `own` | string[] | `[]` | D-Bus services the container can register on the host bus |

```toml
[dbus]
preset = "gnome"
```

```toml
[dbus]
preset = "portal"
talk = [
    "org.freedesktop.Notifications",
    "org.mpris.MediaPlayer2.*",
]
own = [
    "org.mpris.MediaPlayer2.podbox_app",
]
```

See [dbus-proxy.md](dbus-proxy.md) for the full behavior matrix.

## `[wayland]`

The Wayland firewall. A companion service filters which protocol objects the
container may use — screen capture, virtual input, and input methods are
blocked unless you allow them.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `firewall` | bool | `true` | Filter Wayland protocol access through the compositor proxy |
| `blocked_interfaces` | string[] | (see below) | Wayland globals to deny. Replaces the default list when set |

```toml
[wayland]
firewall = true
blocked_interfaces = [
    "zwlr_screencopy_manager_v1",
    "ext_image_copy_capture_v1",
]
```

Setting `blocked_interfaces` replaces the default list entirely — no merging.
The default list is also what a definition without `[wayland]` gets, so the
firewall blocks the same global set whether or not the table appears in the
file; it is written out only when you replace it.

<details>
<summary>Default block list</summary>

Screen capture (`zwlr_screencopy_manager_v1`, `ext_image_copy_capture_v1`),
window listing (`ext_foreign_toplevel_list_v1`), virtual pointers
(`zwlr_virtual_pointer_manager_v1`, `zwlr_virtual_pointer_unstable_v1`),
virtual keyboards and input methods (`zwp_virtual_keyboard_manager_v1`,
`zwp_input_method_v1`, `zwp_input_method_v2`, `ext_input_method_v1`), and
fake input (`org_kde_kwin_fake_input`).

</details>

## Full Example

This is a **reference example** showing every available key with sane defaults.
It is **not** a working config — most install lists, env vars, and mounts
are placeholders. Pick only what you need; omitted keys use their defaults.

Files `podbox` writes (create, init, the Studio) go further: a section that
holds only default values is not written at all, so a minimal definition stays
minimal — e.g. enabling nothing under `[integration]` produces no
`[integration]` header, and the wayland firewall prints its block list only
when you change it.

```toml
# ── Image ──────────────────────────────────────────────
[image]
base = "fedora:44"              # Base image for custom builds
name = "myenv"                  # Image tag name
image = "ghcr.io/user/myenv:latest"  # Prebuilt ref (omit for custom builds)
pull_retry = 3                  # Pull retry count
pull_retry_delay = "5s"         # Delay between pull retries

[image.packages]
install = ["git", "gcc", "ripgrep"]
remove = ["vim-minimal"]
# manager = "pacman"        # omitted = auto-detect from the image name

[image.run]
commands = ["dnf clean all"]    # Extra RUN steps

# ── Container ──────────────────────────────────────────
[container]
name = "myenv"                  # Required; used for unit names and socket paths
home = "~/containers/myenv"     # Required; isolated home directory (~ expands)
shell = "bash"                  # Default login shell
memory = "4G"                   # Memory limit (e.g. "4G", "512M", omitted = unlimited)
cpus = "2.0"                    # CPU limit (e.g. "2.0", "0.5", omitted = unlimited)
reload_cmd = "systemctl reload …"  # systemd ReloadCmd (omitted = none)

[container.mounts]
extra = ["~/Work:/home/user/Work:z"]

[container.env]
EDITOR = "nvim"
PAGER = "less"
# forward = ["HTTP_PROXY", "AWS_*"]  # Host vars copied in at exec time

# ── Caches ─────────────────────────────────────────────
# Both opt-in, same keys, different sources:
#   shared_caches → podbox volumes, shared between podbox containers
#   host_caches   → a directory you already keep on the host, bind-mounted in
# rustup and the ~/.cargo/bin half of cargo hold libc-bound binaries and are
# never shared.
[storage.shared_caches]
cargo  = true
npm    = true
mbx    = false

[storage.host_caches]
mbx = false                       # ~/.cache/mbx on both sides

[[storage.host_caches.custom]]
name = "zig"
host_path = "~/.cache/zig"
container_path = "~/.cache/zig"

# ── Security ───────────────────────────────────────────
[security]
apparmor = "unconfined"         # AppArmor profile (omitted = none)
seccomp = "default"             # Seccomp profile (omitted = none, "unconfined" = off)
security_label_disable = true   # Disable SELinux labels (needed for Wayland)
no_new_privileges = true        # Block setuid escalation (sudo, su, AUR helpers)
read_only_rootfs = false        # Make rootfs read-only (requires writable volumes)
userns = "keep-id"              # UserNS mode: keep-id, nomap, private (omitted = keep-id)
cap_add = ["SYS_PTRACE"]        # Extra Linux capabilities (omitted = none)
secrets = ["openai_key"]        # Podman secrets; no value ever lands in the image

# [[security.secrets]]         # detailed form when you need type/target/mode
# name = "aws_creds"
# type = "mount"
# mode = "0400"

# ── Provisioning ───────────────────────────────────────
# One-shot setup inside the container home, after dotfiles.
[[provision]]
name = "rust-toolchain"        # a-z0-9_- ; unique per container
run = "mise use -g rust@stable"  # executed with sh -c from the home
timeout = "5m"                 # 30s / 5m / 1h (default 5m)
on_failure = "warn"            # warn (default) or abort
env = { FOO = "bar" }          # extra variables; no PODBOX_ keys
root = false                   # run as root inside the container

# ── Network ────────────────────────────────────────────
[network]
mode = "pasta"                  # host, bridge, none, pasta, slirp4netns, private (default: pasta)
ports = ["8080:80"]             # Port mappings (ignored in host mode)

# ── Integration ────────────────────────────────────────
[integration]
wayland     = true              # Share Wayland socket
audio       = true              # Share PipeWire / PulseAudio
gpu         = "auto"            # GPU: true, false, "auto", "nvidia"
dbus        = true              # Enable D-Bus session bus
notify      = true              # Forward desktop notifications
xdg_open    = true              # Forward URI opening (xdg-open)
clipboard   = true              # Clipboard: true/"full" = two-way, "write-only" = copy-out only, false/"off" = off (default)
ssh_agent   = false             # Forward SSH agent (needs Podman ≥ 5.6)
gpg_agent   = false             # Forward GPG agent
sync_fonts  = true              # Sync ~/.fonts / ~/.local/share/fonts (ro)
sync_icons  = true              # Sync ~/.icons / ~/.local/share/icons (ro)
sync_themes = true              # Sync ~/.themes / ~/.local/share/themes (ro)

[integration.hardware]         # Host device passthrough (all opt-in)
webcam = false
kvm = false

[integration.host_exec]
enabled = false
allowlist = { git = "/usr/bin/git" }  # Alias → absolute path (required when enabled)

[integration.xdg_dirs]
documents = false
downloads = false
pictures  = false
music     = false
videos    = false
desktop   = false
projects  = false

[integration.export]
apps = ["gedit", "nautilus"]    # Export .desktop files for these apps
bins = ["rg", "gcc"]            # Create bin shims for these commands

[integration.terminal]          # OSC features for the guest shell (default: off)
osc = ["7", "133", "title"]     # any decimal OSC code ("7", "133", "1337", a future standard's number) plus aliases "title" (= 0) / "container" (= 777) and "notify-fallback"
path_map = "auto"               # "auto" (default) translates cwd reports; "off" = verbatim container paths

# ── Lifecycle ──────────────────────────────────────────
[lifecycle]
quadlet      = false            # Generate systemd Quadlet files on enable
autostart    = false            # Start container on user login
auto_update  = false            # Label for auto-updates (registry/local)
idle_timeout = "off"            # Guest daemon idle timeout: "off", "30s", "5m", "1h"

# ── systemd dependencies ────────────────────────────────
[systemd]
requires = ["postgres.service", "redis.service"]
after    = ["network-online.target"]

# ── D-Bus ──────────────────────────────────────────────
[dbus]
preset = "portal"               # Named preset: flatpak, gnome, kde, portal, none (default when dbus is on: portal)
talk = ["org.freedesktop.Notifications"]
own  = ["org.mpris.MediaPlayer2.podbox_app"]

# ── Wayland firewall ───────────────────────────────────
[wayland]
firewall = true                 # Enable Wayland protocol firewall
blocked_interfaces = [          # Blocked Wayland globals (default list)
    "zwlr_screencopy_manager_v1",
    "ext_image_copy_capture_v1",
]
```

Omitted keys use their defaults. See the tables above for every supported key.
