import React, { createElement, useEffect, useId, useState } from 'react';
import { ChevronDown, Plus, X } from 'lucide-react';
import type { FieldDef, SelectOption } from '../islands/studio/schema';

/**
 * Shared class for the hand-rolled text fields panels build (mount rows,
 * host-exec pairs, RUN commands) so they focus and hover exactly like
 * `StudioInput`. Focus paints a shadow rather than a ring+border combo, which
 * keeps the box from resizing as you tab through the form.
 */
export const STUDIO_FIELD =
  'px-2.5 py-1.5 text-xs font-mono rounded-field bg-[var(--bg-mantle)] border text-[var(--text-primary)] ' +
  'placeholder-[var(--text-muted)] outline-none transition-[border-color,box-shadow] duration-150 ease-out ' +
  'border-[var(--border)] hover:border-[var(--border-focus)] focus:border-[var(--accent-mauve)] ' +
  'focus:shadow-[0_0_0_2px_color-mix(in_srgb,var(--accent-mauve)_22%,transparent)]';

/* -------------------------------------------------------------------------- */
/* Switch Toggle                                                              */
/* -------------------------------------------------------------------------- */
interface StudioSwitchProps {
  id?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: React.ReactNode;
  description?: string;
  disabled?: boolean;
  error?: string;
}

export function StudioSwitch({
  id,
  checked,
  onChange,
  label,
  description,
  disabled = false,
  error,
}: StudioSwitchProps) {
  const autoId = useId();
  const inputId = id ?? autoId;
  const errorId = `${inputId}-error`;
  return (
    <>
    <label
      htmlFor={inputId}
      className={`group flex items-start justify-between gap-3 p-2.5 rounded-panel border transition-[border-color,background-color] duration-150 ease-out cursor-pointer select-none ${
        checked
          ? 'bg-[var(--accent-mauve)]/5 border-[var(--accent-mauve)]/30'
          : 'bg-[var(--bg-mantle)] border-[var(--border)] hover:border-[var(--border-focus)]'
      } ${disabled ? 'opacity-50 cursor-not-allowed' : ''}`}
    >
      <div className="flex-1 min-w-0 pr-1">
        <div className="text-[13px] font-medium text-[var(--text-primary)] flex items-center flex-wrap gap-1">
          {label}
        </div>
        {description && (
          <p className="text-xs text-[var(--text-muted)] mt-0.5 leading-snug">
            {description}
          </p>
        )}
      </div>

      <div className="relative inline-flex items-center shrink-0 mt-0.5">
        <input
          type="checkbox"
          id={inputId}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? errorId : undefined}
          checked={checked}
          disabled={disabled}
          onChange={(e) => onChange(e.target.checked)}
          className="peer sr-only"
        />
        {/* The real checkbox is visually hidden, so the track carries its
            keyboard focus ring. */}
        <div
          className={`w-9 h-5 rounded-full transition-colors duration-150 relative flex items-center p-0.5 peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-[var(--accent-mauve)] ${
            checked ? 'bg-[var(--accent-mauve)]' : 'bg-[var(--bg-surface1)]'
          }`}
        >
          <div
            className={`w-4 h-4 rounded-full bg-[var(--bg-base)] shadow-sm transform transition-transform duration-200 ease-in-out ${
              checked ? 'translate-x-4' : 'translate-x-0'
            }`}
          />
        </div>
      </div>
    </label>
    {error && (
      <p id={errorId} role="alert" className="text-xs text-[var(--accent-red)] mt-1">
        {error}
      </p>
    )}
    </>
  );
}

/* -------------------------------------------------------------------------- */
/* Text Input                                                                 */
/* -------------------------------------------------------------------------- */
interface StudioInputProps extends React.InputHTMLAttributes<HTMLInputElement> {
  label?: React.ReactNode;
  prefixIcon?: React.ReactNode;
  helperText?: string;
  isMono?: boolean;
  error?: string;
  /**
   * Inline repair for this error. Rendered as a small action inside the
   * error line, so the fix is found where the problem is.
   */
  quickFix?: { label: string; run: () => void } | null;
}

