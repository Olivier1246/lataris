// Every user-visible string of the screens comes from the catalogue (en.ts): a JSX text node, or a visible attribute or
// text prop given as a string literal, fails this test. Outside the markup, a string or template literal that reads as
// words (two words, or a template with a word next to a gap) fails it too. Every other language has every key of the
// English one, the same {placeholders}, every plural category its rules need, and the product names as written. The
// notification's texts, which Android reads from res/values*/strings.xml, are generated from these catalogues
// (scripts/android-strings.mjs) and compared with the files here.
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { checkCatalogues, LOCALES, pluralCategories, type Locale } from "@ltr/ui-kit";
import { parseAst } from "vite";
import { describe, expect, it } from "vitest";
import { en } from "./en";
import { catalogues, LANGUAGE_CODES, loadLanguage, setLanguage, t } from "./t";

const SRC = fileURLToPath(new URL("..", import.meta.url));
const LETTER = /\p{L}/u;
/** Attributes a reader or screen reader sees, and the text props of this app's components. */
const VISIBLE = new Set(["aria-label", "title", "placeholder", "alt", "label", "hint", "caption", "empty", "submitText", "detail", "what"]);
/** Files that are not the app's screens: the browser-only simulation for development, and the tests. */
const NOT_SCREENS = new Set(["dev-backend.ts"]);

interface Node {
  type: string;
  start: number;
  end: number;
  value?: unknown;
  name?: Node | string;
  expression?: Node;
  quasis?: { value: { cooked: string } }[];
  callee?: Node;
  arguments?: Node[];
  [key: string]: unknown;
}

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = join(dir, e.name);
    if (e.isDirectory()) return sources(p);
    return /\.tsx?$/.test(e.name) && !e.name.includes(".test.") && !e.name.endsWith(".d.ts") && !NOT_SCREENS.has(e.name) ? [p] : [];
  });
}

function walk(n: unknown, f: (n: Node) => void): void {
  if (n === null || typeof n !== "object") return;
  if (Array.isArray(n)) {
    for (const c of n) walk(c, f);
    return;
  }
  const node = n as Node;
  if (typeof node.type === "string") f(node);
  for (const v of Object.values(node)) if (v !== null && typeof v === "object") walk(v, f);
}

const line = (src: string, at: number) => src.slice(0, at).split("\n").length;

/** Raw text in the markup of `src` (the file `name`), as "name:line text". */
function rawText(src: string, name: string): string[] {
  const ast: unknown = parseAst(src, { lang: name.endsWith(".tsx") ? "tsx" : "ts" });
  const literal = (e: Node | undefined): string | null => {
    if (!e) return null;
    if (e.type === "Literal" && typeof e.value === "string") return e.value;
    if (e.type === "TemplateLiteral") return (e.quasis ?? []).map((q) => q.value.cooked).join("");
    return null;
  };
  const found: string[] = [];
  walk(ast, (n) => {
    if (n.type === "JSXText" && typeof n.value === "string" && LETTER.test(n.value)) {
      const lead = n.value.length - n.value.trimStart().length;
      found.push(`${name}:${line(src, n.start + lead)} ${JSON.stringify(n.value.trim())}`);
    }
    if (n.type === "JSXAttribute" && typeof n.name === "object" && n.name.type === "JSXIdentifier") {
      const attr = String(n.name.name);
      const v = n.value as Node | null;
      if (!VISIBLE.has(attr) || !v) return;
      const text = v.type === "JSXExpressionContainer" ? literal(v.expression) : literal(v);
      if (text !== null && LETTER.test(text)) found.push(`${name}:${line(src, n.start)} ${attr}=${JSON.stringify(text)}`);
    }
  });
  return found;
}

/** Words that are not English and stay as they are in every language: units and the names of the project's own things. */
const UNITS = /\b(?:LTR|H\/s|kH\/s|MH\/s)\b/g;
const WORDS = /\p{L}{2,}\s+\p{L}{2,}/u;
const WORD_BY_GAP = /(?:^|\s)\p{L}{2,}[,.:;!?]?\s|\s\p{L}{2,}[,.:;!?]?$/u;

