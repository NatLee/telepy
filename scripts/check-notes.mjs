#!/usr/bin/env node
// scripts/check-notes.mjs — the project notes under .claude/ stay small, reachable and true
// to the tree. 專案筆記（.claude/）維持精簡、找得到、而且跟原始碼對得上。
//
//   node scripts/check-notes.mjs               the checks; exit 1 with one line per problem
//   node scripts/check-notes.mjs --report      also how much is loaded with a file, and by what
//   node scripts/check-notes.mjs --for <path>  which notes load with that file
//   node scripts/check-notes.mjs --list        every notes file with what it covers (parts indented)
//   node scripts/check-notes.mjs --stale       backticked names that are nowhere in the sources
//
// What is checked:
//   - sizes: the always-loaded file and each rules file stay under their limit;
//   - `paths:`: every rules file has one, written one quoted glob per line, and every glob
//     still matches a tracked file (a moved or deleted file leaves a glob that loads nothing);
//   - the always-loaded file names every area (a part is named by its area's file instead),
//     and nothing that is gone; every file has a title;
//   - a rules file that loads with many source files is small: what almost every task pays
//     for is kept to what almost every task needs;
//   - "Where the code is": every path such a map names exists;
//   - a backticked source file (`lib/x.ts`, `api/y.rs`) is in the repository, and `lib/x.name` is a
//     name that file still has. `--stale` also lists the backticked names found nowhere in the
//     sources: some are history told on purpose ("was `old_name`"), the rest are out of date.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, posix } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const MAIN = ".claude/CLAUDE.md";
const RULES = ".claude/rules";

