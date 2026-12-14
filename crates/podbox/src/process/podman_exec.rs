//! Typed builder for a `podman exec` argv.
//!
//! Session commands used to thread a bare `Vec<OsString>` plus a remembered
//! container-name index, splicing `--env` flags in at that index. The index
//! was load-bearing: searching the argv for the name slot misplaces flags
//! when the user or a command argument equals the container name. Here the
//! slot is structural — [`PodmanExec::to_argv`] always renders flags, then
//! env, then the container, then the command — so late env additions (the
//! container `PATH`, bridged git identity) are plain pushes in call order,
//! never splices at a remembered position.

use std::ffi::OsString;

/// A `podman exec` invocation under construction.
///
/// Rendering order is fixed: `exec`, the mode flag, any extra flags, `-u`,
/// `-w`, `--env=K=V` entries in insertion order, the container name, then
/// the command. Callers that push env after construction therefore keep
/// exactly the argv order the old splice-at-name construction produced.
///
/// The container name is stored as given: callers validate user-supplied
/// names (see `config::validate_container_name`) before constructing this.
#[derive(Clone, Debug)]
pub struct PodmanExec {
    /// Render `-it` instead of `-i` (ignored while detached).
    tty: bool,
    /// Render `-d` instead of an interactive flag.
    detached: bool,
    /// `-u <user>`; absent for root sessions, which keep the image user.
    user: Option<String>,
    /// `-w <dir>`.
    workdir: Option<String>,
    /// `--env=K=V` entries, rendered in insertion order.
    env: Vec<(String, String)>,
    /// Container runtime name; rendered after every flag and env entry.
    container: String,
    /// Command and its arguments, rendered after the container name.
    cmd: Vec<OsString>,
    /// Escape-hatch flags, rendered after the mode flag, before `-u`/`-w`.
    extra_flags: Vec<OsString>,
}

impl PodmanExec {
    /// Start an exec against `container` (already validated by the caller).
    ///
    /// Defaults to the interactive non-tty form (`-i`, no user, no
    /// workdir); use [`tty`](Self::tty)/[`detached`](Self::detached) and
    /// the other builders to shape it.
    pub fn new(container: impl Into<String>) -> Self {
        Self {
            tty: false,
            detached: false,
            user: None,
            workdir: None,
            env: Vec::new(),
            container: container.into(),
            cmd: Vec::new(),
            extra_flags: Vec::new(),
        }
    }

    /// Request a tty: render `-it` instead of `-i`.
    ///
    /// Has no effect while [`detached`](Self::detached) is set.
    pub fn tty(&mut self, tty: bool) -> &mut Self {
        self.tty = tty;
        self
    }

    /// Detach: render `-d` in place of the interactive flag, as `run` does.
    pub fn detached(&mut self, detached: bool) -> &mut Self {
        self.detached = detached;
        self
    }

    /// Run as `user` (`-u <user>`). Sessions that never call this keep the
    /// image's default user — notably root `exec`, passed no `-u` at all.
    pub fn user(&mut self, user: impl Into<String>) -> &mut Self {
        self.user = Some(user.into());
        self
    }

    /// Run in `workdir` (`-w <dir>`).
    pub fn workdir(&mut self, workdir: impl Into<String>) -> &mut Self {
        self.workdir = Some(workdir.into());
        self
    }

    /// Append one `--env=<key>=<value>` entry.
    ///
    /// Entries render after `-u`/`-w` and before the container name, in
    /// the order they were pushed — push order is argv order.
    pub fn env(&mut self, key: impl Into<String>, value: impl Into<String>) -> &mut Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Append several `--env` entries, in iteration order.
    pub fn envs<I, K, V>(&mut self, envs: I) -> &mut Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        self.env.extend(
            envs.into_iter()
                .map(|(key, value)| (key.into(), value.into())),
        );
        self
    }

    /// Append one command argument, rendered after the container name.
    pub fn arg(&mut self, arg: impl Into<OsString>) -> &mut Self {
        self.cmd.push(arg.into());
        self
    }

    /// Append command arguments, rendered after the container name.
    pub fn args<S: AsRef<str>>(&mut self, args: &[S]) -> &mut Self {
        self.cmd
            .extend(args.iter().map(|arg| OsString::from(arg.as_ref())));
        self
    }

    /// Append one escape-hatch flag, rendered after the mode flag.
    pub fn extra_flag(&mut self, flag: impl Into<OsString>) -> &mut Self {
        self.extra_flags.push(flag.into());
        self
    }

    /// Index of the container-name slot in [`to_argv`](Self::to_argv)'s
    /// output.
    ///
    /// Computed from the builder's shape, never by searching the rendered
    /// argv: the name can also appear as the `-u` user, an env value, or a
    /// command argument, and any search misplaces the slot in those cases.
    pub fn name_index(&self) -> usize {
        // "exec" + mode flag, extra flags, -u pair, -w pair, env entries.
        2 + self.extra_flags.len()
            + usize::from(self.user.is_some()) * 2
            + usize::from(self.workdir.is_some()) * 2
            + self.env.len()
    }

    /// Render the full `podman exec` argv (without the `podman` program).
    pub fn to_argv(&self) -> Vec<OsString> {
        let mut argv: Vec<OsString> = vec![
            "exec".into(),
            if self.detached {
                "-d".into()
            } else if self.tty {
                "-it".into()
            } else {
                "-i".into()
            },
        ];
        argv.extend(self.extra_flags.iter().cloned());
        if let Some(user) = &self.user {
            argv.push("-u".into());
            argv.push(user.into());
        }
        if let Some(workdir) = &self.workdir {
            argv.push("-w".into());
            argv.push(workdir.into());
        }
        for (key, value) in &self.env {
            argv.push(format!("--env={key}={value}").into());
        }
        argv.push(self.container.clone().into());
        argv.extend(self.cmd.iter().cloned());
        argv
    }
}

