// Prebuild sync (run with bun): keeps a single markdown source of truth.
// 1. Copies ../docs/*.md        -> src/content/docs/
// 2. Copies ../docs/assets/*     -> public/assets/
// 3. Copies install-online.sh    -> public/install.sh  (must keep serving /podbox/install.sh)
// 4. Regenerates src/design/searchIndex.ts (headings + full-text entries),
//    using the SAME slug algorithm as MarkdownRenderer so palette anchors
//    always match rendered heading ids.
// 5. Generates public/llms.txt + public/llms-full.txt (LLM index + full docs).
// 6. Generates public/podbox.schema.json from the Studio field table in
//    src/design/islands/studio/schema.ts (parsed, not imported — see below).
import { readdirSync, readFileSync, writeFileSync, copyFileSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { marked } from 'marked';

const ROOT = join(import.meta.dir, '..');
const DOCS_SRC = join(ROOT, '..', 'docs');
const CONTENT_DIR = join(ROOT, 'src', 'content', 'docs');
const ASSETS_DST = join(ROOT, 'public', 'assets');

mkdirSync(CONTENT_DIR, { recursive: true });
mkdirSync(ASSETS_DST, { recursive: true });

// Identical to slugify() in design/components/MarkdownRenderer.tsx
function slugify(text: string): string {
  return text.toLowerCase().replace(/[^\w\s-]/g, '').trim().replace(/\s+/g, '-');
}

function plainHeading(text: string): string {
  return text.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').replace(/`([^`]+)`/g, '$1');
}

function parseFrontmatter(raw: string): Record<string, string> {
  const out: Record<string, string> = {};
  if (!raw.startsWith('---\n')) return out;
  const end = raw.indexOf('\n---', 4);
  if (end === -1) return out;
  for (const line of raw.slice(4, end).split('\n')) {
    const m = line.match(/^(\w+):\s*(.*)$/);
    if (m) out[m[1]] = unquote(m[2].trim());
  }
  return out;
}

// Frontmatter values are often YAML-quoted (`description: "..."`). This is
// a line parser, not a YAML parser, so strip one pair of matching quotes;
// otherwise the quotes leak into the search index verbatim.
function unquote(value: string): string {
  if (value.length >= 2) {
    const first = value[0];
    const last = value[value.length - 1];
    if ((first === '"' && last === '"') || (first === "'" && last === "'")) {
      return value.slice(1, -1);
    }
  }
  return value;
}

interface Heading { id: string; text: string; level: number }
interface DocEntry { id: string; title: string; path: string; description: string; headings: Heading[] }

// Full-text search entries for the site palette. One per page, one per
// heading (with the text under it), one per config key in a reference table,
// and one per CLI command. Text is plain (markdown stripped) and capped so
// the lazily loaded index stays small.
interface SearchEntry {
  kind: 'page' | 'section' | 'key' | 'command';
  title: string;
  page: string;
  path: string;
  text: string;
}
const SECTION_TEXT_CAP = 900;

// Docs collected for llms.txt / llms-full.txt below, in the same sorted
// filename order the loop already uses.
interface LlmsDoc { id: string; title: string; path: string; description: string; body: string }

function plainInline(md: string): string {
  return md
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/<[^>]+>/g, ' ')
    .replace(/[`*~]/g, '')
    // Only emphasis underscores; keep the ones inside names like pull_retry.
    .replace(/(^|\s)_+|_+(?=\s|$)/g, '$1')
    .replace(/\s+/g, ' ')
    .trim();
}

function tokenText(t: any): string {
  switch (t.type) {
    case 'paragraph':
    case 'text':
    case 'heading':
      return plainInline(t.text);
    case 'list':
      return t.items.map((i: any) => plainInline(i.text)).join(' · ');
    case 'code':
      return t.text.split('\n').slice(0, 8).join(' ');
    case 'table':
      return [t.header, ...t.rows].map((r: any[]) => r.map((c) => plainInline(c.text)).join(' ')).join(' · ');
    case 'blockquote':
      return (t.tokens ?? []).map(tokenText).join(' ');
    default:
      return '';
  }
}

// First paragraph before any table/code/list block: the natural one-line
// summary of a doc that has no frontmatter description. Docs whose first
// block after the H1 is a table (index, cli) fall back to their title.
function firstEarlyParagraph(tokens: any[]): string {
  for (const t of tokens) {
    if (t.type === 'paragraph') return tokenText(t);
    if (t.type === 'table' || t.type === 'code' || t.type === 'list') break;
  }
  return '';
}

function oneLine(text: string, cap = 220): string {
  const flat = text.replace(/\s+/g, ' ').trim();
  if (flat.length <= cap) return flat;
  const cut = flat.slice(0, cap).lastIndexOf(' ');
  return `${flat.slice(0, cut > 0 ? cut : cap)}…`;
}

const search: SearchEntry[] = [];
const entries: DocEntry[] = [];
const llmsDocs: LlmsDoc[] = [];
const syncedDocs = new Set<string>();
for (const file of readdirSync(DOCS_SRC).filter((f) => f.endsWith('.md')).sort()) {
  const id = file.replace(/\.md$/, '');
  copyFileSync(join(DOCS_SRC, file), join(CONTENT_DIR, file));
  syncedDocs.add(file);

  const raw = readFileSync(join(DOCS_SRC, file), 'utf8');
  const fm = parseFrontmatter(raw);
  // Strip frontmatter before lexing: marked would read it as a setext h2.
  const body = raw.replace(/^---\n[\s\S]*?\n---\n?/, '');
  const tokens = marked.lexer(body);
  const counts = new Map<string, number>();
  const headings: Heading[] = [];
  let h1 = '';
  const path = id === 'index' ? '/docs' : `/docs/${id}`;
  // Sections: text accumulates under the most recent heading (h1-h3).
  const sections: { heading: Heading; parts: string[] }[] = [];
  let current: { heading: Heading; parts: string[] } | null = null;
  for (const t of tokens as any[]) {
    if (t.type === 'heading') {
      const text = plainHeading(t.text);
      if (t.depth === 1 && !h1) h1 = text;
      const base = slugify(text);
      const n = counts.get(base) ?? 0;
      counts.set(base, n + 1);
      const h = { id: n === 0 ? base : `${base}-${n}`, text, level: t.depth };
      headings.push(h);
      if (t.depth <= 3) {
        current = { heading: h, parts: [] };
        sections.push(current);
      }
      continue;
    }
    if (current && !(t.type === 'html' && /<picture>/.test(t.text ?? ''))) {
      const txt = tokenText(t);
      if (txt) current.parts.push(txt);
    }
    // Reference tables whose first column is `Key`: one entry per row.
    if (t.type === 'table' && current && /^key$/i.test(plainInline(t.header[0]?.text ?? ''))) {
      const sectionName = current.heading.text.replace(/^\[|\]$/g, '').replace(/\]\.?/, '.').replace(/[\[\]]/g, '');
      for (const row of t.rows) {
        const key = plainInline(row[0]?.text ?? '');
        if (!key) continue;
        const rest = row.slice(1).map((c: any) => plainInline(c.text)).filter(Boolean);
        search.push({
          kind: 'key',
          title: /^[a-z]/i.test(sectionName) && !/\s/.test(sectionName) ? `${sectionName}.${key}` : key,
          page: fm.title || h1 || id,
          path: `${path}#${current.heading.id}`,
          text: rest.join(' · '),
        });
      }
    }
  }
  const title = fm.title || h1 || id;
  llmsDocs.push({
    id,
    title,
    path,
    description: oneLine(fm.description || firstEarlyParagraph(tokens as any[]) || title),
    body: body.trim(),
  });
  entries.push({
    id,
    title,
    path,
    description: fm.description || '',
    headings: headings.filter((h) => h.level <= 3),
  });
  search.push({ kind: 'page', title, page: title, path, text: fm.description || '' });
  for (const sec of sections) {
    if (sec.heading.level === 1) continue;
    search.push({
      kind: 'section',
      title: sec.heading.text,
      page: title,
      path: `${path}#${sec.heading.id}`,
      text: sec.parts.join(' ').slice(0, SECTION_TEXT_CAP),
    });
  }

  // CLI commands from the "Command groups" table.
  if (id === 'cli') {
    const table = (tokens as any[]).find((t) => t.type === 'table' && /group/i.test(t.header[0]?.text ?? ''));
    for (const row of table?.rows ?? []) {
      const group = plainInline(row[0].text);
      for (const m of row[1].text.matchAll(/`([^`]+)`/g)) {
        search.push({
          kind: 'command',
          title: `podbox ${m[1]}`,
          page: 'CLI reference',
          path: `${path}#command-groups`,
          text: group,
        });
      }
    }
  }
}