export function StudioInput({
  label,
  prefixIcon,
  helperText,
  isMono = true,
  error,
  quickFix,
  className = '',
  ...props
}: StudioInputProps) {
  // A real <label for>: clicking the label focuses the field and screen
  // readers announce it. Tooltip buttons inside the label keep their own
  // click (interactive content doesn't forward to the control).
  const autoId = useId();
  const inputId = props.id ?? autoId;
  const errorId = `${inputId}-error`;
  return (
    <div className="space-y-1.5 w-full">
      {label && (
        <label htmlFor={inputId} className="text-[13px] font-medium text-[var(--text-subtext)] flex items-center flex-wrap gap-1">
          {label}
        </label>
      )}
      <div className="relative flex items-center">
        {prefixIcon && (
          <div className="absolute left-2.5 text-[var(--text-muted)] pointer-events-none">
            {prefixIcon}
          </div>
        )}
        <input
          {...props}
          id={inputId}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? errorId : props['aria-describedby']}
          spellCheck={props.spellCheck ?? false}
          autoComplete={props.autoComplete ?? 'off'}
          autoCorrect={props.autoCorrect ?? 'off'}
          autoCapitalize={props.autoCapitalize ?? 'off'}
          className={`w-full px-3 py-1.5 text-xs rounded-field bg-[var(--bg-mantle)] border text-[var(--text-primary)] placeholder-[var(--text-muted)] outline-none transition-[border-color,box-shadow] duration-150 ease-out ${
            error
              ? 'border-[var(--accent-red)] focus:shadow-[0_0_0_2px_color-mix(in_srgb,var(--accent-red)_25%,transparent)]'
              : 'border-[var(--border)] hover:border-[var(--border-focus)] focus:border-[var(--accent-mauve)] focus:shadow-[0_0_0_2px_color-mix(in_srgb,var(--accent-mauve)_22%,transparent)]'
          } ${
            isMono ? 'font-mono' : 'font-sans'
          } ${prefixIcon ? 'pl-8' : ''} ${className}`}
        />
      </div>
      {error ? (
        <p id={errorId} role="alert" className="text-xs text-[var(--accent-red)] mt-1 flex items-center gap-1.5 flex-wrap">
          <span>{error}</span>
          {quickFix && (
            <button
              type="button"
              onClick={quickFix.run}
              className="inline-flex items-center gap-0.5 px-1 py-px rounded-field border border-[var(--accent-green)]/40 text-[var(--accent-green)] hover:bg-[var(--accent-green)]/10 transition-colors cursor-pointer text-[10px]"
              title={`Replace the value — ${quickFix.label}`}
            >
              {quickFix.label}
            </button>
          )}
        </p>
      ) : helperText && (
        <p className="text-[11px] text-[var(--text-muted)] leading-tight">
          {helperText}
        </p>
      )}
    </div>
  );
}

/* -------------------------------------------------------------------------- */
/* Select Dropdown                                                            */
/* -------------------------------------------------------------------------- */
interface StudioSelectOption {
  value: string;
  label: string;
  sublabel?: string;
  group?: string;
}

interface StudioSelectProps {
  label?: React.ReactNode;
  value: string;
  onChange: (value: string) => void;
  options: StudioSelectOption[];
  helperText?: string;
  error?: string;
}

