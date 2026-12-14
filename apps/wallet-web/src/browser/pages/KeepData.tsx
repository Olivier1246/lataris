// The browser may delete this wallet's data (storage not persisted): the one thing to know before the
// first receive address, and the way out, a copy of the sealed wallet file. Shown after a create (before
// the overview) and before Receive while the notice is unanswered.

import { isIos, isStandalone, Status, useAnnounce } from "@ltr/ui-kit";
import { useEffect, useRef, useState } from "react";
import { t } from "../../i18n/t";
import { useBrowserTitle, useFocusHeading, vaultErrorText } from "../BrowserLayout";
import { useIosInstallNeeded } from "../install";
import { useVault } from "../vault";

/** The file name of a saved wallet file. */
const FILE_NAME = "lataris-wallet.ltw";

/** Whether this device is an iPhone or iPad, in a browser or in the installed home-screen app: the one place the
 * share sheet is used (the download link is unreliable there); everywhere else the wallet file downloads. */
function onIos(): boolean {
  return typeof navigator !== "undefined" && isIos(navigator.userAgent, (navigator.maxTouchPoints ?? 0) > 1);
}

/** The wallet file (sealed, encrypted) as a File, ready to share or download. */
export function toWalletFile(blob: Blob): File {
  return new File([blob], FILE_NAME, { type: blob.type || "application/octet-stream" });
}

/**
 * The wallet file, prepared before the tap. The share sheet opens only inside the tap's user activation,
 * which a wait for the vault's worker can outlast (Safari is the strictest), so the screen exports the file
 * when it opens and again after each save, and the tap hands over a file that is already there. Kept in
 * component state only, never in storage, and dropped when the screen closes.
 */
export function useWalletFile(enabled = true): { file: File | null; refresh: () => void } {
  const vault = useVault();
  const exportFile = useRef(vault.exportFile);
  exportFile.current = vault.exportFile;
  const [file, setFile] = useState<File | null>(null);
  const [round, setRound] = useState(0);
  useEffect(() => {
    // Only iOS shares, and needs the file ready before the tap; elsewhere the tap exports it, as a download needs
    // no user activation.
    if (!enabled || !onIos()) return;
    let live = true;
    exportFile
      .current()
      .then((blob) => live && setFile(toWalletFile(blob)))
      .catch(() => live && setFile(null));
    return () => {
      live = false;
      setFile(null);
    };
  }, [round, enabled]);
  return { file, refresh: () => setRound((r) => r + 1) };
}

/** What became of a save: "saved" (shared or downloaded), "cancelled" (the person closed the share sheet),
 * "retry" (the browser refused the sheet for want of a fresh tap: the same button shares at once next time). */
export type SaveResult = "saved" | "cancelled" | "retry";

/**
 * Save `file` as the wallet file. On an iPhone or iPad whose browser can share files, the Web Share sheet opens
 * (how a home-screen app saves to Files); call it straight from the tap, with the file already made, because
 * `navigator.share` is called before anything is awaited. Everywhere else (desktop browsers, Android) an object URL and a click on a download link, then the URL is revoked. A home-screen app on iOS
 * never falls back to the link (it fails there): the person taps again instead.
 */
export async function saveWalletFile(file: File): Promise<SaveResult> {
  if (onIos() && typeof navigator.share === "function" && typeof navigator.canShare === "function" && navigator.canShare({ files: [file] })) {
    try {
      await navigator.share({ files: [file] });
      return "saved";
    } catch (e) {
      const name = e instanceof DOMException ? e.name : "";
      if (name === "AbortError") return "cancelled";
      if (name === "NotAllowedError" || isStandalone()) return "retry";
      // The sheet could not open: the download link instead.
    }
  }
  const url = URL.createObjectURL(file);
  const link = document.createElement("a");
  link.href = url;
  link.download = FILE_NAME;
  link.rel = "noopener";
  link.hidden = true;
  document.body.append(link);
  link.click();
  link.remove();
  // After the click has started the download.
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  return "saved";
}

/** The line under a save button after the browser refused the share sheet for want of a fresh tap
 * ("retry"): the next tap opens it at once. Nothing while `show` is false. */
export function TapAgain({ show }: { show: boolean }) {
  if (!show) return null;
  return (
    <p className="hint" role="status">
      {t("keepdata.tap_the_button_again_to_open_the_share")}
    </p>
  );
}

export function KeepData({ onDone }: { onDone: () => void }) {
  useBrowserTitle(t("keepdata.keep_a_copy_of_your_wallet"));
  const vault = useVault();
  const announce = useAnnounce();
  const heading = useFocusHeading();
  const installFirst = useIosInstallNeeded();
  const { file, refresh } = useWalletFile();
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  const [again, setAgain] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const download = async () => {
    setBusy(true);
    setError(null);
    setAgain(false);
    try {
      // Ready before the tap, so the share sheet opens inside it; exported now only if it was not ready.
      const result = await saveWalletFile(file ?? toWalletFile(await vault.exportFile()));
      setAgain(result === "retry");
      if (result !== "saved") return;
      refresh();
      setSaved(true);
      announce(t("keepdata.wallet_file_saved"));
      await vault.ackKeepDataNotice();
    } catch (e) {
      setError(vaultErrorText(e));
    } finally {
      setBusy(false);
    }
  };
  const carryOn = async () => {
    try {
      await vault.ackKeepDataNotice();
    } finally {
      onDone();
    }
  };

  return (
    <div className="stack keep-data">
      <div className="page-head">
        <h1 ref={heading} tabIndex={-1}>
          {t("keepdata.keep_a_copy_of_your_wallet")}
        </h1>
      </div>
      <div className="flow">
        <section className="panel flow-plate stack-s" aria-label={t("keepdata.keep_a_copy_of_your_wallet")}>
          <p className="lead-in">{t("keepdata.this_browser_may_delete_this_wallets")}</p>
          {installFirst && <p>{t("keepdata.a_browser_on_an_iphone_or_ipad_can_erase")}</p>}
          <p className="hint">{t("keepdata.a_wallet_file_can_be_guessed_at")}</p>
          {saved && (
            <p role="status">
              <Status kind="done">{t("keepdata.wallet_file_saved")}</Status>
            </p>
          )}
          {error && (
            <p className="field-error" role="alert">
              {error}
            </p>
          )}
          <div className="actions">
            <button type="button" className="key-tag" disabled={busy} onClick={() => void download()}>
              {t("keepdata.download_wallet_file")}
            </button>
            <button type="button" className="button-secondary" onClick={() => void carryOn()}>
              {t("keepdata.continue")}
            </button>
          </div>
          <TapAgain show={again} />
        </section>
      </div>
    </div>
  );
}
