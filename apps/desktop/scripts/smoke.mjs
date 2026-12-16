#!/usr/bin/env node
// Smoke test of the packaged desktop app on Windows and macOS (.github/workflows/check.yml, jobs
// windows-smoke and macos-smoke; scripts/desktop_smoke.sh does the same for the Linux installers):
//
//   node apps/desktop/scripts/smoke.mjs --installer Lataris_<v>_x64-setup.exe [--miner-zip ZIP] [--out DIR]   (Windows)
//   node apps/desktop/scripts/smoke.mjs --app path/to/Lataris.app [--out DIR]               (macOS)
//
// 1. Windows: the installer runs silently (/S), per user: the app in %LOCALAPPDATA%\Programs\Lataris
//    with WebView2Loader.dll beside it, the programs in bin\ (no miner), an uninstall entry under HKCU only,
//    lataris: links registered to it under HKCU\Software\Classes. macOS: the .app's Info.plist declares
//    lataris: links and its bin/ holds the CPU miner.
// 2. macOS: a regtest settings.json in the app's config folder (so the first-run screen is skipped), then
//    the .app starts through `open`. Windows: no settings file at all, so the app opens on its first-run screen,
//    and the test goes through it as a person does (over CDP): the data folder line shows the default,
//    %LOCALAPPDATA%\Lataris Desktop, with the node and wallet folders under it as the hint spells them; Regtest
//    is chosen under "Developer" and Start pressed, and the node must come up in that default folder. The app
//    is closed, its settings and that folder removed, and it starts again on the first-run screen: now a path
//    is typed behind "Type a path instead" (a C:\... style path in the test's folder), Start is pressed, and
//    the rest of the test runs against that folder. The app starts: on Windows the installed lataris-desktop.exe, with WebView2's remote debugging port open
//    (WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS, and the machine policy key of the same name: WebView2 ignores
//    every WEBVIEW2_* variable when the app runs elevated, as it does on a GitHub runner, and honours HKLM);
//    on macOS the .app through `open`, as a user opens it.
// 3. latarisd and ltr-walletd run from the app's own bin folder; the node answers on 127.0.0.1:47572 and
//    the wallet service serves the web wallet on 127.0.0.1:47574 (regtest's ports for the app).
// 4. One payment with the bundled ltr-wallet-cli: create a wallet, mine 101 blocks to it over the node's
//    RPC (its cookie), unlock, send 12.5 LTR, mine one more block, see it confirmed.
// 5. Windows: Playwright connects over the debugging port (connectOverCDP): the wallet window shows the
//    Overview of the new wallet on regtest with a balance; screenshots go to DIR.
// 6. The app is closed as a user closes it (Windows: WM_CLOSE to its main window, which is what the close
//    button sends; macOS: Quit), and the app, latarisd and ltr-walletd are gone within a minute. When they
//    are not, the log prints the process tree, the app's windows and the app's own log.
// 5b. Windows, with --miner-zip (lataris-miner-<v>-x86_64-pc-windows-gnu.zip, which the installer's build
//    took the SHA-256 of): the app is given the miner as a person gives it, through the same path as the
//    mining card's "Choose ltr-miner.exe" (the accept_miner command, which the file dialog's answer also
//    goes through). A file that is not that miner (the installed ltr-wallet-cli.exe) is refused and nothing
//    is copied; the miner of the zip is accepted and copied into bin\ byte for byte (its SHA-256 equals the
//    zip's). Then that copy mines on regtest to the wallet's address until the node has one more block.
//    (The card itself does not offer mining on regtest.) Without the option the installation still has no
//    miner in bin\.
// 5c. Windows, with --miner-zip: the same ltr-miner.exe opened as File Explorer opens it (no arguments, a console
//    window of its own: PowerShell's Start-Process without -NoNewWindow). Its guided start finds the app's node
//    from the app's settings.json, takes the address typed into the window (here its standard input), and mines
//    until the node has one more block; the window does not just close.
// 6b. Windows: latarisd.exe taken away, as antivirus software does: the app opens, says the program is blocked and
//    names the file; with the file back, Restart starts the node.
// 6c. Windows: WebView2 is given a file where it needs a folder, and never answers: after a minute a message box
//    titled Lataris says so and the reason is in lataris-desktop-startup.log; the app ends when the box is closed.
// 7. Windows: the uninstaller runs silently and leaves neither the files, the uninstall entry nor the lataris:
//    link handler.
//
// Exit status 0 when every step passed. Playwright comes from the workspace (apps/wallet-web's
// @playwright/test, `pnpm install --frozen-lockfile` first); no browser is downloaded.