export function StudioSelect({
  label,
  value,
  onChange,
  options,
  helperText,
  error,
}: StudioSelectProps) {
  // <selectedcontent> is filled by the browser itself (cloned from the
  // selected <option>) before React hydrates, so SSR output can never match
  // the client deterministically — not even with suppressHydrationWarning,
  // which doesn't cover the race. Render it only after mount: SSR and the
  // hydration pass agree (nothing there), then the client adds it.
  const [mounted, setMounted] = useState(false);
  useEffect(() => setMounted(true), []);
  // Option content is real markup so the closed button can show just the name
  // while the popup shows the sublabel too (see `.sel-*` in global.css).
  // Browsers without `appearance: base-select` flatten this to plain text and
  // concatenate the spans with nothing between them, so the separator is a
  // real character — Firefox ignores ::before on <option>.
  const selectId = useId();
  const renderOption = (opt: StudioSelectOption, key: string) => (
    <option key={key} value={opt.value}>
      <span className="sel-name">{opt.label}</span>
      {opt.sublabel && (
        <span className="sel-sub">
          {' '}
          {opt.sublabel}
        </span>
      )}
    </option>
  );

  // Grouped options render as <optgroup> so a long preset list stays
  // navigable instead of one flat wall.
  const groups = [...new Set(options.map((o) => o.group).filter(Boolean))] as string[];
  const ungrouped = options.filter((o) => !o.group);
  const body: React.ReactNode =
    groups.length === 0
      ? options.map((o) => renderOption(o, o.value))
      : [
          ...groups.map((group) => (
            <optgroup key={group} label={group}>
              {options.filter((o) => o.group === group).map((o) => renderOption(o, o.value))}
            </optgroup>
          )),
          ...(ungrouped.length > 0
            ? [
                <optgroup key="other" label="Other">
                  {ungrouped.map((o) => renderOption(o, o.value))}
                </optgroup>,
              ]
            : []),
        ];

  return (
    <div className="space-y-1.5 w-full">
      {label && (
        <label htmlFor={selectId} className="text-[13px] font-medium text-[var(--text-subtext)] flex items-center flex-wrap gap-1">
          {label}
        </label>
      )}
      <div className="relative">
        <select
          id={selectId}
          aria-invalid={error ? true : undefined}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          className={`studio-select w-full px-3 py-1.5 pr-8 text-xs font-mono rounded-field bg-[var(--bg-mantle)] border text-[var(--text-primary)] outline-none transition-[border-color,box-shadow] duration-150 ease-out cursor-pointer ${
            error
              ? 'border-[var(--accent-red)] focus:shadow-[0_0_0_2px_color-mix(in_srgb,var(--accent-red)_25%,transparent)]'
              : 'border-[var(--border)] hover:border-[var(--border-focus)] focus:border-[var(--accent-mauve)] focus:shadow-[0_0_0_2px_color-mix(in_srgb,var(--accent-mauve)_22%,transparent)]'
          }`}
        >
          {mounted &&
            createElement('button', null, createElement('selectedcontent'))}
          {body}
        </select>
        {/* Fallback arrow. `appearance: base-select` draws its own via
            ::picker-icon, so this is hidden wherever that is supported. */}
        <ChevronDown className="studio-select-chevron w-3.5 h-3.5 text-[var(--text-muted)] absolute right-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
      </div>
      {error ? (
        <p className="text-xs text-[var(--accent-red)] mt-1">
          {error}
        </p>
      ) : helperText && (
        <p className="text-[11px] text-[var(--text-muted)] leading-tight">
          {helperText}
        </p>
      )}
    </div>
  );
}

/* -------------------------------------------------------------------------- */
/* Chip / Tag Array Input (Packages, Ports)                                   */
/* -------------------------------------------------------------------------- */
interface StudioTagInputProps {
  label?: React.ReactNode;
  tags: string[];
  onChange: (tags: string[]) => void;
  placeholder?: string;
  helperText?: string;
  error?: string;
  /** Values offered as native autocomplete; free text is always accepted. */
  suggestions?: string[];
}

