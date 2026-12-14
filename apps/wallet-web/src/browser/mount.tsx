// The browser wallet's root (wallet.lataris.com): the vault (its worker, src/backend/browser.ts), the session
// the existing pages expect (always signed in: the wallet is in this browser), and the browser screens. In a
// production build the pinned service worker is registered and its tripwire closes the vault.

import { Announcer, startPwa } from "@ltr/ui-kit";
import { type QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import type { Locale } from "@ltr/ui-kit";
import { LanguageProvider } from "../i18n/language";
import { SessionProvider } from "../session";
import { BrowserApp } from "./BrowserApp";
import { InstallDock } from "./install";
import { VaultProvider } from "./vault";

export function mountBrowser(root: HTMLElement, client: QueryClient, locale: Locale): void {
  let trip: (() => void) | null = null;
  let tripped = false;
  const onTripwire = (f: () => void) => {
    trip = f;
    if (tripped) f();
  };
  if (import.meta.env.PROD) {
    void import("../sw/tripwire").then((m) => {
      m.watchTripwire(() => {
        tripped = true;
        trip?.();
      });
      return m.registerPinnedWorker();
    });
  }
  // Install state only (the Install dock, the Home Screen hint): the pinned worker is the one worker, so the
  // kit registers none and its update plate never shows.
  startPwa({ app: "wallet", serviceWorker: null });
  createRoot(root).render(
    <StrictMode>
      <LanguageProvider initial={locale}>
        <QueryClientProvider client={client}>
          <Announcer>
            <BrowserRouter>
              <VaultProvider onTripwire={onTripwire}>
                <SessionProvider>
                  <BrowserApp />
                  <InstallDock />
                </SessionProvider>
              </VaultProvider>
            </BrowserRouter>
          </Announcer>
        </QueryClientProvider>
      </LanguageProvider>
    </StrictMode>,
  );
}