import { execFileSync, spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { findCdp } from "./cdp.mjs";
import {
  CDP_PORT,
  IDENTIFIER,
  NODE_PORT,
  PASSWORD,
  WALLET_PORT,
  addressOf,
  createSmoke,
  json,
  readable,
  rpc,
  sha256,
  waitFor,
} from "./smoke-lib.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../../..");

const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};
const installer = opt("--installer");
const minerZip = opt("--miner-zip");
const appBundle = opt("--app");
const out = path.resolve(opt("--out") ?? path.join(os.tmpdir(), "lataris-smoke"));
if (Boolean(installer) === Boolean(appBundle)) {
  console.error("usage: smoke.mjs --installer <setup.exe> [--miner-zip <zip>] | --app <Lataris.app> [--out DIR]");
  process.exit(2);
}
const windows = Boolean(installer);
if (minerZip && !windows) {
  console.error("smoke.mjs: --miner-zip is for --installer (Windows)");
  process.exit(2);
}
if (windows !== (process.platform === "win32") || (!windows && process.platform !== "darwin")) {
  console.error("smoke.mjs: --installer runs on Windows, --app on macOS");
  process.exit(2);
}

// This test replaces the app's settings and data folder (and, on Windows, the installed app itself): on a
// person's own machine that would delete their real wallet folder. It runs on CI's throwaway machines only.
if (!process.env.CI) {
  console.error("smoke.mjs: refusing to run outside CI: it deletes the app's settings.json and its default data folder (the wallet is in it). Set CI=1 on a machine you can wipe.");
  process.exit(2);
}

fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
const datadir = path.join(out, "data");

// The helpers both smoke tests use (smoke-lib.mjs), bound to this run's folders.
const {
  pass,
  fail,
  failures,
  instdir,
  binDir,
  exe,
  running,
  setBrowserPolicy,
  clearBrowserPolicy,
  diagnose,
  nodeCookie,
  walletDir,
  cli,
  unpackMiner,
  chooseMiner,
  startGuided,
  stopGuided,
  startWindowsApp,
  connectMainWindow,
  closeApp,
} = createSmoke({ out, datadir, windows, appBundle });
const uninstallKey = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Lataris";
// lataris: links: the installer registers the scheme for the user (and removes it on uninstall), the .app
// declares it in Info.plist (tauri.conf.json, plugins.deep-link).
const linkKey = "HKCU\\Software\\Classes\\lataris\\shell\\open\\command";

/**
 * 5b: the miner of the zip goes through the app's accept path, then mines on regtest. `pages` lists the
 * app's WebView2 pages over CDP, `address` is where the block's reward goes.
 */
