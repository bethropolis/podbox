export interface MountItem {
  host: string;
  guest: string;
  mode: string;
}

export interface EnvVarItem {
  key: string;
  value: string;
}

export interface HostExecItem {
  alias: string;
  path: string;
  /** Optional kill timeout in seconds; `undefined` = none. */
  timeout?: number;
  /** Best-effort argument blocklist; off by default. */
  filter?: boolean;
  /** Create a PATH shim in the container; on by default. */
  shim?: boolean;
  /** Refuse to start the command in host $HOME; on by default. */
  refuseHome?: boolean;
  /** Comma-separated allow glob patterns for the argument sequence. */
  argsAllow?: string;
  /** Comma-separated deny glob patterns matched against any argument. */
  argsDeny?: string;
}

export interface ServiceItem {
  name: string;
  command: string;
  restart: string;
}

/** One `[[provision]]` step. */
export interface ProvisionItem {
  name: string;
  run: string;
  /** Postcondition: must exit 0 after `run` does, or the step counts as failed. Absent = none. */
  verify?: string;
  /** Duration: `30s`, `5m`, `1h`. Default `5m` (served by the schema data). */
  timeout: string;
  /** `warn` keeps going; `abort` stops the run. */
  onFailure: 'warn' | 'abort';
  /** Extra env, applied on top of the PODBOX_* set. */
  envList: EnvVarItem[];
  /** Run as root inside the container. */
  root: boolean;
}

/**
 * One `[security].secrets` entry.
 *
 * `secrets = ["name"]` is shorthand for an env secret targeting the same name;
 * anything beyond that needs the detailed form, which is what `target`,
 * `mode` and `source` select.
 */
export interface SecretItem {
  name: string;
  /** `env` → Secret=…,type=env · `mount` → a file in the container. */
  secretType: 'env' | 'mount';
  /** Destination name inside the container; defaults to `name`. */
  target: string;
  /** File mode for mounts, e.g. `0400`. */
  mode: string;
  /** Source of the value (see `[security].secrets` in docs/config.md). */
  source: 'podman' | 'systemd' | 'file' | 'env' | 'cmd';
  /** Source-specific input: host file path (systemd/file), env var (env), or command (cmd). */
  path: string;
  /** For mounts: env var that receives the container path of the secret. */
  env: string;
  /** Read the host credential with LoadCredentialEncrypted= (systemd/file). */
  encrypted: boolean;
}

/** True when the entry is exactly what `secrets = ["name"]` expands to. */
export const isBareSecret = (s: SecretItem): boolean =>
  s.secretType === 'env' &&
  !s.target.trim() &&
  !s.mode.trim() &&
  s.source === 'podman' &&
  !s.path.trim() &&
  !s.env.trim() &&
  !s.encrypted;
