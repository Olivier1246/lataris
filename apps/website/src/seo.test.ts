// What search engines and link previews read (seo.ts): every page of the route table in the sitemap by its
// absolute address, robots.txt pointing at it, each page's canonical address and card, the card's image
// shipped with the site, and the build writing all of it from the route table (vite.config.ts).
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { REPO } from "./repo.test-helpers";
import pageDates from "./page-dates.json";
import { faqEntries, renderPage } from "./prerender";
import { pageText } from "./render.test-helpers";
import { CATALOGUES } from "./i18n/catalogues";
import { NOT_FOUND, route, ROUTES, routeText } from "./routes";
import { LOCALES, localePath } from "./i18n/paths";
import { appUrls, CARD, DEFAULT_SITE_URL, llmsTxt, NOT_FOUND_HEAD, type PageDates, pageHead, pageUrl, robotsTxt, siteUrl, sitemapAppsXml, sitemapPagesXml, sitemapXml, structuredData } from "./seo";

const SITE = "https://lataris.com/";
const DATES = pageDates as PageDates;

/** What a page says: its date changes when this does. The whole text in English, and what search results show in
 * every language. (The other languages' dates and numbers come from `Intl`, whose words differ between versions of
 * Node, so their whole text would have another fingerprint on another machine.) */
function fingerprint(path: string): string {
  const h = createHash("sha256");
  h.update(pageText(path));
  for (const l of LOCALES) {
    const w = routeText(path, CATALOGUES[l]);
    h.update(JSON.stringify([l, w.seoTitle, w.seoDescription]));
  }
  return h.digest("hex").slice(0, 16);
}

describe("page-dates.json", () => {
  // After a change to a page's text: WRITE_PAGE_DATES=1 pnpm --filter @ltr/website test seo
  it("has the day each page's text last changed", () => {
    const old = pageDates as Record<string, { modified: string; text: string }>;
    const today = new Date().toISOString().slice(0, 10);
    const now = Object.fromEntries(
      ROUTES.map((r) => {
        const text = fingerprint(r.path);
        const before = old[r.path];
        return [r.path, before?.text === text ? before : { modified: today, text }];
      }),
    );
    if (process.env.WRITE_PAGE_DATES === "1") {
      writeFileSync(fileURLToPath(new URL("./page-dates.json", import.meta.url)), `${JSON.stringify(now, null, 2)}\n`);
    } else {
      expect(old, "a page's text changed: run WRITE_PAGE_DATES=1 pnpm --filter @ltr/website test seo").toEqual(now);
    }
  });
});

describe("the site's address", () => {
  it("is lataris.com unless the build is told otherwise, always ending in a slash", () => {
    expect(DEFAULT_SITE_URL).toBe(SITE);
    expect(siteUrl(undefined)).toBe(SITE);
    expect(siteUrl("")).toBe(SITE);
    expect(siteUrl("https://example.org/site")).toBe("https://example.org/site/");
    expect(() => siteUrl("lataris.com")).toThrow();
    expect(() => siteUrl("ftp://lataris.com/")).toThrow();
    expect(() => siteUrl("https://lataris.com/?a=1")).toThrow();
  });

  it("gives each page the address the site's own links use: the root, or the path with no closing slash", () => {
    expect(pageUrl(SITE, "/")).toBe(SITE);
    expect(pageUrl(SITE, "/why")).toBe("https://lataris.com/why");
    expect(pageUrl("https://example.org/site/", "/run-a-node")).toBe("https://example.org/site/run-a-node");
  });
});

