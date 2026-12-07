//! Host-exec allowlist suggestions.
//!
//! Mirrors `HOST_EXEC_SUGGESTIONS` in the web Studio
//! (`website/src/design/islands/studio/schema.ts`) so the wizard offers the
//! same one-click set. `website/scripts/check-studio-parity.ts` compares the
//! two lists; change both together.

/// A host command the wizard can add to `[integration.host_exec.allowlist]`.
#[derive(Debug, Clone, Copy)]
pub struct Suggestion {
    pub alias: &'static str,
    pub path: &'static str,
    pub hint: &'static str,
}

/// Commands worth offering one click away. Any absolute path can still be
/// typed by hand after the list.
pub const SUGGESTIONS: &[Suggestion] = &[
    Suggestion {
        alias: "git",
        path: "/usr/bin/git",
        hint: "version control",
    },
    Suggestion {
        alias: "gh",
        path: "/usr/bin/gh",
        hint: "GitHub CLI",
    },
    Suggestion {
        alias: "podman",
        path: "/usr/bin/podman",
        hint: "host containers",
    },
    Suggestion {
        alias: "docker",
        path: "/usr/bin/docker",
        hint: "host containers",
    },
    Suggestion {
        alias: "rsync",
        path: "/usr/bin/rsync",
        hint: "file sync",
    },
    Suggestion {
        alias: "make",
        path: "/usr/bin/make",
        hint: "builds",
    },
    Suggestion {
        alias: "systemctl",
        path: "/usr/bin/systemctl",
        hint: "user services",
    },
    Suggestion {
        alias: "journalctl",
        path: "/usr/bin/journalctl",
        hint: "host logs",
    },
    Suggestion {
        alias: "ssh",
        path: "/usr/bin/ssh",
        hint: "remote hosts",
    },
    Suggestion {
        alias: "kubectl",
        path: "/usr/bin/kubectl",
        hint: "Kubernetes",
    },
    Suggestion {
        alias: "helm",
        path: "/usr/bin/helm",
        hint: "Helm charts",
    },
    Suggestion {
        alias: "terraform",
        path: "/usr/bin/terraform",
        hint: "infrastructure",
    },
    Suggestion {
        alias: "python3",
        path: "/usr/bin/python3",
        hint: "scripts",
    },
    Suggestion {
        alias: "node",
        path: "/usr/bin/node",
        hint: "scripts",
    },
    Suggestion {
        alias: "jq",
        path: "/usr/bin/jq",
        hint: "JSON",
    },
    Suggestion {
        alias: "lsof",
        path: "/usr/bin/lsof",
        hint: "open files",
    },
    Suggestion {
        alias: "ss",
        path: "/usr/bin/ss",
        hint: "sockets",
    },
    Suggestion {
        alias: "podbox",
        path: "/usr/local/bin/podbox",
        hint: "nested podbox",
    },
];
