// The pages as text, at build time: vite.config.ts builds this file for Node and writes what it returns into
// each page's HTML, so a reader without JavaScript, a search engine or an assistant gets the whole page, in
// its language. The browser then takes the same markup over (main.tsx, `hydrateRoot`), so what is drawn here
// is what the browser draws first: parts that depend on the visitor start the same for everyone (os.ts,
// Status.tsx).
import { StrictMode } from "react";
import { renderToString } from "react-dom/server";
import { StaticRouter } from "react-router";
import { App } from "./App";
import { KnownSections } from "./components";
import { CATALOGUES } from "./i18n/catalogues";
import { type Locale, localePath } from "./i18n/paths";
import { recordSaid } from "./i18n/said";
import { type I18n, I18nProvider, useI18n } from "./i18n/use";
import { qas } from "./pages/Faq";
import { htmlText } from "./text";

/** The sections a page's markup holds, as `useSections` (components.tsx) reads them from the page. */
function sectionsIn(html: string): { id: string; title: string }[] {
  return [...html.matchAll(/<section\b([^>]*)>([\s\S]*?)<\/h2>/g)].flatMap((m) => {
    const id = /\bid="([^"]+)"/.exec(m[1] ?? "")?.[1];
    const heading = (m[2] ?? "").slice((m[2] ?? "").lastIndexOf("<h2"));
    return id && /\bclass="(?:[^"]* )?section(?: [^"]*)?"/.test(m[1] ?? "") ? [{ id, title: htmlText(heading) }] : [];
  });
}

/** The page at `path` (a route, or an address that is none: the not-found page) in `locale`, the site being
 * served under `base`: the markup of `#root`, and the data `main.tsx` needs to draw the same again. */
export function renderPage(path: string, locale: Locale, base = "/"): string {
  const root = base.replace(/\/+$/, "");
  const draw = (sections: { id: string; title: string }[]) =>
    renderToString(
      <StrictMode>
        <KnownSections.Provider value={{ path, sections }}>
          <I18nProvider locale={locale} catalogue={CATALOGUES[locale]}>
            <StaticRouter basename={base} location={`${root}${localePath(locale, path)}`}>
              <App />
            </StaticRouter>
          </I18nProvider>
        </KnownSections.Provider>
      </StrictMode>,
    );
  // Twice: the contents list names the sections that the first drawing shows.
  return draw(sectionsIn(draw([])));
}

/** The dates and numbers on that page, as data for the browser (i18n/said.ts). */
export function saidOn(path: string, locale: Locale, base = "/"): string {
  const { pairs } = recordSaid(() => renderPage(path, locale, base));
  return pairs.length === 0 ? "" : `<script type="application/json" id="said">${JSON.stringify(pairs).replace(/</g, "\\u003c")}</script>`;
}

/** The FAQ's questions and answers in `locale`, as plain text (for the page's structured data). */
export function faqEntries(locale: Locale): { question: string; answer: string }[] {
  let x: I18n | undefined;
  const Take = () => {
    x = useI18n();
    return null;
  };
  const within = (node: React.ReactNode) =>
    renderToString(
      <I18nProvider locale={locale} catalogue={CATALOGUES[locale]}>
        <StaticRouter location={localePath(locale, "/faq")}>{node}</StaticRouter>
      </I18nProvider>,
    );
  within(<Take />);
  return x ? qas(x).map((qa) => ({ question: qa.q, answer: htmlText(within(qa.a)) })) : [];
}
