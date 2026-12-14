import React from 'react';
import {
  RefreshCw,
} from 'lucide-react';
import {
  SchemaField,
  StudioInput,
  type SchemaFieldProps,
} from '../../../components/StudioControls';
import { StudioTooltip } from '../../../components/StudioTooltip';
import { FIELDS, onStopOptions, type FieldDef } from '../schema';
import { idleTimeoutFix } from '../quickFixes';
import type { StudioState } from '../useStudioState';

type LifecyclePanelProps = Pick<StudioState, 'lifeAutoCheckpoint' | 'lifeAutoUpdate' | 'lifeAutostart' | 'lifeIdleTimeout' | 'lifeOnStop' | 'lifeQuadlet' | 'setLifeAutoCheckpoint' | 'setLifeAutoUpdate' | 'setLifeAutostart' | 'setLifeIdleTimeout' | 'setLifeOnStop' | 'setLifeQuadlet' | 'setSysAfter' | 'sysAfter'>;

/** Resolve a FIELDS entry by TOML path; a miss is schema drift, so throw. */
function fieldByPath(tomlPath: string): FieldDef {
  const found = FIELDS.find((f) => f.tomlPath === tomlPath);
  if (!found) throw new Error(`FIELDS is missing ${tomlPath}`);
  return found;
}

const IDLE_TIMEOUT_PRESETS = ['off', '30s', '5m', '15m', '30m', '1h'];

export function LifecyclePanel({ st, errorMap }: { st: LifecyclePanelProps; errorMap?: Record<string, string> }) {
  const { lifeAutoCheckpoint, lifeAutoUpdate, lifeAutostart, lifeIdleTimeout, lifeOnStop, lifeQuadlet, setLifeAutoCheckpoint, setLifeAutoUpdate, setLifeAutostart, setLifeIdleTimeout, setLifeOnStop, setLifeQuadlet, setSysAfter, sysAfter } = st;
  const err = (field: string) => errorMap?.[field];
  // Entry order is the panel's long-standing visual order, which differs
  // from FIELDS order (on_stop sits after auto_update here) — resolve each
  // FieldDef by path instead of iterating FIELDS in table order.
  const fields: SchemaFieldProps[] = [
    {
      field: fieldByPath('lifecycle.quadlet'),
      value: lifeQuadlet,
      onChange: (v) => setLifeQuadlet(v as boolean),
      id: 'life-quadlet',
      label: (
        <div className="flex items-center">
          <span>Synthesize Quadlet Unit</span>
          <StudioTooltip
            section="[lifecycle]"
            title="quadlet = true"
            description="Let systemd manage the container."
          />
        </div>
      ),
      description: 'quadlet = true (write unit file on podbox build)',
    },
    {
      field: fieldByPath('lifecycle.autostart'),
      value: lifeAutostart,
      onChange: (v) => setLifeAutostart(v as boolean),
      id: 'life-autostart',
      label: (
        <div className="flex items-center">
          <span>Autostart on Login</span>
          <StudioTooltip
            section="[lifecycle]"
            title="autostart = true"
            description="Start on login."
            quadlet="[Install]\nWantedBy=default.target"
          />
        </div>
      ),
      description: 'Start container automatically when user logs in',
    },
    {
      field: fieldByPath('lifecycle.auto_update'),
      value: lifeAutoUpdate,
      onChange: (v) => setLifeAutoUpdate(v as boolean),
      id: 'life-autoupdate',
      label: (
        <div className="flex items-center">
          <span>Registry Auto-Update</span>
          <StudioTooltip
            section="[lifecycle]"
            title="auto_update = true"
            description="Pull new images automatically."
            quadlet="Label=io.containers.autoupdate=registry"
          />
        </div>
      ),
      description: 'Check upstream registry and restart on new image',
    },
    {
      field: fieldByPath('lifecycle.on_stop'),
      value: lifeOnStop,
      onChange: (v) => setLifeOnStop(v as string),
      label: (
        <div className="flex items-center">
          <span>On Stop Behavior</span>
          <StudioTooltip
            section="[lifecycle]"
            title="on_stop = &quot;keep&quot; | &quot;remove&quot;"
            description="Keep the container on stop, or remove it."
          />
        </div>
      ),
      options: onStopOptions(),
    },
    {
      field: fieldByPath('lifecycle.idle_timeout'),
      value: lifeIdleTimeout,
      onChange: (v) => setLifeIdleTimeout(v as string),
      label: (
        <div className="flex items-center">
          <span>Idle Timeout</span>
          <StudioTooltip
            section="[lifecycle]"
            title='idle_timeout = "off"'
            description="Stop the container after this long with no user processes running. off means it runs until you stop it."
          />
        </div>
      ),
      placeholder: 'off',
      list: 'studio-idle-timeout-presets',
      id: 'studio-input-lifecycle-idle-timeout',
      error: err('lifecycle.idle_timeout'),
      quickFix: idleTimeoutFix(lifeIdleTimeout, setLifeIdleTimeout),
    },
    {
      field: fieldByPath('lifecycle.auto_checkpoint'),
      value: lifeAutoCheckpoint,
      onChange: (v) => setLifeAutoCheckpoint(v as boolean),
      id: 'life-autocheckpoint',
      label: (
        <div className="flex items-center">
          <span>Auto Checkpoint</span>
          <StudioTooltip
            section="[lifecycle]"
            title="auto_checkpoint = true"
            description="Snapshot to disk on stop, for faster restores."
          />
        </div>
      ),
      description: 'Persist container state on stop',
    },
  ];
  return (
<div className="space-y-5 animate-fadeIn">
  <div className="pb-3 border-b border-[var(--border)]">
    <div className="flex items-center gap-2">
      <RefreshCw className="w-4 h-4 text-[var(--accent-mauve)]" />
      <h2 className="text-sm font-bold text-[var(--text-primary)] font-mono">
        [lifecycle] &amp; [systemd] — Quadlet Unit &amp; Autostart
      </h2>
    </div>
    <p className="text-xs text-[var(--text-subtext)] mt-1 font-sans">
      Systemd startup, auto-updates, and restart behavior.
    </p>
  </div>

  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
    {fields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>
  {/* The idle_timeout input references this list by id; a datalist renders
      nothing itself, so it no longer needs to sit inside the grid cell. */}
  <datalist id="studio-idle-timeout-presets">
    {IDLE_TIMEOUT_PRESETS.map((p) => (
      <option key={p} value={p} />
    ))}
  </datalist>

  {/* [systemd] sysAfter has no FIELDS entry: schema_defs.rs serves no
      default for systemd.after, and the TOML value is a Vec<String>
      while the Studio state is one comma-joined string (split by
      configShape, joined by parseImport), so no FIELDS kind describes
      it honestly — it stays a direct StudioInput below the grid. */}
  <div className="pt-2 border-t border-[var(--border)]">
    <StudioInput
      label={
        <div className="flex items-center">
          <span>Systemd Unit Dependency (After=)</span>
          <StudioTooltip
            section="[systemd]"
            title="after = [&quot;network-online.target&quot;]"
            description="Start after these systemd units."
            quadlet="After=network-online.target"
          />
        </div>
      }
      value={sysAfter}
      onChange={(e) => setSysAfter(e.target.value)}
      placeholder="network-online.target"
    />
  </div>
</div>
  );
}
