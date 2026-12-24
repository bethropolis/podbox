import React, { useMemo } from 'react';
import {
  Monitor,
  Plus,
  Trash2,
} from 'lucide-react';
import {
  SchemaField,
  StudioSwitch,
  StudioTagInput,
  STUDIO_FIELD,
  type SchemaFieldProps,
} from '../../../components/StudioControls';
import { StudioTooltip } from '../../../components/StudioTooltip';
import {
  FIELDS,
  clipboardOptions,
  enumOptions,
  gpuOptions,
  HOST_EXEC_SUGGESTIONS,
  DEFAULT_XDG_OPEN_SCHEMES,
  TERMINAL_OSC_SUGGESTIONS,
  terminalPathMapOptions,
  XDG_OPEN_SCHEME_SUGGESTIONS,
  type FieldDef,
  type XdgDirMode,
} from '../schema';
import type { StudioState } from '../useStudioState';

type IntegrationPanelProps = Pick<StudioState, 'exportAppsList' | 'exportBinsList' | 'hostExecApproval' | 'hostExecCwd' | 'hostExecEnabled' | 'hostExecList' | 'hwJoystick' | 'hwKvm' | 'hwSerial' | 'hwUsb' | 'hwWebcam' | 'hwYubikey' | 'intAudio' | 'intClipboard' | 'intDbus' | 'intGitIdentity' | 'intGpgAgent' | 'intGpu' | 'intNotify' | 'intSshAgent' | 'intSyncFonts' | 'intSyncIcons' | 'intSyncThemes' | 'intTerminalOsc' | 'intTerminalPathMap' | 'intWayland' | 'intX11' | 'intXdgOpen' | 'intXdgOpenSchemes' | 'packagesInstallList' | 'setExportAppsList' | 'setExportBinsList' | 'setHostExecApproval' | 'setHostExecCwd' | 'setHostExecEnabled' | 'setHostExecList' | 'setHwJoystick' | 'setHwKvm' | 'setHwSerial' | 'setHwUsb' | 'setHwWebcam' | 'setHwYubikey' | 'setIntAudio' | 'setIntClipboard' | 'setIntDbus' | 'setIntGitIdentity' | 'setIntGpgAgent' | 'setIntGpu' | 'setIntNotify' | 'setIntSshAgent' | 'setIntSyncFonts' | 'setIntSyncIcons' | 'setIntSyncThemes' | 'setIntTerminalOsc' | 'setIntTerminalPathMap' | 'setIntWayland' | 'setIntX11' | 'setIntXdgOpen' | 'setIntXdgOpenSchemes' | 'setXdgDesktop' | 'setXdgDocuments' | 'setXdgDownloads' | 'setXdgMusic' | 'setXdgPictures' | 'setXdgProjects' | 'setXdgVideos' | 'xdgDesktop' | 'xdgDocuments' | 'xdgDownloads' | 'xdgMusic' | 'xdgPictures' | 'xdgProjects' | 'xdgVideos'>;

/** Resolve a FIELDS entry by TOML path; a miss is schema drift, so throw. */
function fieldByPath(tomlPath: string): FieldDef {
  const found = FIELDS.find((f) => f.tomlPath === tomlPath);
  if (!found) throw new Error(`FIELDS is missing ${tomlPath}`);
  return found;
}

/** A tiny themed checkbox for dense option rows; the native control is
 *  unfilled/white on every browser theme. */
function CompactCheck({
  checked,
  onChange,
  label,
  title,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  title?: string;
}) {
  return (
    <label className="flex items-center gap-1 cursor-pointer" title={title}>
      <span className="relative inline-flex h-3 w-3 shrink-0 items-center justify-center">
        <input
          type="checkbox"
          checked={checked}
          onChange={(e) => onChange(e.target.checked)}
          className="peer sr-only"
        />
        <span className="h-3 w-3 rounded-field border border-[var(--border)] bg-[var(--bg-mantle)] transition-colors peer-checked:border-[var(--accent-mauve)] peer-checked:bg-[var(--accent-mauve)] peer-focus-visible:outline-2 peer-focus-visible:outline-offset-1 peer-focus-visible:outline-[var(--accent-mauve)]" />
        <svg
          viewBox="0 0 12 12"
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 m-auto h-2 w-2 text-[var(--bg-base)] opacity-0 peer-checked:opacity-100"
        >
          <path
            d="M2.5 6.2 5 8.5l4.5-5"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      </span>
      <span>{label}</span>
    </label>
  );
}

