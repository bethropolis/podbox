---
description: Fix common podbox issues — find your symptom, run the fix.
---

# Troubleshooting

```bash
podbox doctor         # diagnoses most issues, explains the fix
podbox doctor --fix   # offers to fix them; --yes accepts all
```

| Symptom | Fix |
|---------|-----|
| Container won't start | [Container won't start](#container-wont-start) |
| Container stuck in `removing` | [Stale Podman state](#container-stuck-in-removing-or-inspect-says-container-not-known) |
| Hangs on startup | [D-Bus proxy](#d-bus-proxy-fails-or-container-hangs-on-startup) |
| GUI apps don't appear | [Wayland socket](#gui-apps-dont-appear-wayland-socket-errors) |
| `notify-send`, `xdg-open`, clipboard dead | [Interceptors](#interceptors-not-working) |
| Permission errors in mounted dirs | [UID mismatch](#uid-mismatch-or-permission-errors) |
| SSH agent not forwarded | [SSH agent](#ssh-agent-not-forwarding) |
| Stale image or failed build | [Build](#build-fails-or-produces-a-stale-image) |
| `podbox shell` hangs | [Shell missing](#container-starts-but-podbox-shell-hangs) |
| Wrong colours or missing terminal features | [Terminal identity](#terminal-identity-or-colours-are-wrong) |
| OSC features dead (cwd, prompt marks, titles) | [OSC features not working](#osc-features-not-working-cwd-prompt-marks-titles) |
| Commands hit the wrong container | [Targeting](#commands-target-the-wrong-container) |

## Quick recovery

Won't start? Run this first:

```bash
podbox recover [NAME]        # guided fix; --yes skips prompts
```

Safe and idempotent: reloads systemd, reinstalls Quadlets, rebuilds the
image only if missing, then restarts. Never touches your home or config —
only `podbox remove --home` deletes those.

<details>
<summary>What doctor and recover actually do</summary>

`podbox doctor` groups checks into **Host / Container / Integration** and
ends with a plain-language **Host exposure** summary (network mode, D-Bus
rules, clipboard, agents, host-exec allowlist, extra mounts). Exits non-zero
when anything fails, so scripts can gate on it.

`podbox recover` walks four steps — daemon-reload + reset-failed, Quadlet
reinstall, image rebuild (only when missing), stale-handle cleanup plus
stop/start — confirming each on a TTY.

</details>

## Attaching evidence to a bug report

`podbox doctor` diagnoses and fixes; for a bug report, attach what
`podbox debug` collected instead of screenshots of terminal output:

```bash
podbox debug --bundle podbox-debug.tar.gz   # redacted evidence bundle
podbox debug last                           # just the captured last error
podbox events                               # host-side audit events (journal)
podbox exec <name> -- podbox-guest --diagnose   # guest-side handshake/caps
```

The bundle holds `debug.txt` (versions, what was redacted) plus one
text file per section: resolved config and its `extends` chain,
generated unit files, box/unit state, `podman inspect`, guest-socket
state, bounded journal tails per role, the host-exposure summary,
terminal-env names, cgroup mode, subuid/subgid ranges, and the recent
`last-error.log`. Secret values and your home path are redacted (the
sections that needed it are listed on stderr and in `debug.txt`), and
clipboard contents are never collected. `--no-redact-paths` keeps home
paths verbatim if a maintainer asks for them. Re-running the failing
command with `-v` shows every spawned command (`+ podman … (N ms, exit
0)`); `PODBOX_TIMING=1` adds a phase table at exit.

## Upgrading from podmgr-era installs

Pre-rename installs used the `podmgr` name in image labels, guest binary
names and icon paths, and kept config files directly in
`~/.config/podbox/` instead of `profiles/`. That compatibility is gone:
podbox reads only `podbox.*` labels and `profiles/*.toml`, and guests
answer only to `podbox-guest`/`podbox-clipboard`. To upgrade:

1. Move old configs into place (or let the one-shot mover do it):
   `podbox migrate` moves `~/.config/podbox/<name>.toml` files into
   `~/.config/podbox/profiles/`; files already in `profiles/` are left
   alone. A project `.podmgr.toml` is likewise ignored — rename it to
   `.podbox.toml`.
2. Rebuild images: guests baked into old images carry the old names and
   labels, so `podbox doctor` reports an unknown guest version/protocol
   on them. `podbox build --rebuild <name>` fixes it.
3. Re-export apps and bins (`podbox export ...`): exported icons now live
   under `~/.local/share/icons/podbox/<container>/` instead of
   `icons/podmgr/<container>/`, and launchers from the old layout point at
   the old icon path. Re-running the export rewrites them; the stale
   `icons/podmgr/` tree can then be deleted.

## Container stuck in `removing` or inspect says `container not known`

A stop was killed before Podman could finish its own cleanup. This usually
follows a systemd stop timeout. `podbox status` reports `stopped`, and
`podbox doctor` warns with the recovery command.

```bash
podman ps -a --filter name=<name>   # State: removing
podbox start [NAME]                 # clears the stale handle, then recreates
```

`podbox recover [NAME] --yes` performs the same cleanup when start is not
enough. Only the ephemeral container handle is removed; the home and
definition are untouched. New containers set Podman's `StopTimeout=10` and
systemd's `TimeoutStopSec=30s` so Podman can finish cleanup instead of being
killed mid-removal. Existing containers get those values on the next
`podbox enable [NAME]`.

## Container won't start

```bash
podman ps -a --filter name=<name>      # check container state
podbox logs                            # container output
podbox enable --dry-run                # inspect Quadlets without writing
podbox enable                          # safe to re-run (uses --replace)
```

If Quadlets are installed, also:

```bash
systemctl --user status <name>.service
```

## D-Bus proxy fails or container hangs on startup

`xdg-dbus-proxy` is missing. Install it, or turn D-Bus off:

```bash
which xdg-dbus-proxy   # should print a path
```

```toml
[integration]
dbus = false           # if you don't need D-Bus
```

## GUI apps don't appear / Wayland socket errors

The socket path is baked in at `podbox enable` time. If it changed (e.g.
after a reboot), regenerate:

```bash
echo $WAYLAND_DISPLAY                    # should print wayland-0 or similar
podbox enable                            # regenerate Quadlets (idempotent)
podbox stop && podbox start
```

## X11 apps don't start

For X11 support, enable Wayland and install both host dependencies:
`xwayland-satellite` and `Xwayland`. Then run:

```bash
podbox doctor
systemctl --user status <name>-x11.service
```

If the satellite is missing, install it with your distribution's package
manager or `cargo install xwayland-satellite` where no package is available,
then rerun `podbox enable`. The X11 bridge is per-container; X11 clients in a
container share its display, but the bridge does not use the host X socket.

## Interceptors not working

`notify-send`, `xdg-open`, clipboard, and host-exec all go through the
guest daemon. If it can't reach the host socket, they're silently skipped.

```bash
podbox exec -- ps aux | grep podbox-guest       # daemon running?
podbox exec -- echo $PATH                       # should include /run/podbox/bin
podbox exec -- cat /etc/profile.d/podbox.sh         # PATH injection (fish: /etc/fish/conf.d/podbox.fish)
```

## UID mismatch or permission errors

`UserNS=keep-id` keeps your host IDs: host UID 1000 is container UID 1000.
Container `root` is a different identity — an unprivileged host subuid (for
example 100000) — so a root-run command writes files your user cannot modify.

- Never `chown` a bind-mounted dir from inside the container — it changes
  ownership on the host too.
- Foreign-owned entries inside the home (usually `~/.cache`, left by a run
  under a different userns mapping or by an older podbox that mounted caches
  with `:U`) break writes: mise cannot create its cache, fish cannot write
  history. The guest repairs them automatically on the next start — one
  `podbox-guest: home: repaired ownership of N entry(ies)` line in the logs —
  and `podbox doctor` reports the state before you start. Read-only host
  shares (fonts, icons, themes) keep the host's ownership and are never
  touched by the repair.
- A shared cache volume left root-owned can be repaired once from the host:
  `podman unshare chown -R 0:0 <volume>/_data` (inside `podman unshare`,
  root is your host user). `podbox cache list` shows the volume names.

## SSH agent not forwarding

Needs Podman ≥ 5.6 and:

```toml
[integration]
ssh_agent = true
```

```bash
podbox doctor                             # checks Podman version
grep ssh_agent ~/.config/podbox/profiles/<name>.toml
```

On Podman 5.5 the socket path is baked at `enable` time — if `$SSH_AUTH_SOCK`
changed since (e.g. new login), re-run `podbox disable && podbox enable`.

## `adb`: no permissions / device unauthorized

With `[integration.hardware] usb = true`:

- `podbox doctor` tells you whether any USB node is accessible to your
  user. If none is, install the device's udev rules (`android-tools` /
  `android-udev` for phones) or add yourself to the owning group
  (`plugdev`), then replug.
- Only one adb server can claim a device: `adb kill-server` on the host
  before listing devices in the box.
- "unauthorized" means the phone is waiting on the RSA prompt — accept it
  on the device and run `adb devices` again.

## Build fails or produces a stale image

```bash
podbox build --rebuild
```

Still broken? Clear the build context and rebuild:

```bash
rm -rf ~/.local/share/podbox/<name>/
podbox build --rebuild
```

Custom-build Containerfiles regenerate from TOML on every build — package
and `run.commands` changes are picked up automatically.

## Container starts but `podbox shell` hangs

The shell in `container.shell` isn't installed in the image. Add it to
`[image.packages].install`, then `podbox build --rebuild`.

## Terminal identity or colours are wrong

Symptom: `TERM` is `xterm` instead of the host value, `tput colors` reports
`8`, `TERM_PROGRAM` is empty, or an application reports an unknown terminal.

Cause: the container was created before terminal propagation and host
terminfo support were enabled, or the host terminal's `$TERM` has no terminfo
entry on the host.

Fix: regenerate the unit and recreate the container:

```bash
podbox enable <name>
podbox stop <name>
podbox start <name>
```

Verify from a terminal:

```bash
podbox exec <name> sh -c 'echo TERM=$TERM COLORTERM=$COLORTERM; tput colors'
podbox exec <name> sh -c 'infocmp "$TERM" >/dev/null && echo terminfo ok'
```

`podbox enable` installs a read-only mount of the host terminfo database.
The directory that defines the host's current `$TERM` is selected at
`enable` time, so if you switch to a terminal whose entry lives in a
different directory, rerun `podbox enable` and restart the container. It is
mounted over the container's system terminfo directory, so image-specific
system entries are shadowed while the host database is in use. If you
deliberately set `TERM` in `[container.env]` or pass `-e TERM=...`, that
explicit value wins.

## OSC features not working (cwd, prompt marks, titles)

Symptom: `[integration.terminal]` lists features (`7`, `133`, `title`,
…) but the terminal does not report the container cwd, prompt-jump does
nothing, or titles/badges never appear.

Cause: usually one of four — the image predates the guest snippet, the
env never arrived, the snippet deliberately no-ops, or the terminal
does not honour the sequence. See
[terminal-integration.md](terminal-integration.md) for the full matrix.

Fix, in order:

```bash
podbox doctor                                   # TERM terminfo + terminal identity checks
podbox exec <name> sh -c 'echo $PODBOX_TERMINAL_OSC $PODBOX_PATH_MAP'
podbox exec <name> sh -c 'ls /usr/local/share/podbox/'
podbox build --rebuild <name>                   # if the ls above finds no snippet
```

The snippet no-ops when stdout is not a tty, `TERM=dumb`, or the
terminal already injected its own integration
(`KITTY_SHELL_INTEGRATION`/`VSCODE_INJECTION` set — e.g. kitty's and
VS Code's own integrations already emit these sequences). Inside tmux,
raw OSC 0/2/9/777 are consumed by tmux; notifications need the DCS form
with `set -g allow-passthrough on` and a terminal that parses tmux
passthrough. A user rc that replaces `PS1`/`PROMPT` after `profile.d`
wins over the snippet's A/B marks (OSC 7/title still work); a later
`PROMPT_COMMAND` entry that sets its own title wins over ours.

Terminal-specific dead ends: `alacritty -T/--title` pins the window title
(so OSC 0/2 do nothing), and foot only accepts OSC 52 clipboard writes
while its window is focused.

## Commands target the wrong container

Resolution order: positional `[NAME]` → `-C` → `$PODBOX_CONTAINER` →
active context → picker → single config → embedded default.

```bash
podbox use                  # show current context
podbox use <name>           # set it
podbox use --clear          # clear it
```

## Mount propagation errors (nested mounts not visible)

Symptom: bind mounts or nested mounts created inside the container are not
visible on the host, or `podman` reports mount-propagation errors.

Cause: the root filesystem `/` is not marked `shared`, so mount events do not
propagate across the mount namespace boundary.

Fix: check the current propagation mode and make the root shared:

```bash
findmnt -o PROPAGATION /
sudo mount --make-rshared /
```

To make it persistent across reboots, add the `mount --make-rshared /` step
to your boot sequence (for example via a systemd oneshot unit).

## Slow builds or `overlay` errors in rootless mode

Symptom: image builds are very slow, or fail with overlay/fuse-overlayfs
errors when running rootless podman.

Cause: podman is using the `fuse-overlayfs` storage driver instead of the
kernel's native overlay, usually because the kernel is older than 5.13 or
user-namespace support is disabled.

Diagnose:

```bash
podman info --format '{{.Store.GraphDriverName}}'
```

Fix: upgrade to a kernel >= 5.13 with user namespaces enabled, then reset
the storage:

```bash
podman system reset
```

After reset, `podman info` should report `overlay` as the graph driver.

## Exported app missing from the application menu

Symptom: `podbox export` succeeded but the exported application does not
appear in the desktop menu.

Cause: the generated `.desktop` file fails `TryExec` (the binary is not on
`PATH` inside the container or the shim is stale), or the desktop database
is out of date.

Fix: validate the exported file and refresh the database:

```bash
desktop-file-validate ~/.local/share/applications/<name>.desktop
update-desktop-database ~/.local/share/applications
```

Also verify the `TryExec` line points at an executable that exists.

## Prompt shows "I have no name!"

Symptom: a shell inside the container prints `I have no name!` instead of
the username.

Cause: the image creates a user whose UID collides with an existing UID in
the image's `/etc/passwd`, so NSS cannot resolve the name.

Diagnose inside the container:

```bash
podman exec <container> getent passwd $UID
```

Fix: rebuild with a non-colliding UID; the entrypoint reconciles the image's
user with the host UID (see [guest.md](guest.md#user-setup-and-privilege-drop)).

## `setlocale` warnings

Symptom: commands print warnings such as
`bash: warning: setlocale: LC_ALL: cannot change locale`.

Cause: the locale requested by the host (or by `[container.env]`) is not
generated inside the image.

Diagnose inside the container:

```bash
podman exec <container> locale -a
```

Fix: add the locale packages to `[image.packages].install` (for example
`glibc-langpack-en` on Fedora or `locales` on Debian/Ubuntu) and rebuild,
or drop the offending `LC_*`/`LANG` value from the config.

## Notifications, clipboard or xdg-open do nothing

Symptom: `notify-send`, clipboard copy/paste or `xdg-open` inside the
container silently does nothing.

Cause: the capability was not negotiated during the guest↔host handshake,
or the host socket service is down.

Diagnose:

```bash
systemctl --user status <name>.socket
```

Fix: ensure the socket unit is active and re-run `podbox enable <name>`.
The guest sends a `Hello` on connect; a successful handshake is required
before any interceptor request is served.

## GPU apps fail on NVIDIA

Symptom: GPU-accelerated applications fail to start inside the container on
an NVIDIA host.

Cause: no CDI (Container Device Interface) specification was generated for
the NVIDIA devices, so podman cannot inject them.

Fix: generate the CDI spec and re-enable the container:

```bash
sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml
podbox enable <name>
```

See the NVIDIA container toolkit documentation for details.