describe("the sitemaps and robots.txt", () => {
  const xml = sitemapPagesXml(SITE, DATES);
  const locs = [...xml.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1]);
  const all = ROUTES.flatMap((r) => LOCALES.map((l) => pageUrl(SITE, localePath(l, r.path))));

  it("lists every page of the route table in every language once, by its absolute https address, the status page included", () => {
    expect(locs).toEqual(all);
    expect(new Set(locs).size).toBe(ROUTES.length * LOCALES.length);
    expect(locs).toContain("https://lataris.com/status");
    expect(locs).toContain("https://lataris.com/ar/status");
    expect(locs).toContain("https://lataris.com/pt-BR");
    for (const l of locs) expect(l).toMatch(/^https:\/\/lataris\.com\/([A-Za-z]{2}(-[A-Z]{2})?(\/)?)?([a-z]+(-[a-z]+)*)?$/);
    expect(xml.startsWith('<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">')).toBe(true);
    // Every page names itself and the others in all languages, and x-default (English).
    expect(xml.match(/<xhtml:link /g)).toHaveLength(ROUTES.length * LOCALES.length * (LOCALES.length + 1));
    expect(xml).toContain('hreflang="x-default" href="https://lataris.com/why"');
    // The day each page last changed: from a file, so the build stays reproducible and no date is invented.
    expect(xml.match(/<lastmod>\d{4}-\d{2}-\d{2}<\/lastmod>/g)).toHaveLength(all.length);
    expect(() => sitemapPagesXml(SITE, {})).toThrow(/no date/);
  });

  it("is an index of this site's pages and of the project's other hosts, on this site's own address", () => {
    const index = sitemapXml(SITE, DATES);
    expect([...index.matchAll(/<loc>([^<]+)</g)].map((m) => m[1])).toEqual([`${SITE}sitemap-pages.xml`, `${SITE}sitemap-apps.xml`]);
    const apps = [...sitemapAppsXml(SITE).matchAll(/<loc>([^<]+)</g)].map((m) => m[1]);
    expect(apps).toEqual(appUrls(SITE));
    expect(apps).toContain("https://explorer.lataris.com/");
    expect(apps).toContain("https://wallet.lataris.com/");
    expect(apps).toContain("https://faucet.lataris.com/");
    expect(new Set(apps).size).toBe(apps.length);
    // Another operator's site lists nothing of this project's.
    expect(appUrls("https://example.org/")).toEqual([]);
    expect(sitemapXml("https://example.org/", DATES)).not.toContain("sitemap-apps");
  });

  it("lets every page be read, and names the sitemap", () => {
    expect(robotsTxt(SITE)).toBe("User-agent: *\nAllow: /\n\nSitemap: https://lataris.com/sitemap.xml\n");
  });
});

describe("each page's head", () => {
  it("names its canonical address and its card, from the route table", () => {
    const why = route("/why");
    const head = pageHead(SITE, why);
    expect(head).toContain('<link rel="canonical" href="https://lataris.com/why" />');
    expect(head).toContain(`<meta property="og:title" content="${why.seoTitle}" />`);
    expect(head).toContain(`<meta property="og:description" content="${why.seoDescription}" />`);
    expect(head).toContain('<link rel="sitemap" type="application/xml" href="https://lataris.com/sitemap.xml" />');
    expect(head).toContain('<meta property="og:url" content="https://lataris.com/why" />');
    expect(head).toContain('<meta property="og:image" content="https://lataris.com/og-card.png" />');
    expect(head).toContain('<meta property="og:image:width" content="1200" />');
    expect(head).toContain('<meta name="twitter:card" content="summary_large_image" />');
    expect(head).toContain('<meta name="twitter:image" content="https://lataris.com/og-card.png" />');
    expect(pageHead(SITE, route("/"))).toContain('<link rel="canonical" href="https://lataris.com/" />');
  });

  it("escapes what it writes into attributes", () => {
    const head = pageHead(SITE, { path: "/x", seoTitle: 'A "quoted" & <odd> title', seoDescription: "R&D" });
    expect(head).toContain('content="A &quot;quoted&quot; &amp; &lt;odd&gt; title"');
    expect(head).toContain('content="R&amp;D"');
  });

  it("keeps the not-found page out of the index", () => {
    expect(NOT_FOUND_HEAD).toBe('<meta name="robots" content="noindex" />');
    expect(NOT_FOUND.title.length).toBeGreaterThan(0);
  });

  it("is added by the build to each page, never written once into the shared index.html", () => {
    const config = readFileSync(new URL("apps/website/vite.config.ts", REPO), "utf8");
    expect(config).toContain("pageHead(site, { path: r.path, ...words }");
    expect(config).toContain('fileName: "robots.txt", source: robotsTxt(site)');
    expect(config).toContain('fileName: "sitemap.xml", source: sitemapXml(site, pageDates)');
    expect(config).toContain("NOT_FOUND_HEAD");
    const index = readFileSync(new URL("apps/website/index.html", REPO), "utf8");
    expect(index).not.toMatch(/rel="canonical"|og:|twitter:/);
  });
});

