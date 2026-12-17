import { pwaPluginOptions } from "@ltr/ui-kit/pwa-config";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build, type Plugin } from "vite";
import { VitePWA } from "vite-plugin-pwa";
import { defineConfig } from "vitest/config";
import { CATALOGUES } from "./src/i18n/catalogues.ts";
import { dirOf, LOCALES, type Locale, localePath } from "./src/i18n/paths.ts";
import { documentTitle, htmlFileFor, NOT_FOUND, ROUTES, routeText } from "./src/routes.ts";
import pageDates from "./src/page-dates.json" with { type: "json" };
import { VERSION } from "./src/release.ts";
import { htmlText } from "./src/text.ts";
import { CARD, llmsTxt, NOT_FOUND_HEAD, pageHead, robotsTxt, siteUrl, sitemapAppsXml, sitemapPagesXml, sitemapXml, structuredData } from "./src/seo.ts";

const base = process.env.LTR_SITE_BASE ?? "/";

function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/** Where a page's head links the stylesheet of the styles its markup names, until its file name is known. */
const STYLES_HERE = "<!--styles-->";

/** `src/prerender.tsx` built for Node, and loaded: the pages as the browser would draw them first. */
async function pages(): Promise<typeof import("./src/prerender")> {
  const root = fileURLToPath(new URL(".", import.meta.url));
  const outDir = mkdtempSync(path.join(root, "node_modules", ".prerender-"));
  try {
    await build({
      configFile: false,
      root,
      base,
      logLevel: "warn",
      plugins: [react()],
      build: { ssr: "src/prerender.tsx", outDir, emptyOutDir: true, target: "node24", assetsDir: "assets" },
    });
    return await import(pathToFileURL(path.join(outDir, "prerender.js")).href);
  } finally {
    rmSync(outDir, { recursive: true, force: true });
  }
}

/** Writes one HTML file per route and per language (`why/index.html`, `es/why/index.html`, …) and a 404.html
 * for each language, each with the page's own `<html lang dir>`, title, description, canonical address,
 * its alternates in every language, its link-preview card, its structured data and its whole text
 * (src/prerender.tsx), so any static host serves every address
 * without a rewrite rule. The script and styles are the same hashed files for all of them. robots.txt and
 * sitemap.xml list the pages (src/seo.ts), all from the route table and the catalogues; the site's address
 * is LTR_WEBSITE_URL (default https://lataris.com/). */