export function StudioTagInput({
  label,
  tags,
  onChange,
  placeholder = 'Add item and press Enter...',
  helperText,
  error,
  suggestions,
}: StudioTagInputProps) {
  const [inputVal, setInputVal] = useState('');
  const [dupe, setDupe] = useState<string | null>(null);
  const listId = useId();

  // Split on the separators people actually paste with, so dropping a
  // comma-separated list into the field does the obvious thing.
  const splitInput = (raw: string) =>
    raw
      .split(/[\s,]+/)
      .map((s) => s.trim())
      .filter(Boolean);

  const addAll = (candidates: string[]) => {
    const fresh = candidates.filter((c) => !tags.includes(c));
    if (fresh.length === 0 && candidates.length > 0) {
      setDupe(candidates[0]);
      window.setTimeout(() => setDupe(null), 1400);
      return;
    }
    setDupe(null);
    if (fresh.length > 0) onChange([...tags, ...fresh]);
  };

  const handleAdd = () => {
    const parts = splitInput(inputVal);
    if (parts.length === 0) return;
    addAll(parts);
    setInputVal('');
  };

  const handlePaste = (e: React.ClipboardEvent<HTMLInputElement>) => {
    const pasted = splitInput(e.clipboardData.getData('text'));
    if (pasted.length === 0) return;
    e.preventDefault();
    addAll(pasted);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter' || e.key === ',') {
      e.preventDefault();
      handleAdd();
    } else if (e.key === 'Backspace' && !inputVal && tags.length > 0) {
      onChange(tags.slice(0, -1));
    }
  };

  const handleRemove = (index: number) => {
    onChange(tags.filter((_, i) => i !== index));
  };

  const matches = suggestions
    ? suggestions.filter((s) => !tags.includes(s) && s.includes(inputVal.toLowerCase())).slice(0, 8)
    : [];

  return (
    <div className="space-y-1.5 w-full">
      {label && (
        <div className="text-xs font-medium text-[var(--text-subtext)] flex items-center flex-wrap gap-1">
          {label}
        </div>
      )}
      <div className={`p-2 rounded-field bg-[var(--bg-mantle)] border transition-all flex flex-wrap gap-1.5 items-center min-h-[36px] ${
        error
          ? 'border-[var(--accent-red)] ring-1 ring-[var(--accent-red)]/30'
          : 'border-[var(--border)] focus-within:border-[var(--accent-mauve)] focus-within:ring-1 focus-within:ring-[var(--accent-mauve)]/30'
      }`}>
        {tags.map((tag, idx) => (
          <span
            key={`${tag}-${idx}`}
            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-field bg-[var(--bg-surface0)] text-[var(--accent-mauve)] text-[11px] font-mono border border-[var(--border)] animate-fadeIn"
          >
            <span>{tag}</span>
            <button
              type="button"
              onClick={() => handleRemove(idx)}
              className="text-[var(--text-muted)] hover:text-[var(--accent-red)] p-0.5 rounded-full transition-colors cursor-pointer"
              title={`Remove ${tag}`}
            >
              <X className="w-2.5 h-2.5" />
            </button>
          </span>
        ))}
        <div className="flex-1 min-w-[120px] flex items-center gap-1">
          <input
            type="text"
            value={inputVal}
            list={suggestions ? listId : undefined}
            autoComplete="off"
            spellCheck={false}
            onChange={(e) => setInputVal(e.target.value)}
            onPaste={handlePaste}
            onKeyDown={handleKeyDown}
            placeholder={tags.length === 0 ? placeholder : 'Add more...'}
            className="w-full bg-transparent text-xs font-mono text-[var(--text-primary)] placeholder-[var(--text-muted)] focus:outline-none py-0.5"
          />
          {inputVal.trim() && (
            <button
              type="button"
              onClick={handleAdd}
              className="text-[var(--accent-green)] hover:text-[var(--text-primary)] p-0.5 cursor-pointer"
              title="Add item"
            >
              <Plus className="w-3.5 h-3.5" />
            </button>
          )}
        </div>
      </div>
      {suggestions && (
        <datalist id={listId}>
          {(matches.length > 0 ? matches : suggestions.filter((s) => !tags.includes(s))).map((s) => (
            <option key={s} value={s} />
          ))}
        </datalist>
      )}
      {error ? (
        <p className="text-xs text-[var(--accent-red)] mt-1">
          {error}
        </p>
      ) : dupe ? (
        <p className="text-xs text-[var(--accent-yellow)] mt-1">
          '{dupe}' is already in the list
        </p>
      ) : helperText ? (
        <p className="text-[11px] text-[var(--text-muted)] leading-tight">
          {helperText}
        </p>
      ) : null}
    </div>
  );
}

/* -------------------------------------------------------------------------- */
/* Schema-driven field                                                        */
/* -------------------------------------------------------------------------- */

/** Value shapes a schema field can carry, selected by `FieldDef.kind`. */
export type SchemaFieldValue = string | number | boolean | string[];

/**
 * Props for {@link SchemaField}. `FieldDef` (schema.ts) carries only
 * `stateKey`/`tomlPath`/`kind`, so the UI metadata the panels already own —
 * label/tooltip node, placeholder, helper text, select options — travels
 * alongside it. Panels build one entry per field and map them through
 * `SchemaField`; a future wave can move this metadata onto `FieldDef`.
 */
