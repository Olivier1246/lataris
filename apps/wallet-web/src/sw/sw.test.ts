// The pinned service worker (sw.ts) in a fake ServiceWorkerGlobalScope: what it caches at install, what
// it answers, and how it answers the page's messages. Release fixtures as in sshsig.test.ts.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { sumLine, testSigner } from "../../e2e-browser/sshsign";
import { PAGE_HEADERS, REPAIR_MAX_BYTES } from "./repair";

const fixture = (name: string) => readFileSync(new URL(`./fixtures/wallet/${name}`, import.meta.url));
/** The build number in fixtures/wallet/current.json. */
const BUILD = 1795392000;
const ORIGIN = "https://wallet.test";
const b64sha384 = (s: string) => createHash("sha384").update(s).digest("base64");

const INDEX = "<!doctype html><title>w</title>";
const APP = "console.log('app')";
const PIN = {
  files: { "/index.html": b64sha384(INDEX), "/assets/app.js": b64sha384(APP) },
  build: "b1",
  number: BUILD,
  signers: [
    { name: "k1", key: fixture("k1.pub").toString().trim() },
    { name: "k2", key: fixture("k2.pub").toString().trim() },
  ],
};

type Listener = (e: unknown) => void;
const listeners = new Map<string, Listener>();
const scope = {
  location: { origin: ORIGIN },
  addEventListener: (type: string, l: Listener) => listeners.set(type, l),
  skipWaiting: vi.fn(async () => {}),
  registration: { update: vi.fn(async () => undefined) },
};

/** CacheStorage, in memory. `putFails` makes every cache.put throw (a full quota). */
const stores = new Map<string, Map<string, Response>>();
let putFails = false;
const fakeCaches = {
  async open(name: string) {
    let s = stores.get(name);
    if (!s) {
      s = new Map();
      stores.set(name, s);
    }
    const store = s;
    return {
      put: async (key: string, res: Response) => {
        if (putFails) throw new DOMException("quota", "QuotaExceededError");
        store.set(key, res);
      },
      match: async (key: string) => store.get(key)?.clone(),
    };
  },
  keys: async () => [...stores.keys()],
  delete: async (name: string) => stores.delete(name),
};

/** What the network answers, by path. A browser's same-origin fetch gives type "basic"; `type` and
 * `redirected` stand for what a real fetch would report, `stream` for a body sent in parts. */
interface Served {
  body: string | Uint8Array | (() => ReadableStream<Uint8Array>);
  headers?: Record<string, string>;
  status?: number;
  type?: ResponseType;
  redirected?: boolean;
  /** The network stalls: before any answer, or after the headers with a body that never ends. Either ends
   * only when the request's signal aborts, as a browser's fetch does. */
  stall?: "answer" | "body";
}
let server: Record<string, Served | undefined> = {};
let offline = false;
/** A promise that rejects with the signal's reason when it aborts, and never settles otherwise. */
const untilAborted = (signal: AbortSignal | null | undefined) =>
  new Promise<never>((_, reject) => signal?.addEventListener("abort", () => reject(signal.reason)));
const fetchMock = vi.fn(async (input: string, init?: RequestInit) => {
  if (offline) throw new TypeError("offline");
  const hit = server[input];
  if (hit === undefined) return new Response("no", { status: 404 });
  if (hit.stall === "answer") return untilAborted(init?.signal);
  const stalled = () =>
    new ReadableStream<Uint8Array>({
      start(c) {
        c.enqueue(new Uint8Array(1));
        untilAborted(init?.signal).catch((e: unknown) => c.error(e));
      },
    });
  const body =
    hit.stall === "body" ? stalled() : typeof hit.body === "function" ? hit.body() : typeof hit.body === "string" ? hit.body : new Uint8Array(hit.body);
  const res = new Response(body, { headers: hit.headers, status: hit.status ?? 200 });
  Object.defineProperty(res, "type", { value: hit.type ?? "basic" });
  Object.defineProperty(res, "redirected", { value: hit.redirected ?? false });
  return res;
});

function fire(type: string, event: object): void {
  const l = listeners.get(type);
  if (!l) throw new Error(`no ${type} listener`);
  l(event);
}