function staticRoutes(): Plugin {
  const site = siteUrl(process.env.LTR_WEBSITE_URL);
  return {
    name: "ltr-static-routes",
    apply: "build",
    enforce: "post",
    async generateBundle(_options, bundle) {
      const index = bundle["index.html"];
      if (!index || index.type !== "asset") this.error("index.html is missing from the bundle");
      const html = typeof index.source === "string" ? index.source : new TextDecoder().decode(index.source);
      const { renderPage, saidOn, faqEntries } = await pages();
      // The two fonts of every page's Latin text come with the page, so its lines do not break anew when
      // they replace the fallback.
      const fonts = Object.keys(bundle).filter((f) => /\/(Archivo|MartianMono)-var-(?!ext-)[^/]*\.woff2$/.test(f));
      if (fonts.length !== 2) this.error(`expected the two text fonts, found: ${fonts.join(", ")}`);
      const preload = fonts.map((f) => `<link rel="preload" as="font" type="font/woff2" crossorigin href="${base}${f}" />`).join("\n    ");
      // The site's Content-Security-Policy (style-src 'self') refuses style attributes in a file, though not the
      // ones a script sets. So the styles the build would write in them go into a stylesheet of their own, and
      // each element names its rule. A style changed later is set by the script and wins over its rule.
      const written = new Map<string, string>();
      const files = new Map<string, string>();
      const styled = (markup: string) =>
        markup.replace(/(<[a-z][^<>]*?) style="([^"]*)"/g, (_m, tag: string, css: string) => {
          const name = written.get(css) ?? `s${written.size}`;
          written.set(css, name);
          return `${tag} data-style="${name}"`;
        });
      const page = (locale: Locale, path: string, title: string, description: string | null, head: string) => {
        let out = html
          .replace(/<html lang="en" dir="ltr">/, `<html lang="${locale}" dir="${dirOf(locale)}">`)
          .replace(/<title>[^<]*<\/title>/, `<title>${escapeHtml(title)}</title>`)
          .replace(/\s*<noscript>[\s\S]*?<\/noscript>/, "")
          .replace('<div id="root"></div>', () => `<div id="root">${styled(renderPage(path, locale, base))}</div>${saidOn(path, locale, base)}`);
        if (description) {
          out = out.replace(
            /<meta name="description" content="[^"]*" \/>/,
            `<meta name="description" content="${escapeHtml(description)}" />`,
          );
        }
        return out.replace("</head>", `  ${preload}\n    ${STYLES_HERE}\n    ${head}\n  </head>`);
      };
      for (const locale of LOCALES) {
        const text = CATALOGUES[locale];
        for (const r of ROUTES) {
          const fileName = htmlFileFor(localePath(locale, r.path));
          const words = routeText(r.path, text);
          const head = [
            pageHead(site, { path: r.path, ...words }, locale, text["card.alt"] ?? CARD.alt),
            structuredData(site, { path: r.path, ...words }, {
              locale,
              modified: (pageDates as Record<string, { modified: string }>)[r.path]?.modified ?? "",
              homeLabel: routeText("/", text).label,
              version: VERSION,
              ...(r.path === "/faq" ? { faq: faqEntries(locale) } : {}),
            }),
          ].join("\n    ");
          files.set(fileName, page(locale, r.path, words.seoTitle, words.seoDescription, head));
        }
        const notFound = text["route.notfound.title"] ?? NOT_FOUND.title;
        files.set(locale === "en" ? "404.html" : `${locale}/404.html`, page(locale, "/404", documentTitle(notFound), null, NOT_FOUND_HEAD));
      }
      const styles = [...written].map(([css, name]) => `:root [data-style="${name}"]{${htmlText(css)}}`).join("\n");
      const stylesFile = `assets/pages-${createHash("sha256").update(styles).digest("hex").slice(0, 8)}.css`;
      this.emitFile({ type: "asset", fileName: stylesFile, source: styles });
      for (const [fileName, text] of files) {
        if (/<[a-z][^<>]* style="/.test(text)) this.error(`${fileName} has a style attribute, which the site's security policy refuses`);
        const source = text.replace(STYLES_HERE, `<link rel="stylesheet" href="${base}${stylesFile}" />`);
        if (fileName === "index.html") index.source = source;
        else this.emitFile({ type: "asset", fileName, source });
      }
      this.emitFile({ type: "asset", fileName: "robots.txt", source: robotsTxt(site) });
      this.emitFile({ type: "asset", fileName: "sitemap.xml", source: sitemapXml(site, pageDates) });
      this.emitFile({ type: "asset", fileName: "sitemap-pages.xml", source: sitemapPagesXml(site, pageDates) });
      this.emitFile({ type: "asset", fileName: "sitemap-apps.xml", source: sitemapAppsXml(site) });
      this.emitFile({ type: "asset", fileName: "llms.txt", source: llmsTxt(site) });
    },
  };
}

// A static site: `vite build` writes dist/ and nothing serves it but a plain file server. LTR_SITE_BASE
// sets the path it is served under (default "/"). The build adds the web app manifest and a service worker
// (the kit's pwa-config.ts): pages network-first, each with its own HTML, and offline.html (its own entry)
// where a page was never kept.
export default defineConfig({
  base,
  plugins: [react(), staticRoutes(), VitePWA(pwaPluginOptions("website", base))],
  build: {
    outDir: "dist",
    assetsDir: "assets",
    target: "es2022",
    sourcemap: false,
    rolldownOptions: {
      input: {
        main: fileURLToPath(new URL("index.html", import.meta.url)),
        offline: fileURLToPath(new URL("offline.html", import.meta.url)),
      },
    },
  },
  test: {
    include: ["src/**/*.test.ts"],
  },
});
