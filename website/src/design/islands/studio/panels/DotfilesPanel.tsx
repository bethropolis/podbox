import React from 'react';
import {
  FolderGit2,
} from 'lucide-react';
import {
  SchemaField,
  type SchemaFieldProps,
} from '../../../components/StudioControls';
import { StudioTooltip } from '../../../components/StudioTooltip';
import { FIELDS, dotfilesCloneOnOptions, type FieldDef } from '../schema';
import { ProvisionSteps } from './ProvisionPanel';
import type { StudioState } from '../useStudioState';

type DotfilesPanelProps = Pick<StudioState, 'dotfilesCloneOn' | 'dotfilesInstall' | 'dotfilesSource' | 'dotfilesTarget' | 'setDotfilesCloneOn' | 'setDotfilesInstall' | 'setDotfilesSource' | 'setDotfilesTarget' | 'provisionSteps' | 'setProvisionSteps'>;

/** Resolve a FIELDS entry by TOML path; a miss is schema drift, so throw. */
function fieldByPath(tomlPath: string): FieldDef {
  const found = FIELDS.find((f) => f.tomlPath === tomlPath);
  if (!found) throw new Error(`FIELDS is missing ${tomlPath}`);
  return found;
}

export function DotfilesPanel({ st, errorMap }: { st: DotfilesPanelProps; errorMap?: Record<string, string> }) {
  const { dotfilesCloneOn, dotfilesInstall, dotfilesSource, dotfilesTarget, setDotfilesCloneOn, setDotfilesInstall, setDotfilesSource, setDotfilesTarget } = st;
  const err = (field: string) => errorMap?.[field];
  const sourceFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('dotfiles.source'),
      value: dotfilesSource,
      onChange: (v) => setDotfilesSource(v as string),
      label: (
        <div className="flex items-center">
          <span>Source</span>
          <StudioTooltip
            section="[dotfiles]"
            title='source = "host:~/.dotfiles"'
            description="Where the files come from. A host: directory is copied in; an https:// git URL is cloned. Either way it's a copy, not a live mount — host edits arrive on the next dotfiles sync."
            quadlet="Volume=%h/containers/dev/.dotfiles:/home/user/.dotfiles"
          />
        </div>
      ),
      placeholder: 'host:~/.dotfiles or https://github.com/user/dotfiles',
      id: 'studio-input-dotfiles-source',
      error: err('dotfiles.source'),
    },
  ];
  const targetFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('dotfiles.target'),
      value: dotfilesTarget,
      onChange: (v) => setDotfilesTarget(v as string),
      label: (
        <div className="flex items-center">
          <span>Target</span>
          <StudioTooltip
            section="[dotfiles]"
            title='target = "~/.dotfiles"'
            description="Where the files land inside the container home. Must stay inside it. Defaults to ~/.dotfiles."
          />
        </div>
      ),
      placeholder: '~/.dotfiles',
      id: 'studio-input-dotfiles-target',
      error: err('dotfiles.target'),
    },
    {
      field: fieldByPath('dotfiles.clone_on'),
      value: dotfilesCloneOn,
      onChange: (v) => setDotfilesCloneOn(v as string),
      label: (
        <div className="flex items-center">
          <span>Clone Location</span>
          <StudioTooltip
            section="[dotfiles]"
            title='clone_on = "host"'
            description="Where a git source gets cloned. Host reuses your SSH agent and credentials (private repos just work); container keeps the host untouched but needs its own credentials. Ignored for host: sources."
          />
        </div>
      ),
      options: dotfilesCloneOnOptions(),
      error: err('dotfiles.clone_on'),
    },
  ];
  const installFields: SchemaFieldProps[] = [
    {
      field: fieldByPath('dotfiles.install'),
      value: dotfilesInstall,
      onChange: (v) => setDotfilesInstall(v as string),
      label: (
        <div className="flex items-center">
          <span>Install Command</span>
          <StudioTooltip
            section="[dotfiles]"
            title='install = "./install.sh"'
            description="Runs once inside the container after the files land, from the target directory — e.g. stow, chezmoi apply, or ./install.sh. Leave empty if the files work as-is."
          />
        </div>
      ),
      placeholder: './install.sh',
      id: 'studio-input-dotfiles-install',
      error: err('dotfiles.install'),
    },
  ];
  return (
<div className="space-y-5 animate-fadeIn">
  <div className="pb-3 border-b border-[var(--border)]">
    <div className="flex items-center gap-2">
      <FolderGit2 className="w-4 h-4 text-[var(--accent-mauve)]" />
      <h2 className="text-sm font-bold text-[var(--text-primary)] font-mono">
        [dotfiles] — Repo &amp; Install
      </h2>
    </div>
    <p className="text-xs text-[var(--text-subtext)] mt-1 font-sans">
      Populate the container home with your dotfiles from a directory on the host or a git URL.
      Empty source skips this entirely.
    </p>
  </div>

  {sourceFields.map((entry) => (
    <SchemaField key={entry.field.stateKey} {...entry} />
  ))}

  <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
    {targetFields.map((entry) => (
      <SchemaField key={entry.field.stateKey} {...entry} />
    ))}
  </div>

  {installFields.map((entry) => (
    <SchemaField key={entry.field.stateKey} {...entry} />
  ))}

  <div className="pt-4 border-t border-[var(--border)]">
    <ProvisionSteps st={st} errorMap={errorMap} />
  </div>
</div>
  );
}
