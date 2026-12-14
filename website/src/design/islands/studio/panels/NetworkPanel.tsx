import React from 'react';
import {
  Network,
} from 'lucide-react';
import {
  SchemaField,
  type SchemaFieldProps,
} from '../../../components/StudioControls';
import { StudioTooltip } from '../../../components/StudioTooltip';
import { FIELDS, networkModeOptions, type FieldDef } from '../schema';
import type { StudioState } from '../useStudioState';

type NetworkPanelProps = Pick<StudioState, 'netMode' | 'netOffline' | 'portMappingsList' | 'setNetMode' | 'setNetOffline' | 'setPortMappingsList'>;

/** Resolve a FIELDS entry by TOML path; a miss is schema drift, so throw. */
function fieldByPath(tomlPath: string): FieldDef {
  const found = FIELDS.find((f) => f.tomlPath === tomlPath);
  if (!found) throw new Error(`FIELDS is missing ${tomlPath}`);
  return found;
}

export function NetworkPanel({ st, errorMap }: { st: NetworkPanelProps; errorMap?: Record<string, string> }) {
  const { netMode, netOffline, portMappingsList, setNetMode, setNetOffline, setPortMappingsList } = st;
  const err = (field: string) => errorMap?.[field];
  const mainFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('network.mode'),
      value: netMode,
      onChange: (v) => setNetMode(v as string),
      label: (
        <div className="flex items-center">
          <span>Network Mode</span>
          <StudioTooltip
            section="[network]"
            title="mode = &quot;private&quot; | &quot;pasta&quot; | &quot;host&quot;"
            description="private = isolated. pasta = NAT with working networking. host = shares the host stack."
            quadlet="Network=pasta"
          />
        </div>
      ),
      options: networkModeOptions(),
    },
    {
      field: fieldByPath('network.ports'),
      value: portMappingsList,
      onChange: (v) => setPortMappingsList(v as string[]),
      label: (
        <div className="flex items-center">
          <span>Publish Ports (host:container)</span>
          <StudioTooltip
            section="[network]"
            title="ports = [&quot;8080:80&quot;, &quot;3000:3000&quot;]"
            description="Host ports forwarded into the container. Ignored when network mode is host."
            quadlet="PublishPort=8080:80"
          />
        </div>
      ),
      placeholder: 'e.g. 3000:3000, 8080:80',
      error: err('network.ports'),
    },
  ];
  const offlineFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('network.offline'),
      value: netOffline,
      onChange: (v) => setNetOffline(v as boolean),
      id: 'net-offline',
      label: (
        <div className="flex items-center">
          <span>Offline Mode</span>
          <StudioTooltip
            section="[network]"
            title="offline = true"
            description="No network at all. Overrides the mode above."
          />
        </div>
      ),
      description: 'Airgap the container completely',
    },
  ];
  return (
<div className="space-y-5 animate-fadeIn">
  <div className="pb-3 border-b border-[var(--border)]">
    <div className="flex items-center gap-2">
      <Network className="w-4 h-4 text-[var(--accent-mauve)]" />
      <h2 className="text-sm font-bold text-[var(--text-primary)] font-mono">
        [network] — Pasta &amp; Port Forwarding
      </h2>
    </div>
    <p className="text-xs text-[var(--text-subtext)] mt-1 font-sans">
      Network mode and published ports.
    </p>
  </div>

  <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
    {mainFields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>

  <div className="pt-2 border-t border-[var(--border)]">
    {offlineFields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>
</div>
  );
}
