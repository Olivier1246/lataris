import { Badge, Figure, formatHashrate, formatNumber, KeyTagButton, Ledger, Logo, NetworkMark, Notice, Panel, Sheet, SkipLink, type Tone, VisuallyHidden } from "@ltr/ui-kit";
import { type FormEvent, type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import type { Backend } from "./backend";
import { currentLocale, t } from "./i18n/t";
import { MinerLanguageMenu } from "./i18n/language";
import { type Answer, blockHref, expectedBlockSeconds, type Found, isOn, launchNotice, lookingForNodes, type PauseReason, type Problem, type Settings, type Snapshot, span } from "./model";

/** How often the page asks the app for its state. */
const POLL_MS = 2000;

// ------------------------------------------------------------------------------------------ words

/** A duration, said as "about 3 hours" in the language of the page. */
export function timeText(seconds: number): string {
  const s = span(seconds);
  switch (s.unit) {
    case "under_a_minute":
      return t("time.under_a_minute");
    case "minutes":
      return t("time.about_minutes", { count: s.count });
    case "hours":
      return t("time.about_hours", { count: s.count });
    case "days":
      return t("time.about_days", { count: s.count });
    case "years":
      return t("time.about_years", { count: s.count });
  }
}

const PAUSE_TEXT: Record<PauseReason, { state: () => string; hint: () => string }> = {
  not_charging: { state: () => t("state.paused_not_charging"), hint: () => t("state.hint_paused_not_charging") },
  hot: { state: () => t("state.paused_hot"), hint: () => t("state.hint_paused_hot") },
  battery_saver: { state: () => t("state.paused_battery_saver"), hint: () => t("state.hint_paused_battery_saver") },
};

/** The state line, its tone and its hint, for the snapshot. */
export function stateOf(s: Snapshot): { text: string; tone: Tone; kind: "done" | "pending" | "failed"; hint: string | null } {
  switch (s.phase) {
    case "mining":
      return { text: t("state.mining"), tone: "ok", kind: "done", hint: null };
    case "syncing":
      return { text: t("state.syncing", { height: formatNumber(s.sync?.height ?? 0), target: formatNumber(s.sync?.target ?? 0) }), tone: "warn", kind: "pending", hint: null };
    case "starting":
      return { text: t("state.starting"), tone: "warn", kind: "pending", hint: null };
    case "paused": {
      const p = PAUSE_TEXT[s.pause ?? "not_charging"];
      return { text: p.state(), tone: "warn", kind: "pending", hint: p.hint() };
    }
    case "clock_wrong": {
      const offset = s.clock_offset_secs ?? 0;
      const time = timeText(Math.abs(offset));
      return { text: t("state.clock_wrong"), tone: "warn", kind: "pending", hint: offset >= 0 ? t("state.hint_clock_ahead", { time }) : t("state.hint_clock_behind", { time }) };
    }
    case "error":
      return { text: t("state.error"), tone: "danger", kind: "failed", hint: null };
    case "stopped":
      return { text: t("state.stopped"), tone: "muted", kind: "pending", hint: null };
  }
}

/** The sentence for a command's problem. */
export function problemText(problem: Problem, settings: Pick<Settings, "network">): string {
  switch (problem) {
    case "address_empty":
      return t("problem.address_empty");
    case "address_invalid":
      return t("problem.address_invalid");
    case "address_wrong_network":
      return t("problem.address_wrong_network", { prefix: settings.network === "main" ? "lt1" : "tlt1" });
    case "core":
      return t("problem.core");
    case "service":
      return t("problem.service");
    case "stop_unconfirmed":
      return t("problem.stop_unconfirmed");
  }
}

// ------------------------------------------------------------------------------------------ the shell

export function Shell({ network, children, action }: { network: Snapshot["network"] | null; children: ReactNode; action?: ReactNode }) {
  return (
    <div className="shell">
      <SkipLink label={t("app.skip_to_content")} />
      <header className="topbar app-rail">
        <div className="topbar-inner">
          <span className="brand">
            <Logo />
            <VisuallyHidden>{t("app.product")}</VisuallyHidden>
            <span className="brand-sub" aria-hidden="true">
              {t("app.sub")}
            </span>
          </span>
          <NetworkMark network={network} locale={currentLocale()} />
          {action}
        </div>
      </header>
      <main id="main" className="page miner-page" tabIndex={-1}>
        {children}
      </main>
    </div>
  );
}

// ------------------------------------------------------------------------------------------ the page

function FoundRow({ found, explorer, onOpen }: { found: Found; explorer: string | null; onOpen: (hash: string) => void }) {
  const href = blockHref(explorer, found.hash);
  const state = { sent: t("found.sent"), in_chain: t("found.in_chain"), lost: t("found.lost") }[found.state];
  const tone: Tone = found.state === "in_chain" ? "ok" : found.state === "lost" ? "danger" : "warn";
  return (
    <li className="found-row">
      <span className="found-height">{t("found.block", { height: formatNumber(found.height) })}</span>
      <Badge tone={tone}>{state}</Badge>
      {href !== null && (
        <a
          href={href}
          className="found-link"
          aria-label={t("found.view", { height: formatNumber(found.height) })}
          onClick={(e) => {
            e.preventDefault();
            onOpen(found.hash);
          }}
        >
          {t("found.view_short")}
        </a>
      )}
    </li>
  );
}

export interface MainProps {
  snapshot: Snapshot;
  /** No peer for a while ([`lookingForNodes`]). */
  noPeers?: boolean;
  busy: boolean;
  problem: string | null;
  onStart: () => void;
  onStop: () => void;
  onOpenBlock: (hash: string) => void;
}

/** The one page: the state and the button, your figures, the notes, the blocks found. */
export function MainView({ snapshot: s, noPeers = false, busy, problem, onStart, onStop, onOpenBlock }: MainProps) {
  const state = stateOf(s);
  const on = isOn(s);
  const expected = expectedBlockSeconds(s.hashrate_hs, s.network_hashrate_hs);
  const launch = launchNotice(s);
  const noAddress = s.settings.payout_address.trim() === "";
  return (
    <>
      <h1 className="visually-hidden">{t("app.product")}</h1>
      <Panel label={t("state.title")} className="miner-state">
        <div className="miner-status" role="status" aria-live="polite">
          <Badge tone={state.tone}>{state.text}</Badge>
        </div>
        {s.phase === "syncing" && s.sync !== null && s.sync.target > 0 && (
          <progress className="miner-progress" aria-label={t("state.sync_progress")} max={s.sync.target} value={Math.min(s.sync.height, s.sync.target)} />
        )}
        {state.hint !== null && <p className="hint">{state.hint}</p>}
        {noPeers && <p className="hint">{t("state.no_peers")}</p>}
        {s.phase === "error" && s.error !== null && <p className="hint miner-detail">{t("problem.details", { details: s.error })}</p>}
        {noAddress && !on && <p className="hint">{t("state.needs_address")}</p>}
        <div className="actions miner-actions">
          {on ? (
            <button type="button" className="button-secondary miner-button" onClick={onStop} disabled={busy}>
              {t("state.stop")}
            </button>
          ) : (
            <KeyTagButton className="miner-button" onClick={onStart} disabled={busy}>
              {t("state.start")}
            </KeyTagButton>
          )}
          {noAddress && !on && (
            <a className="button button-quiet miner-button" href="#settings">
              {t("state.open_settings")}
            </a>
          )}
        </div>
        {problem !== null && (
          <p className="field-error" role="alert">
            {problem}
          </p>
        )}
        {!s.notifications && on && (
          <Notice className="notice-warn">
            {t("state.notifications_off")} {t("state.notifications_resume")}
          </Notice>
        )}
        {s.settings.gave_up && !on && <Notice className="notice-warn">{t("state.gave_up")}</Notice>}
      </Panel>

      <Panel label={t("figures.title")} className="miner-figures">
        <Figure label={t("figures.hashrate")} value={formatHashrate(s.hashrate_hs)} />
        <Ledger
          label={t("figures.title")}
          rows={[
            { label: t("figures.network_hashrate"), value: s.network_hashrate_hs === null ? t("figures.unknown") : formatHashrate(s.network_hashrate_hs) },
            { label: t("figures.expected"), value: expected === null ? t("figures.unknown") : timeText(expected), sub: t("figures.expected_note") },
            { label: t("figures.height"), value: s.height === null ? t("figures.unknown") : formatNumber(s.height) },
            // Not a count of the person's devices: the nodes this phone talks to (a number shown once, with what it is).
            { label: t("figures.nodes"), value: formatNumber(s.peers), sub: t("figures.nodes_note") },
          ]}
        />
      </Panel>

      <div className="miner-notes">
        {launch !== null && <Notice>{t("launch.free", { last_free: formatNumber(launch.lastFree), first_paid: formatNumber(launch.firstPaid), time: timeText(launch.seconds) })}</Notice>}
        {s.maturity_blocks > 0 && <p className="hint">{t("note.maturity", { count: s.maturity_blocks })}</p>}
        <p className="hint">{t("note.rare")}</p>
      </div>

      <Panel label={t("found.title")} className="miner-found">
        <h2 className="section-label">{t("found.title")}</h2>
        {s.found.length === 0 ? (
          <p className="hint">{t("found.none")}</p>
        ) : (
          <Sheet>
            <ul className="found-list">
              {s.found.map((f) => (
                <FoundRow key={f.hash} found={f} explorer={s.explorer} onOpen={onOpenBlock} />
              ))}
            </ul>
          </Sheet>
        )}
      </Panel>
    </>
  );
}

// ------------------------------------------------------------------------------------------ settings

export interface SettingsProps {
  snapshot: Snapshot;
  problem: string | null;
  saved: boolean;
  onSave: (settings: Settings) => void;
  /** Open Android's own question about background use. */
  onBackground: () => void;
}

/** The settings: the payout address, the network, the threads, charging only, fast mode, background use, the language. */
export function SettingsView({ snapshot: s, problem, saved, onSave, onBackground }: SettingsProps) {
  const [draft, setDraft] = useState<Settings>(s.settings);
  const threads = Array.from({ length: Math.max(1, s.limits.max_threads) }, (_, i) => i + 1);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    onSave(draft);
  };
  const set = <K extends keyof Settings>(key: K, value: Settings[K]) => setDraft((d) => ({ ...d, [key]: value }));
  return (
    <>
      <h1 className="page-title">{t("settings.title")}</h1>
      <form className="form miner-settings" onSubmit={submit} noValidate>
        <div className="field">
          <label htmlFor="payout">{t("settings.payout_address")}</label>
          <input
            id="payout"
            name="payout"
            type="text"
            inputMode="text"
            dir="ltr"
            className="mono"
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            value={draft.payout_address}
            onChange={(e) => set("payout_address", e.target.value)}
            aria-describedby="payout-hint payout-problem"
            aria-invalid={problem !== null ? true : undefined}
          />
          <p className="hint" id="payout-hint">
            {t("settings.payout_hint")}
          </p>
          <p className="field-error" id="payout-problem" role="alert" hidden={problem === null}>
            {problem}
          </p>
        </div>

        <fieldset>
          <legend>{t("settings.network")}</legend>
          <div className="choices">
            <label className="choice">
              <input type="radio" name="network" value="main" checked={draft.network === "main"} onChange={() => set("network", "main")} />
              <span>{t("settings.network_main")}</span>
            </label>
            <label className="choice">
              <input type="radio" name="network" value="devnet" checked={draft.network === "devnet"} onChange={() => set("network", "devnet")} />
              <span>{t("settings.network_testnet")}</span>
            </label>
          </div>
          <p className="hint">{t("settings.network_hint")}</p>
        </fieldset>

        <div className="field">
          <label htmlFor="threads">{t("settings.threads")}</label>
          <select id="threads" name="threads" value={draft.threads} onChange={(e) => set("threads", Number(e.target.value))} aria-describedby="threads-hint">
            {threads.map((n) => (
              <option key={n} value={n}>
                {formatNumber(n)}
              </option>
            ))}
          </select>
          <p className="hint" id="threads-hint">
            {t("settings.threads_hint", { max: formatNumber(s.limits.max_threads) })}
          </p>
        </div>

        <div className="field">
          <label className="check miner-check">
            <input type="checkbox" checked={draft.charging_only} onChange={(e) => set("charging_only", e.target.checked)} aria-describedby="charging-hint" />
            <span>{t("settings.charging_only")}</span>
          </label>
          <p className="hint" id="charging-hint">
            {t("settings.charging_hint")}
          </p>
        </div>

        <div className="field">
          <label className="check miner-check">
            <input
              type="checkbox"
              checked={draft.fast_mode && s.limits.fast_allowed}
              disabled={!s.limits.fast_allowed}
              onChange={(e) => set("fast_mode", e.target.checked)}
              aria-describedby="fast-hint"
            />
            <span>{t("settings.fast_mode")}</span>
          </label>
          <p className="hint" id="fast-hint">
            {s.limits.fast_allowed ? t("settings.fast_hint") : t("settings.fast_unavailable")}
          </p>
        </div>

        <div className="field" role="group" aria-labelledby="background-label">
          <span className="field-label" id="background-label">
            {t("settings.background")}
          </span>
          <p className="hint" role="status">
            {s.background_allowed ? t("settings.background_on") : t("settings.background_off")}
          </p>
          {!s.background_allowed && (
            <button type="button" className="button button-quiet miner-background" onClick={onBackground}>
              {t("settings.background_ask")}
            </button>
          )}
          <p className="hint">{t("settings.background_hint")}</p>
        </div>

        <div className="field">
          <MinerLanguageMenu />
        </div>

        <div className="actions">
          <KeyTagButton type="submit" className="miner-button">
            {t("settings.save")}
          </KeyTagButton>
          {saved && (
            <span role="status" className="miner-saved">
              {t("settings.saved")}
            </span>
          )}
        </div>
        <p className="hint">{t("settings.rules")}</p>
      </form>
    </>
  );
}

