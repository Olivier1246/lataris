// Is the build this site serves now a signed release? The wallet's own SHA256SUMS (sha256sum format, the
// release's SHA256SUMS.wallet: names are paths in the release's web/ folder, so every one starts with
// wallet/) must carry SSH signatures (namespace lataris-release) by at least two distinct keys built into
// the service worker, and list
//   wallet/sw.js               with the SHA-256 of the /sw.js the site serves now (that name only: not a
//                              sw.js of another site or of an older folder), and
//   wallet/release/current.json  with the SHA-256 of the /release/current.json served now, whose "build" is
//                              then a signed number: a build older than the one running is refused, so a
//                              server cannot offer an old signed release (and its known bugs) as an update.
// The worker's script holds the SHA-384 of every other file of its build, so signing /sw.js signs them
// all. docs/RELEASE.md ("The browser wallet") describes the files; sw.ts fetches them.
//
// That answer is about the release the site serves now, as the worker's own fetches see it: a server may
// send the browser's update check another /sw.js than the one it shows the worker. Whether the build that
// RUNS is a signed release is a second question (runningIsListed): the signed sums must list
// wallet/build.json with the SHA-256 of the /build.json served now, and that file must name the running
// worker's own build hash, which its script embeds.

import { assertEd25519, keyBlob, Unsupported, verifySshsig } from "./sshsig";

/**
 * - `signed`: two distinct embedded keys signed SHA256SUMS, and it lists the served /sw.js.
 * - `unsigned`: anything less (or the release files could not be fetched).
 * - `no-keys`: the build embeds no release key (none exist yet).
 * - `unsupported`: this browser's WebCrypto has no Ed25519, so nothing can be checked.
 */
export type ReleaseStatus = "signed" | "unsigned" | "no-keys" | "unsupported";

export const RELEASE_NAMESPACE = "lataris-release";
/** Distinct keys a release needs (docs/RELEASE.md: `--verify` asks the same). */
export const MIN_SIGNERS = 2;
/** The main network's build's folder in the release's web/ folder; the testnet's is `wallet-testnet`. */
export const MAIN_DIR = "wallet";
/** The service worker's name in SHA256SUMS: its path in the release's web/ folder (main's build). */
export const SW_NAME = `${MAIN_DIR}/sw.js`;
/** The signed notice's name in SHA256SUMS (main's build). */
export const CURRENT_NAME = `${MAIN_DIR}/release/current.json`;
const VERSION = /^[0-9A-Za-z.+-]{1,40}$/;

export interface SumsLine {
  /** SHA-256, lower-case hex. */
  hash: string;
  name: string;
}

/** The lines of a sha256sum file (`<hex>  name`, or `<hex> *name` in binary mode); other lines are skipped. */
export function parseSums(text: string): SumsLine[] {
  return text.split(/\r?\n/).flatMap((line) => {
    const m = /^([0-9a-fA-F]{64}) [ *](.+)$/.exec(line);
    return m?.[1] && m[2] ? [{ hash: m[1].toLowerCase(), name: m[2] }] : [];
  });
}

export interface Current {
  /** The release's version, when it is a plain token. */
  version?: string;
  /** The build number: whole seconds of the commit's time (vite/pinned-sw.ts), a safe integer above 0. */
  build: number;
}

/** /release/current.json: `{"version": "…", "build": N}`; null when it has no usable build number. */
export function parseCurrent(bytes: Uint8Array): Current | null {
  try {
    const doc: unknown = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    if (typeof doc !== "object" || doc === null) return null;
    const { build, version } = doc as { build?: unknown; version?: unknown };
    if (typeof build !== "number" || !Number.isSafeInteger(build) || build < 1) return null;
    return typeof version === "string" && VERSION.test(version) ? { version, build } : { build };
  } catch {
    return null;
  }
}

export interface ReleaseInput {
  /** SHA256SUMS, the exact bytes served. */
  sums: Uint8Array;
  /** The armored signatures fetched (SHA256SUMS.<name>.sig). */
  sigs: string[];
  /** The embedded release keys (`ssh-ed25519 AAAA… name`). */
  keys: string[];
  /** SHA-256 (hex) of the /sw.js the site serves now. */
  swHash: string;
  /** SHA-256 (hex) of the /release/current.json the site serves now ("" when there is none). */
  currentHash: string;
  /** Its build number (parseCurrent), null when there is none. */
  build: number | null;
  /** The running build's own number: nothing older is signed. */
  minBuild: number;
  /** The build's folder in the release's web/ folder (`wallet`, or `wallet-testnet`): its names' prefix. */
  dir?: string;
}

export async function checkRelease(input: ReleaseInput): Promise<ReleaseStatus> {
  const { sums, sigs, keys, swHash, currentHash, build, minBuild } = input;
  const dir = input.dir ?? MAIN_DIR;
  if (keys.length === 0) return "no-keys";
  const signers = new Set<string>();
  try {
    await assertEd25519(keys);
    for (const sig of sigs) {
      const line = await verifySshsig(sig, sums, RELEASE_NAMESPACE, keys);
      const blob = line === null ? null : keyBlob(line);
      // The key itself, not its line: one key listed under two names counts once.
      if (blob !== null) signers.add(blob.join());
    }
  } catch (e) {
    if (e instanceof Unsupported) return "unsupported";
    throw e;
  }
  if (signers.size < MIN_SIGNERS) return "unsigned";
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(sums);
  } catch {
    return "unsigned";
  }
  const lines = parseSums(text);
  const listed = (name: string, hash: string) => hash !== "" && lines.some((l) => l.hash === hash.toLowerCase() && l.name === name);
  if (!listed(`${dir}/sw.js`, swHash) || !listed(`${dir}/release/current.json`, currentHash)) return "unsigned";
  return build !== null && build >= minBuild ? "signed" : "unsigned";
}

/** What {@link runningIsListed} weighs. */
export interface RunningInput {
  /** SHA256SUMS, the exact bytes served; its signatures already checked ({@link checkRelease} said "signed"). */
  sums: Uint8Array;
  /** SHA-256 (hex) of the /build.json the site serves now ("" when there is none). */
  buildJsonHash: string;
  /** Its `hash`, the build's name (SHA-384, hex); null when it has none. */
  buildJsonBuild: string | null;
  /** The running worker's own build hash (its embedded pin). */
  build: string;
  /** The build's folder in the release's web/ folder (`wallet`, or `wallet-testnet`). */
  dir?: string;
}

/** /build.json's `hash` (vite/pinned-sw.ts writes `{hash, number, files}`); null when it has none. */
export function parseBuildJson(bytes: Uint8Array): string | null {
  try {
    const doc: unknown = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    if (typeof doc !== "object" || doc === null) return null;
    const { hash } = doc as { hash?: unknown };
    // Compared with the running worker's own hash only, so any other string simply never matches.
    return typeof hash === "string" && hash !== "" ? hash : null;
  } catch {
    return null;
  }
}

/**
 * Whether the RUNNING build is the signed release: the signed sums list `<dir>/build.json` with the hash of
 * the /build.json served now, and that file names the running worker's build. Only to be asked once
 * {@link checkRelease} answered "signed" for the same sums.
 */
export function runningIsListed(input: RunningInput): boolean {
  const dir = input.dir ?? MAIN_DIR;
  if (input.buildJsonHash === "" || input.buildJsonBuild === null || input.buildJsonBuild !== input.build) return false;
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(input.sums);
  } catch {
    return false;
  }
  const want = input.buildJsonHash.toLowerCase();
  return parseSums(text).some((l) => l.name === `${dir}/build.json` && l.hash === want);
}
