import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  backupHold,
  type CreateFlow,
  clearMarker,
  created,
  creationFailed,
  getFlow,
  noteWallet,
  readMarker,
  restoring,
  setFlow,
  startCreating,
  wordsChecked,
  writeMarker,
} from "./backup";
import { App } from "./App";
import { en } from "./i18n/en";

// The session is "ready" on main for the shell's renders below.
vi.mock("./session", () => ({
  useSession: () => ({ state: { status: "ready", network: "main" }, signIn: async () => {}, signOut: async () => {} }),
  SessionProvider: ({ children }: { children: unknown }) => children,
}));

/** A browser's storage for this origin, kept across "restarts" of the page. */
function fakeStorage() {
  const m = new Map<string, string>();
  return {
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
    size: () => m.size,
  };
}

const WORDS = Array.from({ length: 24 }, (_, i) => `word${i + 1}`).join(" ");
let storage: ReturnType<typeof fakeStorage>;

beforeEach(() => {
  storage = fakeStorage();
  vi.stubGlobal("localStorage", storage);
  setFlow(null);
});

afterEach(() => {
  clearMarker("main");
  clearMarker("devnet");
  setFlow(null);
  vi.unstubAllGlobals();
});

const flowAt = (step: CreateFlow["step"], creating = false): CreateFlow => ({ step, words: [], passphrase: false, creating });

describe("what the shell holds its routes on", () => {
  it("holds them on the flow from createwallet sent until the words are checked", () => {
    for (const f of [flowAt("password", true), flowAt("words"), flowAt("verify")]) {
      expect(backupHold({ flow: f, marker: null, loaded: true, wallet: undefined })).toBe("flow");
    }
    expect(backupHold({ flow: flowAt("password"), marker: null, loaded: false, wallet: undefined })).toBeNull();
    expect(backupHold({ flow: flowAt("done"), marker: null, loaded: true, wallet: undefined })).toBeNull();
  });

  it("without the flow, a marker holds them on the check for the loaded wallet it names", () => {
    const marker = { wallet: "created:1" };
    expect(backupHold({ flow: null, marker, loaded: true, wallet: "created:1" })).toBe("check");
    // Not known yet, or not said: the check, not the wallet.
    expect(backupHold({ flow: null, marker, loaded: true, wallet: undefined })).toBe("check");
    expect(backupHold({ flow: null, marker: { wallet: null }, loaded: true, wallet: "created:2" })).toBe("check");
    // Another wallet, or none loaded: nothing.
    expect(backupHold({ flow: null, marker, loaded: true, wallet: "created:2" })).toBeNull();
    expect(backupHold({ flow: null, marker, loaded: false, wallet: undefined })).toBeNull();
    expect(backupHold({ flow: null, marker: null, loaded: true, wallet: "created:1" })).toBeNull();
  });
});

describe("the marker of a new wallet whose words are not checked", () => {
  it("is set before createwallet is sent, survives a restart, and goes only when the words are checked", () => {
    startCreating("main");
    expect(readMarker("main")).toEqual({ wallet: null });
    created(WORDS, false);
    noteWallet("main", { created: 1_765_000_000 });
    expect(readMarker("main")).toEqual({ wallet: "created:1765000000" });
    expect(getFlow()?.step).toBe("words");
    // The page is reloaded (or the app restarted): this page's memory is gone, the storage is not.
    setFlow(null);
    expect(readMarker("main")).toEqual({ wallet: "created:1765000000" });
    expect(backupHold({ flow: getFlow(), marker: readMarker("main"), loaded: true, wallet: "created:1765000000" })).toBe("check");
    // A failed check changes nothing; a passed one removes it.
    expect(readMarker("main")).not.toBeNull();
    wordsChecked("main");
    expect(readMarker("main")).toBeNull();
    expect(storage.size()).toBe(0);
  });

  it("names the wallet only while it is there: a check that came first is not undone", () => {
    startCreating("main");
    created(WORDS, false);
    wordsChecked("main");
    expect(getFlow()).toEqual({ step: "done", words: [], passphrase: false, creating: false });
    noteWallet("main", { created: 5 });
    expect(readMarker("main")).toBeNull();
  });

  it("stays when createwallet fails (a lost answer may hide a wallet that was made)", () => {
    startCreating("main");
    creationFailed();
    expect(getFlow()).toBeNull();
    expect(readMarker("main")).toEqual({ wallet: null });
  });

  it("is one per network", () => {
    startCreating("main");
    expect(readMarker("devnet")).toBeNull();
  });

  it("a wallet restored from its words sets none, and removes one left", () => {
    restoring("main");
    expect(readMarker("main")).toBeNull();
    writeMarker("main", { wallet: null });
    restoring("main");
    expect(readMarker("main")).toBeNull();
  });

  it("is kept for the page's life where storage is blocked, and an unreadable one holds", () => {
    vi.stubGlobal("localStorage", {
      getItem: () => {
        throw new Error("blocked");
      },
      setItem: () => {
        throw new Error("blocked");
      },
      removeItem: () => {
        throw new Error("blocked");
      },
    });
    startCreating("main");
    expect(readMarker("main")).toEqual({ wallet: null });
    vi.stubGlobal("localStorage", { ...fakeStorage(), getItem: () => "not json" });
    expect(readMarker("main")).toEqual({ wallet: null });
  });
});

