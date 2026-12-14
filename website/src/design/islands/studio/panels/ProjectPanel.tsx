import React from 'react';
import { FolderGit2 } from 'lucide-react';
import { SchemaField, type SchemaFieldProps } from '../../../components/StudioControls';
import { StudioTooltip } from '../../../components/StudioTooltip';
import { FIELDS, projectMountOptions, type FieldDef } from '../schema';
import type { StudioState } from '../useStudioState';

type ProjectPanelProps = Pick<StudioState, 'projectMount' | 'setProjectMount'>;

/** Resolve a FIELDS entry by TOML path; a miss is schema drift, so throw. */
function fieldByPath(tomlPath: string): FieldDef {
  const found = FIELDS.find((f) => f.tomlPath === tomlPath);
  if (!found) throw new Error(`FIELDS is missing ${tomlPath}`);
  return found;
}

export function ProjectPanel({ st, errorMap }: { st: ProjectPanelProps; errorMap?: Record<string, string> }) {
  const { projectMount, setProjectMount } = st;
  const err = (field: string) => errorMap?.[field];
  const fields: SchemaFieldProps[] = [
    {
      field: fieldByPath('project.mount'),
      value: projectMount,
      onChange: (v) => setProjectMount(v as string),
      label: (
        <div className="flex items-center">
          <span>Project Mount</span>
          <StudioTooltip
            section="[project]"
            title='mount = "same-path" | "workspace" | "none"'
            description="Bind-mount the project root into the container. 'unset' means same-path for project files and no mount for profiles."
          />
        </div>
      ),
      options: projectMountOptions(),
      error: err('project.mount'),
    },
  ];
  return (
    <div className="space-y-5 animate-fadeIn">
      <div className="pb-3 border-b border-[var(--border)]">
        <div className="flex items-center gap-2">
          <FolderGit2 className="w-4 h-4 text-[var(--accent-mauve)]" />
          <h2 className="text-sm font-bold text-[var(--text-primary)] font-mono">
            [project] — Project Mount
          </h2>
        </div>
        <p className="text-xs text-[var(--text-subtext)] mt-1 font-sans">
          Where a project-local <code>.podbox.toml</code> mounts its repository root.
          Project files must be trusted (<code>podbox trust</code>) before podbox acts on them;
          <code> podbox up</code> then builds, starts and enters in one step.
        </p>
      </div>

      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        {fields.map((entry) => (
          <SchemaField key={entry.field.stateKey} {...entry} />
        ))}
      </div>
    </div>
  );
}
