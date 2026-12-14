import React from 'react';
import {
  Radio,
} from 'lucide-react';
import {
  SchemaField,
  type SchemaFieldProps,
} from '../../../components/StudioControls';
import { StudioTooltip } from '../../../components/StudioTooltip';
import { FIELDS, dbusPresetOptions, type FieldDef } from '../schema';
import type { StudioState } from '../useStudioState';

type DbusPanelProps = Pick<StudioState, 'dbusPreset' | 'dbusTalkList' | 'setDbusPreset' | 'setDbusTalkList' | 'intDbus'>;

/** Resolve a FIELDS entry by TOML path; a miss is schema drift, so throw. */
function fieldByPath(tomlPath: string): FieldDef {
  const found = FIELDS.find((f) => f.tomlPath === tomlPath);
  if (!found) throw new Error(`FIELDS is missing ${tomlPath}`);
  return found;
}

export function DbusPanel({ st }: { st: DbusPanelProps }) {
  const { dbusPreset, dbusTalkList, setDbusPreset, setDbusTalkList, intDbus } = st;
  const fields: SchemaFieldProps[] = [
    {
      field: fieldByPath('dbus.preset'),
      value: dbusPreset,
      onChange: (v) => setDbusPreset(v as string),
      label: (
        <div className="flex items-center">
          <span>D-Bus Security Preset</span>
          <StudioTooltip
            section="[dbus]"
            title="preset = &quot;portal&quot;"
            description="Rule bundles matching Flatpak expectations."
          />
        </div>
      ),
      options: dbusPresetOptions(),
    },
    {
      field: fieldByPath('dbus.talk'),
      value: dbusTalkList,
      onChange: (v) => setDbusTalkList(v as string[]),
      label: (
        <div className="flex items-center">
          <span>Talk Bus Names (Allowed Messages)</span>
          <StudioTooltip
            section="[dbus]"
            title="talk = [&quot;org.freedesktop.Notifications&quot;]"
            description="Services the container may call."
          />
        </div>
      ),
      placeholder: 'e.g. org.freedesktop.Notifications',
    },
  ];
  return (
<div className="space-y-5 animate-fadeIn">
  <div className="pb-3 border-b border-[var(--border)]">
    <div className="flex items-center gap-2">
      <Radio className="w-4 h-4 text-[var(--accent-mauve)]" />
      <h2 className="text-sm font-bold text-[var(--text-primary)] font-mono">
        [dbus] — xdg-dbus-proxy Filter Rules
      </h2>
    </div>
    <p className="text-xs text-[var(--text-subtext)] mt-1 font-sans">
      Which desktop services the container may talk to.
    </p>
  </div>

  {/* Dead config without the bus: the generator drops [dbus] when
      integration.dbus is off, so dim the controls and say why. */}
  <div className={`grid grid-cols-1 sm:grid-cols-2 gap-4 ${intDbus ? '' : 'opacity-40 pointer-events-none select-none'}`}>
    {fields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>
  {!intDbus && (
    <p className="text-[11px] font-mono text-[var(--text-muted)]">
      Enable D-Bus under [integration] to use the proxy.
    </p>
  )}
</div>
  );
}
