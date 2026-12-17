import { Field, formatCoins, Hash, NBSP, withNetworkNames } from "@ltr/ui-kit";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, type Ref, useId, useRef, useState } from "react";
import { useLocation } from "react-router";
import { ApiError } from "../api";
import { t } from "../i18n/t";
import { errorText } from "./common";
import { CoinAmount, UnlockLink } from "./Swap";
import { checkBtcAddress, heldText, needsUnlock, type SweepResult, type SwapStatus, swaps, sweepErrorText, useSwapInfo } from "./SwapApi";

/** An amount of Bitcoin inside a sentence. */
const btc = (units: number): string => `${formatCoins(units)}${NBSP}BTC`;

/** What a sweep did, with the address it was asked to pay (kept to send it again). */
export interface Done {
  result: SweepResult;
  to: string;
}

/**
 * Bitcoin left at a swap's deposit address (a deposit that came late or short, the funding's change, a
 * refund): where it is, a field for the person's own Bitcoin address, a check of what will happen before
 * anything is sent, and the transaction once it is. Shown only while something can be moved (`can_sweep`),
 * or after a transfer, so the result stays on the page when the coins are gone from the address.
 */
export function SweepDeposit({ s }: { s: SwapStatus }) {
  const ids = useId();
  const { pathname } = useLocation();
  const client = useQueryClient();
  const info = useSwapInfo();
  const input = useRef<HTMLInputElement>(null);
  const [address, setAddress] = useState("");
  const [addressLeft, setAddressLeft] = useState(false);
  const [tried, setTried] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [done, setDone] = useState<Done | null>(null);
  const sweep = useMutation({
    mutationFn: (to: string) => swaps.sweep(s.id, to),
    onSuccess: (result, to) => {
      setConfirming(false);
      setDone({ result, to });
      void client.invalidateQueries({ queryKey: ["swaps"] });
    },
  });
  const left = s.deposit_left;
  const movable = s.can_sweep === true && left != null && left.sweepable_units > 0;
  if (!movable && !done) return null;

  const hrp = info.data?.btc_hrp;
  const check = hrp ? checkBtcAddress(address, hrp) : null;
  const addressError = check && !check.ok && (tried || (addressLeft && address.trim() !== "")) ? check.error : null;
  const review = (e: FormEvent) => {
    e.preventDefault();
    setTried(true);
    if (!check?.ok) {
      input.current?.focus();
      return;
    }
    sweep.reset();
    setConfirming(true);
  };
  const to = check?.ok ? check.address : "";
  const titleId = `${ids}-title`;
  return (
    <section className="panel summary sweep" aria-labelledby={titleId}>
      <h2 id={titleId} className="summary-title">
        {t("swap.sweep_title")}
      </h2>
      {done && <SweepOutcome done={done} pending={sweep.isPending} onSendAgain={() => sweep.mutate(done.to)} />}
      {movable && left && !confirming && (
        <SweepForm
          sweepable={left.sweepable_units}
          held={heldText(left)}
          fieldId={`${ids}-btc`}
          address={address}
          error={addressError}
          inputRef={input}
          onChange={(v) => {
            setAddress(v);
            sweep.reset();
          }}
          onBlur={() => setAddressLeft(true)}
          onSubmit={review}
        />
      )}
      {movable && left && confirming && (
        <SweepConfirm
          units={left.sweepable_units}
          to={to}
          pending={sweep.isPending}
          onSend={() => sweep.mutate(to)}
          onBack={() => {
            sweep.reset();
            setConfirming(false);
          }}
        />
      )}
      {sweep.isError && <SweepFailure error={sweep.error} from={pathname} />}
    </section>
  );
}

/** What can be moved, why the rest waits, and the field for the person's own Bitcoin address. */
export function SweepForm({
  sweepable,
  held,
  fieldId,
  address,
  error,
  inputRef,
  onChange,
  onBlur,
  onSubmit,
}: {
  sweepable: number;
  held: string | null;
  fieldId: string;
  address: string;
  error: string | null;
  inputRef?: Ref<HTMLInputElement>;
  onChange: (v: string) => void;
  onBlur: () => void;
  onSubmit: (e: FormEvent) => void;
}) {
  return (
    <form className="stack-s" onSubmit={onSubmit} noValidate>
      <p>{t("swap.sweep_can_move", { amount: btc(sweepable) })}</p>
      {held && <p className="hint">{held}</p>}
      <Field id={fieldId} label={t("swap.your_bitcoin_address")} hint={t("swap.sweep_address_hint")} error={error}>
        {(p) => (
          <input
            {...p}
            ref={inputRef}
            className="mono"
            type="text"
            spellCheck={false}
            autoComplete="off"
            autoCapitalize="none"
            value={address}
            onChange={(e) => onChange(e.target.value)}
            onBlur={onBlur}
          />
        )}
      </Field>
      <div className="actions">
        <button type="submit" className="button-secondary">
          {t("swap.sweep_review")}
        </button>
      </div>
    </form>
  );
}