export interface SchemaFieldProps {
  /** The `FIELDS` entry to render; its `kind` selects the control. */
  field: FieldDef;
  /** Current value, shaped by `field.kind` (select = string, string-list = string[]). */
  value: SchemaFieldValue;
  /**
   * Called with the next value shaped by `field.kind`. Panels adapt their
   * per-field setters with a cast at the entry site (`v as string`, …) —
   * `SchemaField` only ever emits the shape the kind promises.
   */
  onChange: (value: SchemaFieldValue) => void;
  label?: React.ReactNode;
  /** Description line under the switch label (boolean fields). */
  description?: string;
  /** Helper line under input/select/tag controls. */
  helperText?: string;
  placeholder?: string;
  /**
   * Select options (select fields), e.g. built by `clipboardOptions()` in
   * schema.ts. Supplying options for a `string` field renders it as a
   * select instead (see SchemaField) — `container.shell` uses this so its
   * FIELDS kind stays `string` (parity counts it as such; the engine serves
   * a default for it but no variant list a `select` kind would require).
   */
  options?: SelectOption[];
  /** Native autocomplete suggestions (string-list fields). */
  suggestions?: string[];
  /** Engine error for this field; the controls wire aria-invalid/describedby. */
  error?: string;
  /** Inline repair for `error` (string/number fields); forwarded to StudioInput. */
  quickFix?: { label: string; run: () => void } | null;
  /** DOM id for switch/input controls, preserved from the hand-written panels. */
  id?: string;
  /** Datalist id for string inputs (e.g. the lifecycle idle_timeout presets). */
  list?: string;
  /** Number inputs only. */
  min?: number | string;
  max?: number | string;
  inputMode?: React.HTMLAttributes<HTMLInputElement>['inputMode'];
}

/**
 * Render one `schema.ts` field by its kind: boolean → StudioSwitch,
 * select → StudioSelect, string-list → StudioTagInput, string/number →
 * StudioInput (number inputs keep the panels' `parseInt(...) || 0` rule).
 * Size/path config values are plain `string` fields in `FIELDS`, so they
 * take the string path; a `string` field given `options` renders as a
 * select instead (the `container.shell` override above). `xdg-dir` fields
 * have a bespoke three-state editor in IntegrationPanel and throw here
 * rather than rendering the wrong control.
 */
export function SchemaField({
  field,
  value,
  onChange,
  label,
  description,
  helperText,
  placeholder,
  options,
  suggestions,
  error,
  quickFix,
  id,
  list,
  min,
  max,
  inputMode,
}: SchemaFieldProps) {
  switch (field.kind) {
    case 'boolean':
      return (
        <StudioSwitch
          id={id}
          checked={value as boolean}
          onChange={(checked) => onChange(checked)}
          label={label}
          description={description}
          error={error}
        />
      );
    case 'select':
      if (!options) {
        throw new Error(`SchemaField: select field ${field.tomlPath} needs options`);
      }
      return (
        <StudioSelect
          label={label}
          value={value as string}
          onChange={(v) => onChange(v)}
          options={options}
          helperText={helperText}
          error={error}
        />
      );
    case 'string':
      // String-with-options override (container.shell): the kind stays
      // 'string' for parity, but the panel renders a select.
      if (options) {
        return (
          <StudioSelect
            label={label}
            value={value as string}
            onChange={(v) => onChange(v)}
            options={options}
            helperText={helperText}
            error={error}
          />
        );
      }
      return (
        <StudioInput
          label={label}
          value={value as string}
          onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder}
          helperText={helperText}
          error={error}
          quickFix={quickFix}
          id={id}
          list={list}
          inputMode={inputMode}
          min={min}
          max={max}
        />
      );
    case 'number':
      return (
        <StudioInput
          label={label}
          type="number"
          inputMode={inputMode ?? 'numeric'}
          value={value as number}
          onChange={(e) => onChange(parseInt(e.target.value) || 0)}
          placeholder={placeholder}
          helperText={helperText}
          error={error}
          quickFix={quickFix}
          id={id}
          min={min}
          max={max}
        />
      );
    case 'string-list':
      return (
        <StudioTagInput
          label={label}
          tags={value as string[]}
          onChange={(tags) => onChange(tags)}
          placeholder={placeholder}
          helperText={helperText}
          error={error}
          suggestions={suggestions}
        />
      );
    case 'xdg-dir':
      throw new Error(
        `SchemaField: ${field.tomlPath} is a bespoke xdg-dir control (see IntegrationPanel)`,
      );
  }
  throw new Error(`SchemaField: unsupported kind for ${field.tomlPath}`);
}