async function minerStep(pages, address) {
  const downloaded = unpackMiner(minerZip);
  const want = sha256(downloaded);
  const installed = path.join(binDir, "ltr-miner.exe");
  if (fs.existsSync(installed)) throw new Error("ltr-miner.exe is in the installation before it was chosen");

  // The app's own window (the wallet's is another window, and the app's commands answer only the main one).
  const main = await waitFor("the app's main window", 60_000, () => pages().find((p) => /^https?:\/\/tauri\.localhost|^tauri:/.test(p.url())));
  const choose = (file) => chooseMiner(main, file);

  const wrong = await choose(path.join(binDir, "ltr-wallet-cli.exe"));
  if (wrong === "wrong_file" && !fs.existsSync(installed)) pass("a file that is not the miner is refused (wrong_file) and nothing is copied");
  else fail(`a wrong file: the app answered ${JSON.stringify(wrong)}, ltr-miner.exe ${fs.existsSync(installed) ? "was copied" : "was not copied"}`);

  const accepted = await choose(downloaded);
  if (accepted === "ready" && fs.existsSync(installed) && sha256(installed) === want)
    pass(`the miner of the zip is accepted and copied to ${installed} (SHA-256 ${want})`);
  else throw new Error(`the miner of the zip: the app answered ${JSON.stringify(accepted)}; copy ${fs.existsSync(installed) ? sha256(installed) : "missing"}, zip ${want}`);
  if (fs.existsSync(`${installed}.part`)) fail("a .part file is left beside the copied miner");

  // Mine on regtest with the accepted copy: the node's cookie is in the data folder, and the app's node listens on
  // its own port (NODE_PORT), not regtest's default, which is the one ltr-miner would try. Bounded: 4 minutes.
  const before = await rpc(NODE_PORT, nodeCookie, "getblockcount");
  const minerLog = path.join(out, "miner.log");
  const fd = fs.openSync(minerLog, "w");
  const miner = spawn(installed, ["--network", "regtest", "--node-url", `http://127.0.0.1:${NODE_PORT}`, "--address", address, "--datadir", datadir, "--mode", "light", "--threads", "1", "--blocks", "1"], {
    stdio: ["ignore", fd, fd],
  });
  const exitCode = await new Promise((resolve) => {
    const timer = setTimeout(() => {
      spawnSync("taskkill", ["/PID", String(miner.pid), "/T", "/F"]);
      resolve("timed out after 240 s");
    }, 240_000);
    miner.on("exit", (code) => {
      clearTimeout(timer);
      resolve(code);
    });
    miner.on("error", (e) => {
      clearTimeout(timer);
      resolve(`could not start: ${e.message}`);
    });
  });
  fs.closeSync(fd);
  const text = fs.existsSync(minerLog) ? fs.readFileSync(minerLog, "utf8") : "";
  const after = await rpc(NODE_PORT, nodeCookie, "getblockcount");
  if (exitCode === 0 && after > before && /accepted/i.test(text)) pass(`the accepted ltr-miner.exe mined a regtest block (height ${before} to ${after}): ${text.split(/\r?\n/).filter((l) => /accepted/i.test(l)).slice(-1)[0]?.trim()}`);
  else {
    console.log(`miner output:\n${text.split(/\r?\n/).slice(-30).join("\n")}`);
    fail(`the accepted ltr-miner.exe did not mine a block: ${exitCode}, height ${before} to ${after}`);
  }
  await guidedStep(installed, address);
}

/**
 * 5c: `miner` opened as File Explorer opens it: no arguments and a console window of its own (Start-Process without
 * -NoNewWindow), the address typed into it (its standard input, from a file). It must find the app's node and mine a
 * block to `address`. Bounded: 4 minutes.
 */
async function guidedStep(miner, address) {
  const before = await rpc(NODE_PORT, nodeCookie, "getblockcount");
  const guided = startGuided(miner, address);
  let after = before;
  try {
    after = await waitFor("a block mined by the guided start", 240_000, async () => {
      const h = await rpc(NODE_PORT, nodeCookie, "getblockcount");
      return h > before ? h : false;
    });
  } catch (e) {
    console.log(e.message);
  }
  await stopGuided(guided.pid);
  const text = guided.text();
  const found = /Found the Lataris desktop app's node on the regtest network/.test(text);
  if (after > before && found && /Mining to /.test(text)) {
    pass(`opened as File Explorer opens it, ltr-miner.exe found the app's node, took the address and mined a block (height ${before} to ${after})`);
  } else {
    console.log(`guided start's window:\n${text.split(/\r?\n/).slice(-40).join("\n")}`);
    fail(`ltr-miner.exe opened as File Explorer opens it: ${found ? "found the app's node" : "did not find the app's node"}, height ${before} to ${after}`);
  }
}

/** 6b: the node's program gone from the installation, then back. */
async function blockedStep() {
  const node = path.join(binDir, "latarisd.exe");
  const aside = path.join(out, "latarisd.exe.aside");
  fs.copyFileSync(node, aside);
  fs.rmSync(node);
  startWindowsApp("w", "app-blocked.log");
  const pid = await waitFor("the app's process", 60_000, () => running("lataris-desktop")[0]?.[0]);
  const { browser, main } = await connectMainWindow();
  const status = () => main.evaluate(() => window.__TAURI_INTERNALS__.invoke("status"));
  const problem = await waitFor("the app's problem", 60_000, async () => (await status()).problem ?? false);
  const advice = await main.locator(".error-detail").first().innerText();
  if (problem.kind === "blocked" && problem.message.includes(node) && /Protection history/.test(advice)) pass(`latarisd.exe taken away: the app says "${problem.message}" and "${advice}"`);
  else fail(`latarisd.exe taken away: the app's problem is ${JSON.stringify(problem)}, its advice "${advice}"`);
  await main.screenshot({ path: path.join(out, "blocked.png") }).catch(() => {});
  fs.copyFileSync(aside, node);
  await main.getByRole("button", { name: "Restart", exact: true }).first().click();
  await waitFor("the node after Restart", 180_000, () => fs.existsSync(nodeCookie) && running("latarisd").length > 0 && rpc(NODE_PORT, nodeCookie, "getblockcount").then((h) => h > 0));
  pass("latarisd.exe back: Restart starts the node");
  await browser.close().catch(() => {});
  await closeApp(pid);
}