/**
 * The check before anything is sent: the amount, the address in full and the fee. The fee is not known
 * until the transfer is made (the wallet takes the servers' estimate then), so what will happen is said
 * instead of a figure: the estimate, and the cap of a tenth of the amount.
 */
export function SweepConfirm({ units, to, pending, onSend, onBack }: { units: number; to: string; pending: boolean; onSend: () => void; onBack: () => void }) {
  const id = useId();
  return (
    <div className="notice sweep-confirm" role="group" aria-labelledby={`${id}-q`}>
      <p id={`${id}-q`}>
        <strong>{t("swap.sweep_check_title")}</strong>
      </p>
      <dl className="ledger">
        <div className="ledger-row">
          <dt>{t("swap.sweep_amount")}</dt>
          <dd>
            <CoinAmount units={units} asset="BTC" mode="ledger" />
          </dd>
        </div>
        <div className="ledger-row">
          <dt>{t("send.to")}</dt>
          <dd className="ledger-text">
            <Hash value={to} full group={4} />
          </dd>
        </div>
        <div className="ledger-row">
          <dt>{t("send.network_fee")}</dt>
          <dd className="ledger-text">{t("swap.sweep_fee_text")}</dd>
        </div>
      </dl>
      <p>{t("swap.sweep_final")}</p>
      <div className="actions">
        <button type="button" className="button-secondary" onClick={onSend} disabled={pending}>
          {pending ? t("send.sending") : t("swap.sweep_send")}
        </button>
        <button type="button" className="button-quiet" onClick={onBack} disabled={pending} autoFocus>
          {t("swap.sweep_back")}
        </button>
      </div>
    </div>
  );
}

/** The result: the transaction with what it paid and its fee; or that it is stored and could not be sent now. */
export function SweepOutcome({ done, pending, onSendAgain }: { done: Done; pending: boolean; onSendAgain: () => void }) {
  const { result, to } = done;
  if (!result.sent) {
    return (
      <div className="notice notice-warn" role="status">
        <p>{t("swap.sweep_not_sent", { detail: withNetworkNames(result.not_sent ?? "") })}</p>
        <div className="actions">
          <button type="button" className="button-secondary" onClick={onSendAgain} disabled={pending}>
            {pending ? t("send.sending") : t("swap.sweep_send_again")}
          </button>
        </div>
      </div>
    );
  }
  return (
    <div className="notice" role="status">
      <p>
        <strong>{t("swap.sweep_sent")}</strong> {result.again ? t("swap.sweep_sent_again") : t("swap.sweep_sent_hint")}
      </p>
      <dl className="ledger">
        <div className="ledger-row">
          <dt>{t("swap.sweep_paid")}</dt>
          <dd>
            <CoinAmount units={result.amount_units} asset="BTC" mode="ledger" />
          </dd>
        </div>
        <div className="ledger-row">
          <dt>{t("send.to")}</dt>
          <dd className="ledger-text">
            <Hash value={to} full group={4} />
          </dd>
        </div>
        <div className="ledger-row">
          <dt>{t("send.network_fee")}</dt>
          <dd>
            <CoinAmount units={result.fee_units} asset="BTC" mode="ledger" />
          </dd>
        </div>
        <div className="ledger-row">
          <dt>{t("transfer.transaction")}</dt>
          <dd className="ledger-text">
            <Hash value={result.txid} copy />
          </dd>
        </div>
      </dl>
    </div>
  );
}

/** A failed transfer in the app's own way: unlock first (a locked wallet, or one unlocked elsewhere), else the words of its reason. */
export function SweepFailure({ error, from }: { error: unknown; from: string }) {
  const unlock = needsUnlock(error) || (error instanceof ApiError && (error.reason === "wallet_locked" || error.reason === "unlocked_elsewhere"));
  return (
    <p className="field-error" role="alert">
      {unlock ? (
        <>
          {error instanceof ApiError && error.reason === "unlocked_elsewhere" ? errorText(error) : t("swap.unlock_the_wallet_first")}{" "}
          <UnlockLink from={from}>{t("swap.unlock")}</UnlockLink>
        </>
      ) : (
        (sweepErrorText(error) ?? errorText(error))
      )}
    </p>
  );
}
