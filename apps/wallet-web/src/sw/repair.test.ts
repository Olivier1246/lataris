// repair.ts against the Caddy templates the wallet site is served with: the headers a repaired file carries
// must be the ones the site sets, so a template change that is not made here (or the other way) fails.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { CONTENT_TYPES, contentTypeOf, PAGE_HEADERS, repairHeaders } from "./repair";

const TEMPLATES = new URL("../../../../contrib/deploy/templates/caddy/", import.meta.url);
const CADDYFILE = readFileSync(new URL("Caddyfile", TEMPLATES), "utf8");
const WALLET = readFileSync(new URL("sites/wallet.caddy", TEMPLATES), "utf8");

/** Headers the worker leaves out on purpose (repair.ts). */
const LEFT_OUT = new Set(["strict-transport-security"]);

interface HeaderLine {
  /** "" sets, "?" sets only when not set yet, "-" deletes. */
  op: "" | "?" | "-";
  name: string;
  value?: string;
}

/** The lines of one Caddy `header { … }` block. Anything else, or a `${VAR}` in a value, throws. */
function headerLines(block: string): HeaderLine[] {
  return block
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l !== "" && !l.startsWith("#"))
    .map((line) => {
      const m = /^([?-]?)([A-Za-z][A-Za-z0-9-]*)(?: "([^"]*)")?$/.exec(line);
      if (!m?.[2]) throw new Error(`header line not understood: ${line}`);
      const value = m[3];
      if (value?.includes("${")) throw new Error(`a header value depends on a template variable: ${line}`);
      if ((m[1] === "-") !== (value === undefined)) throw new Error(`header line not understood: ${line}`);
      return { op: m[1] as HeaderLine["op"], name: m[2].toLowerCase(), value };
    });
}

/** The body of the first `header {` block after `from` in `text`, indented by `indent` tabs. */
function block(text: string, from: RegExp, indent: number): string {
  const start = from.exec(text);
  if (!start) throw new Error(`not found: ${from}`);
  const tabs = "\t".repeat(indent);
  const rest = text.slice(start.index);
  const m = new RegExp(`^${tabs}header \\{\\n([\\s\\S]*?)^${tabs}\\}`, "m").exec(rest);
  if (!m?.[1]) throw new Error(`no header block after ${from}`);
  return m[1];
}

/** What the wallet site sends on its static files, as Caddy resolves the site block over the snippet. */
function walletSiteHeaders(): Record<string, string> {
  if (!/^\timport security_headers$/m.test(WALLET)) throw new Error("wallet.caddy no longer imports security_headers");
  const site = headerLines(block(WALLET, /^\$\{WALLET_HOST\} \{$/m, 1));
  const snippet = headerLines(block(CADDYFILE, /^\(security_headers\) \{$/m, 1));
  const out: Record<string, string> = {};
  for (const l of site) {
    if (l.op !== "" || l.value === undefined) throw new Error(`wallet.caddy: only plain header lines are expected, got ${l.op}${l.name}`);
    out[l.name] = l.value;
  }
  for (const l of snippet) {
    if (l.op === "-") {
      if (Object.hasOwn(out, l.name)) throw new Error(`the snippet deletes ${l.name}, which the site sets`);
      continue;
    }
    if (l.value === undefined) throw new Error(`no value: ${l.name}`);
    if (l.op === "?") {
      out[l.name] ??= l.value;
    } else if (Object.hasOwn(out, l.name) && out[l.name] !== l.value) {
      // Which one wins would then depend on Caddy's order: decide it before changing either.
      throw new Error(`both the site and the snippet set ${l.name}, differently`);
    } else {
      out[l.name] = l.value;
    }
  }
  return out;
}

/** The body of the snippet `(name) { … }` in the Caddyfile. */
function snippet(name: string): string {
  const m = new RegExp(`^\\(${name}\\) \\{\\n([\\s\\S]*?)^\\}`, "m").exec(CADDYFILE);
  if (!m?.[1]) throw new Error(`no snippet ${name}`);
  return m[1];
}

/** Every `header` directive in `text` (comments aside), trimmed. */
const headerDirectives = (text: string): string[] =>
  text
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => /^header\b/.test(l));

/**
 * The header directives of the wallet site that walletSiteHeaders() does not read, and that a repaired file
 * needs none of: the cache rules (nothing to a worker's response) and the two Content-Type lines (the release
 * files are not part of a build; the manifest's type is held to CONTENT_TYPES below).
 */
const OTHER_DIRECTIVES = [
  /^header (@[a-z_]+ )?Cache-Control "[^"]*"$/,
  /^header @release_text Content-Type "text\/plain; charset=utf-8"$/,
  /^header @webmanifest Content-Type "application\/manifest\+json"$/,
];

