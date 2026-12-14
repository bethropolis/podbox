---
description: podbox host-guest Unix socket protocol — wire format, handshake, message types, capability negotiation, and notify action callbacks.
---

# Host-Guest Socket Protocol

## Wire Format

Length-prefixed JSON over a Unix stream socket:

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/wire_format.svg">
    <img src="assets/wire_format.svg" alt="Message wire format" width="100%" style="max-width: 820px;">
  </picture>
</p>

## Socket Location

| Socket | Path | Created by |
|--------|------|------------|
| Host socket | `$XDG_RUNTIME_DIR/podbox/<name>.sock` | `.socket` Quadlet unit |
| Local guest socket | `/run/podbox/guest-<name>.sock` | `podbox-guest --daemon` |

The host socket is created by systemd before the container starts and persists across restarts. The guest socket is used by interceptor processes to communicate with the local daemon.

## Handshake

**Guest sends:**

```json
{
  "type": "hello",
  "protocol_version": 1,
  "guest_version": "0.10.0",
  "container": "myenv",
  "capabilities": ["notify", "xdg_open", "clipboard", "host_exec"]
}
```

**Host responds:**

```json
{
  "type": "hello_ack",
  "accepted": ["notify", "xdg_open"],
  "rejected": ["clipboard", "host_exec"],
  "idle_timeout_secs": 0
}
```

The handshake decides which capabilities the guest may use
(`0` timeout = disabled). The guest only installs interceptor symlinks for
accepted ones.

## Message Types

### Guest → Host

