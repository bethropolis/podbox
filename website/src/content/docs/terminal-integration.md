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
| `osc` | string[] | `[]` (off) | OSC features to enable. Any decimal OSC code is accepted (`"7"`, `"133"`, `"1337"`, or a standard newer than podbox — the guest emits it through its generic `podbox_osc` helper). Aliases: `"title"` = `0`, `"container"` = `777`. `"notify-fallback"` is a behaviour, not a code. Non-numeric typos and duplicates (an alias and its code count as one feature) are validation errors |
| `path_map` | string | `"auto"` | Send the container→host path map (`PODBOX_PATH_MAP`) the guest uses to translate cwd reports (OSC 7/8): `"auto"` builds it from the box's bind mounts (home volume, XDG dirs, `[container.mounts].extra`, the `[project]` root), `"off"` reports container paths verbatim |

The host turns this into environment on `enter`/`exec` sessions only:

| Variable | Meaning |
|----------|---------|
| `PODBOX_TERMINAL_OSC` | The comma-joined `osc` list, canonicalised (numeric codes lose leading zeros, aliases stay words); the guest snippet and the `notify-send` fallback gate on it |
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
| `OSC 7` `file://HOST/PATH` | current directory — "new split/tab here", editor terminal cwd | guest prompt hook; path percent-encoded, translated through `PODBOX_PATH_MAP`, hostname = `PODBOX_HOST_NAME` when translated else the container hostname | emission verified byte-exactly; rendering unverified (no queryable state on the spike host) |
| `OSC 133` A/B/C/D | prompt start/end, command-output start, command end + exit code (prompt-jump, output selection) | guest hook: A/B in the prompt string (`\[ \]` bash, `%{ %}` zsh, around the wrapped prompt in fish), C from `PS0` (bash) or the preexec hook (zsh, fish), D from the prompt hook with the real exit status | emission verified end-to-end in an interactive bash pty transcript; rendering unverified |
| `OSC 633` (VS Code) | `633;P;Cwd=<path>` cwd report plus A/B/C/D marks around commands when `133` is also usable | guest hook alongside 133; C is the bare marker (VS Code's own C carries the command line — **[H]** unverified here) | emission verified; rendering **[H]** (no VS Code install) |
| `OSC 0` title | tab title `⬢ <box>: <cwd>`, restored (cleared) on shell exit | guest prompt hook + EXIT trap (best effort) | verified: title changes in Ghostty, foot and Alacritty |
| `OSC 777 container;push/pop` | "this shell is inside a container" badge/palette (VTE/Ptyxis) | push at shell start, pop at exit with `<name>;<runtime>;<uid>` — **[H]** field layout from the published VTE extension description, not live-verified against Ptyxis in this repo | emission verified; rendering **[H]** (no Ptyxis/VTE terminal) |
| `OSC 1337 SetUserVar` | `PODBOX_CONTAINER=<base64 name>` for WezTerm Lua/status bars and external editors; cleared on exit | guest shell start/exit | emission verified; rendering unverified (no WezTerm/iTerm2) |
| `OSC 8` hyperlinks | clickable `file://` links from tools like `ls --hyperlink` | **not rewritten by podbox** — `"8"` is accepted like any code, but the snippet does not wrap other programs' output; link-producing tools keep emitting container paths (use `podbox translate-path` for editor handoff) | n/a |
| `OSC 99` / `777 notify` / `OSC 9` | terminal-native desktop notifications when the host socket refuses | guest `notify-send` interceptor fallback (details below) | verified on Ghostty and foot (9 and 777); kitty 99 spelling **[H]**; Alacritty implements none |
| `OSC 9;4` progress | host-side taskbar/tab progress for long `podbox` operations | host CLI helper (`ui::osc_progress`) through the shared OSC codec — formatter and tty gating exist and are unit-tested; **no call site is wired yet** (build/pull stream child output through their own paths) | deferred |
| `OSC 52` clipboard | terminal-mediated copy from remote programs (nvim, tmux) | **never emitted by podbox** | verified: Ghostty/Alacritty accept writes, foot accepts only while focused; no terminal answered a read request in the spike |

### Generic emitter

Every sequence the snippet emits goes through one internal helper,
`_podbox_osc CODE PAYLOAD`, which spells `ESC ] code ; payload ST` and
strips control bytes. Two public helpers reuse it:

- `podbox_osc CODE PAYLOAD` — emit any numeric code that is enabled in
  `[integration.terminal].osc`. A terminal standard published after
  this podbox release therefore needs configuration, not a podbox
  update: add its number and call the helper (from `~/.bashrc`, a fish
  function, or a future snippet).
- `podbox_map_path PATH` — print `PATH` translated through
  `PODBOX_PATH_MAP`, for path-bearing sequences.

The named features in the table above are thin wrappers over that
helper, not separate escape-spelling paths, and unknown codes are not
dropped from `PODBOX_TERMINAL_OSC`.

Prompt variables are the one exception to ST: bash's `PS1` and `PS0`
marks terminate with BEL (`_podbox_osc_bel`, still through the same
helper and sanitizer), because ST's trailing backslash would be consumed
by bash's prompt expansion and escape the next character of the prompt
or a user `PS0`.

### Notify fallback

With `"notify-fallback"` enabled, a container `notify-send` that cannot
reach the host socket (capability off, daemon down) falls back to a
terminal-native sequence on stdout when stdout is a tty. Dialects are a
registry row per terminal, matched by `TERM_PROGRAM` first and `TERM`
second:

- **kitty** (`TERM_PROGRAM=kitty`, `TERM=xterm-kitty`): OSC 99
  title/body commands **[H]**
- **Ghostty** (`TERM_PROGRAM=ghostty`, `TERM=xterm-ghostty`/`ghostty`),
  **foot** (`TERM_PROGRAM=foot`, `TERM=foot`/`foot-direct`/`foot-extra`),
  and any other **VTE-family** terminal (`VTE_VERSION` present): OSC 777
  `notify`
- **iTerm2 / WezTerm / Windows Terminal / VS Code**: OSC 9
  `<summary>: <body>`
- anything else: no sequence, and the historical failure (exit 1)

Adding a terminal is a row in the registry (`NOTIFY_TERMINALS` in
`interceptors/notify.rs`), not a new match arm. Every fallback sequence
is built through the shared OSC codec.

Summary/body control characters (ESC, BEL, newlines) are stripped before
embedding. Notifications with actions cannot be expressed as OSC and
keep failing loudly on the socket path. The successful socket path is
untouched.

Measured on the spike host (Ghostty 1.4, foot 1.28, Alacritty 0.17): Ghostty
and foot deliver both OSC 9 and OSC 777; Alacritty delivers neither, so its
fallback stays on the failure path. kitty, WezTerm, Ptyxis, VS Code, Zed and
iTerm2 were not available and stay unverified.

## Terminal quirks found in the spike

These are worth knowing when a sequence appears dead:

- **Alacritty `-T`/`--title` pins the window title**, so OSC 0/2 no longer
  change it. Launch it without the flag (or leave `dynamic_title` alone).
- **foot gates OSC 52 writes on window focus** and logs
  `client tried to write to clipboard data while window was unfocused`.
  Its knob is `[main] security.osc52`.
- **tmux consumes raw OSC 0/2 and OSC 9/777.** Inside tmux, titles become
  pane titles (`#{pane_title}`), and a notification only reaches the outer
  terminal as a DCS-wrapped sequence (`ESC Ptmux; ESC ESC ]9;… BEL ESC \`)
  with `set -g allow-passthrough on` — and only if that terminal parses tmux
  passthrough (Ghostty does, foot does not).
- **A later `PROMPT_COMMAND` entry can overwrite the tab title.** podbox
  prepends its prompt hook (it must see the command's exit status first), so
  a distro rc that appends its own `OSC 0` title wins the last word. Remove
  that entry if you want the `⬢ <box>: <cwd>` title.
- **bash closes a command block on every prompt.** The command-start mark
  comes from `PS0` (which bash does not print for an empty line), but the
  end mark has to be emitted whenever the prompt appears, so pressing Enter
  on an empty line closes a zero-length block. Terminals render nothing for
  it.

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
  Verified: an embedded `ESC ]0;…` inside a payload still produces exactly
  one sequence.
- **Clipboard reads stay the terminal's decision.** podbox never emits
  OSC 52, including through `podbox_osc` (the helper still name-gates it);
  a program that *does* ask learns only what the terminal chooses to hand
  over.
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
5. Inside tmux, sequences need tmux passthrough: raw OSC 0/2/9/777 are
   consumed by tmux. Notifications reach the outer terminal only as a
   DCS-wrapped sequence with `set -g allow-passthrough on`, and only in a
   terminal that parses tmux passthrough (Ghostty does, foot does not).

See also the terminal-identity section of
[troubleshooting.md](troubleshooting.md).
