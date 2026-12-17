import { Card, VisuallyHidden } from "@ltr/ui-kit";
import { Link } from "react-router";
import { closedText, DOWNLOAD_URL, isBrowserBuild, swapsClosed, useSwapInfo } from "./SwapApi";
import { t } from "../i18n/t";

/**
 * Swaps, on a dashboard. The browser wallet runs none: its card names the apps that do (the desktop and
 * Android apps) and sends people to their download page, in a new tab. The wallet service's pages (those
 * apps) show the card only where swaps run here, and it opens the swap screen.
 */
export function SwapCard() {
  if (isBrowserBuild()) {
    return (
      <Card title={t("dashboard.swap")} id="swap-h">
        <p className="swap-line">{t("dashboard.swaps_run_in_the_lataris_desktop_and_android_apps")}</p>
        <p className="swap-action">
          <a className="button button-secondary" href={DOWNLOAD_URL} target="_blank" rel="noopener">
            {t("swap.get_the_lataris_app")}
            <VisuallyHidden>{t("dashboard.opens_in_a_new_tab")}</VisuallyHidden>
          </a>
        </p>
      </Card>
    );
  }
  return <ServiceSwapCard />;
}

/** The card where a wallet service answers: shown only when it runs swaps. */
function ServiceSwapCard() {
  const info = useSwapInfo();
  if (info.data?.available !== true) return null;
  // New swaps are closed on the main network: say so, and keep the way to the swaps already started.
  if (swapsClosed(info.data)) {
    return (
      <Card title={t("swap.swap")} id="swap-h">
        <p className="swap-line">{closedText(info.data)}</p>
        <p className="swap-action">
          <Link className="button button-secondary" to="/swaps">
            {t("swap.your_swaps")}
          </Link>
        </p>
      </Card>
    );
  }
  return (
    <Card title={t("swap.swap")} id="swap-h">
      <p className="swap-line">{t("swap.swap_ltr_with_bitcoin_directly_with_a_maker")}</p>
      <p className="swap-action">
        <Link className="button button-secondary" to="/swap">
          {t("swap.new_swap")}
        </Link>
      </p>
    </Card>
  );
}
