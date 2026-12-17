// The browser wallet's service worker, /sw.js (docs/WALLET.md, "Pinned builds"). vite/pinned-sw.ts builds
// this file into a classic script and replaces __LTR_PIN__ with the build's data: the SHA-384 of every file
// of the build, the build hash, and the release keys of contrib/release-signers.
//
// - Install fetches every file of the build, checks its SHA-384, and only then puts them all in the cache
//   `build-<hash>`, each with the headers the server sent (all but the encoding and length ones). One
//   mismatch or a missing file fails the install: the browser keeps the old worker, and the old build stays.
// - Fetch: a navigation gets the cached /index.html; a file of the build comes from that cache;
//   /api/* and everything else go to the network, never cached.
// - Repair: when a file of the build is missing from `build-<hash>` (a browser may delete Cache Storage
//   and keep the registration, for example under storage pressure), the worker fetches that file's own
//   path once more (`cache: "no-store"`, `redirect: "error"`, given up after REPAIR_TIMEOUT_MS) and reads
//   its body, up to REPAIR_MAX_BYTES (repair.ts). It serves those bytes, and puts them back in
//   `build-<hash>`, only if the response is a same-origin ("basic") 200 that was not redirected and the
//   SHA-384 of exactly those bytes equals the file's pin (all 48 bytes compared). In every other case
//   (network error, time-out, another status such as 206 or 404, a redirect, another response type, a body
//   over the cap, a digest that differs, a path that is not pinned or whose extension has no known
//   Content-Type, a pin that does not decode to 48 bytes) the answer stays a 504 and nothing is cached.
//   Why no unchecked byte is served: the one buffer read from the network is hashed, compared, and then
//   given to both the served and the cached Response (each copies it); nothing reads the network again
//   between the check and cache.put.
//   Headers: unlike install, a repaired file keeps NO header from the network. Its headers are built here:
//   the Content-Type of its extension and the wallet site's security headers, both fixed in repair.ts
//   (repair.test.ts holds them to the Caddy templates). So a server that later turns hostile cannot drop
//   the page's CSP or Integrity-Policy, or add a header, through a repair.
//   A file of another build (a newer release on the server) has another digest: 504, never a mixed
//   build. So if a newer release is already on the site when this worker's cache is gone, the page stays
//   closed (504) until every wallet tab and window is closed; the new build then starts, as for any
//   service-worker update. Misses for one path at the same time share one fetch. Repair never installs or
//   activates a worker and never changes the pin.
// - Updates: it never takes over by itself (no skipWaiting at install, no clients.claim). The page offers
//   a new build only after the release check ({type:"check"}) and switches to it on the user's tap
//   ({type:"activate"}); the browser also activates a waiting worker, with neither, once no tab or window
//   uses the old one.
//
// Messages from the page (an answer goes to the MessageChannel port sent with the message, else to the
// sender):
//   {type:"build"}    -> {type:"build", hash}
//   {type:"release"}  -> {type:"release", status, version?, running}: is the /sw.js the site serves now a
//                        signed release? (`status`, `version`: manifest.ts checkRelease). And is THIS worker's
//                        build that release? (`running`: true only when the signed sums also list
//                        wallet/build.json with the hash of the /build.json served now, and that file names
//                        PIN.build; manifest.ts runningIsListed). The first answer is only what the server
//                        shows this worker's fetches: it may send the browser's own fetch of /sw.js another
//                        script, so a worker that is waiting is never called signed by it. Workers of older
//                        releases answer without `running`, which the page reads as false. It fetches, never
//                        cached:
//                          /release/current.json            {"version": "…", "build": N}: listed in SHA256SUMS,
//                                                           so signed with it; N must not be below this
//                                                           worker's own number (manifest.ts)
//                          /release/SHA256SUMS              sha256sum lines; wallet/sw.js and
//                                                           wallet/release/current.json among them
//                          /release/SHA256SUMS.<name>.sig   one per embedded signer, <name> from
//                                                           contrib/release-signers (docs/RELEASE.md)
//                          /sw.js                           hashed with SHA-256
//                          /build.json                      hashed with SHA-256; its `hash` is compared with
//                                                           PIN.build
//   {type:"check"}    -> the same answer; when signed it also asks the browser to fetch /sw.js now
//                        (registration.update()), so a signed update waits for the user's tap.
//   {type:"activate"} -> skipWaiting(), on the waiting worker the page posts it to.