// ------------------------------------------------------------------------------------------ the app

/** The state of the app, asked of the backend now and every two seconds. */
function useSnapshot(backend: Backend): [Snapshot | null, (s: Snapshot) => void] {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  useEffect(() => {
    let alive = true;
    const ask = () => {
      backend
        .status()
        .then((s) => {
          if (alive) setSnapshot(s);
        })
        .catch(() => {});
    };
    ask();
    const timer = window.setInterval(ask, POLL_MS);
    const visible = () => document.visibilityState === "visible" && ask();
    document.addEventListener("visibilitychange", visible);
    return () => {
      alive = false;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", visible);
    };
  }, [backend]);
  return [snapshot, setSnapshot];
}

/** Which of the two views the address names: `#settings` is the settings (so the phone's Back button returns to the page). */
function useView(): "main" | "settings" {
  const read = () => (window.location.hash === "#settings" ? "settings" : "main");
  const [view, setView] = useState<"main" | "settings">(read);
  useEffect(() => {
    const on = () => setView(read());
    window.addEventListener("hashchange", on);
    return () => window.removeEventListener("hashchange", on);
  }, []);
  return view;
}

/** Whether the miner has been without a peer for a while (the snapshots come every two seconds). */
function useNoPeers(snapshot: Snapshot | null): boolean {
  const since = useRef<number | null>(null);
  const [noPeers, setNoPeers] = useState(false);
  useEffect(() => {
    if (snapshot === null || snapshot.peers !== 0 || (snapshot.phase !== "starting" && snapshot.phase !== "syncing")) {
      since.current = null;
      setNoPeers(false);
      return;
    }
    since.current ??= Date.now();
    setNoPeers(lookingForNodes(snapshot, Date.now() - since.current));
  }, [snapshot]);
  return noPeers;
}