/** The always-loaded file: every session pays for all of it. */
const MAIN_LIMIT = 25_000;
/** One rules file: loaded whole when one of its globs matches. */
const RULES_LIMIT = 40 * 1024;
/** A rules file whose globs match more source files than this … */
const WIDE_FILES = 200;
/** … is at most this big: the details belong in a file with narrower globs. */
const WIDE_LIMIT = 12 * 1024;
/** What counts as a source file for that, and for the report. */
const SOURCE = /\.(rs|tsx?|mjs|js|css|py|sh|toml|ya?ml)$/;
/** A map of an area's files: a heading or a paragraph that starts with these words. */
const MAP_START = /^(#{1,6} )?Where the code is\b(?: \(`([^`]+)`\))?/;
/** A backticked word that is a path: it has a slash or a source file's extension. */
const PATH_LIKE = /\/|\.(rs|tsx?|mjs|js|css|md|toml|py|sh|ya?ml|json)$/;

/** Source files the notes name that are not this repository's (another project's code). */
const EXTERNAL = new Set(["channels/io/tx.rs", "channels/mod.rs"]);

const problems = [];
const problem = (file, text) => problems.push(`${file}: ${text}`);

function escape(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** A `paths:` glob as the source of a regular expression: `**` crosses directories, `*` and `?` do not. */
function globSource(glob) {
  let out = "";
  for (let i = 0; i < glob.length; i += 1) {
    const rest = glob.slice(i);
    const atSegmentStart = i === 0 || glob[i - 1] === "/";
    if (atSegmentStart && rest.startsWith("**/")) {
      out += "(?:.*/)?";
      i += 2;
    } else if (rest.startsWith("**")) {
      out += ".*";
      i += 1;
    } else if (glob[i] === "*") {
      out += "[^/]*";
    } else if (glob[i] === "?") {
      out += "[^/]";
    } else if (glob[i] === "{" && rest.includes("}")) {
      const end = rest.indexOf("}");
      out += `(?:${rest.slice(1, end).split(",").map(globSource).join("|")})`;
      i += end;
    } else {
      out += escape(glob[i]);
    }
  }
  return out;
}

export function globToRegExp(glob) {
  return new RegExp(`^${globSource(glob)}$`);
}

/** The globs of a rules file's front matter; `bad` holds the lines that are not `  - "glob"`. */
function pathsOf(text) {
  const front = /^---\n([\s\S]*?)\n---\n/.exec(text);
  if (!front) return null;
  const globs = [];
  const bad = [];
  let inPaths = false;
  for (const line of front[1].split("\n")) {
    if (/^paths:\s*$/.test(line)) {
      inPaths = true;
    } else if (/^paths:/.test(line)) {
      bad.push(line);
    } else if (/^\s*(#|$)/.test(line)) {
      // a comment or an empty line: neither an entry nor the end of the list
    } else if (/^\S/.test(line)) {
      inPaths = false;
    } else if (inPaths) {
      const entry = /^ {2}- "([^"]+)"\s*$/.exec(line);
      if (entry) globs.push(entry[1]);
      else bad.push(line);
    }
  }
  return { globs, bad };
}

/**
 * The paths a "Where the code is" map names, each with the directories to look in. The map is
 * a heading's section (to the next heading of the same or a higher level) or one paragraph;
 * `(`dir/`)` after the words is the directory its paths are relative to. A name after a
 * directory (`cli_def/` … `mod.rs`) may also be inside that directory.
 */
function mapPaths(text) {
  const found = []; // { token, tries }; a map's base directory is checked as itself
  let level = 0; // 0 = not in a headed map
  let base = "";
  const scan = (line, isCode) => {
    // A name after a directory on the same line (`cli_def/` … `mod.rs`) may be inside it.
    let lastDir = "";
    const tokens = isCode
      ? [(/^\s*([\w./-]+)(\s|$)/.exec(line) ?? [])[1]].filter(Boolean)
      : [...line.matchAll(/`([^`\s]+)`/g)].map((m) => m[1]);
    for (const token of tokens) {
      if (/[<>*{}…$?]/.test(token) || !PATH_LIKE.test(token)) continue;
      // Relative to the map's directory, to the directory named just before, to its parent, to the
      // repository; a notes file may be named by its bare name.
      const tries = [posix.join(base, token), posix.join(base, lastDir, token), posix.join(base, "..", token), token, posix.join(RULES, token)];
      found.push({ token, tries });
      if (token.endsWith("/")) lastDir = token;
    }
  };
  let inCode = false;
  for (const line of text.split("\n")) {
    if (line.startsWith("```")) {
      inCode = !inCode;
      continue;
    }
    const start = inCode ? null : MAP_START.exec(line);
    const heading = inCode ? null : /^(#{1,6}) /.exec(line);
    if (start) {
      base = start[2] ?? "";
      if (base) found.push({ token: base, tries: [base] });
      level = start[1] ? start[1].trim().length : level;
      scan(line.slice(start[0].length), false); // the paragraph form: the rest of this line
    } else if (heading && level && heading[1].length <= level) {
      level = 0;
    } else if (level) {
      scan(line, inCode);
    }
  }
  return found;
}

/**
 * Backticked source files that are not tracked (by the end of their path, as the notes write
 * `lib/x.ts` for `src/frontend/src/lib/x.ts`), and `dir/file.name` whose file no longer has `name`.
 */
function goneSources(text) {
  const out = [];
  const body = text.replace(/^---\n[\s\S]*?\n---\n/, "");
  const seen = new Set();
  const holds = (path) => tracked.filter((file) => file === path || file.endsWith(`/${path}`));
  for (const [, raw] of body.matchAll(/`([^`\s]+)`/g)) {
    const token = raw.replace(/\(\)(?=[)\],;:]*$)/, "").replace(/^[([]+|[)\],;:]+$/g, "");
    if (seen.has(token) || /[<>…*{}$|]/.test(token) || EXTERNAL.has(token)) continue;
    seen.add(token);
    if (/^[\w.@[\]-]+(\/[\w.@[\]-]+)*\.(rs|tsx?|css)$/.test(token)) {
      if (holds(token).length === 0) out.push(`names a source file that is not in the repository: ${token}`);
      continue;
    }
    const named = /^((?:[\w@[\]-]+\/)+[\w-]+)\.([A-Za-z_]\w*)$/.exec(token);
    if (!named || holds(token).length > 0) continue; // `app/ui.js` is a file, not `app/ui` + a name
    const files = [".ts", ".tsx", ".rs"].flatMap((ext) => holds(named[1] + ext));
    if (files.length === 0) {
      // Not a file of ours (a key, a MIME type, another project) unless it sits in one of our source directories.
      const dir = named[1].slice(0, named[1].lastIndexOf("/") + 1);
      if (/^(lib|hooks|components|app|api|db|ws|ssh|gateway|types)\//.test(dir) && sources.some((file) => `/${file}`.includes(`/${dir}`))) {
        out.push(`${token}: there is no ${named[1]}.ts / .tsx / .rs`);
      }
      continue;
    }
    const word = new RegExp(`\\b${named[2]}\\b`);
    if (!files.some((file) => word.test(readFileSync(join(ROOT, file), "utf8")))) {
      out.push(`${token}: ${files[0]} has no \`${named[2]}\` any more`);
    }
  }
  return out;
}

