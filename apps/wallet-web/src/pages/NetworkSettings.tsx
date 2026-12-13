// Settings' network section (Android app only; src/network.ts): main for a new install, Testnet to try Lataris with
// coins that have no value. Outside the app it renders nothing.
import { useAnnounce, VisuallyHidden } from "@ltr/ui-kit";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { t } from "../i18n/t";
import { answerText, choiceDetail, choiceName, type NetworkId, networkBridge, offersSwitch } from "../network";
import { Section } from "./common";

/** The query of the app's network. */
export const NETWORK_QUERY = ["network"] as const;

/** What a call that threw (the app, not the wallet service) is told as. */
const thrown = (e: unknown) => t("network.failed", { detail: e instanceof Error ? e.message : String(e) });

/**
 * The two networks as choices, the one the app is on checked. Choosing the other and pressing the button switches:
 * the app restarts its wallet service on that network (a moment), and the page reloads into its session.
 */
export function NetworkSettings() {
  const bridge = networkBridge();
  const announce = useAnnounce();
  const query = useQuery({
    queryKey: NETWORK_QUERY,
    queryFn: async () => (bridge === null ? null : await bridge.status()),
    enabled: bridge !== null,
  });
  const [picked, setPicked] = useState<NetworkId | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const status = query.data;
  if (bridge === null || !offersSwitch(status)) return null;
  const now = status.network as NetworkId;
  const chosen = picked ?? now;
  const switchTo = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const a = await bridge.choose(chosen);
      if (a.outcome === "done") {
        announce(t("network.switching"));
        // The session is the other network's: load the page again into it.
        window.location.reload();
        return;
      }
      setMessage(answerText(a));
      setPicked(null);
      void query.refetch();
    } catch (e) {
      setMessage(thrown(e));
    }
    setBusy(false);
  };
  return (
    <Section id="network" title={t("network.network")}>
      <div className="stack">
        <p>{t("network.how_it_works")}</p>
        <fieldset disabled={busy}>
          <legend>
            <VisuallyHidden>{t("network.network")}</VisuallyHidden>
          </legend>
          <div className="choices choices-stacked">
            {status.choices.map((id) => (
              <label className="choice" key={id}>
                <input type="radio" name="network" value={id} checked={chosen === id} onChange={() => setPicked(id)} />
                <span>
                  {choiceName(id)}
                  <small>{choiceDetail(id)}</small>
                </span>
              </label>
            ))}
          </div>
        </fieldset>
        <div className="actions">
          <button
            type="button"
            className="button-secondary"
            onClick={() => void switchTo()}
            disabled={busy || chosen === now}
            aria-busy={busy || undefined}
          >
            {busy ? t("network.switching") : t("network.switch_to", { network: choiceName(chosen) })}
          </button>
        </div>
        {message && (
          <p className="field-error" role="alert">
            {message}
          </p>
        )}
      </div>
    </Section>
  );
}