/** String and template literals of `src` outside the markup that read as words, as "name:line text". */
function rawStrings(src: string, name: string): string[] {
  const ast: unknown = parseAst(src, { lang: name.endsWith(".tsx") ? "tsx" : "ts" });
  const found: string[] = [];
  const skip = new Set<unknown>();
  const visit = (n: unknown): void => {
    if (n === null || typeof n !== "object") return;
    if (Array.isArray(n)) {
      for (const c of n) visit(c);
      return;
    }
    const node = n as Node;
    if (node.source) skip.add(node.source);
    const callee = node.callee;
    if (node.type === "CallExpression" && callee?.type === "Identifier" && callee.name === "t") skip.add(node.arguments?.[0]);
    if (node.type === "JSXAttribute" && typeof node.name === "object" && (node.name.name === "className" || node.name.name === "aria-describedby")) {
      const v = node.value as Node | null;
      skip.add(v);
      skip.add(v?.expression);
    }
    if (!skip.has(node)) {
      let text: string | null = null;
      let gaps = false;
      if (node.type === "Literal" && typeof node.value === "string") text = node.value;
      if (node.type === "TemplateLiteral") {
        const parts = (node.quasis ?? []).map((q) => q.value.cooked.replace(UNITS, ""));
        text = parts.join(" ");
        gaps = parts.some((q) => WORD_BY_GAP.test(q));
      }
      if (text !== null && (WORDS.test(text.replace(UNITS, "")) || gaps)) found.push(`${name}:${line(src, node.start)} ${JSON.stringify(text)}`);
    }
    if (node.type === "TemplateLiteral") return;
    for (const v of Object.values(node)) if (v !== null && typeof v === "object") visit(v);
  };
  visit(ast);
  return found;
}

/** Every t("key", vars) call: the key, and the names of the vars given (null: not a literal object). */
function calls(file: string): { at: string; key: string; vars: string[] | null }[] {
  const src = readFileSync(file, "utf8");
  const ast: unknown = parseAst(src, { lang: file.endsWith(".tsx") ? "tsx" : "ts" });
  const out: { at: string; key: string; vars: string[] | null }[] = [];
  walk(ast, (n) => {
    const callee = n.callee;
    if (n.type !== "CallExpression" || callee?.type !== "Identifier" || callee.name !== "t") return;
    const [key, vars] = n.arguments ?? [];
    if (key?.type !== "Literal" || typeof key.value !== "string") return;
    out.push({
      at: `${relative(SRC, file)}:${line(src, n.start)}`,
      key: key.value,
      vars:
        vars === undefined
          ? []
          : vars.type === "ObjectExpression"
            ? ((vars as unknown as { properties?: { key?: Node; type: string }[] }).properties ?? []).map((p) => {
                const k = p.key;
                return k?.type === "Identifier" ? String(k.name) : String(k?.value);
              })
            : null,
    });
  });
  return out;
}

const placeholders = (text: string) => [...new Set([...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1] ?? ""))].sort();
const VARIANT = /\.(zero|one|two|few|many|other)$/;
const baseOf = (key: string) => key.replace(VARIANT, "");
const isCounted = (base: string) => Object.keys(en).some((k) => VARIANT.test(k) && baseOf(k) === base);
/** The keys a language must have: every plain key, and for a counted text every category its plural rules can return. */
function keysFor(code: string): string[] {
  const bases = [...new Set(Object.keys(en).map(baseOf))];
  const categories = pluralCategories(code as Locale);
  return bases.flatMap((b) => (isCounted(b) ? categories.map((c) => `${b}.${c}`) : [b]));
}
/** Keys that are the product's own name or a sentence-less unit: the same text in every language. */
/** Plus words that several languages write the same as English: Status, Threads, Block, and the loanword peer. */
const SAME_EVERYWHERE = ["app.product", "app.sub", "state.title", "settings.threads", "found.block"];
const LOADS_EVERY_LANGUAGE = 30_000;

