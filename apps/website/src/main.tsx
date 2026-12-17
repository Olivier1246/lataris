import "@ltr/ui-kit/styles.css";
import "@ltr/ui-kit/i18n.css";
import "./site.css";
import { readStoredLocale, startPwa } from "@ltr/ui-kit";
import { StrictMode } from "react";
import { createRoot, hydrateRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { App } from "./App";
import { KnownSections } from "./components";
import { I18nProvider } from "./i18n/use";
import { loadCatalogue } from "./i18n/load";
import { rememberSaid } from "./i18n/said";
import { localePath, splitLocale, stripBase } from "./i18n/paths";
import { ROUTES } from "./routes";

// The site's service worker (built by vite-plugin-pwa; none in development): pages network-first, the
// offline page where one was never kept. A new version takes over at once (pages are fetched fresh anyway).
// The site makes no install offer of its own: the browser's menu installs it.
startPwa({
  app: "website",
  serviceWorker: import.meta.env.PROD ? { url: `${import.meta.env.BASE_URL}sw.js`, scope: import.meta.env.BASE_URL, update: "auto" } : null,
  offerInstall: false,
});

const base = import.meta.env.BASE_URL;
const { locale, path: asked } = splitLocale(stripBase(window.location.pathname, base));
// A closing slash names the same page (the server sends such an address to the one without).
const path = asked.replace(/\/+$/, "") || "/";

// The English address of a page for a reader who has chosen another language (the language menu, or the
// offer's answer) opens that language's page: the choice is theirs and it is kept. Only the English
// addresses do this; a page in any language is shown as it was asked for, and no link is ever rewritten.
const chosen = readStoredLocale();
if (locale === "en" && chosen !== null && chosen !== "en" && ROUTES.some((r) => r.path === path)) {
  window.location.replace(`${base.replace(/\/+$/, "")}${localePath(chosen, path)}${window.location.search}${window.location.hash}`);
} else {
  const root = document.getElementById("root");
  if (root) {
    // The page's own language is loaded before React starts: it never shows keys or English first.
    void loadCatalogue(locale).then((catalogue) => {
      // The build wrote the page into its file (prerender.tsx): React takes it over as it stands, with the
      // same dates, numbers and contents list. In development, and if the language could not be loaded, it
      // draws the page itself.
      const written = root.hasChildNodes() && (catalogue !== undefined || locale === "en");
      const said = document.getElementById("said")?.textContent;
      if (written && said) rememberSaid(JSON.parse(said) as [string, string][]);
      const sections = [...root.querySelectorAll<HTMLElement>("article > section.section")].map((s) => ({
        id: s.id,
        title: s.querySelector(":scope h2")?.textContent?.trim() ?? "",
      }));
      const site = (
        <StrictMode>
          <KnownSections.Provider value={written ? { path, sections } : null}>
            <I18nProvider locale={locale} catalogue={catalogue}>
              <BrowserRouter basename={base}>
                <App />
              </BrowserRouter>
            </I18nProvider>
          </KnownSections.Provider>
        </StrictMode>
      );
      if (written) hydrateRoot(root, site);
      else createRoot(root).render(site);
    });
  }
}