async function extendable(type: string, extra: object = {}): Promise<void> {
  let wait: Promise<unknown> = Promise.resolve();
  fire(type, { ...extra, waitUntil: (p: Promise<unknown>) => void (wait = p) });
  await wait;
}

function request(path: string, init: { method?: string; mode?: string; origin?: string } = {}) {
  let answer: Promise<Response> | Response | null = null;
  fire("fetch", {
    request: { url: `${init.origin ?? ORIGIN}${path}`, method: init.method ?? "GET", mode: init.mode ?? "cors" },
    respondWith: (r: Promise<Response> | Response) => void (answer = r),
    waitUntil: () => {},
  });
  return answer as Promise<Response> | Response | null;
}

async function message(data: unknown): Promise<unknown[]> {
  const port = { postMessage: vi.fn() };
  await extendable("message", { data, ports: [port], source: null });
  return port.postMessage.mock.calls.map((c) => c[0]);
}

function serveBuild(): void {
  server = {
    "/index.html": {
      body: INDEX,
      headers: {
        "content-type": "text/html",
        "content-security-policy": "default-src 'none'",
        "content-encoding": "gzip",
      },
    },
    "/assets/app.js": { body: APP, headers: { "content-type": "text/javascript" } },
  };
}

function serveRelease(): void {
  server["/sw.js"] = { body: new Uint8Array(fixture("sw.js")) };
  server["/release/current.json"] = { body: new Uint8Array(fixture("current.json")) };
  server["/release/SHA256SUMS"] = { body: new Uint8Array(fixture("SHA256SUMS")) };
  server["/release/SHA256SUMS.k1.sig"] = { body: fixture("SHA256SUMS.k1.sig").toString() };
  server["/release/SHA256SUMS.k2.sig"] = { body: fixture("SHA256SUMS.k2.sig").toString() };
}

beforeAll(async () => {
  vi.stubGlobal("__LTR_PIN__", PIN);
  vi.stubGlobal("self", scope);
  vi.stubGlobal("caches", fakeCaches);
  vi.stubGlobal("fetch", fetchMock);
  await import("./sw");
});

beforeEach(() => {
  stores.clear();
  server = {};
  offline = false;
  putFails = false;
  fetchMock.mockClear();
  scope.skipWaiting.mockClear();
  scope.registration.update.mockClear();
});

describe("install", () => {
  it("verifies every file of the build and caches it under build-<hash>, without taking over", async () => {
    serveBuild();
    await extendable("install");
    const store = stores.get("build-b1");
    expect([...(store?.keys() ?? [])].sort()).toEqual(["/assets/app.js", "/index.html"]);
    const index = store?.get("/index.html");
    expect(await index?.clone().text()).toBe(INDEX);
    // The page's own policy comes with it; the transfer encoding does not (the body is decoded).
    expect(index?.headers.get("content-security-policy")).toBe("default-src 'none'");
    expect(index?.headers.get("content-encoding")).toBeNull();
    expect(fetchMock.mock.calls.every(([, init]) => init?.cache === "no-store")).toBe(true);
    expect(scope.skipWaiting).not.toHaveBeenCalled();
  });

  it("fails when one file differs from the build, and caches nothing", async () => {
    serveBuild();
    server["/assets/app.js"] = { body: "console.log('evil')" };
    await expect(extendable("install")).rejects.toThrow();
    expect(stores.get("build-b1")?.size ?? 0).toBe(0);
  });

  it("fails when a file is missing", async () => {
    serveBuild();
    server["/assets/app.js"] = undefined;
    await expect(extendable("install")).rejects.toThrow();
    expect(stores.get("build-b1")?.size ?? 0).toBe(0);
  });
});

describe("activate", () => {
  it("drops the other builds' caches and keeps its own", async () => {
    for (const name of ["build-old", "build-b1", "other"]) await fakeCaches.open(name);
    await extendable("activate");
    expect([...stores.keys()].sort()).toEqual(["build-b1", "other"]);
  });
});