/** The loaded wallet as getwalletinfo says it: new, locked. */
const INFO = {
  loaded: true,
  network: "main",
  kind: "hd",
  locked: true,
  unlocked_for: null,
  synced_height: 0,
  birth_height: 0,
  keypool: 20,
  next_index: 0,
  txcount: 0,
  gap_exceeded: false,
  restore_scanning: false,
  rescanning: false,
  pre_restore_receive_end: null,
  encrypted_db: false,
  db_locked: false,
  keys_left: [20, 20],
  warnings: [],
  node_height: 0,
  sync_error: null,
  balances: {
    total: "0", total_units: 0, confirmed: "0", confirmed_units: 0, unconfirmed: "0", unconfirmed_units: 0, immature: "0", immature_units: 0,
  },
};

/** The lockup as a link to the overview. */
const BRAND_LINK = /<a(?=[^>]*class="brand")(?=[^>]*href="\/")[^>]*>/;

/** The walletd page at `path`, rendered once (no effects run). */
function page(path: string): string {
  const client = new QueryClient();
  client.setQueryData(["info"], INFO);
  return renderToStaticMarkup(
    createElement(QueryClientProvider, { client }, createElement(MemoryRouter, { initialEntries: [path] }, createElement(App))),
  );
}

describe("the shell while the words are not checked", () => {
  it("keeps the words on screen whatever the route (the lockup, back, a typed address), with no way out", async () => {
    startCreating("main");
    created(WORDS, false);
    for (const path of ["/", "/receive", "/settings", "/create"]) {
      const html = page(path);
      expect(html, path).toContain(en["create.write_down_your_recovery_words"]);
      expect(html, path).toContain("word24");
      // The lockup is not a link, the lock control (a link to /unlock) is not there, and no page of the wallet is.
      expect(html, path).toMatch(/<span class="brand">/);
      expect(html, path).not.toContain('href="/"');
      expect(html, path).not.toContain('href="/unlock"');
      expect(html, path).not.toContain('href="/receive"');
    }
  });

  it("keeps the check on screen, with 'show the words again' going back inside the flow", async () => {
    startCreating("main");
    created(WORDS, false);
    setFlow({ ...getFlow()!, step: "verify" });
    const html = page("/");
    expect(html).toContain(en["create.check_your_recovery_words"]);
    expect(html).toContain(en["create.show_the_words_again"]);
    expect(html).not.toContain('href="/"');
  });

  it("after a reload or a restart, sends every route to the check of the words", async () => {
    writeMarker("main", { wallet: null });
    for (const path of ["/", "/receive", "/create"]) {
      const html = page(path);
      expect(html, path).toContain(en["health.your_paper_copy_of_the_recovery"]);
      expect(html, path).toContain(en["settings.check_your_paper_copy_of_the"]);
      expect(html, path).not.toContain('href="/"');
      expect(html, path).not.toContain('href="/unlock"');
    }
  });

  it("shows the wallet once the words are checked, with the lockup a link again", async () => {
    startCreating("main");
    created(WORDS, false);
    wordsChecked("main");
    setFlow(null);
    const html = page("/");
    expect(html).not.toContain(en["health.your_paper_copy_of_the_recovery"]);
    expect(html).toMatch(BRAND_LINK);
    expect(html).toContain('href="/unlock"');
  });

  it("a restored wallet is used at once", async () => {
    restoring("main");
    const html = page("/");
    expect(html).not.toContain(en["health.your_paper_copy_of_the_recovery"]);
    expect(html).toMatch(BRAND_LINK);
  });
});