// Assets + installer. Mirror the source: pages or assets deleted upstream
// must not linger as stale copies (deploys re-sync, but `bun run dev`
// serves these files directly, via the predev hook below).
for (const f of readdirSync(CONTENT_DIR).filter((f) => f.endsWith('.md'))) {
  if (!syncedDocs.has(f)) rmSync(join(CONTENT_DIR, f));
}
const syncedAssets = new Set<string>();
for (const f of readdirSync(join(DOCS_SRC, 'assets'))) {
  copyFileSync(join(DOCS_SRC, 'assets', f), join(ASSETS_DST, f));
  syncedAssets.add(f);
}
for (const f of readdirSync(ASSETS_DST)) {
  if (!syncedAssets.has(f)) rmSync(join(ASSETS_DST, f), { recursive: true });
}
copyFileSync(join(ROOT, '..', 'scripts', 'install-online.sh'), join(ROOT, 'public', 'install.sh'));

// llms.txt / llms-full.txt: generated from docs/*.md (single source of
// truth above), in the loop's sorted filename order. llms.txt opens with
// the `# podbox` H1 as the convention requires; llms-full.txt concatenates
// every doc body (frontmatter stripped, headings preserved verbatim).
const SITE_URL = 'https://bethropolis.github.io/podbox';
const docUrl = (p: string) => `${SITE_URL}${p}/`;
mkdirSync(join(ROOT, 'public'), { recursive: true });
writeFileSync(
  join(ROOT, 'public', 'llms.txt'),
  [
    '# podbox',
    '',
    '> Declarative, Podman-native container environment manager for Linux: one TOML file per environment generates the Containerfile and systemd Quadlet units, and systemd owns the lifecycle. This index is generated from the documentation in docs/*.md; llms-full.txt in this directory concatenates every page.',
    '',
    '## Documentation',
    '',
    ...llmsDocs.map((d) => `- [${d.title}](${docUrl(d.path)}): ${d.description}`),
    '',
    '## Machine-readable schema',
    '',
    `- [podbox.schema.json](${SITE_URL}/podbox.schema.json): JSON Schema (draft 2020-12) for podbox configuration files, generated from the Studio field table.`,
    '',
  ].join('\n'),
);
writeFileSync(
  join(ROOT, 'public', 'llms-full.txt'),
  [
    '# podbox',
    '',
    '> Generated from docs/*.md by website/scripts/sync-content.ts: every documentation page concatenated in filename order, headings preserved.',
    '',
    ...llmsDocs.map((d) => `---\n\nSource: docs/${d.id}.md (${docUrl(d.path)})\n\n${d.body}`),
    '',
  ].join('\n'),
);