import { checkRelease, parseBuildJson, parseCurrent, type ReleaseStatus, runningIsListed } from "./manifest";
import { REPAIR_MAX_BYTES, repairHeaders } from "./repair";

/** What the build embeds (vite/pinned-sw.ts, `PinData`). */
interface Pin {
  /** URL path ("/assets/x.js") -> SHA-384, base64. */
  files: Record<string, string>;
  /** SHA-384 (hex) of the sorted "path hash" lines: the build's name. */
  build: string;
  /** The build's number, the commit's time in seconds (0 for a build that is not a release): the oldest signed release this worker accepts as an update. */
  number: number;
  /** The release keys: name (the .sig file's) and key line `ssh-ed25519 AAAA… name`. */
  signers: { name: string; key: string }[];
  /** The build's folder in the release's web/ folder: `wallet` (main) or `wallet-testnet`. */
  dir: string;
}

declare const __LTR_PIN__: Pin;

// The parts of the ServiceWorkerGlobalScope this file uses (the WebWorker lib is not in this project's
// tsconfig, whose DOM lib describes the page).
interface SwExtendableEvent extends Event {
  waitUntil(p: Promise<unknown>): void;
}
interface SwFetchEvent extends SwExtendableEvent {
  readonly request: { url: string; method: string; mode: string };
  respondWith(r: Promise<Response> | Response): void;
}
interface SwPort {
  postMessage(message: unknown): void;
}
interface SwMessageEvent extends SwExtendableEvent {
  readonly data: unknown;
  readonly ports: readonly SwPort[];
  readonly source: SwPort | null;
}
interface SwScope {
  readonly location: { origin: string };
  readonly registration: { update(): Promise<unknown> };
  skipWaiting(): Promise<void>;
  addEventListener(type: "install" | "activate", listener: (e: SwExtendableEvent) => void): void;
  addEventListener(type: "fetch", listener: (e: SwFetchEvent) => void): void;
  addEventListener(type: "message", listener: (e: SwMessageEvent) => void): void;
}
declare const self: SwScope;

export interface ReleaseAnswer {
  type: "release";
  /** The release the site serves now, as this worker's fetches see it. */
  status: ReleaseStatus;
  /** That release's version, when signed. */
  version?: string;
  /** Whether this worker's own build is that signed release. */
  running: boolean;
}

const PIN: Pin = __LTR_PIN__;
const CACHE = "build-" + PIN.build;
const INDEX = "/index.html";
/** Headers not kept with a cached copy: the body is stored decoded and whole. */
const DROPPED = new Set(["content-encoding", "content-length", "transfer-encoding"]);
/** How long a repair waits for the network, the body included, before it answers 504. */
export const REPAIR_TIMEOUT_MS = 30_000;
/** SHA-384: 48 bytes. */
const DIGEST_BYTES = 48;

function base64(buf: ArrayBuffer): string {
  return btoa(String.fromCharCode(...new Uint8Array(buf)));
}