describe("the English catalogue", () => {
  const files = sources(SRC);

  it("holds every user-visible string of the markup", () => {
    expect(files.filter((f) => f.endsWith(".tsx")).length).toBeGreaterThan(0);
    expect(files.flatMap((f) => rawText(readFileSync(f, "utf8"), relative(SRC, f)))).toEqual([]);
  });

  it("holds every user-visible string outside the markup", () => {
    const outside = files.filter((f) => !relative(SRC, f).startsWith("i18n"));
    expect(outside.some((f) => f.endsWith(".ts"))).toBe(true);
    expect(outside.flatMap((f) => rawStrings(readFileSync(f, "utf8"), relative(SRC, f)))).toEqual([]);
  });

  it("finds raw text and raw strings where there are some (the checks themselves work)", () => {
    const sample = ['export const A = () => <p title="Hello" aria-label={`Count ${1}`} className="x">Some words {t("k")}</p>;', 'export const b = fail("it is too long.");'].join("\n");
    expect(rawText(sample, "sample.tsx")).toEqual(['sample.tsx:1 title="Hello"', 'sample.tsx:1 aria-label="Count "', 'sample.tsx:1 "Some words"']);
    expect(rawStrings(sample, "sample.tsx")).toEqual(['sample.tsx:1 "Count  "', 'sample.tsx:2 "it is too long."']);
  });

  it("has a text for every key the code asks for, the code passes every placeholder, and no key is unused", () => {
    const problems: string[] = [];
    const used = new Set<string>();
    for (const c of files.flatMap(calls)) {
      used.add(c.key);
      const counted = isCounted(c.key);
      const text = (en as Record<string, string>)[counted ? `${c.key}.other` : c.key];
      if (text === undefined) {
        problems.push(`${c.at} unknown key ${c.key}`);
        continue;
      }
      if (counted && !c.vars?.includes("count")) problems.push(`${c.at} ${c.key}: a counted text needs a count`);
      const given = (c.vars ?? []).filter((v) => !counted || v !== "count");
      const wanted = placeholders(text).filter((p) => !counted || p !== "count");
      if (c.vars !== null && wanted.join() !== [...given].sort().join()) problems.push(`${c.at} ${c.key}: placeholders ${wanted.join()} but given ${given.join()}`);
    }
    // The notification's texts are read by the service from Android's resources, never by the page.
    for (const key of Object.keys(en)) if (!used.has(key) && !used.has(baseOf(key)) && !key.startsWith("notification.")) problems.push(`unused key ${key}`);
    expect(problems).toEqual([]);
  });

  it("is matched by every other language, key for key and placeholder for placeholder, product names unchanged", async () => {
    await Promise.all(LANGUAGE_CODES.map(loadLanguage));
    expect(Object.keys(catalogues).sort()).toEqual([...LANGUAGE_CODES].sort());
    expect(LOCALES.length).toBe(13);
    expect([...LANGUAGE_CODES].sort()).toEqual([...LOCALES].sort());
    for (const [code, c] of Object.entries(catalogues)) expect(Object.keys(c).sort(), code).toEqual(keysFor(code).sort());
    // The kit's own check: the same placeholders, no empty text, the names Lataris, LTR and RandomX as written, no English left behind.
    const problems = checkCatalogues(catalogues as never, { allowSame: SAME_EVERYWHERE });
    expect(problems).toEqual([]);
    for (const code of LANGUAGE_CODES) {
      const c = catalogues[code] as Record<string, string>;
      expect(c["app.product"], code).toBe("Lataris Miner");
      expect(c["app.sub"], code).toBe("Miner");
    }
  }, LOADS_EVERY_LANGUAGE);

  it("never uses the word audit in any language's text", async () => {
    await Promise.all(LANGUAGE_CODES.map(loadLanguage));
    for (const [code, c] of Object.entries(catalogues)) {
      for (const [key, text] of Object.entries(c as Record<string, string>)) expect(text, `${code} ${key}`).not.toMatch(/audit/i);
    }
  }, LOADS_EVERY_LANGUAGE);

  it("picks the variant of the language for the count", async () => {
    await Promise.all(["ru", "ar", "ja"].map(loadLanguage));
    try {
      setLanguage("ru");
      expect(new Set([1, 2, 5, 21].map((n) => t("note.maturity", { count: n }).replace(/[\d\s]+/g, ""))).size).toBe(3);
      setLanguage("ja");
      expect(new Set([0, 1, 2, 50].map((n) => t("note.maturity", { count: n }).replace(/[\d⁦⁩\s]+/g, ""))).size).toBe(1);
    } finally {
      setLanguage("en");
    }
    expect(t("note.maturity", { count: 1 })).toBe("A block's reward can be spent 1 block after that block.");
    expect(t("note.maturity", { count: 5 })).toBe("A block's reward can be spent 5 blocks after that block.");
    expect(t("time.about_hours", { count: 1 })).toBe("about 1 hour");
  });
});
