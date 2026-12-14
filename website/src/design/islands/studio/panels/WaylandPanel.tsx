import React from 'react';
import {
  Layers3,
} from 'lucide-react';
import {
  SchemaField,
  type SchemaFieldProps,
} from '../../../components/StudioControls';
import { StudioTooltip } from '../../../components/StudioTooltip';
import { FIELDS, type FieldDef } from '../schema';
import type { StudioState } from '../useStudioState';

type WaylandPanelProps = Pick<StudioState, 'setWaylandBlockedList' | 'setWaylandFirewall' | 'waylandBlockedList' | 'waylandFirewall' | 'intWayland'>;

/** Resolve a FIELDS entry by TOML path; a miss is schema drift, so throw. */
function fieldByPath(tomlPath: string): FieldDef {
  const found = FIELDS.find((f) => f.tomlPath === tomlPath);
  if (!found) throw new Error(`FIELDS is missing ${tomlPath}`);
  return found;
}

export function WaylandPanel({ st }: { st: WaylandPanelProps }) {
  const { setWaylandBlockedList, setWaylandFirewall, waylandBlockedList, waylandFirewall, intWayland } = st;
  const fields: SchemaFieldProps[] = [
    {
      field: fieldByPath('wayland.firewall'),
      value: waylandFirewall,
      onChange: (v) => setWaylandFirewall(v as boolean),
      id: 'wayland-firewall',
      label: (
        <div className="flex items-center">
          <span>Enable Wayland Protocol Firewall</span>
          <StudioTooltip
            section="[wayland]"
            title="firewall = true"
            description="Blocks screenshots and keylogging."
          />
        </div>
      ),
      description: 'Block sensitive compositor interfaces from untrusted container apps',
    },
    {
      field: fieldByPath('wayland.blocked_interfaces'),
      value: waylandBlockedList,
      onChange: (v) => setWaylandBlockedList(v as string[]),
      label: (
        <div className="flex items-center">
          <span>Blocked Wayland Interfaces</span>
          <StudioTooltip
            section="[wayland]"
            title="blocked_interfaces = [...]"
            description="Protocol names hidden from container apps."
          />
        </div>
      ),
      placeholder: 'e.g. zwlr_screencopy_manager_v1',
    },
  ];
  return (
<div className="space-y-5 animate-fadeIn">
  <div className="pb-3 border-b border-[var(--border)]">
    <div className="flex items-center gap-2">
      <Layers3 className="w-4 h-4 text-[var(--accent-mauve)]" />
      <h2 className="text-sm font-bold text-[var(--text-primary)] font-mono">
        [wayland] — Protocol Firewall
      </h2>
    </div>
    <p className="text-xs text-[var(--text-subtext)] mt-1 font-sans">
      Block screen capture and keylogging protocols.
    </p>
  </div>

  {/* Dead config without the Wayland socket: the generator drops [wayland]
      when integration.wayland is off, so dim the controls and say why. */}
  <div className={intWayland ? undefined : 'opacity-40 pointer-events-none select-none'}>
    {fields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>
  {!intWayland && (
    <p className="text-[11px] font-mono text-[var(--text-muted)]">
      Enable Wayland under [integration] to use the firewall.
    </p>
  )}
</div>
  );
}