| Type | Fields |
|------|--------|
| `hello` | `protocol_version`, `guest_version`, `container`, `capabilities` |
| `notify` | `summary`, `body`, `urgency`, `actions` (optional), `app_name` (optional) |
| `xdg_open` | `uri` |
| `clipboard_set` | `text` (at most 8 MiB; larger content gets an `error` reply and leaves the session open) |
| `clipboard_get` | — (the host answers `error` when the selection exceeds 8 MiB) |
| `host_exec` | `cmd`, `args` |
| `host_exec_v2` | `cmd`, `args`, `env` (optional key/value pairs; terminal presentation variables such as `TERM`, `COLORTERM`, `TERM_PROGRAM`, version fields and `LANG` pass; host sockets do not), `cwd` (optional guest working directory; interpreted per the configured [cwd handling](config.md#cwd-handling), defaulting to mapping the container path to the host), `tty` (optional; see [TTY sessions](#tty-sessions) below) — the child's stdin/stdout/stderr arrive as three descriptors via `SCM_RIGHTS` on the same connection |
| `host_exec_signal` | `sig` (optional signal number to relay to a running fd-passing host-exec child) |
| `register_session` | — (pidfd via `SCM_RIGHTS`) |
| `busy` | — |
| `idle_timeout` | — |

### Host → Guest

| Type | Fields |
|------|--------|
| `hello_ack` | `accepted`, `rejected`, `idle_timeout_secs` |
| `clipboard_data` | `text` |
| `host_exec_stdout` | `data` |
| `host_exec_stderr` | `data` |
| `host_exec_output` | `stream` (`stdout`/`stderr`), `data` (raw bytes) — chunked streaming output, only when the guest negotiated `host_exec_stream` |
| `host_exec_done` | `exit_code`, `signal` (optional; the killing signal when the child died of one — `exit_code` is then `128 + signal`) |
| `notify_action_result` | `notification_id` (per-connection counter starting at 1), `action_key` |
| `ping` | — |
| `check_idle` | — (deprecated: the host never sends it; idle shutdown is guest-driven — kept for wire compatibility) |
| `shutdown` | — |

## Notify actions

`actions` is an optional array of `{key, label}`. The host replies with
`notify_action_result` carrying the `notification_id` and the chosen
`action_key`.

```json
{
  "type": "notify",
  "summary": "Build complete",
  "body": "Exit code: 0",
  "actions": [
    { "key": "open", "label": "Open project" },
    { "key": "dismiss", "label": "Dismiss" }
  ]
}
```

Older guests omit `actions`/`app_name` — both default empty server-side.

## Capabilities

One interceptor symlink per capability. Rejected ones are skipped silently —
no symlink, no retries.

| Capability | Interceptor | Description |
|------------|-------------|-------------|
| `notify` | `notify-send` | Desktop notification forwarding |
| `xdg_open` | `xdg-open` | URI opening via host |
| `clipboard` | `podbox-clipboard` | Clipboard sharing |
| `host_exec` | `host-exec` | Execute commands on host |
| `host_exec_stream` | — (requested by `host-exec` alongside `host_exec`) | Chunked raw-byte output streaming; without it the host buffers one frame per pipe |
| `host_exec_fds` | — (requested by `host-exec` alongside `host_exec`) | Attached-stdio sessions: `host_exec_v2` requests carry the child's three stdio descriptors via `SCM_RIGHTS`, so bytes flow through the pipes themselves with no protocol copying; `host_exec_signal` relays signals to the child |

A guest that predates `host_exec_stream` never requests it and keeps
receiving buffered `host_exec_stdout`/`host_exec_stderr` frames, and it
parses the newer `host_exec_done` fine (the extra `signal` field is
ignored). No protocol version bump was needed.

`host_exec_fds` follows the same rule. A guest without it keeps using the
plain `host_exec` frames exactly as before; a host that predates the
capability never grants it, so an acknowledging guest falls back to the
plain path. The child spawned for an fd-passing session sits in its own
process group, so Ctrl-C typed in the guest's terminal reaches it as a
relayed SIGINT rather than killing anything else; the exit is still
reported through the regular `host_exec_done` frame. Each allowlist entry
also defaults to `refuse_home = true`: a V2 request that would start in the
host home is rejected with a typed `not_allowed` error. Legacy `host_exec`
requests are unchanged; see [cwd handling](config.md#cwd-handling).

## Host-exec tiers

Which tier a request runs at is the product of three guest capabilities
(`host_exec`, `host_exec_stream`, `host_exec_fds`), the host config switch
that grants them — all three ride on `integration.host_exec.enabled` in the
handshake, so a host either grants every offered exec capability or none —
and, for the fd tier, whether the guest's stdout is a terminal. The guest
shim always *requests* `host_exec` (required) plus `host_exec_stream` and
`host_exec_fds` (optional); the tiers:

| Granted to the guest | Guest shim sends | Host behaviour |
|---|---|---|
| *(none — `host_exec.enabled = false`)* | — (negotiation fails: the required capability was refused) | Shim exits 1 with the negotiation error; no command runs. |
| `host_exec` only (older guest or older host) | `host_exec` (v1, buffered) | Runs the allowlisted command; output returns as buffered `host_exec_stdout`/`host_exec_stderr` frames, then `host_exec_done`. |
| `host_exec` + `host_exec_stream` | `host_exec` (v1, buffered request) | Output streams as chunked `host_exec_output` frames while the child runs, instead of one buffered frame per pipe. |
| `host_exec` + `host_exec_fds`, stdout not a tty | `host_exec_v2` with `tty = false` and the child's three stdio descriptors via `SCM_RIGHTS` | Child's stdio *is* the attached descriptors (bytes never pass through the protocol); child in its own process group, entry timeout applies, `host_exec_signal` relays SIGINT/SIGTERM/SIGHUP/SIGWINCH. Exit still arrives as one `host_exec_done`. |
| `host_exec` + `host_exec_fds`, stdout is a tty | `host_exec_v2` with `tty = true`, the pty slave three times | See [TTY sessions](#tty-sessions): controlling terminal via `setsid` + `TIOCSCTTY`, no entry timeout. |

Refusals are uniform in the host loop: a `host_exec` frame without the
`host_exec` grant, or a `host_exec_v2` frame without *both* `host_exec` and
`host_exec_fds`, gets a typed `error` reply (`capability '…' not accepted`),
closes any attached descriptors unexecuted, and charges one negotiation
failure (five consecutive failures drop the connection). The allowlist,
argument filter, cwd policy and `refuse_home` guard apply identically at
every tier.

## TTY sessions

A fd-passing `host_exec_v2` request with `tty = true` carries the slave
end of the guest's own pty three times (one descriptor per stdio slot).
The guest allocates the pty when its stdout is a terminal, copies its
terminal's termios and window size onto the slave, and keeps the master
open until the session's exit report arrives — dropping it hangs the
terminal up.

While the session runs, the guest shim relays bytes in both directions:
its stdin into the master, and the master onto its stdout. It also puts
its own terminal into raw mode for the duration, because the child's pty
already carries the original termios and therefore owns line editing and
echo; it restores the caller's termios when the child exits. The guest
closes its own slave copies once the descriptors have been sent, so the
relay reaches end-of-file when the child exits rather than waiting for
the shim itself to return.

The host runs the child as the new session's leader: `setsid` gives it
a process group of its own (the same group `host_exec_signal` targets),
and `TIOCSCTTY` on the inherited stdin makes the pty its controlling
terminal, so the kernel delivers Ctrl-C, job control and window-size
changes on the child directly, the way an interactive shell expects.
An error in that setup aborts the spawn, and the guest sees the same
typed failure a missing command does.

Everything else on the session is unchanged: the cwd policy, the
allowlist and argument filter apply the same way, output flows through
the descriptors rather than the protocol, and the exit arrives as one
`host_exec_done`. The per-entry `timeout` (below) never applies to a
tty session: an interactive child outliving its request is correct
behaviour, not a leak. A window-size change in the guest terminal is
copied onto the pty and its `SIGWINCH` relayed, so full-screen programs
track resizes in either direction.