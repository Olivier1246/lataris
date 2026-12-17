// The release check on a site that shows the worker's check one /sw.js and gives the browser another (finding
// V-1). The test runs a site of its own (server.mjs, its LTR_SITE_OTHER_SW mode) from a copy of dist-browser whose
// worker embeds two release keys made here (e2e-browser/sshsign.ts), with a release signed by both: current.json,
// SHA256SUMS listing <folder>/sw.js, <folder>/release/current.json and <folder>/build.json, and the two signatures.
// The other worker is the same script with another build hash: it installs (its files are the build's) but is not
// the signed build. No text may call it signed: not the About plate while it runs, not the update while it waits.

import { type ChildProcess, spawn } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { type Browser, expect, type Page, test } from "@playwright/test";
import { createWallet, freePort, loadState, nav, newVisitor, REPO, unlock, waitFor } from "./harness";
import { sumLine, testSigner } from "./sshsign";

const s = loadState();
const VERSION = "0.1.1";
const SIGNED_BUILD = "This build is a signed release.";
const SITE_SIGNED = `The release this site serves is signed: version ${VERSION}.`;

let site: ChildProcess | null = null;
let origin = "";
let ctl = "";
let dir = "";

/** The build's worker with the release keys replaced by `keys` (the bundler writes strings in " or ` quotes). */
function withKeys(sw: string, keys: { name: string; key: string }[]): string {
  const real = [...sw.matchAll(/(["`])(ssh-ed25519 [A-Za-z0-9+/=]+ ([A-Za-z0-9._-]+))\1/g)];
  expect(real.length, "the built worker embeds the release keys").toBeGreaterThanOrEqual(2);
  let out = sw;
  real.forEach((m, i) => {
    const k = keys[i % keys.length]!;
    const q = m[1]!;
    out = out.split(`${q}${m[2]}${q}`).join(`${q}${k.key}${q}`).split(`${q}${m[3]}${q}`).join(`${q}${k.name}${q}`);
  });
  return out;
}

test.beforeAll(async () => {
  const dist = path.join(REPO, "apps", "wallet-web", "dist-browser");
  dir = mkdtempSync(path.join(tmpdir(), "ltr-release-e2e-"));
  const root = path.join(dir, "site");
  cpSync(dist, root, { recursive: true });
  const g1 = testSigner("g1");
  const g2 = testSigner("g2");
  const sw = withKeys(readFileSync(path.join(root, "sw.js"), "utf8"), [g1, g2]);
  writeFileSync(path.join(root, "sw.js"), sw);
  const { hash: build, number } = JSON.parse(readFileSync(path.join(root, "build.json"), "utf8")) as { hash: string; number: number };
  expect(sw.split(build).length - 1, "the worker embeds its build hash once").toBe(1);
  // The other worker: the same files (so it installs), another build hash (so it is not the signed build).
  const other = sw.replace(build, "0".repeat(96));
  writeFileSync(path.join(dir, "other-sw.js"), other);
  mkdirSync(path.join(root, "release"), { recursive: true });
  // The running build's own number or later: an older signed release is never an update.
  const current = `${JSON.stringify({ version: VERSION, build: Math.max(1, number) })}\n`;
  writeFileSync(path.join(root, "release", "current.json"), current);
  // The build's folder in the release's web/ folder (wallet, or wallet-testnet for this regtest build): its names' prefix.
  const folder = /dir:\s*["`]([a-z-]+)["`]/.exec(sw)?.[1];
  expect(folder, "the worker names its release folder").toBeTruthy();
  const sums =
    sumLine(sw, `${folder}/sw.js`) +
    sumLine(current, `${folder}/release/current.json`) +
    sumLine(readFileSync(path.join(root, "build.json")), `${folder}/build.json`);
  writeFileSync(path.join(root, "release", "SHA256SUMS"), sums);
  for (const g of [g1, g2]) writeFileSync(path.join(root, "release", `SHA256SUMS.${g.name}.sig`), g.sign(sums));

  const [port, ctlPort] = await Promise.all([freePort(), freePort()]);
  const explorerPort = new URL(s.explorer).port;
  origin = `http://127.0.0.1:${port}`;
  ctl = `http://127.0.0.1:${ctlPort}`;
  site = spawn(process.execPath, [path.join(REPO, "apps", "wallet-web", "e2e-browser", "server.mjs"), String(port), root, explorerPort, String(ctlPort)], {
    stdio: "ignore",
    env: { ...process.env, LTR_SITE_OTHER_SW: path.join(dir, "other-sw.js") },
  });
  await waitFor("the release test's site", 30_000, async () => ((await fetch(`${origin}/`).catch(() => null))?.ok ? true : undefined));
});

test.afterAll(() => {
  if (site?.pid) process.kill(site.pid);
  if (dir) rmSync(dir, { recursive: true, force: true });
});

async function otherWorker(on: boolean): Promise<void> {
  const r = await fetch(`${ctl}/other-sw/${on ? "on" : "off"}`, { method: "POST" });
  expect(r.ok).toBe(true);
}

/** A wallet in a fresh browser context, once a worker is active. */
async function walletPage(browser: Browser): Promise<Page> {
  await newVisitor(s);
  const context = await browser.newContext({ baseURL: origin });
  const page = await context.newPage();
  await page.goto("/");
  await page.waitForFunction(async () => (await navigator.serviceWorker.getRegistration("/"))?.active?.state === "activated", null, { timeout: 60_000 });
  await createWallet(page);
  return page;
}

/** The page's text, once the About plate's check has answered (this site's release is signed, so it says one of the two). */
async function answered(page: Page): Promise<string> {
  await expect(page.getByText(SIGNED_BUILD).or(page.getByText(SITE_SIGNED))).toBeVisible({ timeout: 60_000 });
  return (await page.locator("main").innerText()).replace(/\s+/g, " ");
}

/** Settings, through the app's own navigation (a page loaded afresh asks for the password first). */
async function about(page: Page): Promise<string> {
  const locked = page.getByRole("heading", { level: 1, name: "Unlock your wallet" });
  const settings = nav(page, "Settings");
  await expect(locked.or(settings)).toBeVisible({ timeout: 60_000 });
  if (await locked.isVisible()) {
    await unlock(page);
    await expect(settings).toBeVisible({ timeout: 60_000 });
  }
  await settings.click();
  return answered(page);
}

test.describe("the release check against a site that shows the check another worker", () => {
  test("the build this site serves, running, is a signed release", async ({ browser }) => {
    await otherWorker(false);
    const page = await walletPage(browser);
    const text = await about(page);
    expect(text).toContain(SIGNED_BUILD);
    await page.context().close();
  });

  test("a worker the browser got instead of the signed one is never called signed", async ({ browser }) => {
    await otherWorker(true);
    try {
      const page = await walletPage(browser);
      const text = await about(page);
      expect(text).not.toContain(SIGNED_BUILD);
      expect(text).toContain(SITE_SIGNED);
      await page.context().close();
    } finally {
      await otherWorker(false);
    }
  });

  test("a waiting update is never called signed, and once it runs, it is not either", async ({ browser }) => {
    await otherWorker(false);
    const page = await walletPage(browser);
    expect(await about(page)).toContain(SIGNED_BUILD);
    // The browser's next fetch of /sw.js gets the other worker: the About plate's check asks the browser to look.
    await otherWorker(true);
    try {
      const update = page.getByRole("button", { name: "Update", exact: true });
      // Each visit's check asks the browser to look for a new worker; the plate offers it once it waits.
      for (let i = 0; i < 6 && !(await update.isVisible()); i++) {
        await page.reload();
        await about(page);
        await update.waitFor({ timeout: 10_000 }).catch(() => undefined);
      }
      await expect(update).toBeVisible();
      const waiting = await answered(page);
      expect(waiting).not.toContain("Update (signed)");
      expect(waiting).toContain(SIGNED_BUILD); // still true of the build that runs
      const reloaded = page.waitForEvent("load", { timeout: 60_000 });
      await update.click();
      await reloaded;
      const after = await about(page);
      expect(after).not.toContain(SIGNED_BUILD);
      expect(after).toContain(SITE_SIGNED);
      await page.context().close();
    } finally {
      await otherWorker(false);
    }
  });
});
