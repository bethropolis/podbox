// Reverse of generateStudioToml: parsed podbox.toml -> studio state patch.
//
// Scalar fields come straight from schema FIELDS (one line per field);
// only genuinely custom shapes and legacy-key back-compat have hand-written
// readers below. Unknown keys are ignored; missing keys keep current state.

import type { StudioValues } from './useStudioState';
import type { MountItem, EnvVarItem, HostExecItem, ProvisionItem, SecretItem, ServiceItem } from './types';
import { FIELDS, cacheOrder, provisionTimeout, getPath, coerceScalar } from './schema';

type Patch = Partial<StudioValues>;

const str = (v: unknown): string | undefined => (typeof v === 'string' ? v : undefined);
const bool = (v: unknown): boolean | undefined => (typeof v === 'boolean' ? v : undefined);
const strArr = (v: unknown): string[] | undefined =>
  Array.isArray(v) ? v.filter((e): e is string => typeof e === 'string') : undefined;

function parseMounts(list: string[] | undefined): MountItem[] | undefined {
  if (!list) return undefined;
  return list.flatMap((m) => {
    const parts = m.split(':');
    if (parts.length < 2) return [];
    const mode = parts.length > 2 ? parts.pop()! : 'z';
    const guest = parts.pop()!;
    const host = parts.join(':');
    if (!host.trim() || !guest.trim()) return [];
    return [{ host: host.trim(), guest: guest.trim(), mode: mode.trim() || 'z' }];
  });
}

function parseEnv(rec: unknown): EnvVarItem[] | undefined {
  if (!rec || typeof rec !== 'object') return undefined;
  return Object.entries(rec as Record<string, unknown>)
    // `forward` is a list in the same table, not a KEY=value pair.
    .filter(([key, value]) => key !== 'forward' && typeof value === 'string')
    .map(([key, value]) => ({ key, value: value as string }));
}

/** `secrets = ["a"]` or `[[security.secrets]]` — both land in the same list. */
function parseSecrets(rec: unknown): SecretItem[] | undefined {
  if (!Array.isArray(rec)) return undefined;
  const out: SecretItem[] = [];
  for (const entry of rec) {
    if (typeof entry === 'string') {
      if (entry.trim())
        out.push({
          name: entry,
          secretType: 'env',
          target: '',
          mode: '',
          source: 'podman',
          path: '',
          env: '',
          encrypted: false,
        });
      continue;
    }
    if (entry && typeof entry === 'object') {
      const t = entry as Record<string, unknown>;
      const name = str(t.name);
      if (!name) continue;
      const rawSource = str(t.source);
      const source =
        rawSource === 'systemd' || rawSource === 'file' || rawSource === 'env' || rawSource === 'cmd'
          ? rawSource
          : 'podman';
      out.push({
        name,
        secretType: t.type === 'mount' ? 'mount' : 'env',
        target: str(t.target) ?? '',
        mode: str(t.mode) ?? '',
        source,
        path: str(t.path) ?? '',
        env: str(t.env) ?? '',
        encrypted: bool(t.encrypted) ?? false,
      });
    }
  }
  return out.length > 0 ? out : undefined;
}

function parseAllowlist(rec: unknown): HostExecItem[] | undefined {
  if (!rec || typeof rec !== 'object') return undefined;
  const num = (v: unknown): number | undefined =>
    typeof v === 'number' && Number.isFinite(v) ? v : undefined;
  return Object.entries(rec as Record<string, unknown>)
    .map(([alias, v]) => {
      // Simple `alias = "path"` or the detailed table form
      // `{ path = "...", timeout = 30 }` the engine accepts.
      if (typeof v === 'string') return { alias, path: v };
      if (v && typeof v === 'object') {
        const detail = v as Record<string, unknown>;
        return {
          alias,
          path: typeof detail.path === 'string' ? detail.path : '',
          timeout: num(detail.timeout),
          filter: bool(detail.filter),
          shim: bool(detail.shim),
          refuseHome: bool(detail.refuse_home),
          argsAllow: Array.isArray((detail.args as any)?.allow)
            ? ((detail.args as any).allow as unknown[]).filter((x): x is string => typeof x === 'string').join(', ')
            : undefined,
          argsDeny: Array.isArray((detail.args as any)?.deny)
            ? ((detail.args as any).deny as unknown[]).filter((x): x is string => typeof x === 'string').join(', ')
            : undefined,
        };
      }
      return { alias, path: '', timeout: undefined };
    })
    .filter((e) => e.path !== '' || e.timeout !== undefined);
}