describe("PAGE_HEADERS", () => {
  it("is exactly what wallet.caddy and its security_headers snippet set, but HSTS", () => {
    const site = walletSiteHeaders();
    for (const name of LEFT_OUT) expect(Object.hasOwn(site, name), `${name} is still set by the templates`).toBe(true);
    const want = Object.fromEntries(Object.entries(site).filter(([name]) => !LEFT_OUT.has(name)));
    expect(PAGE_HEADERS).toEqual(want);
  });

  it("no other header directive of the wallet site sets a header: one block in the site, one in the snippet, and the known lines", () => {
    // A header set by a one-line directive, or inside a handle block or another snippet, would reach the live
    // page and not a repaired file, with the comparison above still passing.
    const imports = [...WALLET.matchAll(/^\s*import (\S+)$/gm)].map((m) => m[1]);
    // seo_app answers /robots.txt and the sitemaps' addresses alone, none of them a file of the wallet's build.
    expect(imports.sort()).toEqual(["security_headers", "seo_app", "static_cache"]);
    expect([...snippet("seo_app").matchAll(/^\s*@\S+ path (.+)$/gm)].flatMap((m) => m[1]?.split(" ") ?? [])).toEqual(["/robots.txt", "/sitemap.xml", "/sitemap-pages.xml", "/sitemap-apps.xml"]);
    expect(snippet("seo_app")).not.toMatch(/^\theader/m);
    for (const [where, text] of [["wallet.caddy", WALLET], ["security_headers", snippet("security_headers")], ["static_cache", snippet("static_cache")]] as const) {
      const lines = headerDirectives(text);
      const blocks = lines.filter((l) => l === "header {");
      expect(blocks, where).toHaveLength(where === "static_cache" ? 0 : 1);
      for (const line of lines.filter((l) => l !== "header {")) {
        expect(OTHER_DIRECTIVES.some((re) => re.test(line)), `${where}: ${line}`).toBe(true);
      }
    }
    expect(snippet("static_cache")).not.toMatch(/^\s*import /m);
    expect(snippet("security_headers")).not.toMatch(/^\s*import /m);
  });

  it("holds the page's own policy: Trusted Types, no inline script, scripts with integrity, no framing", () => {
    expect(PAGE_HEADERS["content-security-policy"]).toContain("require-trusted-types-for 'script'");
    expect(PAGE_HEADERS["content-security-policy"]).not.toContain("unsafe-inline");
    expect(PAGE_HEADERS["integrity-policy"]).toBe("blocked-destinations=(script)");
    expect(PAGE_HEADERS["x-frame-options"]).toBe("DENY");
    expect(PAGE_HEADERS["x-content-type-options"]).toBe("nosniff");
  });

  it("the parser refuses a template variable in a value, and lines it does not know", () => {
    expect(() => headerLines('\t\tContent-Security-Policy "default-src ${CSP}"')).toThrow("template variable");
    expect(() => headerLines("\t\tdefer")).toThrow("not understood");
    expect(() => headerLines('\t\t>Content-Type "x"')).toThrow("not understood");
    expect(() => headerLines('\t\t-Server "x"')).toThrow("not understood");
  });
});

describe("CONTENT_TYPES", () => {
  it("gives .webmanifest the type the static_cache snippet sets", () => {
    const m = /^\theader @webmanifest Content-Type "([^"]*)"$/m.exec(CADDYFILE);
    expect(m?.[1]).toBe(CONTENT_TYPES[".webmanifest"]);
  });

  it("has the types the browser needs: wasm for streaming compilation, html and js with utf-8", () => {
    expect(contentTypeOf("/vault/core-3269c87fda7d.wasm")).toBe("application/wasm");
    expect(contentTypeOf("/index.html")).toBe("text/html; charset=utf-8");
    expect(contentTypeOf("/assets/index-BW1y8-bT.js")).toBe("text/javascript; charset=utf-8");
    expect(contentTypeOf("/manifest.webmanifest")).toBe("application/manifest+json");
    expect(contentTypeOf("/ICON.PNG")).toBe("image/png");
  });

  it("knows no type for a missing, unknown or inherited extension", () => {
    for (const path of ["/LICENSE", "/.hidden", "/a.mjs", "/a.toString", "/a.constructor", "/assets.v1/x", "/a."]) {
      expect(contentTypeOf(path), path).toBeNull();
    }
  });
});

describe("repairHeaders", () => {
  it("is the whole fixed set plus the file's Content-Type, nothing else", () => {
    const h = repairHeaders("/index.html");
    expect(Object.fromEntries(h?.entries() ?? [])).toEqual({ ...PAGE_HEADERS, "content-type": "text/html; charset=utf-8" });
    expect(repairHeaders("/a.bin")).toBeNull();
  });
});
