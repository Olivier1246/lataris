// The browser wallet's install path (wallet.lataris.com): what tells a person to install, and where. The
// install state comes from the kit's startPwa (mount.tsx), which here only follows the install offer: the pinned
// service worker (src/sw) stays the one worker. Nothing here builds HTML from a string.

import { inDesktopApp, isIosBrowser, isStandalone, PwaDock, usePwa } from "@ltr/ui-kit";
import { t } from "../i18n/t";

/**
 * Whether this is a browser on an iPhone or iPad that has not installed the wallet: the one case that loses
 * data (the browser may erase a site's data after 7 days without a visit, a Home Screen app is kept, and the
 * two keep separate data), and where no install offer exists (iOS has no beforeinstallprompt).
 */
export function useIosInstallNeeded(): boolean {
  const { standalone } = usePwa();
  if (typeof navigator === "undefined" || inDesktopApp()) return false;
  return isIosBrowser(navigator.userAgent, (navigator.maxTouchPoints ?? 0) > 1) && !standalone && !isStandalone();
}

/** The kit's dock, for the install offer of a browser that fires beforeinstallprompt (Android, desktop
 * Chromium). The "new version" plate of the dock is never shown here: no kit worker is registered. */
export function InstallDock() {
  return (
    <PwaDock
      text={{
        updateTitle: t("pwa.update_title"),
        updateAction: t("pwa.update_action"),
        updateLater: t("pwa.update_later"),
        installTitle: t("pwa.install_title"),
        installBody: t("install.open_the_wallet_in_its_own_window"),
        installAction: t("pwa.install_action"),
        installLater: t("pwa.install_later"),
      }}
    />
  );
}