#[cfg(test)]
mod tests {
    use super::PodmanExec;

    fn rendered(exec: &PodmanExec) -> Vec<String> {
        exec.to_argv()
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn tty_on_renders_it_and_off_renders_i() {
        let mut with_tty = PodmanExec::new("dev");
        with_tty.tty(true).arg("sh");
        assert_eq!(rendered(&with_tty), ["exec", "-it", "dev", "sh"]);

        let mut without_tty = PodmanExec::new("dev");
        without_tty.tty(false).arg("sh");
        assert_eq!(rendered(&without_tty), ["exec", "-i", "dev", "sh"]);
    }

    #[test]
    fn detached_replaces_the_interactive_flag() {
        // `run` shape: -d in the flag slot, -u next, no -i/-t anywhere,
        // even if tty was also requested.
        let mut exec = PodmanExec::new("dev");
        exec.detached(true).tty(true).user("bet").arg("app");
        assert_eq!(rendered(&exec), ["exec", "-d", "-u", "bet", "dev", "app"]);
    }

    #[test]
    fn user_and_workdir_render_in_order_before_env() {
        let mut exec = PodmanExec::new("dev");
        exec.tty(true)
            .user("bet")
            .workdir("/home/bet/work")
            .env("TERM", "xterm-256color")
            .arg("sh");
        assert_eq!(
            rendered(&exec),
            [
                "exec",
                "-it",
                "-u",
                "bet",
                "-w",
                "/home/bet/work",
                "--env=TERM=xterm-256color",
                "dev",
                "sh",
            ]
        );
    }

    #[test]
    fn no_user_no_workdir_is_the_root_exec_shape() {
        // `podbox exec --root`: neither -u nor -w is emitted.
        let mut exec = PodmanExec::new("dev");
        exec.tty(true).arg("id");
        assert_eq!(rendered(&exec), ["exec", "-it", "dev", "id"]);
    }

    #[test]
    fn env_renders_in_insertion_order_before_the_container() {
        let mut exec = PodmanExec::new("dev");
        exec.env("B", "2")
            .env("A", "1")
            .envs([("C", "3"), ("TOKEN", "a=b")])
            .args(&["echo", "hi"]);
        assert_eq!(
            rendered(&exec),
            [
                "exec",
                "-i",
                "--env=B=2",
                "--env=A=1",
                "--env=C=3",
                "--env=TOKEN=a=b",
                "dev",
                "echo",
                "hi",
            ]
        );
    }

    #[test]
    fn extra_flags_render_after_the_mode_flag() {
        let mut exec = PodmanExec::new("dev");
        exec.tty(true)
            .extra_flag("--privileged")
            .user("bet")
            .arg("sh");
        assert_eq!(
            rendered(&exec),
            ["exec", "-it", "--privileged", "-u", "bet", "dev", "sh"]
        );
    }

    #[test]
    fn name_index_points_at_the_container_slot() {
        let mut exec = PodmanExec::new("dev");
        exec.tty(true).user("bet").workdir("/work").env("A", "1");
        let argv = rendered(&exec);
        assert_eq!(argv[exec.name_index()], "dev");
        assert_eq!(exec.name_index(), 7);
    }

    #[test]
    fn name_index_survives_user_equal_to_container_name() {
        // The historical bug: a first-match search for the name lands on
        // the -u value. The structural index must not move.
        let mut exec = PodmanExec::new("dev");
        exec.tty(true).user("dev").arg("sh");
        exec.env("GIT_AUTHOR_NAME", "x");
        assert_eq!(
            rendered(&exec),
            [
                "exec",
                "-it",
                "-u",
                "dev",
                "--env=GIT_AUTHOR_NAME=x",
                "dev",
                "sh"
            ]
        );
        assert_eq!(rendered(&exec)[exec.name_index()], "dev");
    }

    #[test]
    fn name_index_survives_command_equal_to_container_name() {
        // The other historical bug: a last-match search lands on the
        // command argument and puts flags after the container name.
        let mut exec = PodmanExec::new("dev");
        exec.tty(true).user("bet").arg("dev");
        exec.env("GIT_AUTHOR_NAME", "x");
        assert_eq!(
            rendered(&exec),
            [
                "exec",
                "-it",
                "-u",
                "bet",
                "--env=GIT_AUTHOR_NAME=x",
                "dev",
                "dev"
            ]
        );
        assert_eq!(rendered(&exec)[exec.name_index()], "dev");
    }

    #[test]
    fn name_index_survives_env_value_equal_to_container_name() {
        let mut exec = PodmanExec::new("dev");
        exec.env("HOSTNAME", "dev")
            .env("PATH", "/usr/bin")
            .arg("sh");
        assert_eq!(exec.name_index(), 4);
        assert_eq!(rendered(&exec)[exec.name_index()], "dev");
    }

    #[test]
    fn late_env_pushes_stay_before_the_container_in_push_order() {
        // The session flow: explicit env first, then the container PATH
        // (pushed after ensure_running), then bridged git identity — the
        // same order the old splice-at-name produced.
        let mut exec = PodmanExec::new("dev");
        exec.tty(true).user("bet").env("EXPLICIT", "1").arg("sh");
        exec.env("PATH", "/home/bet/.local/bin:/usr/bin");
        exec.env("GIT_AUTHOR_NAME", "bet");
        assert_eq!(
            rendered(&exec),
            [
                "exec",
                "-it",
                "-u",
                "bet",
                "--env=EXPLICIT=1",
                "--env=PATH=/home/bet/.local/bin:/usr/bin",
                "--env=GIT_AUTHOR_NAME=bet",
                "dev",
                "sh",
            ]
        );
    }
}
