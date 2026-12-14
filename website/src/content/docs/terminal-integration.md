---
description: Terminal OSC escape-sequence support — cwd reporting (OSC 7), prompt marks (OSC 133/633), tab titles and container badges, notification fallback, and progress — what podbox emits, what each terminal honours, and the security boundaries.
---

# Terminal integration (OSC sequences)

A terminal emulator knows a lot about a shell running directly on the
host: where it is (`OSC 7`), where each command starts and ends
(`OSC 133`), what its tab should be titled, whether it sits in a
container. Inside a podbox container none of its host-side integrations
load, so the terminal treats the session as a foreign shell on a remote
machine. Podbox closes that gap from inside the container: a small
guest shell snippet emits the standard sequences on every prompt, and
the host passes it pure configuration data — no pty interposition, no
protocol change.

Everything here is **opt-in**. With no `[integration.terminal]` section,
nothing is emitted and today's behaviour is unchanged.

## Configuration

```toml
[integration.terminal]
osc = ["7", "133", "title", "container", "notify-fallback"]
path_map = "auto"      # "auto" | "off"
```

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `osc` | string[] | `[]` (off) | Features to enable; every token must be one of `"7"`, `"133"`, `"633"`, `"8"`, `"title"`, `"container"`, `"notify-fallback"`, `"1337"` — unknown or duplicated tokens are a validation error naming the valid set |
| `path_map` | string | `"auto"` | Send the container→host path map (`PODBOX_PATH_MAP`) the guest uses to translate cwd reports (OSC 7/8): `"auto"` builds it from the box's bind mounts (home volume, XDG dirs, `[container.mounts].extra`, the `[project]` root), `"off"` reports container paths verbatim |

The host turns this into environment on `enter`/`exec` sessions only:

| Variable | Meaning |
|----------|---------|
| `PODBOX_TERMINAL_OSC` | The comma-joined `osc` list; the guest snippet and the `notify-send` fallback gate on it |
| `PODBOX_PATH_MAP` | `cont=host;cont2=host2` pairs (`path_map = "auto"` only, and only when mappings exist; paths containing `;`/`=` are skipped rather than escaped) |
| `PODBOX_HOST_NAME` | The real host hostname (from `/proc/sys/kernel/hostname`), used as the OSC 7 hostname when a path maps to a host-visible directory |

The guest daemon writes the snippet itself to
`/usr/local/share/podbox/shell-integration.{sh,fish}` at startup and the
generated `/etc/profile.d/podbox.sh` / `/etc/fish/conf.d/podbox.fish`
source it when `PODBOX_TERMINAL_OSC` is set. **A rebuilt image is
required** for the snippet to exist — the guest in an old image does not
know it, and old guests simply ignore the new env vars.

Inert shells do nothing: the snippet (and the notify fallback) no-op
when stdout is not a tty, when `TERM=dumb`, when the terminal already
injected its own integration (`KITTY_SHELL_INTEGRATION`,
`VSCODE_INJECTION`), or on every re-source.

## Sequences

