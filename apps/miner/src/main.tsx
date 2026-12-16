import "@ltr/ui-kit/styles.css";
import "@ltr/ui-kit/i18n.css";
import "./app.css";
import { applyStoredTheme } from "@ltr/ui-kit";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { LanguageProvider, startLanguage } from "./i18n/language";

// The language comes first: the app's modules are loaded after it is set (i18n/t.ts).
const locale = await startLanguage();
const [{ App }, { openBackend }] = await Promise.all([import("./App"), import("./backend")]);

// The light or dark scheme follows the phone; a choice made by hand in another Lataris app is not shared with this one.
applyStoredTheme();

const root = document.getElementById("root");
if (root) {
  const backend = await openBackend();
  createRoot(root).render(
    <StrictMode>
      <LanguageProvider initial={locale}>
        <App backend={backend} />
      </LanguageProvider>
    </StrictMode>,
  );
}