// podbox.schema.json: JSON Schema derived from the Studio field table
// (FIELDS + ENUM_LABELS) in design/islands/studio/schema.ts, read at sync
// time so a field added there appears here with no second table to keep in
// sync. The file is parsed rather than imported: importing schema.ts would
// pull in engine.ts and the wasm-bindgen glue, which a prebuild script
// should not have to load. Limitations, by construction: FIELDS carries
// only the scalar one-field-each entries, so array-of-table and custom
// shapes (provision steps, mounts, env vars, services, secrets,
// host_exec allowlist, [integration.gpu], wayland.firewall, …) are absent
// and every object therefore allows additional properties. The Rust
// engine's validator remains authoritative; this schema describes the
// scalar TOML surface the Studio edits.
interface StudioFieldRow { tomlPath: string; kind: string }

function parseStudioFields(schemaText: string): StudioFieldRow[] {
  const fields: StudioFieldRow[] = [];
  const re = /\{\s*stateKey:\s*['"][^'"]+['"]\s*,\s*tomlPath:\s*['"]([^'"]+)['"]\s*,\s*kind:\s*['"]([^'"]+)['"]\s*\}/g;
  for (const m of schemaText.matchAll(re)) fields.push({ tomlPath: m[1], kind: m[2] });
  return fields;
}