export function App({ backend }: { backend: Backend }) {
  const [snapshot, setSnapshot] = useSnapshot(backend);
  const view = useView();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [saved, setSaved] = useState(false);
  // The network of the settings being saved: a refused address is named for it, not for the network saved before.
  const [saving, setSaving] = useState<Settings["network"] | null>(null);
  const noPeers = useNoPeers(snapshot);
  const main = useRef<HTMLElement | null>(null);

  useEffect(() => {
    document.title = t("app.product");
  }, []);
  useEffect(() => {
    window.scrollTo(0, 0);
    setSaved(false);
    setProblem(null);
    setSaving(null);
  }, [view]);

  const run = useCallback(
    async (command: () => Promise<Answer>) => {
      setBusy(true);
      try {
        const answer = await command();
        setSnapshot(answer.snapshot);
        setProblem(answer.problem);
        return answer;
      } finally {
        setBusy(false);
      }
    },
    [setSnapshot],
  );

  if (snapshot === null) {
    return (
      <Shell network={null}>
        <p className="loading" role="status">
          {t("app.loading")}
        </p>
      </Shell>
    );
  }
  const back = (
    <a className="button button-quiet miner-top" href={view === "settings" ? "#" : "#settings"}>
      {view === "settings" ? t("settings.back") : t("settings.title")}
    </a>
  );
  return (
    <Shell network={snapshot.network} action={back}>
      {view === "settings" ? (
        <SettingsView
          key={JSON.stringify(snapshot.settings)}
          snapshot={snapshot}
          saved={saved}
          problem={problem === null ? null : problemText(problem, { network: saving ?? snapshot.settings.network })}
          onSave={(draft) => {
            setSaved(false);
            setSaving(draft.network);
            void run(() => backend.save(draft)).then((a) => setSaved(a.problem === null));
          }}
          onBackground={() => void backend.askBackground().catch(() => {})}
        />
      ) : (
        <MainView
          snapshot={snapshot}
          noPeers={noPeers}
          busy={busy}
          problem={problem === null ? null : problemText(problem, snapshot.settings)}
          onStart={() => void run(() => backend.start())}
          onStop={() => void run(() => backend.stop())}
          onOpenBlock={(hash) => void backend.openBlock(hash).catch(() => {})}
        />
      )}
    </Shell>
  );
}