| Sequence | What it tells the terminal | Emitted by | Verified? |
|----------|---------------------------|------------|-----------|
| `OSC 7` `file://HOST/PATH` | current directory — "new split/tab here", editor terminal cwd | guest prompt hook; path percent-encoded, translated through `PODBOX_PATH_MAP`, hostname = `PODBOX_HOST_NAME` when translated else the container hostname | spec-only, live spike pending (`.plan/artifacts/osc-matrix.md`) |
| `OSC 133` A/B/C/D | prompt start/end, command-output start, command end + exit code (prompt-jump, output selection) | guest hook: A/B in the prompt string (`\[ \]` bash, `%{ %}` zsh, around the wrapped prompt in fish), C on preexec, D on the next prompt | spec-only, live spike pending |
| `OSC 633` (VS Code) | `633;P;Cwd=<path>` cwd report plus A/B/C/D marks around commands when `133` is also usable | guest hook alongside 133; C is the bare marker (VS Code's own C carries the command line — **[H]** unverified here) | spec-only **[H]**, live spike pending |
| `OSC 0` title | tab title `⬢ <box>: <cwd>`, restored (cleared) on shell exit | guest prompt hook + EXIT trap (best effort) | spec-only, live spike pending |
| `OSC 777 container;push/pop` | "this shell is inside a container" badge/palette (VTE/Ptyxis) | push at shell start, pop at exit with `<name>;<runtime>;<uid>` — **[H]** field layout from the published VTE extension description, not live-verified against Ptyxis in this repo | spec-only **[H]**, spike pending |
| `OSC 1337 SetUserVar` | `PODBOX_CONTAINER=<base64 name>` for WezTerm Lua/status bars and external editors; cleared on exit | guest shell start/exit | spec-only, live spike pending |
| `OSC 8` hyperlinks | clickable `file://` links from tools like `ls --hyperlink` | **not rewritten by podbox** — the `"8"` token is accepted as reserved so configs can name it ahead of support; link-producing tools keep emitting container paths (use `podbox translate-path` for editor handoff) | n/a this wave |
| `OSC 99` / `777 notify` / `OSC 9` | terminal-native desktop notifications when the host socket refuses | guest `notify-send` interceptor fallback (details below) | kitty 99 spelling **[H]**; others spec-only, spike pending |
| `OSC 9;4` progress | host-side taskbar/tab progress for long `podbox` operations | host CLI helper (`ui::osc_progress`) — formatter and tty gating exist and are unit-tested; **no call site is wired yet** (build/pull stream child output through their own paths) | deferred |
| `OSC 52` clipboard | terminal-mediated copy from remote programs (nvim, tmux) | **never emitted by podbox** | works through the pty already; terminals gate clipboard *reads* themselves |

### Notify fallback

With `"notify-fallback"` enabled, a container `notify-send` that cannot
reach the host socket (capability off, daemon down) falls back to a
terminal-native sequence on stdout when stdout is a tty:

- **kitty** (`TERM_PROGRAM=kitty`): OSC 99 title/body commands **[H]**
- **VTE-family** (`VTE_VERSION` present) / **Ghostty** / **foot**: OSC 777 `notify`
- **iTerm2 / WezTerm / Windows Terminal / VS Code**: OSC 9 `<summary>: <body>`
- anything else: no sequence, and the historical failure (exit 1)

Summary/body control characters (ESC, BEL, newlines) are stripped before
embedding. Notifications with actions cannot be expressed as OSC and
keep failing loudly on the socket path. The successful socket path is
untouched.

## Security notes

- **Socket-bearing variables never cross.** The terminal identity
  allowlist (`TERM`, `COLORTERM`, `TERM_PROGRAM`, `VTE_VERSION`,
  `KITTY_WINDOW_ID`, …) carries presentation metadata only. Control
  sockets (`KITTY_LISTEN_ON`, `WEZTERM_UNIX_SOCKET`, `VSCODE_IPC_HOOK_CLI`
  and friends) and multiplexer state (`TMUX`, `STY`) stay on the host —
  audited again for this feature with zero additions (see
  `TERMINAL_ENV_KEYS` in `podbox-protocol`).
- **Podbox never emits OSC 52.** Clipboard reads from a container shell
  remain the terminal's own gated decision; enabling an OSC feature
  cannot turn a container program into a silent clipboard reader.
- **Free text is sanitized.** Cwd paths are percent-encoded for OSC 7
  URIs; titles, container names and notification text have control
  bytes stripped (and `;` stripped where it is a field separator), so a
  hostile directory or app name cannot terminate or hijack a sequence.
- **OSC 777/1337 disclose identity to your own terminal:** the box name
  and uid, nothing else — and only because you enabled the feature.

## Troubleshooting

OSC features dead despite the config? Work through, in order:

1. `podbox doctor` — the *TERM terminfo* check resolves your `$TERM`
   inside the container (or against the host databases it mounts), and
   *terminal identity* lists what will be forwarded when OSC is on.
2. Rebuilt image? The snippet ships with the guest; `podbox build
   --rebuild` after upgrading is what puts
   `/usr/local/share/podbox/shell-integration.sh` in the image.
3. `podbox exec -- sh -c 'echo $PODBOX_TERMINAL_OSC'` shows the feature
   list; empty means the host did not send it (config not saved? token
   typo rejected at validate time?).
4. `TERM=dumb`, a non-tty session, or a terminal that injected its own
   integration (`KITTY_SHELL_INTEGRATION` set) all intentionally no-op.
5. Inside tmux, sequences need tmux passthrough (`allow-passthrough`);
   tmux itself consumes most OSCs for its own pane state.

See also the terminal-identity section of
[troubleshooting.md](troubleshooting.md).