function hex(buf: ArrayBuffer): string {
  return [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

async function install(): Promise<void> {
  const verified = await Promise.all(
    Object.entries(PIN.files).map(async ([path, want]) => {
      const res = await fetch(path, { cache: "no-store", credentials: "same-origin" });
      if (!res.ok) throw new Error(path);
      const body = await res.arrayBuffer();
      if (base64(await crypto.subtle.digest("SHA-384", body)) !== want) throw new Error(path);
      return [path, new Response(body, { status: 200, headers: keptHeaders(res.headers) })] as const;
    }),
  );
  const cache = await caches.open(CACHE);
  await Promise.all(verified.map(([path, res]) => cache.put(path, res)));
}

async function dropOldBuilds(): Promise<void> {
  for (const name of await caches.keys()) {
    if (name.startsWith("build-") && name !== CACHE) await caches.delete(name);
  }
}

/** The headers install keeps with a cached copy: the server's, but the encoding and length ones. (Repair
 * uses none of the server's: repairHeaders().) */
function keptHeaders(from: Headers): Headers {
  const headers = new Headers();
  from.forEach((value, name) => {
    if (!DROPPED.has(name)) headers.set(name, value);
  });
  return headers;
}

/** The pin of `path` as its 48 bytes, or null when the path is not pinned or its pin is not the
 * canonical base64 of 48 bytes. */
function pinnedDigest(path: string): Uint8Array | null {
  if (!Object.hasOwn(PIN.files, path)) return null;
  const want = PIN.files[path];
  if (typeof want !== "string") return null;
  let bytes: Uint8Array<ArrayBuffer>;
  try {
    bytes = Uint8Array.from(atob(want), (c) => c.charCodeAt(0));
  } catch {
    return null;
  }
  // atob also takes unpadded or spaced text: only the canonical form the build writes is a pin.
  if (bytes.length !== DIGEST_BYTES || base64(bytes.buffer) !== want) return null;
  return bytes;
}

/** Whether two digests are equal, every byte compared (no early exit). */
function sameDigest(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= (a[i] ?? 0) ^ (b[i] ?? 0);
  return diff === 0;
}

/** The whole body, or null past `max` bytes (reading stops there). */
async function bodyUpTo(res: Response, max: number): Promise<ArrayBuffer | null> {
  if (res.body === null) return new ArrayBuffer(0);
  const reader = res.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > max) {
      await reader.cancel().catch(() => undefined);
      return null;
    }
    chunks.push(value);
  }
  const out = new Uint8Array(size);
  let at = 0;
  for (const c of chunks) {
    out.set(c, at);
    at += c.byteLength;
  }
  return out.buffer;
}

/** A file of the build fetched again and checked against its pin. */
interface Repaired {
  /** The bytes that were hashed: the only bytes ever served or cached for this repair. */
  body: ArrayBuffer;
  /** Built by repairHeaders(), never taken from the network. */
  headers: Headers;
}

/** `path` from the network, or null unless its bytes are the pinned ones (sw.ts header, "Repair"). */
async function refetch(path: string): Promise<Repaired | null> {
  const want = pinnedDigest(path);
  const headers = repairHeaders(path);
  if (want === null || headers === null) return null;
  try {
    // The signal also ends a body that stalls: reading it then throws.
    const res = await fetch(path, {
      cache: "no-store",
      credentials: "same-origin",
      redirect: "error",
      signal: AbortSignal.timeout(REPAIR_TIMEOUT_MS),
    });
    if (res.status !== 200 || res.type !== "basic" || res.redirected) {
      await res.body?.cancel().catch(() => undefined);
      return null;
    }
    const body = await bodyUpTo(res, REPAIR_MAX_BYTES);
    if (body === null) return null;
    // crypto.subtle.digest reads a copy of `body`; `body` is never written after this point.
    if (!sameDigest(new Uint8Array(await crypto.subtle.digest("SHA-384", body)), want)) return null;
    // No header of the network's response is used (sw.ts header, "Headers").
    return { body, headers };
  } catch {
    return null;
  }
}

/** A Response of checked bytes. The constructor copies the body and the headers, so the shared
 * `Repaired` is never changed through a Response. */
function served(r: Repaired): Response {
  return new Response(r.body, { status: 200, headers: r.headers });
}

/** Repairs in progress, by path: misses for one path at the same time share one fetch. */
const repairs = new Map<string, Promise<Repaired | null>>();

async function repair(path: string): Promise<Response | null> {
  let job = repairs.get(path);
  if (job === undefined) {
    job = (async () => {
      const r = await refetch(path);
      if (r !== null) {
        // The cache is a convenience: when it cannot be written (storage full), the checked bytes are
        // still served, and the next miss repairs again.
        try {
          await (await caches.open(CACHE)).put(path, served(r));
        } catch {
          // nothing cached
        }
      }
      return r;
    })().finally(() => repairs.delete(path));
    repairs.set(path, job);
  }
  const r = await job;
  return r === null ? null : served(r);
}

async function fromCache(path: string): Promise<Response> {
  const hit = await caches
    .open(CACHE)
    .then((c) => c.match(path))
    .catch(() => undefined);
  if (hit !== undefined) return hit;
  // Never bytes nobody checked: the network's copy only if it is the pinned one, else a 504.
  return (await repair(path)) ?? new Response(null, { status: 504 });
}