describe("fetch", () => {
  beforeEach(async () => {
    serveBuild();
    await extendable("install");
    fetchMock.mockClear();
  });

  it("answers a navigation with the cached /index.html", async () => {
    const res = await request("/send?to=x", { mode: "navigate" });
    expect(await res?.text()).toBe(INDEX);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("answers the build's files from its cache, without the network", async () => {
    expect(await (await request("/assets/app.js"))?.text()).toBe(APP);
    expect(await (await request("/assets/app.js?v=2"))?.text()).toBe(APP);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("leaves /api, other methods, other origins and unknown paths to the network", () => {
    expect(request("/api/wallet/v1/tip")).toBeNull();
    expect(request("/api/wallet/v1/tip", { mode: "navigate" })).toBeNull();
    expect(request("/api", { mode: "navigate" })).toBeNull();
    expect(request("/assets/app.js", { method: "POST" })).toBeNull();
    expect(request("/assets/app.js", { origin: "https://other.test" })).toBeNull();
    expect(request("/release/SHA256SUMS")).toBeNull();
    expect(request("/sw.js")).toBeNull();
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe("repair of a file missing from the cache", () => {
  const files = PIN.files as Record<string, string>;
  const store = () => stores.get("build-b1");

  beforeEach(async () => {
    serveBuild();
    await extendable("install");
    fetchMock.mockClear();
  });

  /** The whole of Cache Storage lost, the registration kept (as iOS may do under storage pressure). */
  const evictAll = () => stores.clear();

  it("serves the page fetched again when it matches its pin, caches it, then answers from the cache", async () => {
    evictAll();
    const res = await request("/send?to=x", { mode: "navigate" });
    expect(res?.status).toBe(200);
    expect(await res?.text()).toBe(INDEX);
    // One fetch, of the pinned path itself (never the navigation's URL), past the HTTP cache, no redirect.
    expect(fetchMock.mock.calls).toEqual([
      ["/index.html", { cache: "no-store", credentials: "same-origin", redirect: "error", signal: expect.any(AbortSignal) }],
    ]);
    expect(await store()?.get("/index.html")?.clone().text()).toBe(INDEX);
    fetchMock.mockClear();
    expect(await (await request("/", { mode: "navigate" }))?.text()).toBe(INDEX);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  /** The repaired copy's headers: the built-in set and the file's type, whatever the network sent. */
  const builtIn = (type: string) => ({ ...PAGE_HEADERS, "content-type": type });
  const headersOf = (r: Response | null | undefined) => Object.fromEntries(r?.headers.entries() ?? []);

  it("takes no header from the network: the built-in set, served and cached, whatever the server sent", async () => {
    const hostile: Record<string, string>[] = [
      // No policy at all.
      { "content-type": "text/html" },
      // A permissive policy, a stylesheet from elsewhere, a refresh, a cookie, another type.
      {
        "content-type": "text/plain",
        "content-security-policy": "default-src * 'unsafe-inline' 'unsafe-eval'",
        "integrity-policy": "blocked-destinations=()",
        link: "<https://evil.example/k.css>; rel=stylesheet",
        refresh: "0; url=https://evil.example/",
        "set-cookie": "a=b",
        "x-frame-options": "ALLOWALL",
        "content-encoding": "gzip",
      },
    ];
    for (const headers of hostile) {
      evictAll();
      server["/index.html"] = { body: INDEX, headers };
      const res = await request("/", { mode: "navigate" });
      expect(await res?.text()).toBe(INDEX);
      expect(headersOf(res)).toEqual(builtIn("text/html; charset=utf-8"));
      expect(headersOf(store()?.get("/index.html"))).toEqual(builtIn("text/html; charset=utf-8"));
    }
  });

  it("gives each repaired file the Content-Type of its extension", async () => {
    evictAll();
    server["/assets/app.js"] = { body: APP, headers: { "content-type": "text/html" } };
    expect(headersOf(await request("/assets/app.js"))).toEqual(builtIn("text/javascript; charset=utf-8"));
  });

  it("never repairs a pinned file whose extension has no known type, and caches nothing", async () => {
    try {
      files["/data.bin"] = b64sha384("x");
      server["/data.bin"] = { body: "x" };
      fetchMock.mockClear();
      expect((await request("/data.bin"))?.status).toBe(504);
      expect(fetchMock).not.toHaveBeenCalled();
      expect(store()?.has("/data.bin")).toBe(false);
    } finally {
      delete files["/data.bin"];
    }
  });

  it("keeps the server's headers at install, as before (only a repair builds its own)", async () => {
    expect(store()?.get("/index.html")?.headers.get("content-security-policy")).toBe("default-src 'none'");
    expect(store()?.get("/index.html")?.headers.get("content-type")).toBe("text/html");
  });

  /** AbortSignal.timeout() replaced by a signal the test aborts. */
  function injectTimeout() {
    const controller = new AbortController();
    const spy = vi.spyOn(AbortSignal, "timeout").mockReturnValue(controller.signal);
    return { fire: () => controller.abort(new DOMException("timed out", "TimeoutError")), spy };
  }

  it("gives up on a network that never answers after 30 seconds: 504 for every waiting request", async () => {
    const t = injectTimeout();
    try {
      evictAll();
      server["/index.html"] = { body: INDEX, stall: "answer" };
      const waiting = [request("/", { mode: "navigate" }), request("/send", { mode: "navigate" })];
      await new Promise((r) => setTimeout(r, 10));
      expect(t.spy).toHaveBeenCalledWith(30_000);
      expect(fetchMock).toHaveBeenCalledTimes(1);
      t.fire();
      expect((await Promise.all(waiting)).map((r) => r?.status)).toEqual([504, 504]);
      expect(store()?.size ?? 0).toBe(0);
    } finally {
      t.spy.mockRestore();
    }
  });

  it("gives up on a body that stops arriving: 504, nothing cached", async () => {
    const t = injectTimeout();
    try {
      evictAll();
      server["/index.html"] = { body: INDEX, stall: "body" };
      const waiting = request("/", { mode: "navigate" });
      await new Promise((r) => setTimeout(r, 10));
      t.fire();
      expect((await waiting)?.status).toBe(504);
      expect(store()?.size ?? 0).toBe(0);
    } finally {
      t.spy.mockRestore();
    }
  });

  it("repairs one file of the build and leaves the rest of the cache as it was", async () => {
    store()?.delete("/assets/app.js");
    expect(await (await request("/assets/app.js"))?.text()).toBe(APP);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect([...(store()?.keys() ?? [])].sort()).toEqual(["/assets/app.js", "/index.html"]);
    expect(await store()?.get("/assets/app.js")?.clone().text()).toBe(APP);
  });

  it("answers 504 and caches nothing when the network's copy differs from the pin", async () => {
    evictAll();
    server["/index.html"] = { body: "<!doctype html><script>evil()</script>", headers: { "content-type": "text/html" } };
    expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    expect(store()?.size ?? 0).toBe(0);
  });

  it("answers 504 for a file of a newer build on the server, never a mixed build", async () => {
    // A new release replaced the files: the server answers the old asset path with the new page
    // (`try_files {path} /index.html`) and serves a new index.html.
    store()?.delete("/assets/app.js");
    server["/assets/app.js"] = { body: "<!doctype html><title>w2</title>", headers: { "content-type": "text/html" } };
    expect((await request("/assets/app.js"))?.status).toBe(504);
    evictAll();
    server["/index.html"] = { body: "<!doctype html><title>w2</title>" };
    expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    expect(store()?.size ?? 0).toBe(0);
  });

  it("answers 504 for a body longer than the file, even when it starts with the file", async () => {
    evictAll();
    server["/index.html"] = { body: `${INDEX}\n<script>evil()</script>` };
    expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    server["/index.html"] = { body: INDEX.slice(0, -1) };
    expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    expect(store()?.size ?? 0).toBe(0);
  });

  it("stops reading a body past the cap and answers 504", async () => {
    evictAll();
    const chunk = new Uint8Array(1024 * 1024);
    let sent = 0;
    let cancelled = false;
    server["/index.html"] = {
      body: () =>
        new ReadableStream<Uint8Array>({
          pull(c) {
            sent += chunk.byteLength;
            c.enqueue(chunk);
          },
          cancel() {
            cancelled = true;
          },
        }),
    };
    expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    expect(cancelled).toBe(true);
    // The stream may run a few parts ahead of the reader, never far past the cap.
    expect(sent).toBeLessThanOrEqual(REPAIR_MAX_BYTES + 4 * chunk.byteLength);
    expect(store()?.size ?? 0).toBe(0);
  });

  it("reads a body sent in parts as a whole", async () => {
    evictAll();
    const bytes = new TextEncoder().encode(INDEX);
    server["/index.html"] = {
      body: () =>
        new ReadableStream<Uint8Array>({
          start(c) {
            c.enqueue(bytes.slice(0, 5));
            c.enqueue(bytes.slice(5));
            c.close();
          },
        }),
    };
    expect(await (await request("/", { mode: "navigate" }))?.text()).toBe(INDEX);
  });

  it("answers 504 and caches nothing when the network fails", async () => {
    evictAll();
    offline = true;
    expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    expect((await request("/assets/app.js"))?.status).toBe(504);
    expect(store()?.size ?? 0).toBe(0);
    // Back online, the next miss repairs.
    offline = false;
    expect(await (await request("/", { mode: "navigate" }))?.text()).toBe(INDEX);
  });

  it("answers 504 for any status but 200, partial content included", async () => {
    evictAll();
    for (const status of [206, 203, 404, 500]) {
      server["/index.html"] = { body: INDEX, status };
      expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    }
    expect(store()?.size ?? 0).toBe(0);
  });

  it("answers 504 for a redirected response, even with the right bytes", async () => {
    evictAll();
    server["/index.html"] = { body: INDEX, redirected: true };
    expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    expect(fetchMock.mock.calls[0]?.[1]?.redirect).toBe("error");
    expect(store()?.size ?? 0).toBe(0);
  });

  it("answers 504 for a response that is not same-origin basic", async () => {
    evictAll();
    for (const type of ["opaque", "opaqueredirect", "cors", "default", "error"] as const) {
      server["/index.html"] = { body: INDEX, type };
      expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
    }
    expect(store()?.size ?? 0).toBe(0);
  });

  it("never fetches a path that is not pinned", async () => {
    const want = files["/index.html"] ?? "";
    try {
      delete files["/index.html"];
      evictAll();
      expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
      expect(request("/unknown.js")).toBeNull();
      expect(fetchMock).not.toHaveBeenCalled();
      expect(store()?.size ?? 0).toBe(0);
    } finally {
      files["/index.html"] = want;
    }
  });

  it("never fetches for a pin that is not the canonical base64 of 48 bytes", async () => {
    const want = files["/index.html"] ?? "";
    try {
      evictAll();
      const hexForm = Buffer.from(want, "base64").toString("hex");
      const urlForm = want.replace(/\+/g, "-").replace(/\//g, "_");
      for (const bad of ["", "not base64!", want.slice(0, -4), `${want}AAAA`, ` ${want}`, `${want}\n`, hexForm, urlForm]) {
        if (bad === want) continue;
        files["/index.html"] = bad;
        expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
      }
      expect(fetchMock).not.toHaveBeenCalled();
    } finally {
      files["/index.html"] = want;
    }
  });

  it("compares the whole digest: a pin that differs in its last byte refuses the file", async () => {
    const want = files["/index.html"] ?? "";
    try {
      const bytes = Buffer.from(want, "base64");
      bytes[47] = (bytes[47] ?? 0) ^ 1;
      files["/index.html"] = bytes.toString("base64");
      evictAll();
      expect((await request("/", { mode: "navigate" }))?.status).toBe(504);
      expect(fetchMock).toHaveBeenCalledTimes(1);
      expect(store()?.size ?? 0).toBe(0);
    } finally {
      files["/index.html"] = want;
    }
  });

  it("shares one fetch between misses for the same file at the same time", async () => {
    evictAll();
    const answers = [
      request("/", { mode: "navigate" }),
      request("/send", { mode: "navigate" }),
      request("/assets/app.js"),
      request("/assets/app.js"),
    ];
    const texts = await Promise.all(answers.map(async (a) => (await a)?.text()));
    expect(texts).toEqual([INDEX, INDEX, APP, APP]);
    expect(fetchMock.mock.calls.map(([url]) => url).sort()).toEqual(["/assets/app.js", "/index.html"]);
    expect([...(store()?.keys() ?? [])].sort()).toEqual(["/assets/app.js", "/index.html"]);
  });

  it("shares a failed fetch too, and tries again on a later miss", async () => {
    evictAll();
    offline = true;
    const both = await Promise.all([request("/", { mode: "navigate" }), request("/", { mode: "navigate" })]);
    expect(both.map((r) => (r as Response).status)).toEqual([504, 504]);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    offline = false;
    expect(await (await request("/", { mode: "navigate" }))?.text()).toBe(INDEX);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("serves the checked bytes when the cache cannot be written, and repairs again next time", async () => {
    evictAll();
    putFails = true;
    expect(await (await request("/", { mode: "navigate" }))?.text()).toBe(INDEX);
    expect(store()?.size ?? 0).toBe(0);
    expect(await (await request("/", { mode: "navigate" }))?.text()).toBe(INDEX);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("repairs when the cache cannot be opened at all", async () => {
    const open = vi.spyOn(fakeCaches, "open").mockRejectedValue(new DOMException("gone", "UnknownError"));
    try {
      expect(await (await request("/", { mode: "navigate" }))?.text()).toBe(INDEX);
      expect(fetchMock).toHaveBeenCalledTimes(1);
    } finally {
      open.mockRestore();
    }
  });

  it("changes nothing about a new build: no install, no take-over, no other cache", async () => {
    evictAll();
    expect(await (await request("/", { mode: "navigate" }))?.text()).toBe(INDEX);
    expect(scope.skipWaiting).not.toHaveBeenCalled();
    expect(scope.registration.update).not.toHaveBeenCalled();
    expect([...stores.keys()]).toEqual(["build-b1"]);
  });
});

describe("messages", () => {
  it("answers build with the embedded build hash", async () => {
    expect(await message({ type: "build" })).toEqual([{ type: "build", hash: "b1" }]);
  });

  it("takes over only when the page asks", async () => {
    await message({ type: "activate" });
    expect(scope.skipWaiting).toHaveBeenCalledTimes(1);
  });

  it("checks the release files and answers signed, with the version, then looks for the update", async () => {
    serveRelease();
    expect(await message({ type: "check" })).toEqual([{ type: "release", status: "signed", version: "0.2.0", running: false }]);
    expect(fetchMock.mock.calls.map(([url]) => url).sort()).toEqual([
      "/build.json",
      "/release/SHA256SUMS",
      "/release/SHA256SUMS.k1.sig",
      "/release/SHA256SUMS.k2.sig",
      "/release/current.json",
      "/sw.js",
    ]);
    expect(scope.registration.update).toHaveBeenCalledTimes(1);
  });

  it("answers release without looking for the update", async () => {
    serveRelease();
    expect(await message({ type: "release" })).toEqual([{ type: "release", status: "signed", version: "0.2.0", running: false }]);
    expect(scope.registration.update).not.toHaveBeenCalled();
  });

  it("answers unsigned with one signature, without a version, and looks for no update", async () => {
    serveRelease();
    server["/release/SHA256SUMS.k2.sig"] = undefined;
    expect(await message({ type: "check" })).toEqual([{ type: "release", status: "unsigned", running: false }]);
    expect(scope.registration.update).not.toHaveBeenCalled();
  });

  it("answers unsigned when the served /sw.js is not the one listed", async () => {
    serveRelease();
    server["/sw.js"] = { body: "self.evil = 1" };
    expect(await message({ type: "check" })).toEqual([{ type: "release", status: "unsigned", running: false }]);
  });

  it("answers unsigned when the network fails", async () => {
    serveRelease();
    offline = true;
    expect(await message({ type: "check" })).toEqual([{ type: "release", status: "unsigned", running: false }]);
  });

  it("answers unsigned for a notice that is not the signed one, so its version and build are not believed", async () => {
    serveRelease();
    server["/release/current.json"] = { body: JSON.stringify({ version: "9.9.9", build: BUILD + 1 }) };
    expect(await message({ type: "check" })).toEqual([{ type: "release", status: "unsigned", running: false }]);
  });

  it("refuses a signed release older than the running build, and takes an equal or newer one", async () => {
    serveRelease();
    try {
      PIN.number = BUILD + 1;
      expect(await message({ type: "check" })).toEqual([{ type: "release", status: "unsigned", running: false }]);
      expect(scope.registration.update).not.toHaveBeenCalled();
      PIN.number = BUILD - 1;
      expect(await message({ type: "check" })).toEqual([{ type: "release", status: "signed", version: "0.2.0", running: false }]);
    } finally {
      PIN.number = BUILD;
    }
  });

  it("answers unsigned for a release whose sw.js is listed under another site's folder", async () => {
    serveRelease();
    server["/release/SHA256SUMS"] = { body: new Uint8Array(fixture("SHA256SUMS.website")) };
    server["/release/SHA256SUMS.k1.sig"] = { body: fixture("SHA256SUMS.website.k1.sig").toString() };
    server["/release/SHA256SUMS.k2.sig"] = { body: fixture("SHA256SUMS.website.k2.sig").toString() };
    expect(await message({ type: "check" })).toEqual([{ type: "release", status: "unsigned", running: false }]);
  });

  describe("whether the running build is the signed release", () => {
    const g1 = testSigner("g1");
    const g2 = testSigner("g2");
    const SW = "self.genuine = 1";
    const CURRENT = JSON.stringify({ version: "0.3.0", build: BUILD });
    const buildJson = (hash: string) => JSON.stringify({ hash, number: BUILD, files: PIN.files });

    /** A release signed by g1 and g2 whose sums list `sw`, current.json and `listed` as wallet/build.json; the
     * site serves `served` as /build.json and SW as /sw.js to the worker's fetch. */
    function signedSite(listed: string, served = listed): void {
      const sums = sumLine(SW, "wallet/sw.js") + sumLine(CURRENT, "wallet/release/current.json") + sumLine(listed, "wallet/build.json");
      server["/sw.js"] = { body: SW };
      server["/release/current.json"] = { body: CURRENT };
      server["/build.json"] = { body: served };
      server["/release/SHA256SUMS"] = { body: sums };
      server["/release/SHA256SUMS.g1.sig"] = { body: g1.sign(sums) };
      server["/release/SHA256SUMS.g2.sig"] = { body: g2.sign(sums) };
    }

    async function answer(): Promise<unknown> {
      const signers = PIN.signers;
      PIN.signers = [g1, g2].map(({ name, key }) => ({ name, key }));
      try {
        return (await message({ type: "check" }))[0];
      } finally {
        PIN.signers = signers;
      }
    }

    it("is answered true when the signed sums list the served build.json and it names this worker's build", async () => {
      signedSite(buildJson(PIN.build));
      expect(await answer()).toEqual({ type: "release", status: "signed", version: "0.3.0", running: true });
    });

    it("is answered false when the site serves a signed release of another build: this worker is not it", async () => {
      // What a server that sends the browser another worker than it shows the worker's fetch leads to: the
      // worker the browser installed (this one, build b1) finds the release signed, but not its own build.
      signedSite(buildJson("another-build"));
      expect(await answer()).toEqual({ type: "release", status: "signed", version: "0.3.0", running: false });
    });

    it("is answered false when the served build.json is not the listed one, or missing", async () => {
      signedSite(buildJson("another-build"), buildJson(PIN.build));
      expect(await answer()).toEqual({ type: "release", status: "signed", version: "0.3.0", running: false });
      signedSite(buildJson(PIN.build));
      server["/build.json"] = undefined;
      expect(await answer()).toEqual({ type: "release", status: "signed", version: "0.3.0", running: false });
    });

    it("is answered false when the release is not signed, even with this build listed", async () => {
      signedSite(buildJson(PIN.build));
      server["/release/SHA256SUMS.g2.sig"] = undefined;
      expect(await answer()).toEqual({ type: "release", status: "unsigned", running: false });
    });
  });

  it("ignores other messages", async () => {
    expect(await message({ type: "other" })).toEqual([]);
    expect(await message("check")).toEqual([]);
  });
});
