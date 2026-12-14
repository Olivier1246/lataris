import { Field, Panel, useAnnounce } from "@ltr/ui-kit";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useCallback, useEffect, useId, useState } from "react";
import { type WalletInfo, wallet } from "../api";
import { backupHold, clearMarker, type Hold, staleMarker, useCreateFlow, useMarker, walletIdOf, wordsChecked } from "../backup";
import { usePageTitle } from "../layout";
import { SecretScreen } from "../screen";
import { useSession } from "../session";
import { errorText } from "./common";
import { t } from "../i18n/t";

/** What the shell holds every route on (backup.ts): the creation flow, the check of the words, or nothing. */
export function useBackupHold(info: WalletInfo | undefined): Hold {
  const { state } = useSession();
  const network = state.status === "ready" ? state.network : null;
  const flow = useCreateFlow();
  const marker = useMarker(network);
  // Only a wallet with recovery words of its own (not a watch-only one) has words to check.
  const loaded = info?.loaded === true && info.kind === "hd";
  const card = useQuery({
    queryKey: ["backup-wallet", network],
    queryFn: wallet.recoveryCard,
    enabled: loaded && marker !== null,
    retry: false,
  });
  // Unknown while it is asked; a wallet that does not say (or an error) is a wallet the marker may be for.
  const id = card.isSuccess ? walletIdOf(card.data) : card.isError ? null : undefined;
  useEffect(() => {
    // A marker written for another wallet than the one loaded is dropped.
    if (network !== null && marker && loaded && !flow && staleMarker(marker, id)) clearMarker(network);
  }, [network, marker, loaded, flow, id]);
  return backupHold({ flow, marker, loaded, wallet: id });
}

/**
 * The check of a new wallet's recovery words, when the creation flow was cut short after `createwallet` (a reload,
 * the app closed): the wallet asks for three of the words and the password and says only whether they match
 * (`checkrecoverywords`; a browser session never sees the words after creation, review finding R-11). Until they
 * match, the shell shows nothing else.
 */
export function FinishBackupPage() {
  usePageTitle(t("create.check_your_recovery_words"));
  const { state } = useSession();
  const network = state.status === "ready" ? state.network : null;
  const client = useQueryClient();
  const announce = useAnnounce();
  const id = useId();
  const [positions, setPositions] = useState<number[] | null>(null);
  const [answers, setAnswers] = useState<string[]>([]);
  const [password, setPassword] = useState("");
  const [wrong, setWrong] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ask = useCallback(async () => {
    try {
      const c = await wallet.recoveryChallenge();
      setPositions(c.positions);
      setAnswers(c.positions.map(() => ""));
    } catch (err) {
      setError(errorText(err));
    }
  }, []);
  useEffect(() => {
    void ask();
  }, [ask]);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      const r = await wallet.checkRecoveryWords(password, answers);
      if (r.correct) {
        announce(t("settings.your_paper_copy_matches"));
        void client.invalidateQueries({ queryKey: ["health"] });
        // The words are checked: the hold ends and the page asked for shows.
        wordsChecked(network);
        return;
      }
      setWrong(true);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
    // One answer per check: the next try asks for other words.
    setPassword("");
    setPositions(null);
    void ask();
  };
  return (
    <div className="stack create">
      <div className="page-head flow-head">
        <h1 tabIndex={-1}>{t("create.check_your_recovery_words")}</h1>
      </div>
      <div className="flow">
        <Panel className="flow-plate stack-s">
          <div className="notice notice-warn">
            <p>{t("health.your_paper_copy_of_the_recovery")}</p>
          </div>
          <p>{t("settings.check_your_paper_copy_of_the")}</p>
          {wrong && (
            <p role="alert" className="notice notice-warn">
              {t("settings.those_words_do_not_match_look")}
            </p>
          )}
          {error && !positions && (
            <p className="field-error" role="alert">
              {error}
            </p>
          )}
          {positions && (
            // Recovery words are typed here: a secret screen (no screenshot in the app).
            <SecretScreen>
              <form className="form" onSubmit={(e) => void submit(e)} noValidate>
                {positions.map((pos, i) => (
                  <Field key={pos} id={`${id}-w${pos}`} label={t("settings.word_pos", { pos })}>
                    {(p) => (
                      <input
                        {...p}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        value={answers[i] ?? ""}
                        onChange={(e) => setAnswers(answers.map((a, j) => (j === i ? e.target.value : a)))}
                      />
                    )}
                  </Field>
                ))}
                <Field id={`${id}-pw`} label={t("settings.wallet_password")} error={error}>
                  {(p) => (
                    <input {...p} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
                  )}
                </Field>
                <div className="actions">
                  <button
                    type="submit"
                    className="key-tag"
                    disabled={busy || !password || answers.some((a) => !a.trim())}
                    aria-busy={busy || undefined}
                  >
                    {t("settings.check_the_words")}
                  </button>
                </div>
              </form>
            </SecretScreen>
          )}
        </Panel>
      </div>
    </div>
  );
}