function parseServices(rec: unknown): ServiceItem[] | undefined {
  if (!rec || typeof rec !== 'object') return undefined;
  const out: ServiceItem[] = [];
  for (const [name, svc] of Object.entries(rec as Record<string, unknown>)) {
    if (typeof svc === 'string') {
      if (name.trim() && svc.trim()) out.push({ name, command: svc, restart: 'on-failure' });
    } else if (svc && typeof svc === 'object') {
      const detail = svc as Record<string, unknown>;
      if (typeof detail.command === 'string' && detail.command.trim()) {
        out.push({
          name,
          command: detail.command,
          restart: typeof detail.restart === 'string' ? detail.restart : 'on-failure',
        });
      }
    }
  }
  return out;
}

// `[storage.shared_caches]` / `[storage.host_caches]` are flat name->bool
// tables; canonical order first, unknown names preserved after.
function parseCacheFlags(rec: unknown): string[] | undefined {
  if (!rec || typeof rec !== 'object') return undefined;
  const entries = rec as Record<string, unknown>;
  const order = cacheOrder();
  return order.filter((c) => entries[c] === true).concat(
    Object.keys(entries).filter((k) => !order.includes(k) && entries[k] === true),
  );
}

/** `[[provision]]` array-of-tables → step list, in declared order. */
function parseProvisionSteps(rec: unknown): ProvisionItem[] | undefined {
  if (!Array.isArray(rec)) return undefined;
  return rec.flatMap((entry) => {
    if (!entry || typeof entry !== 'object') return [];
    const t = entry as Record<string, unknown>;
    const name = str(t.name);
    const run = str(t.run);
    // A step without both is not loadable; keep the rest.
    if (!name?.trim() || !run?.trim()) return [];
    return [{
      name,
      run,
      verify: str(t.verify),
      timeout: str(t.timeout) ?? provisionTimeout(),
      onFailure: t.on_failure === 'abort' ? 'abort' : 'warn',
      envList: parseEnv(t.env) ?? [],
      root: bool(t.root) ?? false,
    }];
  });
}

/** `parse_toml_to_json` hands Rust `BTreeMap`s back as JS `Map`s. `Object
 * entries`/property reads can't see Map entries, so any allowlist, env table,
 * cache table, or other map-shaped TOML table silently collapses to nothing.
 * Convert nested Maps to plain objects so the import pipeline sees them on
 * the wasm path exactly as it does on the smol-toml fallback path. */
function toPlain(v: unknown): unknown {
  if (v instanceof Map) {
    const out: Record<string, unknown> = {};
    for (const [k, val] of v.entries()) out[String(k)] = toPlain(val);
    return out;
  }
  if (Array.isArray(v)) return v.map(toPlain);
  if (v && typeof v === 'object') {
    const out: Record<string, unknown> = {};
    for (const [k, val] of Object.entries(v)) out[k] = toPlain(val);
    return out;
  }
  return v;
}