/** The answer for a request, or null to leave it to the network. */
function route(req: SwFetchEvent["request"]): Promise<Response> | null {
  if (req.method !== "GET") return null;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return null;
  if (url.pathname === "/api" || url.pathname.startsWith("/api/")) return null;
  if (req.mode === "navigate") return fromCache(INDEX);
  if (Object.hasOwn(PIN.files, url.pathname)) return fromCache(url.pathname);
  return null;
}

async function get(path: string, init: RequestInit = {}): Promise<Response | null> {
  try {
    const res = await fetch(path, { cache: "no-store", credentials: "same-origin", ...init });
    return res.ok ? res : null;
  } catch {
    return null;
  }
}

async function bytesOf(path: string, init?: RequestInit): Promise<Uint8Array<ArrayBuffer> | null> {
  const res = await get(path, init);
  return res === null ? null : new Uint8Array(await res.arrayBuffer());
}

async function textOf(path: string): Promise<string | null> {
  const res = await get(path);
  return res === null ? null : res.text();
}

async function release(): Promise<ReleaseAnswer> {
  const keys = PIN.signers.map((s) => s.key);
  if (keys.length === 0) return { type: "release", status: "no-keys", running: false };
  const [sums, sw, current, buildJson, ...sigs] = await Promise.all([
    bytesOf("/release/SHA256SUMS"),
    // The header the browser sends when it fetches a worker's script, so an honest server answers as it
    // would the browser's own update check (a hostile one may still tell the two apart: `running`).
    bytesOf("/sw.js", { headers: { "Service-Worker": "script" } }),
    bytesOf("/release/current.json"),
    bytesOf("/build.json"),
    ...PIN.signers.map((s) => textOf(`/release/SHA256SUMS.${s.name}.sig`)),
  ]);
  const notice = current === null ? null : parseCurrent(current);
  const status = await checkRelease({
    sums: sums ?? new Uint8Array(0),
    sigs: sigs.filter((s): s is string => typeof s === "string"),
    keys,
    swHash: sw === null ? "" : hex(await crypto.subtle.digest("SHA-256", sw)),
    currentHash: current === null ? "" : hex(await crypto.subtle.digest("SHA-256", current)),
    build: notice?.build ?? null,
    minBuild: PIN.number,
    dir: PIN.dir,
  });
  const running =
    status === "signed" &&
    sums !== null &&
    buildJson !== null &&
    runningIsListed({
      sums,
      buildJsonHash: hex(await crypto.subtle.digest("SHA-256", buildJson)),
      buildJsonBuild: parseBuildJson(buildJson),
      build: PIN.build,
      dir: PIN.dir,
    });
  return status === "signed" && notice?.version !== undefined
    ? { type: "release", status, version: notice.version, running }
    : { type: "release", status, running };
}

/** One check at a time: messages that arrive during a check share its answer. */
let pending: Promise<ReleaseAnswer> | null = null;

async function answerRelease(update: boolean): Promise<ReleaseAnswer> {
  pending ??= release()
    .catch((): ReleaseAnswer => ({ type: "release", status: "unsigned", running: false }))
    .finally(() => {
      pending = null;
    });
  const answer = await pending;
  if (update && answer.status === "signed") await self.registration.update().catch(() => undefined);
  return answer;
}

self.addEventListener("install", (e) => {
  e.waitUntil(install());
});

self.addEventListener("activate", (e) => {
  e.waitUntil(dropOldBuilds());
});

self.addEventListener("fetch", (e) => {
  const answer = route(e.request);
  if (answer !== null) e.respondWith(answer);
});

self.addEventListener("message", (e) => {
  const type = typeof e.data === "object" && e.data !== null ? (e.data as { type?: unknown }).type : undefined;
  const to = e.ports[0] ?? e.source;
  const reply = (m: unknown) => to?.postMessage(m);
  if (type === "build") reply({ type: "build", hash: PIN.build });
  else if (type === "activate") e.waitUntil(self.skipWaiting());
  else if (type === "release" || type === "check") e.waitUntil(answerRelease(type === "check").then(reply));
});
