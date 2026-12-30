// File paths in agents' text and terminal output, such as `src/lib.rs:932`,
// `src/lib.rs:932-940`, `./app/main.ts:12:4`, `docs/AGENTS.md#L40-L52` or
// `/Users/me/x.py (line 3)`, for the file viewer.

import { isWindows } from "../os";

export interface FileRef {
  path: string;
  line?: number;
  /** The last line of a range such as `:114-116` (inclusive), after `line`. */
  endLine?: number;
  col?: number;
}

export interface FoundRef extends FileRef {
  /** Where the reference starts and ends in the text (end exclusive). */
  start: number;
  end: number;
}

/** File endings that make a bare name like `store.rs` a file without a folder or line. */
const EXTS = new Set(
  (
    "rs ts tsx js jsx mjs cjs svelte vue json jsonc toml yaml yml md mdx txt css scss sass less html htm xml svg " +
    "rb erb rake gemspec py pyi go java kt kts swift m mm h hpp c cc cpp cs php lua ex exs eex heex sh bash zsh fish " +
    "sql graphql gql proto lock ini cfg conf env plist gradle tf hcl dart scala clj zig nim r jl pl ps1 bat"
  ).split(" "),
);
/**
 * Names without an ending that are still files: `Makefile`, `Guardfile`, `Vagrantfile`
 * and the like, plus a few others.
 */
const NAME_RE = /^(?:[A-Z][a-z]*(?:[A-Z][a-z]*)*file|Dockerfile\.[\w.-]+|LICENSE|CODEOWNERS)$/;

// A path: optional `~/`, `./`, `../` or `/`, folders, then a name with an ending (or a
// known name). Then a line: `:12`, `:12:4`, `:12-20`, `#L12`, `#L12-L20`, ` (line 12)`
// or ` (lines 12-20)`.
// A name without an ending (`bin/rails`) is matched too, and kept only when it is a
// known kind of name or comes with both a folder and a line.
// `C:\...` and `C:/...` are always read as paths; a relative path with backslashes only on
// Windows, since elsewhere a backslash in text is more likely an escape.
const NAME = String.raw`(?:[\w@+\-.]*\.[A-Za-z][\w]{0,11}|[\w@+\-]+)`;
const DRIVE = String.raw`[A-Za-z]:[\\/](?:[\w@+\-.]+[\\/])*${NAME}`;
const PATH = String.raw`(?:~\/|\.{1,2}\/|\/)?(?:[\w@+\-.]+\/)*${NAME}`;
const WIN_PATH = String.raw`(?:~[\\/]|\.{1,2}[\\/]|\/)?(?:[\w@+\-.]+[\\/])*${NAME}`;
const LINE = String.raw`(?::(\d+)(?:-(\d+)|:(\d+))?|#L(\d+)(?:-L?(\d+))?| \(lines? (\d+)(?:[-–](\d+))?\))?`;
const pattern = (path: string) => new RegExp(String.raw`(?<![\w/\\.~\-:@])(${DRIVE}|${path})${LINE}(?![\w/\\])`, "g");
const RE = pattern(PATH);
const WIN_RE = pattern(WIN_PATH);

const num = (s: string | undefined) => (s ? Number(s) : undefined);

/**
 * The file references in `text`. A bare name such as `store.rs` (no folder, no line)
 * counts only when `loose` is set and its ending is a known one; with a folder or a
 * line any ending counts.
 */
export function findRefs(text: string, loose = false, windows = isWindows()): FoundRef[] {
  const out: FoundRef[] = [];
  for (const m of text.matchAll(windows ? WIN_RE : RE)) {
    const path = m[1];
    const line = num(m[2] ?? m[5] ?? m[7]);
    const end = num(m[3] ?? m[6] ?? m[8]);
    // A backwards or one-line range is just its first line.
    const endLine = line !== undefined && end !== undefined && end > line ? end : undefined;
    const col = num(m[4]);
    const name = path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
    const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "";
    const named = NAME_RE.test(name);
    const known = EXTS.has(ext) || named;
    const folder = /[\\/]/.test(path);
    if (!ext && !named && !(folder && line !== undefined)) continue;
    // A version number or a domain is not a file: `v1.2`, `example.com`.
    if (!folder && line === undefined && !(loose && known)) continue;
    if (!folder && !known && !/^\.?[\w-]+\.[a-z]+$/i.test(name)) continue;
    if (name.startsWith(".") && name.length < 3) continue;
    // A URL's host (`github.com/...`) is not a folder of the project.
    if (folder && !path.startsWith(".") && !path.startsWith("/") && !path.startsWith("~") && /^[\w-]+\.(com|org|net|io|dev|app|ai|co)\//i.test(path)) continue;
    out.push({ path, line, endLine, col, start: m.index!, end: m.index! + m[0].length });
  }
  return out;
}

/** The whole of `text` read as one reference (e.g. inline code), or null. */
export function parseRef(text: string): FileRef | null {
  const t = text.trim();
  const r = findRefs(t, true);
  if (r.length !== 1 || r[0].start !== 0 || r[0].end !== t.length) return null;
  const { path, line, endLine, col } = r[0];
  return endLine ? { path, line, endLine, col } : { path, line, col };
}

/** `path:line` or `path:line-end` for copying. */
export function refLabel(r: FileRef): string {
  if (!r.line) return r.path;
  return r.endLine ? `${r.path}:${r.line}-${r.endLine}` : `${r.path}:${r.line}`;
}