export function tomlToPatch(doc: Record<string, any>): Patch {
  const root = toPlain(doc) as Record<string, any>;
  const patch: Record<string, any> = { activePreset: 'custom' };
  const sec = (name: string): Record<string, any> =>
    root?.[name] && typeof root[name] === 'object' ? root[name] : {};

  // Generic scalars: every FIELDS entry reads its TOML path.
  for (const f of FIELDS) {
    const coerced = coerceScalar(f.kind, getPath(root, f.tomlPath));
    if (coerced !== undefined) patch[f.stateKey] = coerced;
  }

  const image = sec('image');
  // `base` selects the custom-URI mode; legacy `preset` selects a preset.
  // (The generic pass above ignores both: they share one state switch.)
  if (str(image.preset) !== undefined) {
    patch.imageType = 'preset';
    patch.selectedPresetDistro = image.preset!;
  } else if (str(image.base) !== undefined) {
    patch.imageType = 'custom';
    patch.customImageBase = image.base!;
  }
  // Legacy flat keys from older Studio exports.
  if (str(image.prebuilt) !== undefined && str(image.image) === undefined) {
    patch.imagePrebuiltRef = image.prebuilt;
  }
  if (str(image.package_manager) !== undefined) {
    const pkgs = sec('image').packages;
    if (!pkgs || typeof pkgs !== 'object' || (pkgs as Record<string, unknown>).manager === undefined) {
      patch.packageManager = image.package_manager;
    }
  }
  const pkgsRaw = image.packages;
  if (Array.isArray(pkgsRaw)) {
    const pkgs = strArr(pkgsRaw);
    if (pkgs) patch.packagesInstallList = pkgs;
  }
  if (Array.isArray(image.remove_packages)) {
    const rm = strArr(image.remove_packages);
    if (rm) patch.packagesRemoveList = rm;
  }
  const runRaw = image.run;
  if (Array.isArray(runRaw)) {
    const run = strArr(runRaw);
    if (run) patch.runCommands = run;
  } else if (runRaw && typeof runRaw === 'object' && !Array.isArray(runRaw)) {
    const run = strArr((runRaw as Record<string, unknown>).commands);
    if (run) patch.runCommands = run;
  }

  const container = sec('container');
  const cname = str(container.name);
  if (cname !== undefined) {
    const clean = cname.toLowerCase().replace(/[^a-z0-9_-]/g, '');
    patch.containerName = clean;
    if (str(image.name) === undefined) patch.imageName = clean;
    patch.containerHome = `~/containers/${clean}`;
  }
  if (str(container.home) !== undefined) patch.containerHome = container.home;
  const mountsObj =
    container.mounts && typeof container.mounts === 'object' && !Array.isArray(container.mounts)
      ? (container.mounts as Record<string, unknown>)
      : undefined;
  // Legacy flat `mounts` list.
  const mounts = parseMounts(strArr(mountsObj?.extra) ?? strArr(container.mounts));
  if (mounts) patch.extraMounts = mounts;
  const secrets = parseSecrets(sec('security').secrets);
  if (secrets) patch.secrets = secrets;

  const env = parseEnv(container.env);
  if (env) patch.envVars = env;
  const envRec = container.env as Record<string, unknown> | undefined;
  const forward = strArr(envRec?.forward);
  if (forward) patch.envForward = forward;
  const services = parseServices(container.services);
  if (services) patch.services = services;

  const storage = sec('storage');
  const sharedCaches = parseCacheFlags(storage.shared_caches);
  if (sharedCaches) patch.sharedCaches = sharedCaches;
  const hostCaches = parseCacheFlags(storage.host_caches);
  if (hostCaches) patch.hostCaches = hostCaches;

  const provision = parseProvisionSteps((root as Record<string, any>).provision);
  if (provision) patch.provisionSteps = provision;

  const integration = sec('integration');
  // gpu accepts bare bools or "auto"/"nvidia"/"true"/"false" strings.
  if (typeof integration.gpu === 'boolean' || typeof integration.gpu === 'string') {
    patch.intGpu = String(integration.gpu);
  }
  const hostExec = integration.host_exec as any;
  if (hostExec && typeof hostExec === 'object') {
    if (bool(hostExec.enabled) !== undefined) patch.hostExecEnabled = hostExec.enabled;
    if (typeof hostExec.cwd === 'string') patch.hostExecCwd = hostExec.cwd;
    if (typeof hostExec.approval === 'string') patch.hostExecApproval = hostExec.approval;
    const allow = parseAllowlist(hostExec.allowlist);
    if (allow) patch.hostExecList = allow;
  }

  // `xdg_open = { enabled, allowed_schemes }` — the bool form arrives through
  // the generic pass above; naming schemes without `enabled` still enables
  // (the engine's rule), so an import of either shape lands in state.
  const xdgOpen = integration.xdg_open as Record<string, unknown> | undefined;
  if (xdgOpen && typeof xdgOpen === 'object') {
    patch.intXdgOpen = bool(xdgOpen.enabled) ?? true;
    const schemes = strArr(xdgOpen.allowed_schemes);
    if (schemes) patch.intXdgOpenSchemes = schemes;
    else patch.intXdgOpenSchemes = [];
  }

  const dbus = sec('dbus');
  if (str(dbus.preset) !== undefined) {
    patch.dbusPreset = dbus.preset;
    if (dbus.preset === 'none') patch.intDbus = false;
  }

  // Comma-joined systemd lists (custom state shape).
  const systemd = sec('systemd');
  const requires = strArr(systemd.requires);
  if (requires) patch.sysRequires = requires.join(', ');
  const after = strArr(systemd.after);
  if (after) patch.sysAfter = after.join(', ');

  return patch as Patch;
}