describe("titles and descriptions", () => {
  it("fit a search result in every language, name the project, and are never the same on two pages", () => {
    const wide = new Set(["zh-CN", "ja", "ko"]);
    for (const l of LOCALES) {
      const words = ROUTES.map((r) => routeText(r.path, CATALOGUES[l]));
      for (const w of words) {
        expect(w.seoTitle, l).toContain("Lataris");
        expect(w.seoTitle.length, `${l}: ${w.seoTitle}`).toBeLessThanOrEqual(wide.has(l) ? 45 : 65);
        expect(w.seoDescription.length, `${l}: ${w.seoDescription}`).toBeGreaterThanOrEqual(wide.has(l) ? 35 : 80);
        expect(w.seoDescription.length, `${l}: ${w.seoDescription}`).toBeLessThanOrEqual(180);
      }
      expect(new Set(words.map((w) => w.seoTitle)).size).toBe(ROUTES.length);
      expect(new Set(words.map((w) => w.seoDescription)).size).toBe(ROUTES.length);
    }
  });
});

describe("the text in each file", () => {
  it("is the whole page in its language: one h1, its words, the way to every other page", () => {
    for (const l of LOCALES) {
      for (const r of ROUTES) {
        const html = renderPage(r.path, l);
        expect(html.match(/<h1\b/g), `${l} ${r.path}`).toHaveLength(1);
        expect(html.length, `${l} ${r.path}`).toBeGreaterThan(8_000);
        expect(html).toContain(`href="${localePath(l, "/mining")}"`);
      }
    }
    expect(renderPage("/404", "en")).toContain(NOT_FOUND.h1);
    expect(renderPage("/why", "es", "/site/")).toContain('href="/site/es/mining"');
  }, 60_000);
});

describe("the structured data", () => {
  const read = (path: string, locale: (typeof LOCALES)[number] = "en") => {
    const words = routeText(path, CATALOGUES[locale]);
    const script = structuredData(SITE, { path, ...words }, { locale, modified: "2026-12-17", homeLabel: "Home", version: "0.1.1", ...(path === "/faq" ? { faq: faqEntries(locale) } : {}) });
    const m = /^<script type="application\/ld\+json">(.*)<\/script>$/.exec(script);
    expect(m?.[1]).not.toContain("<");
    return JSON.parse(m?.[1] ?? "") as { "@context": string; "@graph": Record<string, unknown>[] };
  };
  const ofType = (d: ReturnType<typeof read>, t: string) => d["@graph"].filter((x) => x["@type"] === t);

  it("says who publishes the site and what each page is, in its language", () => {
    const d = read("/mining", "es");
    expect(d["@context"]).toBe("https://schema.org");
    expect(ofType(d, "Organization")).toHaveLength(1);
    expect(ofType(d, "WebPage")[0]).toMatchObject({ url: "https://lataris.com/es/mining", inLanguage: "es", dateModified: "2026-12-17" });
    expect(ofType(d, "BreadcrumbList")).toHaveLength(1);
    expect(ofType(read("/"), "BreadcrumbList")).toHaveLength(0);
  });

  it("lists the FAQ's own questions and the free programs on Download, and claims no ratings", () => {
    const faq = ofType(read("/faq"), "FAQPage")[0]?.mainEntity as { name: string; acceptedAnswer: { text: string } }[];
    expect(faq.length).toBeGreaterThan(10);
    for (const q of faq) {
      expect(pageText("/faq")).toContain(q.name);
      expect(pageText("/faq")).toContain(q.acceptedAnswer.text);
    }
    const programs = ofType(read("/download"), "SoftwareApplication");
    expect(programs.map((p) => p.name)).toEqual(["Lataris", "Lataris Miner"]);
    expect(JSON.stringify(programs)).not.toMatch(/aggregateRating|review/i);
  });
});

describe("llms.txt", () => {
  it("names every page with its address and what it holds", () => {
    const text = llmsTxt(SITE);
    expect(text.startsWith("# Lataris\n\n> ")).toBe(true);
    for (const r of ROUTES.filter((p) => p.path !== "/")) expect(text).toContain(`](${pageUrl(SITE, r.path)}): ${r.seoDescription}`);
  });
});

describe("the card's image", () => {
  it("ships with the site, the brand's own card at 1200 × 630", () => {
    const site = readFileSync(new URL(`apps/website/public/${CARD.file}`, REPO));
    const brand = readFileSync(new URL("brand/exports/og-card.png", REPO));
    expect(Buffer.compare(site, brand)).toBe(0);
    expect([site.readUInt32BE(16), site.readUInt32BE(20)]).toEqual([CARD.width, CARD.height]);
  });
});
