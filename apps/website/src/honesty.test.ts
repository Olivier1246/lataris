// The honesty and voice rules for every user-facing word, checked over the site's sources and the pages as
// rendered.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { PAGES } from "./App";
import { allPageTexts, allSiteTexts, htmlText, pageHtml } from "./render.test-helpers";
import { siteSources } from "./repo.test-helpers";

// The sources, and every page as rendered inside the site's frame (the footer included): the words a reader
// sees, whatever code built them.
const texts = [
  // The other languages' catalogues are checked by languages.test.ts, with each language's own words.
  ...siteSources().filter((s) => !/\/i18n\/(es|pt-BR|fr|de|zh-CN|ja|it|tr|ko|ru|ar|sq)\.ts$/.test(s.file)),
  { file: "index.html", text: readFileSync(new URL("../index.html", import.meta.url), "utf8") },
  { file: "offline.html", text: readFileSync(new URL("../offline.html", import.meta.url), "utf8") },
  ...allSiteTexts().map((p) => ({ file: `rendered ${p.path}`, text: p.text })),
];

/** What a reader is shown: index.html and the rendered pages. */
const shown = texts.filter((t) => t.file.endsWith(".html") || t.file.startsWith("rendered "));

/** The names of other cryptocurrencies the site never uses, stored encoded (base64 of each pattern), so the
 * plain names appear nowhere in the site's own source either. */
const OTHER_COINS: readonly string[] = [
  "Yml0Y29pbg==",
  "c2F0b3NoaQ==",
  "bmFrYW1vdG8=",
  "ZXRoZXJldW0=",
  "bGl0ZWNvaW4=",
  "bW9uZXJv",
  "emNhc2g=",
  "ZG9nZWNvaW4=",
  "XGJCVENcYg==",
  "XGJFVEhcYg==",
];

/** The names of the coins a swap trades LTR with (Bitcoin and Ethereum, and their tickers), by their index in
 * OTHER_COINS. They are named only where a swap is described: the catalogue entries below, and the pages that
 * show them (the Wallets page's swaps section and the FAQ's answer on where LTR comes from). Everywhere else
 * they, and every other name, stay out. */
const SWAP_COINS = [0, 3, 8, 9];
const decode = (b64: string) => new RegExp(Buffer.from(b64, "base64").toString("utf8"), "i");
const STRICT_COINS = OTHER_COINS.filter((_, i) => !SWAP_COINS.includes(i)).map(decode);
const SWAP_ONLY_COINS = SWAP_COINS.map((i) => decode(OTHER_COINS[i] ?? ""));
const SWAP_KEYS = ["wallets.swaps.p1", "faq.ltr.a"] as const;
const SWAP_PAGES = ["rendered /wallets", "rendered /faq"];

/** Legal hedges, roadmap tone and dead addresses: never on a rendered page. */
const NEVER_SHOWN: readonly RegExp[] = [
  /financial advice/i,
  /not an offer/i,
  /open decisions/i,
  /\bin progress\b/i,
  /not released yet/i,
  /source\.lataris\.invalid/i,
  /docs\.lataris\.com/i,
  /makes no (prediction|forecast)/i,
  /gives no price/i,
  /it is not a plan/i,
  /a draft is not a rule/i,
  /\bundecided\b/i,
];

const BANNED: RegExp[] = [
  /quantum[- ]?(proof|secure|safe)/i,
  /unhackable/i,
  /\bguaranteed\b/i,
  /market ?cap/i,
  /\bto the moon\b/i,
  /\brevolutionary\b/i,
  /\b(our )?(users|customers) (trust|love)\b/i,
  /\bpartnered\b|\bpartnership\b/i,
  // Security rests on unproven hardness assumptions (Module-LWE/SIS); nothing about it is proven.
  /proven by math/i,
  /\bprovabl[ey] (secure|safe|unbreakable)\b/i,
  /\bmathematically (proven|guaranteed|secure)\b/i,
  /\b(bank|military)[- ]grade\b/i,
  /\bfuture[- ]proof\b/i,
  /\bASIC[- ]resistant\b/i,
  // Testnet coins are given away for testing.
  /testnet coins? (is|are) (worth|valuable)/i,
];