function parseEnumLabels(schemaText: string): Record<string, string[]> {
  const out: Record<string, string[]> = {};
  const start = schemaText.indexOf('export const ENUM_LABELS');
  if (start === -1) return out;
  const end = schemaText.indexOf('\n};', start);
  const block = end === -1 ? schemaText.slice(start) : schemaText.slice(start, end);
  const matches = [...block.matchAll(/^ {2}'([^']+)':\s*\{/gm)];
  matches.forEach((m, i) => {
    const segStart = (m.index ?? 0) + m[0].length;
    const segEnd = i + 1 < matches.length ? (matches[i + 1].index ?? block.length) : block.length;
    const seg = block.slice(segStart, segEnd);
    out[m[1]] = [...seg.matchAll(/^\s+(?:'([^']+)'|([\w-]+)):\s*\{/gm)]
      .map((v) => v[1] ?? v[2])
      .filter((v): v is string => Boolean(v));
  });
  return out;
}

function leafSchema(kind: string, tomlPath: string, enums: Record<string, string[]>): Record<string, unknown> {
  switch (kind) {
    case 'boolean':
      return { type: 'boolean' };
    case 'number':
      return { type: 'number' };
    case 'string-list':
      return { type: 'array', items: { type: 'string' } };
    case 'xdg-dir':
      // Three-state in the Studio (off/ro/rw); the engine also accepts a
      // bare boolean or the detailed {enabled, read_write} table form.
      return {
        anyOf: [
          { type: 'string', enum: ['off', 'ro', 'rw'] },
          { type: 'boolean' },
          {
            type: 'object',
            properties: { enabled: { type: 'boolean' }, read_write: { type: 'boolean' } },
            additionalProperties: false,
          },
        ],
      };
    case 'select': {
      const variants = enums[tomlPath];
      return variants?.length ? { type: 'string', enum: variants } : { type: 'string' };
    }
    default:
      return { type: 'string' };
  }
}

const studioSchemaText = readFileSync(
  join(ROOT, 'src', 'design', 'islands', 'studio', 'schema.ts'),
  'utf8',
);
const studioFields = parseStudioFields(studioSchemaText);
if (studioFields.length === 0) {
  throw new Error('podbox.schema.json: no FIELDS entries parsed from schema.ts — parser is out of date');
}
const studioEnums = parseEnumLabels(studioSchemaText);
const schemaRoot: any = { type: 'object', properties: {}, additionalProperties: true };
for (const field of studioFields) {
  const parts = field.tomlPath.split('.');
  let node: any = schemaRoot;
  for (const part of parts.slice(0, -1)) {
    node.properties[part] ??= { type: 'object', properties: {}, additionalProperties: true };
    node.properties[part].properties ??= {};
    node = node.properties[part];
  }
  node.properties[parts[parts.length - 1]] = leafSchema(field.kind, field.tomlPath, studioEnums);
}
writeFileSync(
  join(ROOT, 'public', 'podbox.schema.json'),
  JSON.stringify(
    {
      $schema: 'https://json-schema.org/draft/2020-12/schema',
      $id: `${SITE_URL}/podbox.schema.json`,
      title: 'podbox configuration',
      description:
        'JSON Schema for a podbox TOML configuration, generated from the Studio scalar field table by website/scripts/sync-content.ts. Array-of-table and custom shapes are not represented (objects allow additional properties); the podbox engine validator is authoritative.',
      type: 'object',
      properties: schemaRoot.properties,
      additionalProperties: true,
    },
    null,
    2,
  ) + '\n',
);

// Social cards: X/Discord scrapers reject SVG og:image, so render a
// 1200x630 PNG from the cover SVG (requires rsvg-convert, present in CI).
try {
  const proc = Bun.spawnSync([
    'rsvg-convert',
    '-w', '1200',
    join(ROOT, 'public', 'podbox-cover-image.svg'),
    '-o', join(ROOT, 'public', 'og-image.png'),
  ]);
  if (proc.exitCode !== 0) throw new Error('rsvg-convert failed');
  console.log('rendered og-image.png');
} catch {
  console.warn('rsvg-convert unavailable, skipping og-image.png');
}

const out =
  `// GENERATED by scripts/sync-content.ts — do not edit by hand.\n` +
  `export interface SearchHeading { id: string; text: string; level: number }\n` +
  `export interface SearchDoc { id: string; title: string; path: string; description: string; headings: SearchHeading[] }\n` +
  `export interface SearchEntry { kind: 'page' | 'section' | 'key' | 'command'; title: string; page: string; path: string; text: string }\n` +
  `export const SEARCH_DOCS: SearchDoc[] = ${JSON.stringify(entries, null, 2)};\n` +
  `export const SEARCH_ENTRIES: SearchEntry[] = ${JSON.stringify(search)};\n`;
writeFileSync(join(ROOT, 'src', 'design', 'searchIndex.ts'), out);
console.log(`synced ${entries.length} docs + assets + install.sh + llms.txt/llms-full.txt + podbox.schema.json (${studioFields.length} fields) + search index (${search.length} entries)`);