export function IntegrationPanel({ st, errorMap }: { st: IntegrationPanelProps; errorMap?: Record<string, string> }) {
  const { exportAppsList, exportBinsList, hostExecApproval, hostExecCwd, hostExecEnabled, hostExecList, hwJoystick, hwKvm, hwSerial, hwUsb, hwWebcam, hwYubikey, intAudio, packagesInstallList, intClipboard, intDbus, intGitIdentity, intGpgAgent, intGpu, intNotify, intSshAgent, intSyncFonts, intSyncIcons, intSyncThemes, intTerminalOsc, intTerminalPathMap, intWayland, intX11, intXdgOpen, intXdgOpenSchemes, setExportAppsList, setExportBinsList, setHostExecApproval, setHostExecCwd, setHostExecEnabled, setHostExecList, setHwJoystick, setHwKvm, setHwSerial, setHwUsb, setHwWebcam, setHwYubikey, setIntAudio, setIntClipboard, setIntDbus, setIntGitIdentity, setIntGpgAgent, setIntGpu, setIntNotify, setIntSshAgent, setIntSyncFonts, setIntSyncIcons, setIntSyncThemes, setIntTerminalOsc, setIntTerminalPathMap, setIntWayland, setIntX11, setIntXdgOpen, setIntXdgOpenSchemes, setXdgDesktop, setXdgDocuments, setXdgDownloads, setXdgMusic, setXdgPictures, setXdgProjects, setXdgVideos, xdgDesktop, xdgDocuments, xdgDownloads, xdgMusic, xdgPictures, xdgProjects, xdgVideos } = st;
  const err = (field: string) => errorMap?.[field];
  const XDG_DIRS = [
    { id: 'documents', label: 'Documents', mode: xdgDocuments, setter: setXdgDocuments },
    { id: 'downloads', label: 'Downloads', mode: xdgDownloads, setter: setXdgDownloads },
    { id: 'pictures', label: 'Pictures', mode: xdgPictures, setter: setXdgPictures },
    { id: 'music', label: 'Music', mode: xdgMusic, setter: setXdgMusic },
    { id: 'videos', label: 'Videos', mode: xdgVideos, setter: setXdgVideos },
    { id: 'desktop', label: 'Desktop', mode: xdgDesktop, setter: setXdgDesktop },
    { id: 'projects', label: 'Projects', mode: xdgProjects, setter: setXdgProjects },
  ] as const;
  // off -> read-only -> read-write -> off. The engine defaults an enabled dir
  // to read-only (`ro,z`) and only honours a writable bind through the
  // detailed table form, so the mode has to be explicit in the TOML.
  const cycleXdg = (mode: XdgDirMode) =>
    mode === 'off' ? 'ro' : mode === 'ro' ? 'rw' : 'off';

  // What can actually be exported is what the image contains, and the Studio
  // already knows that: `[image] packages.install`. Suggest those first (in
  // the order you listed them), then fall back to the curated list for
  // anything you did not install through podbox.
  const imagePackages = useMemo(
    () => packagesInstallList.map((p) => p.trim()).filter(Boolean),
    [packagesInstallList],
  );
  // Suggestions are the packages actually installed into the image. A curated
  // list looked helpful but mostly offered names that aren't in the image,
  // which is worse than no suggestion at all.
  const suggestions = useMemo(
    () => [...new Set(imagePackages)],
    [imagePackages],
  );

  // An allowlist entry only counts once both halves are filled in; the Rust
  // validator rejects partial rows, so the hint keys off the same rule.
  const allowlistReady = hostExecList.some((e) => e.alias.trim() && e.path.trim());
  const addAllowlistEntry = (entry: { alias: string; path: string }) => {
    if (hostExecList.some((e) => e.alias === entry.alias)) return;
    setHostExecList([...hostExecList, { alias: entry.alias, path: entry.path }]);
  };
  const updateHostExecEntry = (
    idx: number,
    patch: Partial<(typeof hostExecList)[number]>,
  ) => {
    setHostExecList(hostExecList.map((e, i) => (i === idx ? { ...e, ...patch } : e)));
  };
  // Rules exist for a proxy that is switched off: the engine rejects the
  // config, so offer the switch right here rather than a banner.
  const needsDbus = !!err('dbus');
  const needsWayland = !!err('wayland');
  const needsX11Wayland = !!err('integration.x11');
  // Entry order within each array is the panel's long-standing visual order
  // for that section; bespoke sections (xdg-dir cycler, allowed_schemes tag
  // input, host-exec allowlist editor and the host-exec enabled switch —
  // allowed_schemes and host_exec.enabled have no FIELDS entries and
  // schema_defs.rs serves no default for either) stay hand-written below.
  const mainFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('integration.wayland'),
      value: intWayland,
      onChange: (v) => setIntWayland(v as boolean),
      id: 'int-wayland',
      label: (
        <div className="flex items-center">
          <span>Wayland Display Socket</span>
          <StudioTooltip
            section="[integration]"
            title="wayland = true"
            description="GUI apps show up on your desktop."
            quadlet="Volume=/run/user/%U/wayland-0:/run/user/1000/wayland-0:ro"
          />
        </div>
      ),
      description: 'GUI apps on your desktop',
    },
    {
      field: fieldByPath('integration.x11'),
      value: intX11,
      onChange: (v) => setIntX11(v as boolean),
      id: 'int-x11',
      label: (
        <div className="flex items-center">
          <span>X11 via Xwayland Satellite</span>
          <StudioTooltip
            section="[integration]"
            title="x11 = true"
            description="Runs X11 apps through an isolated per-container X server. Requires Wayland and xwayland-satellite on the host."
            quadlet="Environment=DISPLAY=:0"
          />
        </div>
      ),
      description: 'Legacy X11 apps on your desktop',
    },
    {
      field: fieldByPath('integration.audio'),
      value: intAudio,
      onChange: (v) => setIntAudio(v as boolean),
      id: 'int-audio',
      label: (
        <div className="flex items-center">
          <span>PipeWire &amp; PulseAudio</span>
          <StudioTooltip
            section="[integration]"
            title="audio = true"
            description="Sound in and out of the container."
            quadlet="Volume=/run/user/%U/pipewire-0:/run/user/1000/pipewire-0:ro"
          />
        </div>
      ),
      description: 'Sound and microphone',
    },
    {
      field: fieldByPath('integration.dbus'),
      value: intDbus,
      onChange: (v) => setIntDbus(v as boolean),
      id: 'int-dbus',
      label: (
        <div className="flex items-center">
          <span>Filtered D-Bus Proxy</span>
          <StudioTooltip
            section="[integration]"
            title="dbus = true"
            description="Filtered access to notifications and portals — never the whole bus."
          />
        </div>
      ),
      description: 'Filtered desktop messaging',
    },
    {
      field: fieldByPath('integration.notify'),
      value: intNotify,
      onChange: (v) => setIntNotify(v as boolean),
      id: 'int-notify',
      label: (
        <div className="flex items-center">
          <span>Desktop Notifications</span>
          <StudioTooltip
            section="[integration]"
            title="notify = true"
            description="notify-send pops up on your desktop."
          />
        </div>
      ),
      description: 'Alerts on your desktop',
    },
    {
      field: fieldByPath('integration.clipboard'),
      value: intClipboard,
      onChange: (v) => setIntClipboard(v as string),
      label: (
        <div className="flex items-center">
          <span>Clipboard Sharing</span>
          <StudioTooltip
            section="[integration]"
            title='clipboard = true | "write-only" | false'
            description="Full allows two-way copy/paste between container and host. Write-only lets the container copy to your clipboard but never read it."
          />
        </div>
      ),
      options: clipboardOptions(),
    },
    {
      field: fieldByPath('integration.ssh_agent'),
      value: intSshAgent,
      onChange: (v) => setIntSshAgent(v as boolean),
      id: 'int-ssh-agent',
      label: (
        <div className="flex items-center">
          <span>Forward SSH Agent</span>
          <StudioTooltip
            section="[integration]"
            title="ssh_agent = true"
            description="Git uses your host SSH keys. Keys never enter the container."
          />
        </div>
      ),
      description: 'Git with your host keys',
    },
  ];
  const gpuFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('integration.gpu'),
      value: intGpu,
      onChange: (v) => setIntGpu(v as string),
      label: (
        <div className="flex items-center">
          <span>Hardware GPU Acceleration</span>
          <StudioTooltip
            section="[integration]"
            title="gpu = &quot;auto&quot; | &quot;nvidia&quot; | true | false"
            description="GPU for games, Vulkan, and compute."
            quadlet="Device=/dev/dri"
          />
        </div>
      ),
      options: gpuOptions(),
    },
  ];
  const syncFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('integration.sync_themes'),
      value: intSyncThemes,
      onChange: (v) => setIntSyncThemes(v as boolean),
      id: 'int-sync-themes',
      label: (
        <div className="flex items-center">
          <span>Theme Sync</span>
          <StudioTooltip
            section="[integration]"
            title="sync_themes = true"
            description="Container apps use your host theme."
            quadlet="Volume=%h/.themes:/home/user/.themes:ro"
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.sync_icons'),
      value: intSyncIcons,
      onChange: (v) => setIntSyncIcons(v as boolean),
      id: 'int-sync-icons',
      label: (
        <div className="flex items-center">
          <span>Icon Sync</span>
          <StudioTooltip
            section="[integration]"
            title="sync_icons = true"
            description="Icons match your desktop."
            quadlet="Volume=%h/.icons:/home/user/.icons:ro"
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.sync_fonts'),
      value: intSyncFonts,
      onChange: (v) => setIntSyncFonts(v as boolean),
      id: 'int-sync-fonts',
      label: (
        <div className="flex items-center">
          <span>Font Sync</span>
          <StudioTooltip
            section="[integration]"
            title="sync_fonts = true"
            description="Documents and terminals use your installed fonts."
            quadlet="Volume=%h/.fonts:/home/user/.fonts:ro"
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.git_identity'),
      value: intGitIdentity,
      onChange: (v) => setIntGitIdentity(v as boolean),
      id: 'int-git-identity',
      label: (
        <div className="flex items-center">
          <span>Git Identity Passthrough</span>
          <StudioTooltip
            section="[integration]"
            title="git_identity = true"
            description="Commits authored as you; pushes use your credentials."
            quadlet="Volume=%h/.gitconfig:/home/user/.gitconfig:ro"
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.gpg_agent'),
      value: intGpgAgent,
      onChange: (v) => setIntGpgAgent(v as boolean),
      id: 'int-gpg-agent',
      label: (
        <div className="flex items-center">
          <span>Forward GPG Agent</span>
          <StudioTooltip
            section="[integration]"
            title="gpg_agent = true"
            description="Sign commits without importing keys."
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.xdg_open'),
      value: intXdgOpen,
      onChange: (v) => setIntXdgOpen(v as boolean),
      id: 'int-xdg-open',
      label: (
        <div className="flex items-center">
          <span>XDG Open Portal</span>
          <StudioTooltip
            section="[integration]"
            title="xdg_open = true"
            description="Links open in your host browser."
          />
        </div>
      ),
    },
  ];
  const hardwareFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('integration.hardware.webcam'),
      value: hwWebcam,
      onChange: (v) => setHwWebcam(v as boolean),
      id: 'hw-webcam',
      label: (
        <div className="flex items-center">
          <span>Webcam</span>
          <StudioTooltip
            section="[integration.hardware]"
            title="webcam = true"
            description="Camera for Zoom, OBS, OpenCV (/dev/video*)."
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.hardware.joystick'),
      value: hwJoystick,
      onChange: (v) => setHwJoystick(v as boolean),
      id: 'hw-joystick',
      label: (
        <div className="flex items-center">
          <span>Joystick / Gamepad</span>
          <StudioTooltip
            section="[integration.hardware]"
            title="joystick = true"
            description="Gamepads and joysticks (/dev/input)."
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.hardware.yubikey'),
      value: hwYubikey,
      onChange: (v) => setHwYubikey(v as boolean),
      id: 'hw-yubikey',
      label: (
        <div className="flex items-center">
          <span>YubiKey / Smartcard</span>
          <StudioTooltip
            section="[integration.hardware]"
            title="yubikey = true"
            description="YubiKey and smartcards for signing and 2FA."
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.hardware.serial'),
      value: hwSerial,
      onChange: (v) => setHwSerial(v as boolean),
      id: 'hw-serial',
      label: (
        <div className="flex items-center">
          <span>Serial / USB MCU</span>
          <StudioTooltip
            section="[integration.hardware]"
            title="serial = true"
            description="Microcontrollers and serial adapters (/dev/ttyUSB*)."
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.hardware.kvm'),
      value: hwKvm,
      onChange: (v) => setHwKvm(v as boolean),
      id: 'hw-kvm',
      label: (
        <div className="flex items-center">
          <span>KVM</span>
          <StudioTooltip
            section="[integration.hardware]"
            title="kvm = true"
            description="Nested virtualization: emulators, nested VMs."
          />
        </div>
      ),
    },
    {
      field: fieldByPath('integration.hardware.usb'),
      value: hwUsb,
      onChange: (v) => setHwUsb(v as boolean),
      id: 'hw-usb',
      label: (
        <div className="flex items-center">
          <span>USB Passthrough</span>
          <StudioTooltip
            section="[integration.hardware]"
            title="usb = true"
            description="Whole /dev/bus/usb tree for devices QEMU/USBIP don't cover individually."
            quadlet="Volume=-/dev/bus/usb:/dev/bus/usb"
          />
        </div>
      ),
    },
  ];
  const hostExecCwdFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('integration.host_exec.cwd'),
      value: hostExecCwd,
      onChange: (v) => setHostExecCwd(v as string),
      label: (
        <div className="flex items-center">
          <span>Working directory</span>
          <StudioTooltip
            section="[integration.host_exec]"
            title='cwd = "map" (default) | "home" | "refuse"'
            description="Map uses the matching host directory when the container path is shared. Home requests the host $HOME. Refuse blocks unmapped paths. Per-entry Refuse host $HOME overrides both home and map fallback by default."
          />
        </div>
      ),
      options: enumOptions('integration.host_exec.cwd'),
    },
    {
      field: fieldByPath('integration.host_exec.approval'),
      value: hostExecApproval,
      onChange: (v) => setHostExecApproval(v as string),
      label: (
        <div className="flex items-center">
          <span>Approval</span>
          <StudioTooltip
            section="[integration.host_exec]"
            title='approval = "never" (default) | "first-use" | "always"'
            description="Ask through a desktop notification with Allow/Deny actions before host commands run. First-use remembers the decision per container + command + entry policy; failures and timeouts refuse the request (fail-closed)."
          />
        </div>
      ),
      options: enumOptions('integration.host_exec.approval'),
    },
  ];
  const terminalFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('integration.terminal.osc'),
      value: intTerminalOsc,
      onChange: (v) => setIntTerminalOsc(v as string[]),
      label: 'OSC Features',
      placeholder: 'OSC code or alias, e.g. 7, 1337, title',
      suggestions: TERMINAL_OSC_SUGGESTIONS.filter((t) => !intTerminalOsc.includes(t)),
      helperText:
        intTerminalOsc.length === 0
          ? 'Empty = no OSC sequences (the default). "7" reports the cwd, "133" enables prompt-jump marks, "title" names the tab after the box.'
          : `Enables ${intTerminalOsc.join(', ')} in interactive guest shells. Any decimal OSC code is accepted, so a future standard works without a podbox update; "title" and "container" are aliases for 0 and 777.`,
    },
    {
      field: fieldByPath('integration.terminal.path_map'),
      value: intTerminalPathMap,
      onChange: (v) => setIntTerminalPathMap(v as string),
      label: (
        <div className="flex items-center">
          <span>OSC Path Translation</span>
          <StudioTooltip
            section="[integration.terminal]"
            title='path_map = "auto" | "off"'
            description="Auto sends the bind-mount map so cwd reports land on host-visible paths. Off reports container paths verbatim."
          />
        </div>
      ),
      options: terminalPathMapOptions(),
    },
  ];
  const exportFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('integration.export.apps'),
      value: exportAppsList,
      onChange: (v) => setExportAppsList(v as string[]),
      label: 'Exported Apps',
      placeholder: 'Pick an installed package or type a name...',
      suggestions,
      helperText:
        imagePackages.length > 0
          ? `Suggests the ${imagePackages.length} package${imagePackages.length === 1 ? '' : 's'} you install. Anything can be typed.`
          : 'Add packages under [image] to get suggestions here.',
    },
    {
      field: fieldByPath('integration.export.bins'),
      value: exportBinsList,
      onChange: (v) => setExportBinsList(v as string[]),
      label: 'Exported Bins',
      placeholder: 'Pick an installed package or type a binary...',
      suggestions,
      helperText: 'Executables added to your PATH from inside the container.',
    },
  ];
  return (
<div className="space-y-5 animate-fadeIn">
  <div className="pb-3 border-b border-[var(--border)]">
    <div className="flex items-center gap-2">
      <Monitor className="w-4 h-4 text-[var(--accent-mauve)]" />
      <h2 className="text-sm font-bold text-[var(--text-primary)] font-mono">
        [integration] — Wayland, Audio, GPU &amp; Desktop
      </h2>
    </div>
    <p className="text-xs text-[var(--text-subtext)] mt-1 font-sans">
      Share Wayland, audio, GPU, and desktop features with the host.
    </p>
  </div>

  {(needsDbus || needsWayland || needsX11Wayland) && (
    <div className="flex flex-wrap items-center gap-2 text-[11px] font-mono text-[var(--accent-red)]">
      <span>
        {needsDbus ? '[dbus] rules need D-Bus on' : needsX11Wayland ? '[integration.x11] needs Wayland on' : '[wayland] rules need Wayland on'}
      </span>
      <span className="text-[var(--text-muted)]">→</span>
      {needsDbus && (
        <button
          type="button"
          onClick={() => setIntDbus(true)}
          className="px-1.5 py-px rounded-field border border-[var(--accent-green)]/40 text-[var(--accent-green)] hover:bg-[var(--accent-green)]/10 transition-colors cursor-pointer"
        >
          enable D-Bus
        </button>
      )}
      {needsWayland && (
        <button
          type="button"
          onClick={() => setIntWayland(true)}
          className="px-1.5 py-px rounded-field border border-[var(--accent-green)]/40 text-[var(--accent-green)] hover:bg-[var(--accent-green)]/10 transition-colors cursor-pointer"
        >
          enable Wayland
        </button>
      )}
      {needsX11Wayland && !needsWayland && (
        <button
          type="button"
          onClick={() => setIntWayland(true)}
          className="px-1.5 py-px rounded-field border border-[var(--accent-green)]/40 text-[var(--accent-green)] hover:bg-[var(--accent-green)]/10 transition-colors cursor-pointer"
        >
          enable Wayland
        </button>
      )}
    </div>
  )}

  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
    {mainFields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>

  <div className="pt-2 border-t border-[var(--border)]">
    {gpuFields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>

  {/* Desktop sync + identity */}
  <div className="pt-2 border-t border-[var(--border)] space-y-3">
    <div className="flex items-center">
      <span className="text-xs font-medium text-[var(--text-subtext)]">Desktop Sync &amp; Identity</span>
    </div>
    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
      {syncFields.map((entry) => (
        <SchemaField key={entry.field.stateKey} {...entry} />
      ))}
    </div>
    {/* integration.xdg_open.allowed_schemes has no FIELDS entry: it is the
        table-form sibling of the boolean xdg_open (XdgOpenConfig is a
        bool-or-table shape), configShape emits the table only for a
        non-default scheme list, and schema_defs.rs serves no default or
        variants for it — so this tag input stays direct. */}
    {intXdgOpen && (
      <StudioTagInput
        label="Allowed URI Schemes"
        tags={intXdgOpenSchemes}
        onChange={setIntXdgOpenSchemes}
        placeholder="Scheme token, e.g. smb..."
        suggestions={XDG_OPEN_SCHEME_SUGGESTIONS.filter((c) => !intXdgOpenSchemes.includes(c))}
        helperText={
          intXdgOpenSchemes.length === 0
            ? `Empty = the engine default (${DEFAULT_XDG_OPEN_SCHEMES.join(', ')}). Widening this list lets container-supplied URIs reach host handlers — add only schemes you understand.`
            : `Opens ${intXdgOpenSchemes.join(', ')} on the host, alongside the default web schemes. Widened allowlists are a trust decision: container URLs now drive host handlers.`
        }
      />
    )}
  </div>

  {/* XDG directories */}
  <div className="pt-2 border-t border-[var(--border)] space-y-3">
    <div className="flex items-center">
      <span className="text-xs font-medium text-[var(--text-subtext)]">XDG Directories</span>
      <StudioTooltip
        section="[integration.xdg_dirs]"
        title='projects = { enabled = true, read_write = true }'
        description="Mount the matching host folder (Documents, Downloads, …) so saved files land in the same place. Click a directory to cycle: off, read-only, read-write."
        quadlet="Volume=%h/Documents:/home/user/Documents:z"
      />
    </div>
    <div className="flex flex-wrap gap-1.5">
      {XDG_DIRS.map(({ id, label, mode, setter }) => (
        <button
          key={id}
          type="button"
          onClick={() => setter(cycleXdg(mode))}
          aria-pressed={mode !== 'off'}
          title={
            mode === 'rw'
              ? `~/${label} is mounted read-write. Click for read-only.`
              : mode === 'ro'
                ? `~/${label} is mounted read-only. Click for read-write, again to disable.`
                : `~/${label} is not mounted. Click to mount it read-only.`
          }
          className={`px-2 py-1 rounded-field text-[11px] font-mono transition-colors cursor-pointer border flex items-center gap-1 ${
            mode === 'rw'
              ? 'bg-[var(--accent-green)]/15 border-[var(--accent-green)]/50 text-[var(--accent-green)] font-bold'
              : mode === 'ro'
                ? 'bg-[var(--accent-blue)]/10 border-[var(--accent-blue)]/40 text-[var(--accent-blue)] font-bold'
                : 'bg-[var(--bg-mantle)] border-[var(--border)] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:border-[var(--border-focus)]'
          }`}
        >
          {label}
          {mode !== 'off' && (
            <span className="text-[9px] uppercase opacity-80">{mode}</span>
          )}
        </button>
      ))}
    </div>
    <p className="text-[11px] text-[var(--text-muted)]">
      Click a directory to cycle: off &rarr; read-only &rarr; read-write.
    </p>
  </div>

  {/* Host hardware passthrough */}
  <div className="pt-2 border-t border-[var(--border)] space-y-3">
    <div className="flex items-center">
      <span className="text-xs font-medium text-[var(--text-subtext)]">Hardware Passthrough</span>
      <StudioTooltip
        section="[integration.hardware]"
        title="kvm = true"
        description="Hand host devices (webcam, gamepad, YubiKey, /dev/kvm) to the container. A device the host lacks is skipped, never fatal."
        quadlet="AddDevice=-/dev/kvm"
      />
    </div>
    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
      {hardwareFields.map((entry) => (
        <SchemaField key={entry.field.stateKey} {...entry} />
      ))}
    </div>
  </div>

  {/* Host exec — integration.host_exec.enabled has no FIELDS entry:
      schema_defs.rs serves a default (and variants) only for
      host_exec.cwd, not for enabled, and configShape emits the whole
      [integration.host_exec] table only when enabled — so its switch
      stays direct; the allowlist editor below stays bespoke too. */}
  <div className="pt-2 border-t border-[var(--border)] space-y-3">
    <StudioSwitch
      id="host-exec-enabled"
      checked={hostExecEnabled}
      onChange={setHostExecEnabled}
      label={
        <div className="flex items-center">
          <span>Host Command Execution</span>
          <StudioTooltip
            section="[integration.host_exec]"
            title="enabled = true"
            description="Let the container run host commands you name below. Nothing is exposed until allowlisted — no blanket host access."
            quadlet="Environment=PODBOX_HOST_EXEC_ALLOWLIST=&quot;{...}&quot;"
          />
        </div>
      }
      description="Expose allowlisted host commands inside the container"
    />
    {hostExecEnabled && (
      <div className="space-y-2">
        {/* The engine rejects enabled-without-allowlist, and rightly so. Keep
            the error, but say what fixes it instead of just refusing. */}
        {!allowlistReady && (
          <div className="rounded-panel border border-[var(--accent-yellow)]/40 bg-[var(--accent-yellow)]/5 p-2.5">
            <p className="text-[11px] text-[var(--text-subtext)] leading-snug">
              <span className="font-bold text-[var(--accent-yellow)]">Needs an allowlist.</span>{' '}
              Pick a trusted tool below, or add an alias + path pair.
            </p>
          </div>
        )}

        <div className="rounded-panel border border-[var(--border)] bg-[var(--bg-mantle)]/40 p-2 space-y-1.5">
          <div className="flex flex-wrap items-baseline justify-between gap-x-2">
            <span className="text-[10px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
              Popular tools
            </span>
            <span className="text-[10px] text-[var(--text-muted)]">
              one click adds a common path
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {HOST_EXEC_SUGGESTIONS.map((s) => (
              <button
                key={s.alias}
                type="button"
                onClick={() => addAllowlistEntry(s)}
                disabled={hostExecList.some((e) => e.alias === s.alias)}
                title={`${s.path} - ${s.hint}`}
                className="px-1.5 py-0.5 rounded-field text-[11px] font-mono border border-[var(--border)] bg-[var(--bg-mantle)] text-[var(--text-subtext)] hover:text-[var(--text-primary)] hover:border-[var(--accent-mauve)]/50 transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default disabled:hover:text-[var(--text-subtext)]"
              >
                {s.alias}
              </button>
            ))}
          </div>
        </div>

        {hostExecList.map((e, idx) => (
          <div
            key={idx}
            className="rounded-panel border border-[var(--border)] bg-[var(--bg-mantle)]/30 p-2 space-y-1.5"
          >
            <div className="flex items-center gap-2">
              <input
                type="text"
                value={e.alias}
                aria-label={`Host exec ${idx + 1} alias`}
                onChange={(ev) => updateHostExecEntry(idx, { alias: ev.target.value })}
                placeholder="alias"
                className={`${STUDIO_FIELD} w-28 shrink-0`}
              />
              <input
                type="text"
                value={e.path}
                aria-label={`Host exec ${idx + 1} path`}
                onChange={(ev) => updateHostExecEntry(idx, { path: ev.target.value })}
                placeholder="/usr/bin/..."
                className={`${STUDIO_FIELD} min-w-0 flex-1`}
              />
              <button
                type="button"
                onClick={() => setHostExecList(hostExecList.filter((_, i) => i !== idx))}
                className="p-1.5 text-[var(--text-muted)] hover:text-[var(--accent-red)] rounded-field cursor-pointer"
                title="Remove entry"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[10px] text-[var(--text-muted)]">
              <CompactCheck
                checked={e.shim !== false}
                onChange={(checked) => updateHostExecEntry(idx, { shim: checked })}
                label="PATH shim"
                title="Create a PATH shim inside the container (default: on)."
              />
              <CompactCheck
                checked={e.filter === true}
                onChange={(checked) => updateHostExecEntry(idx, { filter: checked })}
                label="Arg filter"
                title="Reject arguments with shell metacharacters, globs or parentheses. Off by default: allowlisted programs are trusted; this is a best-effort blocklist."
              />
              <CompactCheck
                checked={e.refuseHome !== false}
                onChange={(checked) => updateHostExecEntry(idx, { refuseHome: checked })}
                label="Refuse host $HOME"
                title="Refuse fd-passing sessions that would start in the host home, including unmapped or missing working directories. On by default; disabling restores the historical fallback."
              />
              <label className="flex items-center gap-1">
                <span>Timeout</span>
                <input
                  type="text"
                  inputMode="numeric"
                  pattern="[0-9]*"
                  value={e.timeout ?? ''}
                  aria-label={`Host exec ${idx + 1} timeout`}
                  onChange={(ev) => {
                    const raw = ev.target.value.replace(/\D/g, '');
                    updateHostExecEntry(idx, {
                      timeout: raw === '' ? undefined : Number(raw),
                    });
                  }}
                  placeholder="none"
                  title="Optional kill timeout in seconds; empty = no timeout. TTY sessions are never time-limited."
                  className="w-16 rounded-field bg-[var(--bg-mantle)] border border-[var(--border)] px-1.5 py-0.5 text-[10px] font-mono text-[var(--text-primary)] placeholder-[var(--text-muted)] outline-none focus:border-[var(--accent-mauve)]"
                />
                <span>s</span>
              </label>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              <input
                type="text"
                value={e.argsAllow ?? ''}
                aria-label={`Host exec ${idx + 1} allow args`}
                spellCheck={false}
                onChange={(ev) => updateHostExecEntry(idx, { argsAllow: ev.target.value })}
                placeholder="allow args (comma): status, log *"
                className={`${STUDIO_FIELD} px-2 py-1.5 text-[10px] font-mono`}
              />
              <input
                type="text"
                value={e.argsDeny ?? ''}
                aria-label={`Host exec ${idx + 1} deny args`}
                spellCheck={false}
                onChange={(ev) => updateHostExecEntry(idx, { argsDeny: ev.target.value })}
                placeholder="deny args (comma): -c, --exec-path*"
                className={`${STUDIO_FIELD} px-2 py-1.5 text-[10px] font-mono`}
              />
            </div>
          </div>
        ))}

        <button
          type="button"
          onClick={() => setHostExecList([...hostExecList, { alias: '', path: '' }])}
          className="text-xs text-[var(--accent-mauve)] hover:text-white flex items-center gap-1 cursor-pointer"
        >
          <Plus className="w-3 h-3" />
          <span>Add allowlist entry</span>
        </button>

        {hostExecCwdFields.map((entry) => (
          <SchemaField key={entry.field.stateKey} {...entry} />
        ))}
        <p className="text-[10px] leading-snug text-[var(--text-muted)]">
          Commands run in the matching host directory when the container path is shared.
          Unmapped or missing paths are refused by default; disable “Refuse host $HOME” on
          an entry to restore the historical fallback.
        </p>
      </div>
    )}
    {err('integration.host_exec') && !allowlistReady && (
      <p className="text-[11px] leading-snug text-[var(--text-muted)]">
        podbox will refuse this config until the allowlist has at least one entry.
      </p>
    )}
  </div>

  {/* Terminal OSC integration */}
  <div className="pt-2 border-t border-[var(--border)] space-y-3">
    <div className="flex items-center">
      <span className="text-xs font-medium text-[var(--text-subtext)]">Terminal Integration</span>
      <StudioTooltip
        section="[integration.terminal]"
        title='osc = ["7", "133", "title"]'
        description="Let the guest shell tell your terminal where it is: cwd reporting (7), prompt marks (133/633), tab title, container badge, and a notification fallback when the host socket is off. Opt-in and off by default; needs a rebuilt image."
      />
    </div>
    {terminalFields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>

  {/* Desktop export */}
  <div className="pt-2 border-t border-[var(--border)] space-y-3">
    <div className="flex items-center">
      <span className="text-xs font-medium text-[var(--text-subtext)]">Desktop Export</span>
      <StudioTooltip
        section="[integration.export]"
        title="apps = [...]"
        description="Container apps show up in your host launcher with icons (apps), or on your PATH as commands (bins). Both survive container stops."
      />
    </div>
    {exportFields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>
</div>
  );
}