describe("honest words", () => {
  it.each(BANNED.map((r) => [r.source, r] as const))("never says %s", (_name, re) => {
    expect(texts.filter((t) => re.test(t.text)).map((t) => t.file)).toEqual([]);
  });

  it('says "final" only to deny it, or as the name of a LIP status', () => {
    const bad: string[] = [];
    for (const t of texts) {
      for (const m of t.text.matchAll(/\bfinal\b/gi)) {
        const before = t.text.slice(Math.max(0, (m.index ?? 0) - 40), m.index).toLowerCase();
        const after = t.text.slice(m.index ?? 0, (m.index ?? 0) + 20);
        if (before.includes("never") || before.includes("no number of")) continue;
        bad.push(`${t.file}: …${before}${after}…`);
      }
    }
    expect(bad).toEqual([]);
  });

  it("never says that SHA-256 ASICs or their pools can mine Lataris (ADR 0017)", () => {
    const bad: string[] = [];
    for (const t of texts) {
      for (const m of t.text.matchAll(/\b(ASICs?|pools?|Stratum)\b[^.]{0,40}?\bcan (mine|join)\b/gi)) {
        const before = t.text.slice(Math.max(0, (m.index ?? 0) - 60), (m.index ?? 0) + m[0].length);
        if (/\b(no|not|cannot|neither|nor|never)\b/i.test(before)) continue;
        bad.push(`${t.file}: …${before}…`);
      }
    }
    expect(bad).toEqual([]);
  });

  it("gives measured figures with the machine they were measured on", () => {
    const rendered = allPageTexts();
    const mining = rendered.find((p) => p.path === "/mining")?.text ?? "";
    expect(mining).toContain("Measured on one machine");
    expect(mining).toContain("not as figures for any other");
    const crypto = rendered.find((p) => p.path === "/cryptography")?.text ?? "";
    expect(crypto).toContain("Measured on one machine");
  });

  it("uses the approved phrasing for what ML-DSA does", () => {
    const all = texts.map((t) => t.text).join("\n");
    expect(all).toContain("post-quantum signatures (NIST ML-DSA)");
    expect(all).toContain("designed to resist known quantum attacks on signatures");
  });

  it("carries no banner, and no pre-launch, demo or placeholder wording, on any page", () => {
    const layout = texts.find((t) => t.file.endsWith("/layout.tsx"))?.text ?? "";
    expect(layout).not.toContain("status-banner");
    expect(layout).not.toMatch(/Reviewed|Pre-launch/i);
    const bad = shown.flatMap((t) =>
      [
        /pre-launch/i,
        /hold real value/i,
        /worthless/i,
        /\bplaceholder\b/i,
        /tried by hand/i,
        /\bdemo\b/i,
      ]
        .filter((re) => re.test(t.text))
        .map((re) => `${t.file}: ${re.source}`),
    );
    expect(bad).toEqual([]);
  });

  it("carries no legal hedge, roadmap tone or dead address on any page", () => {
    const bad = shown.flatMap((t) => NEVER_SHOWN.filter((re) => re.test(t.text)).map((re) => `${t.file}: ${re.source}`));
    expect(bad).toEqual([]);
  });

  it("states the main network's start plainly, on the home page and in the FAQ only", () => {
    const sentence = "The main network started at";
    const rendered = allPageTexts();
    expect(rendered.filter((p) => p.text.includes(sentence)).map((p) => p.path).sort()).toEqual(["/", "/faq"]);
  });

  it("says that Testnet coins have no value only about the test network: on its own page and where it is introduced", () => {
    const where = allPageTexts()
      .filter((p) => /\bno value\b/i.test(p.text))
      .map((p) => p.path)
      .sort();
    expect(where).toEqual(["/", "/download", "/faq", "/run-a-node", "/testnet"]);
    // Every sentence that says it is about Testnet or its coins.
    for (const p of allPageTexts().filter((p) => where.includes(p.path))) {
      for (const m of p.text.matchAll(/[^.]*\bno value\b[^.]*\./gi)) expect(m[0], p.path).toMatch(/Testnet|test network|testnet/i);
    }
  });

  it("calls the public test network Testnet in its words (devnet is only an identifier in commands and paths)", () => {
    for (const path of Object.keys(PAGES)) {
      const words = htmlText(pageHtml(path).replace(/<pre\b[\s\S]*?<\/pre>|<code\b[\s\S]*?<\/code>/gi, " "));
      expect(words, path).not.toMatch(/\bdevnet\b/i);
    }
  });

  it("never shows the security mailbox, which is not open", () => {
    for (const t of texts) expect(t.text, t.file).not.toMatch(/security@lataris\.com/);
  });

  it("speaks of Lataris only: no other cryptocurrency is named, except Bitcoin and Ether where a swap is described", () => {
    expect(OTHER_COINS.length).toBeGreaterThanOrEqual(10);
    const bad = texts.filter((t) => STRICT_COINS.some((re) => re.test(t.text))).map((t) => t.file);
    expect(bad).toEqual([]);
    // The names of the two coins a swap trades are allowed in the swap entries of the English catalogue and in the
    // two rendered pages that show them, and nowhere else.
    // The English catalogue without the swap entries and the translators' comments about them; facts.ts, which quotes
    // the documents' own sentences (docs/DESKTOP.md names the Bitcoin servers of the desktop app).
    const english = (t: { file: string; text: string }) =>
      t.file.endsWith("/i18n/en.ts")
        ? {
            file: t.file,
            text: t.text
              .split("\n")
              .filter((line) => !SWAP_KEYS.some((k) => line.startsWith(`  "${k}":`)) && !/^\s*\/\/.*coin names/.test(line))
              .join("\n"),
          }
        : t;
    const outside = texts.filter((t) => !SWAP_PAGES.includes(t.file) && !t.file.endsWith("/src/facts.ts")).map(english);
    expect(outside.filter((t) => SWAP_ONLY_COINS.some((re) => re.test(t.text))).map((t) => t.file)).toEqual([]);
    // Where they are named, a swap is what is described: the sentence says so.
    for (const key of SWAP_KEYS) {
      const entry = texts.find((t) => t.file.endsWith("/i18n/en.ts"))?.text.split("\n").find((line) => line.startsWith(`  "${key}":`)) ?? "";
      expect(entry, key).toMatch(/swap/i);
      expect(entry, key).toMatch(/Bitcoin/);
    }
    // The check itself works.
    expect(STRICT_COINS.concat(SWAP_ONLY_COINS).every((re) => re.source.length > 0)).toBe(true);
    expect(SWAP_ONLY_COINS.some((re) => re.test(Buffer.from("Yml0Y29pbg==", "base64").toString("utf8")))).toBe(true);
  });
});