function git(...args) {
  return execFileSync("git", ["-c", "core.quotePath=false", ...args], { cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 26 });
}
// A file deleted from disk but not yet staged is gone as far as the notes are concerned.
const tracked = git("ls-files", "-z").split("\0").filter((path) => path && existsSync(join(ROOT, path)));
const sources = tracked.filter((path) => SOURCE.test(path) && !path.includes("/vendor/"));
const bytes = (file) => readFileSync(join(ROOT, file)).length;

// ── the always-loaded file ──
const mainText = readFileSync(join(ROOT, MAIN), "utf8").replace(/\r\n/g, "\n");
for (const gone of goneSources(mainText)) problem(MAIN, gone);
if (bytes(MAIN) > MAIN_LIMIT) problem(MAIN, `${bytes(MAIN)} bytes, over the ${MAIN_LIMIT} every session loads; move a section into a rules file`);
// The areas are named in one sentence of the section about the notes ("The areas: `a`, `b`, …").
const notesSection = (/^## Where the detailed notes live\n([\s\S]*?)(?=^#{1,2} |(?![\s\S]))/m.exec(mainText) ?? ["", ""])[1];
const areasLine = /The areas: ([^.\n]*)\./.exec(notesSection.replace(/^```[\s\S]*?^```/gm, ""));
if (!areasLine) problem(MAIN, 'no "The areas: `…`, `…`." sentence under "## Where the detailed notes live"');
const tableRows = new Set([...(areasLine?.[1] ?? "").matchAll(/`([\w.-]+)`/g)].map((m) => `${m[1]}.md`));

// ── each rules file ──
const rules = readdirSync(join(ROOT, RULES), { recursive: true })
  .map((name) => String(name).split("\\").join("/"))
  .filter((name) => name.endsWith(".md"))
  .sort();
// A part of an area (`terminal-keyboard.md`) needs no row of its own when the area's file
// (`terminal.md`, which has one) names it: the table stays short, and the area file is the way in.
const unfenced = (text) => text.replace(/\r\n/g, "\n").replace(/^```[\s\S]*?^```/gm, "");
function partsOf(area) {
  const text = unfenced(readFileSync(join(ROOT, RULES, area), "utf8"));
  const table = /^\|\s*Notes\s*\|\s*Part\s*\|\n\|[-| :]+\|\n((?:\|.*\|\n?)+)/m.exec(text);
  return table ? [...table[1].matchAll(/^\|\s*`([\w.-]+\.md)`\s*\|/gm)].map((m) => m[1]) : [];
}
function listedByArea(name) {
  for (let cut = name.lastIndexOf("-"); cut > 0; cut = name.lastIndexOf("-", cut - 1)) {
    const area = `${name.slice(0, cut)}.md`;
    if (rules.includes(area) && tableRows.has(area) && partsOf(area).includes(name)) return true;
  }
  return false;
}
for (const area of rules) {
  for (const part of partsOf(area)) {
    if (!rules.includes(part)) problem(`${RULES}/${area}`, `its parts table names ${part}, which is not in ${RULES}/`);
  }
}
const loaded = []; // { name, size, patterns }
const titles = new Map(); // what each file says it covers
for (const name of rules) {
  const file = `${RULES}/${name}`;
  const text = readFileSync(join(ROOT, file), "utf8").replace(/\r\n/g, "\n");
  const size = bytes(file);
  if (size > RULES_LIMIT) problem(file, `${size} bytes, over ${RULES_LIMIT}; split it by feature`);
  if (!tableRows.has(name) && !listedByArea(name)) {
    problem(MAIN, `"The areas:" under "Where the detailed notes live" does not name ${name.replace(/\.md$/, "")}, and no area file lists it as one of its parts`);
  }
  const title = /^# (.+)$/m.exec(text.replace(/^---\n[\s\S]*?\n---\n/, ""));
  if (!title) problem(file, "no `# Title` line: `--list` shows it as what the file is about");
  titles.set(name, (/^Covers: (.+)$/m.exec(text) ?? title ?? ["", "?"])[1]);

  const paths = pathsOf(text);
  for (const line of paths?.bad ?? []) problem(file, `\`paths:\` entry is not written as \`  - "glob"\`: ${line.trim()}`);
  if (!paths || paths.globs.length === 0) {
    problem(file, "no `paths:` list, so it would load for every task");
  } else {
    const patterns = paths.globs.map(globToRegExp);
    paths.globs.forEach((glob, i) => {
      if (!tracked.some((path) => patterns[i].test(path))) problem(file, `\`paths:\` glob matches no tracked file: ${glob}`);
    });
    loaded.push({ name, size, patterns });
    const wide = sources.filter((path) => patterns.some((pattern) => pattern.test(path))).length;
    if (wide > WIDE_FILES && size > WIDE_LIMIT) {
      problem(file, `${size} bytes and loaded with ${wide} source files; over ${WIDE_FILES} files it may be ${WIDE_LIMIT} at most — keep what every one of them needs, move the rest to a file with narrower globs`);
    }
  }

  for (const gone of goneSources(text)) problem(file, gone);

  for (const { token, tries } of mapPaths(text)) {
    if (!tries.some((path) => existsSync(join(ROOT, path)))) problem(file, `"Where the code is" names a path that does not exist: ${token}`);
  }
}
for (const name of tableRows) {
  if (!rules.includes(name)) problem(MAIN, `"The areas:" names ${name.replace(/\.md$/, "")}, which is not in ${RULES}/`);
}

// ── how much is loaded with a file ──
const kb = (n) => `${(n / 1024).toFixed(1)} KB`;
const notesFor = (path) => loaded.filter((rule) => rule.patterns.some((pattern) => pattern.test(path)));

if (process.argv.includes("--list")) {
  for (const area of rules.filter((name) => tableRows.has(name))) {
    console.log(`${area.padEnd(30)} ${titles.get(area) ?? ""}`);
    for (const part of partsOf(area)) console.log(`  ${part.padEnd(28)} ${titles.get(part) ?? ""}`);
  }
}

if (process.argv.includes("--stale")) {
  // Every word of the tracked text files, the notes themselves aside.
  const TEXT = /\.(rs|tsx?|mjs|js|css|py|sh|toml|ya?ml|json|md|html|conf|ps1|txt|xml)$|(^|\/)Dockerfile$/;
  const words = new Set();
  let corpus = "";
  for (const file of tracked) {
    if (file.startsWith(".claude/") || file.includes("/vendor/") || /(package-lock\.json|Cargo\.lock)$/.test(file) || !TEXT.test(file)) continue;
    const text = readFileSync(join(ROOT, file), "utf8");
    corpus += `${text}\n`;
    for (const word of text.match(/[A-Za-z_][A-Za-z0-9_]*/g) ?? []) words.add(word);
  }
  let count = 0;
  for (const name of rules) {
    const body = readFileSync(join(ROOT, RULES, name), "utf8").replace(/^---\n[\s\S]*?\n---\n/, "");
    const gone = new Set();
    for (const [, raw] of body.matchAll(/`([^`\s]+)`/g)) {
      const token = raw.replace(/\(\)(?=[)\],;:?!]*$)/, "").replace(/^[([]+|[)\],;:?!]+$/g, "");
      if (token.length < 4 || !/^[A-Za-z_]\w*((::|\.|-)[A-Za-z_]\w*)*$/.test(token)) continue;
      // A plain name must be a whole word somewhere (`TIMED_OUT` is not in `TCP_TIMED_OUT`); a qualified one may appear as written.
      if (/^\w+$/.test(token) ? words.has(token) : corpus.includes(token)) continue;
      if (/\.(rs|tsx?|mjs|js|py|sh|css|md|json|ya?ml|toml)$/.test(token)) continue; // a file name: the check above, or a lab script
      // A name of ours has an underscore, mixed case or is all capitals; a plain word is prose.
      const parts = token.split(/::|\.|-/).filter((part) => part.length >= 4 && (part.includes("_") || part !== part.toLowerCase()));
      if (parts.some((part) => !words.has(part))) gone.add(token);
    }
    if (gone.size > 0) console.log(`${name}: ${[...gone].join(", ")}`);
    count += gone.size;
  }
  console.log(`${count} backticked names are nowhere in the tracked sources (history told on purpose, another project's names, or out of date)`);
}

const forAt = process.argv.indexOf("--for");
if (forAt !== -1) {
  const path = posix.normalize(process.argv[forAt + 1] ?? "");
  const notes = notesFor(path);
  console.log(`${path}: ${notes.length} rules file(s), ${kb(notes.reduce((sum, rule) => sum + rule.size, 0))}, on top of ${kb(bytes(MAIN))} always loaded`);
  for (const rule of notes) console.log(`  ${kb(rule.size).padStart(9)}  ${rule.name}`);
}

if (process.argv.includes("--report")) {
  const hits = new Map(loaded.map((rule) => [rule.name, 0]));
  const perFile = sources.map((path) => {
    const notes = notesFor(path);
    for (const rule of notes) hits.set(rule.name, hits.get(rule.name) + 1);
    return { path, total: notes.reduce((sum, rule) => sum + rule.size, 0) };
  });
  perFile.sort((a, b) => a.total - b.total);
  const at = (share) => perFile[Math.min(perFile.length - 1, Math.floor(perFile.length * share))]?.total ?? 0;
  console.log(`Always loaded: ${kb(bytes(MAIN))} (${MAIN})`);
  console.log(`Loaded with a source file (${sources.length} files): median ${kb(at(0.5))}, 90% under ${kb(at(0.9))}, most ${kb(at(1))}, none for ${perFile.filter((f) => f.total === 0).length}`);
  console.log("Heaviest files:");
  for (const { path, total } of perFile.slice(-5).reverse()) console.log(`  ${kb(total).padStart(9)}  ${path}`);
  console.log("Notes by the number of source files that load them:");
  for (const [name, count] of [...hits].sort((a, b) => b[1] - a[1]).slice(0, 10)) {
    console.log(`  ${String(count).padStart(5)} files  ${kb(loaded.find((rule) => rule.name === name).size).padStart(9)}  ${name}`);
  }
}

if (problems.length > 0) {
  for (const line of problems) console.error(line);
  console.error(`\n${problems.length} problem${problems.length === 1 ? "" : "s"} in the notes.`);
  process.exit(1);
}
console.log(`notes: ${rules.length} rules files in ${tableRows.size} areas, every glob matches a file`);
