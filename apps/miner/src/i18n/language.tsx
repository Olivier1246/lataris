// The app's language: the reader's stored choice, else the phone's language, else English; the catalogue is loaded before
// the first render and a change of language is a reload. The menu is the kit's.
import { applyDocumentLocale, DEFAULT_LOCALE, detectedLocale, LanguageMenu, type Locale, LocaleProvider, readStoredLocale, rememberLocale } from "@ltr/ui-kit";
import type { ReactNode } from "react";
import { loadLanguage, setLanguage } from "./t";

function phoneLanguages(): string[] {
  return typeof navigator === "undefined" ? [] : [...(navigator.languages ?? [navigator.language])];
}

/** The language of this start: the stored choice, else the phone's (English if the app has none). */
export function chosenLocale(): Locale {
  return readStoredLocale() ?? detectedLocale({ languages: phoneLanguages(), country: null }) ?? DEFAULT_LOCALE;
}

/** Load the catalogue of the start's language, use it and put it on the document. Await before the first render. */
export async function startLanguage(): Promise<Locale> {
  const locale = chosenLocale();
  await loadLanguage(locale);
  setLanguage(locale);
  applyDocumentLocale(locale);
  return locale;
}

/** Makes `locale` the reader's choice and reloads the page in it. */
export function switchLanguage(locale: Locale): void {
  rememberLocale(locale);
  window.location.reload();
}

export function LanguageProvider({ initial, children }: { initial: Locale; children: ReactNode }) {
  return <LocaleProvider initial={initial}>{children}</LocaleProvider>;
}

/** The language menu: a native select; a change reloads the app in that language. */
export function MinerLanguageMenu() {
  return <LanguageMenu onChange={switchLanguage} />;
}
