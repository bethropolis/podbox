use std::path::PathBuf;

/// Home directory, or `/root` when none can be determined (mirrors
/// `env::resolve`). Never a literal `~`: that is a *relative* path, so
/// using it as a host path would silently create `./~/...` under the CWD
/// instead of failing loudly in a location the user can see.
fn home_or_root() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/root"))
}

/// Default home directory for a container: `~/containers/<name>`.
pub fn default_home(name: &str) -> PathBuf {
    home_or_root().join("containers").join(name)
}

pub fn expand_tilde(path: &str) -> PathBuf {
    expand_tilde_with(path, dirs::home_dir().as_deref())
}

/// [`expand_tilde`] with the home directory supplied by the caller.
///
/// Pure, so parse-time home injection (`Config::parse_with_home`) and
/// tests need no process-environment mutation. `None` leaves a leading
/// `~`/`~/` untouched — the `dirs::home_dir() == None` behaviour (e.g.
/// wasm, where the Studio expands a literal `~`).
pub fn expand_tilde_with(path: &str, home: Option<&std::path::Path>) -> PathBuf {
    if let Some(stripped) = path.strip_prefix("~/") {
        if let Some(home) = home {
            return home.join(stripped);
        }
    }
    if path == "~" {
        if let Some(home) = home {
            return home.to_path_buf();
        }
    }
    PathBuf::from(path)
}

pub fn config_dir() -> PathBuf {
    config_dir_from(dirs::config_dir(), dirs::home_dir())
}

/// Pure fallback derivation for [`config_dir`], factored out so tests need
/// no environment mutation.
///
/// `dirs::config_dir()` is `None` when both `$XDG_CONFIG_HOME` and `$HOME`
/// are unset; fall back to the `$HOME`-based path, then to `/root` (see
/// [`home_or_root`]). The result is always absolute — never a literal `~`,
/// which would be relative to the CWD and create a `./~/...` directory.
fn config_dir_from(config: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = config {
        return dir.join("podbox");
    }
    home.unwrap_or_else(|| PathBuf::from("/root"))
        .join(".config")
        .join("podbox")
}

/// Canonical profiles directory: ~/.config/podbox/profiles/
pub fn profiles_dir() -> PathBuf {
    config_dir().join("profiles")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_dir_fallback_uses_home_then_absolute_root() {
        assert_eq!(
            config_dir_from(
                Some(PathBuf::from("/xdg-config")),
                Some(PathBuf::from("/home/user"))
            ),
            PathBuf::from("/xdg-config/podbox")
        );
        assert_eq!(
            config_dir_from(None, Some(PathBuf::from("/home/user"))),
            PathBuf::from("/home/user/.config/podbox")
        );
        // Neither source available: still absolute, never a literal `~`
        // (which would create `./~/.config/podbox` under the CWD).
        let neither = config_dir_from(None, None);
        assert_eq!(neither, PathBuf::from("/root/.config/podbox"));
        assert!(neither.is_absolute());
    }

    #[test]
    fn test_expand_tilde() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand_tilde("~/foo"), home.join("foo"));
        assert_eq!(expand_tilde("~"), home.clone());
        assert_eq!(expand_tilde("/foo/bar"), PathBuf::from("/foo/bar"));
    }

    #[test]
    fn test_expand_tilde_with_injected_home() {
        let injected = std::path::Path::new("/injected/home");
        assert_eq!(
            expand_tilde_with("~/foo", Some(injected)),
            PathBuf::from("/injected/home/foo")
        );
        assert_eq!(expand_tilde_with("~", Some(injected)), injected);
        // No home available: `~` spellings pass through (wasm/`dirs` None).
        assert_eq!(expand_tilde_with("~/foo", None), PathBuf::from("~/foo"));
        assert_eq!(expand_tilde_with("~", None), PathBuf::from("~"));
        assert_eq!(
            expand_tilde_with("/foo/bar", Some(injected)),
            PathBuf::from("/foo/bar")
        );
    }
}