/** 6c: no window can be created. WEBVIEW2_USER_DATA_FOLDER is WebView2's own setting and wins over the app's. */
async function noWindowStep() {
  const notAFolder = path.join(out, "not-a-folder");
  fs.writeFileSync(notAFolder, "");
  const log = path.join(process.env.LOCALAPPDATA, "Lataris Desktop", "logs", "lataris-desktop-startup.log");
  fs.rmSync(log, { force: true });
  const child = spawn(path.join(instdir, "lataris-desktop.exe"), [], { stdio: "ignore", env: { ...process.env, WEBVIEW2_USER_DATA_FOLDER: notAFolder } });
  let ended = null;
  child.on("exit", (code) => (ended = code ?? "a signal"));
  const ps1 = (...a) => spawnSync("powershell.exe", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", path.join(here, "windows.ps1"), "-ProcessId", String(child.pid), ...a], { encoding: "utf8" }).stdout;
  // #32770 is the window class of the system's dialogs.
  const box = await waitFor("the message box", 120_000, () => ps1().split(/\r?\n/).find((l) => /#32770 visible 'Lataris'/.test(l)) ?? false);
  const entry = fs.existsSync(log) ? fs.readFileSync(log, "utf8").trim() : "";
  if (/could not start: \S/.test(entry)) pass(`without a window the app says why (${box}): ${entry}`);
  else fail(`the app shows a message box but ${log} says "${entry}"`);
  ps1("-Close", "Lataris", "-Class", "#32770");
  await waitFor("the app to end once the box is closed", 30_000, () => ended !== null);
  pass(`the app ended once the box was closed (${ended})`);
}

let app = null;
let appPid = 0;

/**
 * Windows, step 2: the first-run screen, twice. Leaves the app running, set up on regtest in `datadir`
 * (a path typed behind "Type a path instead").
 */
async function setUpThroughTheScreen(configDir) {
  const settingsFile = path.join(configDir, "settings.json");
  const defaultDir = path.join(process.env.LOCALAPPDATA, "Lataris Desktop");
  fs.rmSync(settingsFile, { force: true });
  fs.rmSync(defaultDir, { recursive: true, force: true });

  // A: the default folder, taken as it is.
  app = startWindowsApp("w");
  let pid = await waitFor("the app's process", 60_000, () => running("lataris-desktop")[0]?.[0]);
  let { browser, main } = await connectMainWindow();
  await main.getByRole("heading", { name: "Set up Lataris" }).waitFor({ timeout: 60_000 });
  const line = readable(await main.locator("#datadir-line").textContent());
  if (line.includes(defaultDir)) pass(`the setup screen says where the data goes, by default: ${line}`);
  else fail(`the setup screen's data folder line is "${line}", not ${defaultDir}`);
  await main.locator("summary", { hasText: "Developer" }).click();
  await main.getByRole("radio", { name: /Regtest/ }).check();
  const hint = readable(await main.locator("#datadir-hint").textContent());
  const nodeFolder = path.join(defaultDir, "regtest");
  if (hint.includes(nodeFolder) && hint.includes(path.join(nodeFolder, "wallet"))) pass(`the hint spells the real node and wallet folders: ${hint}`);
  else fail(`the data folder hint is "${hint}", it should name ${nodeFolder} and ${path.join(nodeFolder, "wallet")}`);
  await main.getByRole("button", { name: "Start", exact: true }).click();
  const defaultCookie = path.join(nodeFolder, ".cookie");
  const h = await waitFor("the node in the default folder", 180_000, () => fs.existsSync(defaultCookie) && rpc(NODE_PORT, defaultCookie, "getblockcount"));
  pass(`set up with the default folder, no typing: the node runs in ${nodeFolder} (height ${h === true ? 0 : h})`);
  const defaultWalletCookie = path.join(nodeFolder, "wallet", ".cookie");
  await waitFor("the wallet service in the default folder", 180_000, () => fs.existsSync(defaultWalletCookie) && running("ltr-walletd").length > 0);
  pass(`ltr-walletd runs in the default folder too: its cookie is ${defaultWalletCookie}`);
  await browser.close().catch(() => {});
  await closeApp(pid);
  fs.rmSync(settingsFile, { force: true });
  fs.rmSync(defaultDir, { recursive: true, force: true });

  // B: a typed path (C:\... style).
  app = startWindowsApp("a");
  pid = await waitFor("the app's process", 60_000, () => running("lataris-desktop")[0]?.[0]);
  ({ browser, main } = await connectMainWindow());
  await main.getByRole("heading", { name: "Set up Lataris" }).waitFor({ timeout: 60_000 });
  await main.locator("summary", { hasText: "Type a path instead" }).click();
  await main.locator("#datadir").fill(datadir);
  await main.locator("summary", { hasText: "Developer" }).click();
  await main.getByRole("radio", { name: /Regtest/ }).check();
  await main.getByRole("button", { name: "Start", exact: true }).click();
  const refused = await main.locator("#datadir-error").waitFor({ timeout: 3_000 }).then(() => main.locator("#datadir-error").textContent(), () => null);
  if (refused === null) pass(`the typed path ${datadir} is taken`);
  else fail(`the typed path ${datadir} was refused: ${refused}`);
  await browser.close().catch(() => {});
  return pid;
}

try {
  // ---- 1. install (Windows) -----------------------------------------------------------------------------
  if (windows) {
    const r = spawnSync(path.resolve(installer), ["/S"], { stdio: "inherit" });
    if (r.status !== 0) throw new Error(`the installer exited with ${r.status}`);
    const want = ["lataris-desktop.exe", "WebView2Loader.dll", "uninstall.exe", "BUILD-INFO.txt", "wallet-web/index.html",
      "bin/latarisd.exe", "bin/ltr-walletd.exe", "bin/ltr-wallet-cli.exe"];
    const missing = want.filter((f) => !fs.existsSync(path.join(instdir, f)));
    if (missing.length === 0) pass(`installed per user in ${instdir}: ${want.join(", ")}`);
    else fail(`not installed in ${instdir}: ${missing.join(", ")}`);
    const hkcu = spawnSync("reg", ["query", uninstallKey, "/v", "DisplayVersion"], { encoding: "utf8" });
    const hklm = spawnSync("reg", ["query", uninstallKey.replace(/^HKCU/, "HKLM")], { encoding: "utf8" });
    if (hkcu.status === 0 && hklm.status !== 0) pass("the uninstall entry is the user's (HKCU), not the machine's");
    else fail(`uninstall entry: HKCU ${hkcu.status === 0 ? "present" : "missing"}, HKLM ${hklm.status === 0 ? "present" : "absent"}`);
    const link = spawnSync("reg", ["query", linkKey, "/ve"], { encoding: "utf8" });
    const opens = `"${path.join(instdir, "lataris-desktop.exe")}" "%1"`;
    if (link.status === 0 && link.stdout.includes(opens)) pass(`lataris: links open the app (${linkKey}: ${opens})`);
    else fail(`lataris: links: ${linkKey} is ${link.status === 0 ? link.stdout.trim() : "missing"}, not ${opens}`);
    if (!fs.existsSync(path.join(instdir, "bin", "ltr-miner.exe"))) pass("no miner in the Windows installation");
    else fail("ltr-miner.exe is installed on Windows (an unsigned miner is quarantined)");
  } else {
    const plist = execFileSync("plutil", ["-extract", "CFBundleURLTypes", "json", "-o", "-", path.join(appBundle, "Contents", "Info.plist")], { encoding: "utf8" });
    const schemes = JSON.parse(plist).flatMap((u) => u.CFBundleURLSchemes ?? []);
    if (schemes.includes("lataris")) pass(`Info.plist declares lataris: links (CFBundleURLSchemes ${schemes.join(", ")})`);
    else fail(`Info.plist's CFBundleURLTypes has no lataris scheme: ${plist.trim()}`);
    if (fs.existsSync(path.join(binDir, "ltr-miner"))) pass("the .app carries the CPU miner (Contents/Resources/bin/ltr-miner)");
    else fail(`no ltr-miner in ${binDir}`);
  }

  // ---- 2. settings and start ----------------------------------------------------------------------------
  const configDir = windows
    ? path.join(process.env.APPDATA, IDENTIFIER)
    : path.join(os.homedir(), "Library", "Application Support", IDENTIFIER);
  fs.mkdirSync(configDir, { recursive: true });
  if (windows) {
    setBrowserPolicy(`--remote-debugging-port=${CDP_PORT}`);
    appPid = await setUpThroughTheScreen(configDir);
  } else {
    fs.writeFileSync(path.join(configDir, "settings.json"), `${JSON.stringify({ network: "regtest", datadir, mode: "local" })}\n`, { mode: 0o600 });
    const logFile = path.join(out, "app.log");
    execFileSync("open", ["-n", "--stdout", logFile, "--stderr", logFile, appBundle]);
    appPid = await waitFor("the app's process", 60_000, () => running("lataris-desktop")[0]?.[0]);
  }
  pass(`the app runs (pid ${appPid})`);

  // ---- 3. the node and the wallet service ---------------------------------------------------------------
  await waitFor("latarisd and ltr-walletd", 180_000, () => running("latarisd").length > 0 && running("ltr-walletd").length > 0);
  if (windows) {
    const paths = execFileSync("powershell", ["-NoProfile", "-Command", "(Get-Process latarisd,ltr-walletd).Path"], { encoding: "utf8" })
      .split(/\r?\n/)
      .filter(Boolean);
    if (paths.length === 2 && paths.every((p) => p.toLowerCase().startsWith(binDir.toLowerCase())))
      pass(`latarisd and ltr-walletd run from the app's bin folder (${paths.join(", ")})`);
    else fail(`latarisd and ltr-walletd paths: ${paths.join(", ")}`);
  } else {
    pass("latarisd and ltr-walletd run");
  }
  const height = await waitFor("the node's RPC", 180_000, () => fs.existsSync(nodeCookie) && rpc(NODE_PORT, nodeCookie, "getblockcount"));
  pass(`the node answers on 127.0.0.1:${NODE_PORT} (height ${height === true ? 0 : height})`);
  await waitFor("the web wallet", 180_000, async () => /<html/i.test(await (await fetch(`http://127.0.0.1:${WALLET_PORT}/`)).text()));
  pass(`the wallet service serves the web wallet on 127.0.0.1:${WALLET_PORT}`);

  // ---- 4. one payment with ltr-wallet-cli ---------------------------------------------------------------
  const created = json(cli(["call", "--rpcwait", "60", "createwallet", "-"], PASSWORD));
  if (typeof created !== "object" || !created.mnemonic) throw new Error(`createwallet: ${JSON.stringify(created)}`);
  const funded = addressOf(json(cli(["call", "getnewaddress"])));
  await rpc(NODE_PORT, nodeCookie, "generatetoaddress", [101, funded]);
  const balance = await waitFor("a spendable balance", 120_000, () => {
    const b = json(cli(["call", "getbalances"]));
    return b.confirmed_units > 0 ? b.confirmed_units : undefined;
  });
  pass(`wallet created, 101 blocks mined to ${funded}: ${balance} units spendable`);
  cli(["call", "unlock", "-", "600"], PASSWORD);
  const to = addressOf(json(cli(["call", "getnewaddress"])));
  const sent = json(cli(["send", to, "12.5"]));
  const txid = typeof sent === "string" ? sent : sent.txid;
  if (!/^[0-9a-f]{64}$/.test(txid ?? "")) throw new Error(`send: ${JSON.stringify(sent)}`);
  await rpc(NODE_PORT, nodeCookie, "generatetoaddress", [1, funded]);
  const confs = await waitFor(`${txid} confirmed`, 120_000, () => {
    const t = json(cli(["call", "gettransaction", txid]));
    return t.confirmations >= 1 ? t.confirmations : undefined;
  });
  pass(`one payment: ltr-wallet-cli send 12.5 LTR, ${txid}, ${confs} confirmation(s)`);

  // ---- 5. the UI over WebView2's debugging port (Windows) ---------------------------------------------
  if (windows) {
    const { chromium } = createRequire(path.join(repo, "apps/wallet-web/package.json"))("@playwright/test");
    // IPv4 and IPv6 loopback are tried; the WebView2 browser starts with the first window, long before this.
    const cdp = await waitFor("WebView2's debugging port", 120_000, async () => {
      const { base, errors } = await findCdp(CDP_PORT);
      if (!base) throw new Error(errors.join("; "));
      return base;
    });
    pass(`WebView2's debugging port answers on ${cdp}`);
    const browser = await chromium.connectOverCDP(cdp);
    const pages = () => browser.contexts().flatMap((c) => c.pages());
    const wallet = await waitFor("the wallet window's page", 60_000, () => pages().find((p) => p.url().startsWith(`http://127.0.0.1:${WALLET_PORT}`)));
    const titles = await Promise.all(pages().map(async (p) => `${await p.title()} <${p.url()}>`));
    pass(`over CDP: ${titles.join("; ")}`);
    if (minerZip) await minerStep(pages, funded);
    await wallet.reload();
    await wallet.getByRole("heading", { name: "Overview" }).waitFor({ timeout: 60_000 });
    const banner = await wallet.getByRole("banner").innerText();
    if (/Regtest/.test(banner)) pass("the wallet window shows the Overview, on Regtest");
    else fail(`the wallet window's banner does not say Regtest: ${banner}`);
    const total = await wallet.locator(".ledger-row", { has: wallet.locator("dt", { hasText: /^Total$/ }) }).locator("dd").innerText();
    if (/LTR/.test(total) && !/^0(\.0+)?\s*LTR$/.test(total.trim())) pass(`the Overview shows the balance: ${total.trim()}`);
    else fail(`the Overview's total: ${total}`);
    await wallet.screenshot({ path: path.join(out, "wallet-overview.png") });
    for (const [i, p] of pages().entries()) await p.screenshot({ path: path.join(out, `window-${i}.png`) }).catch(() => {});
    await browser.close().catch(() => {});
  }

  // ---- 6. close the app as a user does ------------------------------------------------------------------
  try {
    await closeApp(appPid);
    pass("after closing, no app, latarisd or ltr-walletd process remains");
  } catch (e) {
    fail(e.message);
    diagnose();
  }
  if (windows) {
    for (const check of [blockedStep, noWindowStep]) {
      try {
        await check();
      } catch (e) {
        fail(`${check.name}: ${e.message}`);
        diagnose();
      }
    }
  }
} catch (e) {
  fail(e.message);
  diagnose();
} finally {
  // Whatever happened: nothing left running, and (Windows) the app uninstalled.
  if (windows) clearBrowserPolicy();
  for (const n of ["lataris-desktop", "latarisd", "ltr-walletd"]) {
    for (const [pid] of running(n)) {
      if (windows) spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"]);
      else spawnSync("kill", ["-KILL", String(pid)]);
    }
  }
  if (windows && fs.existsSync(path.join(instdir, "uninstall.exe"))) {
    // _?= runs the uninstaller in place and waits for it (it cannot delete itself then).
    const r = spawnSync(path.join(instdir, "uninstall.exe"), ["/S", `_?=${instdir}`], { stdio: "inherit" });
    const left = ["lataris-desktop.exe", "WebView2Loader.dll", "bin", "wallet-web"].filter((f) => fs.existsSync(path.join(instdir, f)));
    const key = spawnSync("reg", ["query", uninstallKey], { encoding: "utf8" });
    const link = spawnSync("reg", ["query", linkKey], { encoding: "utf8" });
    if (r.status === 0 && left.length === 0 && key.status !== 0 && link.status !== 0) pass("the uninstaller removed the app, its uninstall entry and the lataris: link handler");
    else fail(`uninstall: exit ${r.status}, left behind: ${left.join(", ") || "no files"}, entry ${key.status === 0 ? "still there" : "gone"}, link handler ${link.status === 0 ? "still there" : "gone"}`);
    fs.rmSync(instdir, { recursive: true, force: true });
  }
  const failed = failures();
  console.log(`smoke.mjs: ${failed === 0 ? "all passed" : `${failed} FAILED`}; logs and screenshots in ${out}`);
  process.exitCode = failed === 0 ? 0 : 1;
}
