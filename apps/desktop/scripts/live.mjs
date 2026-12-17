#!/usr/bin/env node
// The published Windows files on the real networks (.github/workflows/windows-live.yml, job `live`), as a person who
// downloads them uses them, with Microsoft Defender on (the job turns it on before this script, with no exclusion):
//
//   node apps/desktop/scripts/live.mjs --installer Lataris_<v>_x64-setup.exe --miner-zip lataris-miner-<v>-....zip [--out DIR]
//
// smoke.mjs does the regtest version of this (check.yml's windows-smoke); the helpers both use are in smoke-lib.mjs.
// Every step ends in PASS or FAIL lines, as smoke.mjs prints them. A failed step prints the diagnostics (the problem
// the app shows, the app's and the node's log, the processes, Defender's detections) and takes screenshots, and the
// steps after it still run where they can. Every wait has a limit of its own. Exit status 1 when anything failed.
//
// A. Main. The published installer runs silently (/S). The app opens on its first-run screen, the default folder is
//    kept and Main is chosen. The node syncs from the public seeds (no addnode) to within 2 blocks of the tip
//    https://explorer.lataris.com shows (its /api/summary), 25 minutes at most, height, headers and peers logged every
//    30 s. A wallet is created (ltr-wallet-cli, as smoke.mjs does) and its receive address starts with lt1. The app's
//    state says the mining card is offered. Mining is NEVER started on main: setMining() below is the only code that
//    sends the app's set_mining command, and it throws when the app's network is not the test network.
// B. The same installer runs again over the running app, silently. What /S does to a running app is in the comment of
//    stepReinstall. Afterwards the files, the settings and the wallet are there, the app is started again if the
//    installer did not, and the node resumes near its earlier height.
// C. Testnet in an unusual data folder. The app is closed (no Lataris process may be left within a minute), its
//    settings are removed (as smoke.mjs removes them), and the first-run screen is gone through again with Testnet and
//    a typed folder with spaces and accented letters (<RUNNER_TEMP>\Données Lataris\Ünï). The node and the wallet
//    service run from that folder; the node syncs to within 2 blocks of https://testnet-explorer.lataris.com; a wallet
//    is created (tlt1 address). The miner of the published zip goes through the app's accept_miner command, mining
//    starts, and within 5 minutes the app shows a hash rate and an ltr-miner.exe runs (its command line is printed).
//    Mining stops (the process is gone within 30 s). The same ltr-miner.exe opened as File Explorer opens it finds the
//    app's node and shows a hash rate.
// D. The app is closed as a person closes it: no Lataris process is left.
//
// It refuses to run unless CI is set: it deletes the app's settings.json (and the default data folder, the wallet in
// it) and installs over whatever is installed.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { format } from "node:util";

import {
  CDP_PORT,
  IDENTIFIER,
  PASSWORD,
  addressOf,
  createSmoke,
  explorerTip,
  json,
  powershell,
  progressRates,
  readable,
  rpc,
  sha256,
  sleep,
  waitFor,
} from "./smoke-lib.mjs";

const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};
const installer = opt("--installer");
const minerZip = opt("--miner-zip");
const out = path.resolve(opt("--out") ?? path.join(os.tmpdir(), "lataris-live"));
if (!installer || !minerZip) {
  console.error("usage: live.mjs --installer <setup.exe> --miner-zip <lataris-miner zip> [--out DIR]");
  process.exit(2);
}
if (process.platform !== "win32") {
  console.error("live.mjs: runs on Windows only (the published Windows files)");
  process.exit(2);
}
// This test replaces the app's settings and data folder and installs over any installation: on a person's own
// machine that would delete their real wallet folder. It runs on CI's throwaway machines only.
if (!process.env.CI) {
  console.error("live.mjs: refusing to run outside CI: it deletes the app's settings.json and its default data folder (the wallet is in it). Set CI=1 on a machine you can wipe.");
  process.exit(2);
}

fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
// Everything printed is also kept in live.log (the job uploads *.log), PASS and FAIL lines as they are.
{
  const transcript = fs.openSync(path.join(out, "live.log"), "a");
  const log = console.log.bind(console);
  console.log = (...a) => {
    log(...a);
    try {
      fs.writeSync(transcript, `${format(...a)}\n`);
    } catch {
      // the console still has it
    }
  };
}

const T0 = Date.now();
// The job's own limit is 90 minutes; no wait runs past this, so the clean-up and the artifact upload still happen.
const DEADLINE = T0 + 82 * 60_000;
const limit = (ms) => Math.max(30_000, Math.min(ms, DEADLINE - Date.now() - 4 * 60_000));
const since = (t = T0) => `+${Math.floor((Date.now() - t) / 60_000)}m${String(Math.floor(((Date.now() - t) % 60_000) / 1000)).padStart(2, "0")}s`;
const within = (ms, promise, what) => {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what} did not answer within ${ms / 1000}s`)), ms);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
};

const configDir = path.join(process.env.APPDATA, IDENTIFIER);
const settingsFile = path.join(configDir, "settings.json");
const defaultDir = path.join(process.env.LOCALAPPDATA, "Lataris Desktop");
const typedDir = path.join(process.env.RUNNER_TEMP ?? os.tmpdir(), "Données Lataris", "Ünï");

const lib = createSmoke({ out, datadir: defaultDir, windows: true, appBundle: undefined });
const { pass, fail, instdir, binDir, running, processes, cli, unpackMiner, chooseMiner, startGuided, stopGuided, startWindowsApp, connectMainWindow, closeApp } = lib;

/** The two networks as the app and its programs name them: `id` is the app's identifier (the testnet is devnet there). */
const NETS = {
  main: { label: "main", id: "main", rpcPort: 47372, walletPort: 47374, explorer: "https://explorer.lataris.com", prefix: "lt1", radio: /^Main/ },
  testnet: { label: "testnet", id: "devnet", rpcPort: 47472, walletPort: 47474, explorer: "https://testnet-explorer.lataris.com", prefix: "tlt1", radio: /^Testnet/ },
};
/** The app's folders on `net` under `datadir`: the node's cookie, the wallet folder and its cookie. */
const where = (net, datadir) => ({
  datadir,
  cookie: path.join(datadir, net.id, ".cookie"),
  walletDir: path.join(datadir, net.id, "wallet"),
  walletCookie: path.join(datadir, net.id, "wallet", ".cookie"),
});
const nodeRpc = (net, w, method, params = []) => within(20_000, rpc(net.rpcPort, w.cookie, method, params), `the node's ${method}`);
const walletCli = (net, w, cliArgs, input) => cli(cliArgs, input, { network: net.id, walletDir: w.walletDir, port: net.walletPort }, 180_000);

// ---- the app's own window, over WebView2's debugging port ----------------------------------------------------------

let ui = null; // { browser, main }
async function openUi() {
  ui = await connectMainWindow();
  return ui;
}
async function closeUi() {
  const u = ui;
  ui = null;
  if (u) await within(10_000, u.browser.close(), "closing the debugging connection").catch(() => {});
}
/** An app command, as the app's screen sends it; reconnects once when the connection to the window was lost. */
async function rawInvoke(command, cmdArgs) {
  const send = () => within(30_000, ui.main.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a), [command, cmdArgs]), `the app's ${command}`);
  if (!ui && running("lataris-desktop").length === 0) throw new Error(`the app is not running (${command})`);
  try {
    if (!ui) await openUi();
    return await send();
  } catch (e) {
    if (!/closed|detached|destroyed|disconnected|context|Target|did not answer/i.test(String(e.message ?? e))) throw e;
    await closeUi();
    await openUi();
    return send();
  }
}
/** Any app command but set_mining, which only setMining() sends. */
function callApp(command, cmdArgs) {
  if (command === "set_mining") throw new Error("set_mining goes through setMining(), which refuses main");
  return rawInvoke(command, cmdArgs);
}
const appStatus = () => callApp("status");

/**
 * THE MINING GUARD. The only place that sends the app's set_mining command. Mining starts on the test network only: it
 * throws when the app's state (its `status` command) or its settings.json name any other network, and when the state
 * cannot be read. Stopping is always allowed.
 */
async function setMining(on) {
  if (on) {
    const s = await appStatus();
    const network = s.settings?.network;
    let onDisk = null;
    try {
      onDisk = JSON.parse(fs.readFileSync(settingsFile, "utf8")).network;
    } catch {
      // the app's own state is what counts; the file is a second look
    }
    if (network !== "devnet" || (onDisk !== null && !["devnet", "testnet"].includes(onDisk))) {
      throw new Error(`REFUSED: mining was asked for while the app's network is ${network} (settings.json: ${onDisk}); it starts on the test network only`);
    }
  }
  return rawInvoke("set_mining", { on });
}

// ---- steps, and what a failed one prints -------------------------------------------------------------------------

const state = {
  appPid: 0,
  logDirs: new Set(),
  wallets: {},
  heightBeforeReinstall: 0,
};
const ok = {}; // which steps passed, for the ones that need them

/** The tail of a file as text, or why there is none. */
function tailOf(file, lines) {
  try {
    const text = fs.readFileSync(file, "utf8");
    return `${file} (${text.length} bytes, the last ${lines} lines):\n${text.split("\n").slice(-lines).join("\n")}`;
  } catch (e) {
    return `${file}: ${e.code ?? e.message}`;
  }
}
const section = async (title, body) => {
  try {
    const text = await body();
    console.log(`-- ${title}:\n${text}`);
  } catch (e) {
    console.log(`-- ${title}: not available (${e.message ?? e})`);
  }
};
/** PowerShell's text with UTF-8 output, so accented names in a command line read back as they are. */
const psText = (command) => powershell(`[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); ${command}`);

/** What Defender detected: each detection's resources, as objects. */
function detections() {
  const text = powershell("try { @(Get-MpThreatDetection | ForEach-Object { [pscustomobject]@{ time = \"$($_.InitialDetectionTime)\"; threat = $_.ThreatID; blocked = $_.ActionSuccess; resources = @($_.Resources) } }) | ConvertTo-Json -Compress -Depth 4 } catch { \"\" }");
  if (!text) return [];
  try {
    return [JSON.parse(text)].flat().filter(Boolean);
  } catch {
    return [];
  }
}
const defenderText = () =>
  powershell("try { Get-MpThreatDetection | Select-Object InitialDetectionTime, ThreatID, ActionSuccess, @{n='Resources';e={$_.Resources -join '; '}} | Format-List | Out-String -Width 300 } catch { \"Get-MpThreatDetection: $_\" }") +
  "\n" +
  powershell("try { Get-MpThreat | Select-Object ThreatID, ThreatName, SeverityID, @{n='Resources';e={$_.Resources -join '; '}} | Format-List | Out-String -Width 300 } catch { \"Get-MpThreat: $_\" }");

async function screenshots(tag) {
  try {
    const pages = ui ? ui.browser.contexts().flatMap((c) => c.pages()) : [];
    for (const [i, p] of pages.entries()) await within(15_000, p.screenshot({ path: path.join(out, `${tag}-window-${i}.png`) }), "a window's screenshot").catch((e) => console.log(`no screenshot of window ${i}: ${e.message}`));
  } catch (e) {
    console.log(`no window screenshots: ${e.message ?? e}`);
  }
  const file = path.join(out, `${tag}-desktop.png`);
  const r = powershell(
    `try { Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $b = [System.Windows.Forms.SystemInformation]::VirtualScreen; $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height; $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); $bmp.Save('${file}'); $g.Dispose(); $bmp.Dispose() } catch { "desktop screenshot failed: $_" }`,
  );
  console.log(r ? r : `screenshot ${file}`);
}

let diagnosed = 0;
/** After a failure: the problem the app shows, its log, the node's log, the processes, Defender's detections, screenshots. */
async function diagnoseLive(label) {
  diagnosed += 1;
  console.log(`\n---- diagnostics ${diagnosed} (${since()}): ${label} ----`);
  await section("the app's state: the problem it shows, its phase and its chain", async () => {
    const s = await appStatus();
    const keep = { phase: s.phase, step: s.step, problem: s.problem, settings: s.settings, node: s.node, wallet: s.wallet, chain: s.chain, wallet_info: s.wallet_info, mining: s.mining, versions: s.versions, app: s.app, link_problem: s.link_problem };
    return JSON.stringify(keep, null, 2);
  });
  await section("the app's log (in memory), last 60 lines", async () => {
    const lines = await rawInvoke("logs", { after: 0 });
    return lines.filter((l) => l.source !== "node").slice(-60).map((l) => `${l.source} ${l.text}`).join("\n") || "(empty)";
  });
  await section("the node's log (in the app), last 60 lines", async () => {
    const lines = await rawInvoke("logs", { after: 0 });
    return lines.filter((l) => l.source === "node").slice(-60).map((l) => l.text).join("\n") || "(empty)";
  });
  for (const f of fs.readdirSync(out).filter((n) => /^app-.*\.log$/.test(n))) console.log(`-- ${tailOf(path.join(out, f), 25)}`);
  const logDirs = [...state.logDirs, path.join(defaultDir, "logs"), path.join(typedDir, "logs")];
  for (const dir of new Set(logDirs)) {
    if (fs.existsSync(dir)) console.log(`-- the app's log on disk: ${tailOf(path.join(dir, "lataris-desktop.log"), 60)}`);
  }
  lib.diagnose();
  await section("Microsoft Defender's detections", async () => defenderText());
  await screenshots(`fail-${diagnosed}`);
  console.log(`---- end of diagnostics ${diagnosed} ----\n`);
}

/** One step: a thrown error is a FAIL line, a step that printed FAIL lines also gets its diagnostics. */
async function step(name, fn) {
  console.log(`\n==== ${name} (${since()}) ====`);
  const before = lib.failures();
  let passed = true;
  try {
    await fn();
  } catch (e) {
    fail(`${name}: ${e.message ?? e}`);
    passed = false;
  }
  if (lib.failures() > before) {
    passed = false;
    await diagnoseLive(name);
  }
  return passed;
}
const skip = (name, needs) => console.log(`SKIP ${name}: needs ${needs}, which did not pass`);

// ---- first-run, sync, wallet ---------------------------------------------------------------------------------------

const PROGRAMS = ["lataris-desktop", "latarisd", "ltr-walletd", "ltr-miner"];
const alive = () => PROGRAMS.flatMap((n) => running(n).map(([pid]) => `${n}(${pid})`));
function killLeftovers() {
  for (const n of PROGRAMS) for (const [pid] of running(n)) spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"]);
}

/** Start the installed app and go through the first-run screen with `net`; `folder` is typed behind "Type a path instead" (null: the default is kept). */
async function firstRun(net, folder, logName) {
  fs.rmSync(settingsFile, { force: true });
  lib.startWindowsApp("w", logName);
  const pid = await waitFor("the app's process", 60_000, () => running("lataris-desktop")[0]?.[0]);
  state.appPid = pid;
  await closeUi();
  const { main } = await openUi();
  await main.getByRole("heading", { name: "Set up Lataris" }).waitFor({ timeout: 60_000 });
  const line = readable(await main.locator("#datadir-line").textContent());
  if (folder === null) {
    if (line.includes(defaultDir)) pass(`the setup screen says where the data goes, by default: ${line}`);
    else fail(`the setup screen's data folder line is "${line}", not ${defaultDir}`);
  }
  await main.getByRole("radio", { name: net.radio }).check();
  if (!(await main.getByRole("radio", { name: net.radio }).isChecked())) throw new Error(`the ${net.label} network could not be chosen on the first-run screen`);
  if (folder !== null) {
    await main.locator("summary", { hasText: "Type a path instead" }).click();
    await main.locator("#datadir").fill(folder);
    const typed = await main.locator("#datadir").inputValue();
    if (typed !== folder) throw new Error(`the typed folder reads back as "${typed}", not "${folder}"`);
  }
  const hint = readable(await main.locator("#datadir-hint").textContent());
  console.log(`the screen's hint: ${hint}`);
  await main.getByRole("button", { name: "Start", exact: true }).click();
  const refused = await main.locator("#datadir-error").waitFor({ timeout: 3_000 }).then(() => main.locator("#datadir-error").textContent(), () => null);
  if (refused !== null) throw new Error(`the data folder was refused: ${refused}`);
  const saved = await waitFor("settings.json to be saved", 60_000, () => (fs.existsSync(settingsFile) ? JSON.parse(fs.readFileSync(settingsFile, "utf8")) : false));
  if (saved.network !== net.id) throw new Error(`settings.json names the network ${saved.network}, not ${net.id}`);
  if (saved.peers?.length) throw new Error(`settings.json has peers ${JSON.stringify(saved.peers)}: the node must find its peers through the public seeds`);
  pass(`set up on ${net.label} in ${saved.datadir} with no peer typed (settings.json: ${JSON.stringify(saved)})`);
  return { pid, settings: saved };
}

/** The node and the wallet service of `net` run from `w.datadir`: their cookies, the node's answer, the command lines. */
async function programsRun(net, w) {
  const height = await waitFor("the node's RPC", limit(300_000), () => fs.existsSync(w.cookie) && nodeRpc(net, w, "getblockcount"));
  pass(`the node answers on 127.0.0.1:${net.rpcPort} from ${w.datadir} (height ${height === true ? 0 : height})`);
  await waitFor("the wallet service", limit(300_000), () => fs.existsSync(w.walletCookie) && running("ltr-walletd").length > 0);
  pass(`ltr-walletd runs from ${w.datadir} (its cookie is ${w.walletCookie})`);
  const paths = powershell("(Get-Process latarisd,ltr-walletd).Path").split(/\r?\n/).filter(Boolean);
  if (paths.length === 2 && paths.every((p) => p.toLowerCase().startsWith(binDir.toLowerCase()))) pass(`latarisd and ltr-walletd run from the app's bin folder (${paths.join(", ")})`);
  else fail(`latarisd and ltr-walletd paths: ${paths.join(", ")}`);
  const lines = psText("Get-CimInstance Win32_Process | Where-Object { $_.Name -in 'latarisd.exe','ltr-walletd.exe' } | ForEach-Object { \"$($_.Name) ($($_.ProcessId)): $($_.CommandLine)\" }");
  console.log(`command lines:\n${lines}`);
  return height;
}

/** The node's chain as it answers: blocks, headers and peers, from its own RPC (no window needed). */
async function chainOf(net, w) {
  const info = await nodeRpc(net, w, "getblockchaininfo");
  const peers = await nodeRpc(net, w, "getpeerinfo").then((p) => (Array.isArray(p) ? p.length : null), () => null);
  return { blocks: info.blocks, headers: info.headers, peers };
}

/**
 * The node syncs from the public seeds until its height is within 2 blocks of the explorer's tip (looked at again at
 * the moment of success: a chain grows while a node catches up). Logs height, headers, peers and the tip every 30 s.
 */
async function syncToTip(net, w, minutes) {
  const started = Date.now();
  const end = started + limit(minutes * 60_000);
  let tip = null;
  let tipAt = 0;
  let tipError = "";
  let last = null;
  let lastLog = 0;
  while (Date.now() < end) {
    if (tip === null || Date.now() - tipAt > 60_000) {
      try {
        tip = await explorerTip(net.explorer);
        tipAt = Date.now();
        tipError = "";
      } catch (e) {
        tipError = e.message ?? String(e);
      }
    }
    try {
      last = await chainOf(net, w);
    } catch (e) {
      last = { error: e.message ?? String(e) };
    }
    if (Date.now() - lastLog >= 30_000) {
      lastLog = Date.now();
      let app = "";
      try {
        const s = await appStatus();
        app = ` | app: ${s.phase} "${s.step}"${s.problem ? `, problem ${s.problem.kind}: ${s.problem.message}` : ""}, peer height ${s.chain?.peer_height ?? "none"}`;
      } catch (e) {
        app = ` | app: no state (${e.message})`;
      }
      console.log(`[sync ${net.label} ${since(started)}] ${last.error ? `node: ${last.error}` : `height ${last.blocks}, headers ${last.headers}, peers ${last.peers ?? "?"}`} | explorer tip ${tip ?? `unknown (${tipError})`}${app}`);
    }
    if (last.blocks !== undefined && tip !== null && last.blocks + 2 >= tip) {
      let fresh = tip;
      try {
        fresh = await explorerTip(net.explorer);
      } catch {
        // the tip of a minute ago stands
      }
      if (last.blocks + 2 >= fresh) {
        return { height: last.blocks, headers: last.headers, peers: last.peers, tip: fresh, seconds: Math.round((Date.now() - started) / 1000) };
      }
      tip = fresh;
      tipAt = Date.now();
    }
    await sleep(5_000);
  }
  throw new Error(`the node did not come within 2 blocks of ${net.explorer}'s tip within ${minutes} minutes (limit ${Math.round((end - started) / 60_000)}): ${last?.error ? `node: ${last.error}` : `height ${last?.blocks}, headers ${last?.headers}, peers ${last?.peers}`}; explorer tip ${tip ?? `unknown (${tipError})`}`);
}

/** Create the wallet through the command line (as smoke.mjs does); its receive address must start with `net.prefix`. */
function makeWallet(net, w) {
  const created = json(walletCli(net, w, ["call", "--rpcwait", "60", "createwallet", "-"], PASSWORD));
  if (typeof created !== "object" || !created.mnemonic) throw new Error(`createwallet: ${JSON.stringify(created).replace(/"mnemonic":"[^"]*"/, '"mnemonic":"..."')}`);
  const address = addressOf(json(walletCli(net, w, ["call", "getreceiveaddress"])));
  if (typeof address === "string" && address.startsWith(net.prefix)) {
    pass(`a wallet is created on ${net.label}; its receive address ${address} starts with ${net.prefix}`);
  } else fail(`the receive address of the new ${net.label} wallet is ${JSON.stringify(address)}, it should start with ${net.prefix}`);
  return address;
}

/** The app's own close, and then no Lataris process within a minute. */
async function quitAsAPerson(why) {
  await closeUi();
  await closeApp(state.appPid);
  await waitFor("no Lataris process to be left", 60_000, () => alive().length === 0);
  pass(`${why}: no lataris-desktop, latarisd, ltr-walletd or ltr-miner process is left`);
}

// ---- A. main ---------------------------------------------------------------------------------------------------

function expectedFiles() {
  return ["lataris-desktop.exe", "WebView2Loader.dll", "uninstall.exe", "BUILD-INFO.txt", "wallet-web/index.html", "bin/latarisd.exe", "bin/ltr-walletd.exe", "bin/ltr-wallet-cli.exe"];
}
const uninstallKey = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Lataris";
const linkKey = "HKCU\\Software\\Classes\\lataris\\shell\\open\\command";

function runInstaller(what) {
  const started = Date.now();
  const r = spawnSync(path.resolve(installer), ["/S"], { stdio: "inherit", timeout: 300_000 });
  console.log(`the installer (${what}) ended after ${Math.round((Date.now() - started) / 1000)} s: exit ${r.status ?? r.error?.message}${r.signal ? `, signal ${r.signal}` : ""}`);
  return r;
}
function installedFiles(what) {
  const missing = expectedFiles().filter((f) => !fs.existsSync(path.join(instdir, f)));
  if (missing.length === 0) pass(`${what}: the files are in ${instdir} (${expectedFiles().join(", ")})`);
  else fail(`${what}: not in ${instdir}: ${missing.join(", ")}`);
  const hkcu = spawnSync("reg", ["query", uninstallKey, "/v", "DisplayVersion"], { encoding: "utf8" });
  if (hkcu.status === 0) pass(`${what}: the uninstall entry is there (${hkcu.stdout.trim().split(/\r?\n/).pop().trim()})`);
  else fail(`${what}: no uninstall entry under ${uninstallKey}`);
  const link = spawnSync("reg", ["query", linkKey, "/ve"], { encoding: "utf8" });
  const opens = `"${path.join(instdir, "lataris-desktop.exe")}" "%1"`;
  if (link.status === 0 && link.stdout.includes(opens)) pass(`${what}: lataris: links open the app`);
  else fail(`${what}: lataris: links: ${linkKey} is ${link.status === 0 ? link.stdout.trim() : "missing"}, not ${opens}`);
}

async function stepInstall() {
  const r = runInstaller("first installation");
  if (r.status !== 0) throw new Error(`the installer exited with ${r.status ?? r.error?.message}`);
  installedFiles("after the first installation");
  if (!fs.existsSync(path.join(binDir, "ltr-miner.exe"))) pass("no miner in the Windows installation");
  else fail("ltr-miner.exe is installed on Windows (an unsigned miner is quarantined)");
}

async function stepMainFirstRun() {
  fs.rmSync(defaultDir, { recursive: true, force: true });
  lib.setBrowserPolicy(`--remote-debugging-port=${CDP_PORT}`);
  await firstRun(NETS.main, null, "app-main.log");
  pass(`the app runs (pid ${state.appPid})`);
  const w = where(NETS.main, defaultDir);
  await programsRun(NETS.main, w);
  try {
    const s = await appStatus();
    if (s.app?.log_dir) state.logDirs.add(s.app.log_dir);
    console.log(`the app: version ${s.app?.version}, ${s.app?.os}, logs in ${s.app?.log_dir}, node ${s.versions?.node}, wallet service ${s.versions?.wallet}`);
  } catch (e) {
    console.log(`the app's state is not readable yet: ${e.message}`);
  }
}

async function stepMainSync() {
  const w = where(NETS.main, defaultDir);
  const r = await syncToTip(NETS.main, w, 25);
  pass(`the node synced from the public seeds to ${r.height} (headers ${r.headers}, peers ${r.peers}), within 2 blocks of ${NETS.main.explorer}'s tip ${r.tip}, in ${r.seconds} s`);
  state.heightBeforeReinstall = r.height;
}

async function stepMainWallet() {
  const w = where(NETS.main, defaultDir);
  const address = makeWallet(NETS.main, w);
  const list = json(walletCli(NETS.main, w, ["call", "listreceiveaddresses"]));
  const info = json(walletCli(NETS.main, w, ["call", "getwalletinfo"]));
  state.wallets.main = { address, addresses: Array.isArray(list) ? list.map((a) => a.address) : [], kind: info.kind, loaded: info.loaded, birth: info.birth_height, walletFile: path.join(w.walletDir, "wallet.redb") };
  console.log(`the wallet: ${JSON.stringify({ address, kind: info.kind, loaded: info.loaded, birth_height: info.birth_height, receive_addresses: state.wallets.main.addresses.length })}`);
}

async function stepMainCard() {
  const s = await waitFor("the mining card to be offered", limit(180_000), async () => {
    const st = await appStatus();
    return st.mining?.offered ? st : false;
  }).catch(async (e) => {
    const st = await appStatus().catch(() => null);
    throw new Error(`${e.message}; the card: ${JSON.stringify(st?.mining)}`);
  });
  const m = s.mining;
  pass(`the mining card is offered once the node has caught up (height ${m.height}, state ${m.state}, miner file ${m.miner_file}, network hash rate ${m.network_hashrate ?? "not yet"}, launch ${m.launch ? `${m.launch.blocks_left} blocks without reward left` : "none"})`);
  if (m.network_hashrate === null) console.log("note: the app has not yet measured the network's hash rate (it does that once the node has caught up with a peer)");
}

async function stepMainNeverMines() {
  let refused = null;
  try {
    await setMining(true);
  } catch (e) {
    refused = e.message;
  }
  const s = await appStatus();
  if (refused !== null && /REFUSED/.test(refused)) pass(`the mining guard refuses on main: ${refused}`);
  else fail(`the mining guard did not refuse on main (${refused ?? "no error"})`);
  if (s.mining.state !== "off") {
    await setMining(false); // stopping is always allowed
    fail(`the app's mining state on main is ${s.mining.state}, it was stopped`);
  } else if (running("ltr-miner").length > 0) fail("an ltr-miner.exe runs on main");
  else pass("mining was never started on main: the app's state is off and no ltr-miner.exe runs");
}

// ---- B. reinstall over the running app ---------------------------------------------------------------------------

/**
 * B. What a silent installer does to a running app, from windows/installer.nsi and Tauri's process.nsh:
 *
 * `/S` is NSIS's silent mode. Section Install begins with `CheckIfAppIsRunning "$INSTDIR\lataris-desktop.exe"`. That
 * opens a Windows Restart Manager session, registers the one file and asks `RmGetList` who has it open. The running
 * app does, so the answer is ERROR_MORE_DATA. Then:
 *  - when Restart Manager reports that the installer has no permission to close it (the app runs under another user, or
 *    elevated while the installer is not), a silent installer writes that to the console and Aborts: nothing is
 *    replaced and the exit code is not 0. On a GitHub runner both run elevated, so this is not expected here;
 *  - otherwise `IfSilent kill_` skips the "close it?" message box (which only the non-silent, non-passive installer
 *    shows) and calls `RmShutdown(session, RmForceShutdown)`: Restart Manager asks the app to shut down (the way a
 *    session end does) and ends it by force when it does not, with no question to the person. The files are then
 *    replaced.
 *  - Restart Manager knows lataris-desktop.exe only. latarisd.exe and ltr-walletd.exe in bin\ are not registered, but
 *    the app puts them in a job object that the system closes with the app, whichever way the app ends (process.rs), so
 *    they end with it and bin\ is free for the installer, give or take the moments the system needs to end them.
 *  - Nothing starts the app again: .onInstSuccess runs it only when the installer got /R, which this one does not.
 *    So a silent reinstall over a running app leaves the app closed; the test starts it the way a person would.
 *  - Settings (%APPDATA%\org.lataris.desktop), the data folder and the wallet are not in the installer's file list and
 *    are not touched; the uninstaller deletes app data only with /DELETEAPPDATA, and this is not the uninstaller.
 */
async function stepReinstall() {
  const w = where(NETS.main, defaultDir);
  const main = state.wallets.main;
  const heightBefore = await nodeRpc(NETS.main, w, "getblockcount");
  const settingsBefore = fs.readFileSync(settingsFile, "utf8");
  const configBefore = fs.readdirSync(configDir).sort();
  const walletBefore = main ? fs.statSync(main.walletFile).size : null;
  const exeFile = path.join(instdir, "lataris-desktop.exe");
  const mtimeBefore = fs.statSync(exeFile).mtimeMs;
  const old = ["lataris-desktop", "latarisd", "ltr-walletd"].flatMap((n) => running(n).map(([pid]) => [n, pid]));
  console.log(`before the reinstall: height ${heightBefore}, running ${old.map(([n, p]) => `${n}(${p})`).join(", ")}, config folder ${configBefore.join(", ")}`);
  if (!old.some(([n]) => n === "lataris-desktop")) throw new Error("the app is not running before the reinstall: nothing to test");
  await closeUi(); // the debugging connection is not the app

  const r = runInstaller("over the running app");
  if (r.status === 0) pass("the installer ran silently over the running app and exited with 0");
  else fail(`the installer over the running app exited with ${r.status ?? r.error?.message}`);

  // The old processes end with the installer's shutdown (the app, then its job's children).
  const t0 = Date.now();
  const gone = await waitFor("the old app, node and wallet service to end", 60_000, () => old.every(([, pid]) => !processes().some(([p]) => p === pid))).then(() => true, () => false);
  const left = old.filter(([, pid]) => processes().some(([p]) => p === pid));
  if (gone) pass(`the installer ended the running app and its node and wallet service (${old.map(([n, p]) => `${n}(${p})`).join(", ")}) within ${Math.round((Date.now() - t0) / 1000)} s of its own end`);
  else {
    fail(`still running 60 s after the reinstall: ${left.map(([n, p]) => `${n}(${p})`).join(", ")}`);
    for (const [, pid] of left) spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"]);
    await sleep(2_000);
  }
  console.log(tailOf(path.join([...state.logDirs][0] ?? path.join(defaultDir, "logs"), "lataris-desktop.log"), 12));

  installedFiles("after the reinstall");
  const mtimeAfter = fs.statSync(exeFile).mtimeMs;
  console.log(`lataris-desktop.exe was modified ${mtimeAfter > mtimeBefore ? "by the reinstall" : "NOT by the reinstall"} (${new Date(mtimeBefore).toISOString()} -> ${new Date(mtimeAfter).toISOString()})`);

  const startedByInstaller = running("lataris-desktop").length > 0;
  console.log(`the installer ${startedByInstaller ? "started" : "did not start"} the app again (no /R)`);
  if (!startedByInstaller) startWindowsApp("a", "app-main-after-reinstall.log");
  state.appPid = await waitFor("the app's process", 60_000, () => running("lataris-desktop")[0]?.[0]);
  await openUi();

  const settingsAfter = fs.readFileSync(settingsFile, "utf8");
  if (settingsAfter === settingsBefore) pass("settings.json is unchanged by the reinstall");
  else fail(`settings.json changed: ${settingsBefore.trim()} -> ${settingsAfter.trim()}`);
  const configAfter = fs.readdirSync(configDir).sort();
  const lost = configBefore.filter((f) => !configAfter.includes(f));
  if (lost.length === 0) pass(`the app's config folder keeps its files (${configAfter.join(", ")})`);
  else fail(`the config folder lost ${lost.join(", ")}`);
  const s = await waitFor("the app's state", 120_000, async () => {
    const st = await appStatus();
    return st.phase === "setup" || st.settings ? st : false;
  });
  if (s.phase === "setup") fail("the app is back on its first-run screen after the reinstall");
  else pass(`the app opens straight to its dashboard, not the first-run screen (phase ${s.phase}, network ${s.settings?.network}, data folder ${s.settings?.datadir})`);

  // The node resumes where it was, from its own data, not from block 0.
  const first = await waitFor("the node's RPC after the reinstall", 180_000, () => fs.existsSync(w.cookie) && nodeRpc(NETS.main, w, "getblockcount"));
  const resumed = first === true ? 0 : first;
  if (resumed >= heightBefore - 50) pass(`the node resumes at ${resumed}, near its earlier height ${heightBefore}, not from 0`);
  else fail(`the node resumed at ${resumed}, earlier it was at ${heightBefore}`);

  // The wallet is the same wallet: its file is there, it loads, and the address handed out before is one of its own.
  if (main) {
    await waitFor("the wallet service", 180_000, () => fs.existsSync(w.walletCookie) && running("ltr-walletd").length > 0);
    const walletAfter = fs.statSync(main.walletFile).size;
    console.log(`wallet.redb: ${walletBefore} bytes before, ${walletAfter} after`);
    const info = await waitFor("the wallet to load", 120_000, () => {
      const i = json(walletCli(NETS.main, w, ["call", "getwalletinfo"]));
      return i.loaded ? i : false;
    });
    const list = json(walletCli(NETS.main, w, ["call", "listreceiveaddresses"]));
    const addresses = Array.isArray(list) ? list.map((a) => a.address) : [];
    if (addresses.includes(main.address) && info.kind === main.kind && info.birth_height === main.birth) pass(`the wallet is the same: it loads, kind ${info.kind}, birth height ${info.birth_height}, and it knows the address ${main.address} from before`);
    else fail(`the wallet after the reinstall: kind ${info.kind} (was ${main.kind}), birth height ${info.birth_height} (was ${main.birth}), addresses ${addresses.join(", ") || "none"}, expected ${main.address}`);
  }
}

// ---- C. testnet, an unusual folder -------------------------------------------------------------------------------

async function stepQuitMain() {
  await quitAsAPerson("the app was quit");
}

async function stepTestnetFirstRun() {
  console.log(`the typed folder: ${typedDir}`);
  await firstRun(NETS.testnet, typedDir, "app-testnet.log");
  pass(`the app runs (pid ${state.appPid})`);
  const w = where(NETS.testnet, typedDir);
  await programsRun(NETS.testnet, w);
  const lines = psText("Get-CimInstance Win32_Process | Where-Object { $_.Name -in 'latarisd.exe','ltr-walletd.exe' } | ForEach-Object { $_.CommandLine }");
  if (lines.toLowerCase().includes(typedDir.toLowerCase())) pass(`the node and the wallet service were started with the folder ${typedDir} in their command lines`);
  else fail(`their command lines do not name ${typedDir}: ${lines}`);
  const s = await appStatus();
  if (s.settings?.datadir?.toLowerCase() === typedDir.toLowerCase()) pass(`the app's state names the folder: ${s.settings.datadir}`);
  else fail(`the app's state says the data folder is ${s.settings?.datadir}`);
  if (s.app?.log_dir) state.logDirs.add(s.app.log_dir);
  console.log(`logs in ${s.app?.log_dir}`);
}

async function stepTestnetSync() {
  const w = where(NETS.testnet, typedDir);
  const r = await syncToTip(NETS.testnet, w, 25);
  pass(`the node synced from the public seeds to ${r.height} (headers ${r.headers}, peers ${r.peers}), within 2 blocks of ${NETS.testnet.explorer}'s tip ${r.tip}, in ${r.seconds} s`);
}

async function stepTestnetWallet() {
  const w = where(NETS.testnet, typedDir);
  state.wallets.testnet = { address: makeWallet(NETS.testnet, w) };
}

const minerCommandLines = () => psText("Get-CimInstance Win32_Process -Filter \"name='ltr-miner.exe'\" | ForEach-Object { \"$($_.ProcessId): $($_.CommandLine)\" }");

async function stepTestnetMining() {
  const downloaded = unpackMiner(minerZip);
  const want = sha256(downloaded);
  const installed = path.join(binDir, "ltr-miner.exe");
  state.miner = installed;
  const { main } = ui ?? (await openUi());
  const accepted = await chooseMiner(main, downloaded);
  if (accepted === "ready" && fs.existsSync(installed) && sha256(installed) === want) pass(`the miner of the published zip is accepted and copied to ${installed} (SHA-256 ${want})`);
  else throw new Error(`the miner of the zip: the app answered ${JSON.stringify(accepted)}; copy ${fs.existsSync(installed) ? sha256(installed) : "missing"}, zip ${want}`);
  const before = await appStatus();
  console.log(`the mining card before: ${JSON.stringify(before.mining)}`);
  if (!before.mining.offered) throw new Error("the mining card is not offered on testnet");

  await setMining(true);
  const started = Date.now();
  const end = started + 5 * 60_000;
  let seen = null;
  let lastLog = 0;
  while (Date.now() < end && !seen) {
    const s = await appStatus();
    const m = s.mining;
    if (Date.now() - lastLog >= 30_000) {
      lastLog = Date.now();
      console.log(`[mining ${since(started)}] state ${m.state}, hash rate ${m.hashrate ?? "none yet"}, threads ${m.threads}, note ${m.note ?? "none"}, ltr-miner.exe ${running("ltr-miner").map(([p]) => p).join(", ") || "not running"}`);
    }
    if (m.state === "off" && m.note) throw new Error(`mining stopped by itself: ${m.note}`);
    if (m.hashrate > 0 && running("ltr-miner").length > 0) seen = m;
    else await sleep(3_000);
  }
  if (!seen) {
    const s = await appStatus().catch(() => null);
    throw new Error(`no hash rate above 0 within 5 minutes: the card says ${JSON.stringify(s?.mining)}, ltr-miner.exe ${running("ltr-miner").length ? "runs" : "does not run"}`);
  }
  pass(`mining shows a hash rate of ${seen.hashrate} H/s after ${Math.round((Date.now() - started) / 1000)} s with ${seen.threads} thread(s), and ltr-miner.exe runs`);
  console.log(`ltr-miner.exe command line:\n${minerCommandLines()}`);
}

const minerPid = () => running("ltr-miner")[0]?.[0];
const kill = (pid) => spawnSync("taskkill", ["/PID", String(pid), "/F"]);
/** The card says "running" and an ltr-miner.exe other than `old` runs. */
const minesAgain = (what, ms, old) =>
  waitFor(what, ms, async () => {
    const pid = minerPid();
    return pid !== undefined && pid !== old && (await appStatus()).mining.state === "running" ? pid : false;
  });

/** The command Windows runs at sign-in (an elevated app writes it for the machine, as on this runner; a person's for the user). */
function signInEntry() {
  for (const root of ["HKCU", "HKLM"]) {
    const r = spawnSync("reg", ["query", `${root}\\Software\\Microsoft\\Windows\\CurrentVersion\\Run`, "/v", "Lataris"], { encoding: "utf8" });
    const command = /Lataris\s+REG_SZ\s+(.+)/.exec(r.stdout ?? "")?.[1]?.trim();
    if (r.status === 0 && command) return { root, command };
  }
  return null;
}
/** Run `command` as Windows does: the whole line to CreateProcess, with no shell. */
function runAtSignIn(command) {
  const out = psText(`(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = '${command.replaceAll("'", "''")}' }).ReturnValue`);
  if (out.trim() !== "0") throw new Error(`Windows did not start ${command}: ${out}`);
}
/** As when the computer loses its power: the app and everything it started end at once. */
async function powerOff() {
  await closeUi();
  killLeftovers();
  await waitFor("every Lataris process to be gone", 60_000, () => alive().length === 0);
}

async function stepTestnetKeepsGoing() {
  const first = minerPid();
  kill(first);
  const second = await minesAgain("the miner to be started again", 60_000, first);
  pass(`ltr-miner.exe (${first}) ended behind the app's back: it was started again by itself (${second})`);

  const node = running("latarisd")[0][0];
  kill(node);
  const third = await minesAgain("the node and the miner to come back", limit(300_000), second);
  pass(`latarisd.exe (${node}) ended behind the app's back: the node (${running("latarisd")[0]?.[0]}) and mining (${third}) came back by themselves`);

  const entry = signInEntry();
  const p = (await appStatus()).preferences;
  if (entry && /--background/.test(entry.command) && p.start_at_login && p.keep_running) pass(`starting mining turned on the start at sign-in (${entry.root}: ${entry.command}) and running in the background`);
  else throw new Error(`after Start the sign-in entry is ${JSON.stringify(entry)}, the preferences ${JSON.stringify(p)}`);

  await powerOff();
  const t0 = Date.now();
  runAtSignIn(entry.command);
  state.appPid = await waitFor("the app at sign-in", 60_000, () => running("lataris-desktop")[0]?.[0]);
  await openUi();
  await minesAgain("mining after the restart, with nothing pressed", limit(300_000), third);
  pass(`after a restart the app started from its sign-in entry and mined by itself ${Math.round((Date.now() - t0) / 1000)} s later`);
  const windows = lib.appWindows(state.appPid).output;
  const shown = windows.split(/\r?\n/).filter((l) => /Tauri Window visible/.test(l));
  if (shown.length === 0) pass("it did so from the tray: no window opened by itself");
  else fail(`windows opened by themselves at sign-in: ${shown.join("; ")}`);
}

async function stepTestnetStaysOff() {
  const p = (await appStatus()).preferences;
  if (!p.mining_on && !p.start_at_login && !p.keep_running && signInEntry() === null) pass("Stop turned the start at sign-in and the background off again, and forgot mining");
  else fail(`after Stop the preferences are ${JSON.stringify(p)}, the sign-in entry ${JSON.stringify(signInEntry())}`);
  await powerOff();
  startWindowsApp("a", "app-testnet-after-stop.log");
  state.appPid = await waitFor("the app", 60_000, () => running("lataris-desktop")[0]?.[0]);
  await openUi();
  await waitFor("the app to run", limit(300_000), async () => {
    const s = await appStatus();
    return s.phase === "running" && s.wallet_info?.loaded;
  });
  await sleep(20_000);
  const m = (await appStatus()).mining;
  if (m.state === "off" && running("ltr-miner").length === 0) pass("started again after Stop, the app does not mine");
  else fail(`started again after Stop, the app's mining state is ${m.state}, ltr-miner.exe ${minerPid() ?? "does not run"}`);
}

async function stepTestnetStop() {
  await setMining(false);
  const t0 = Date.now();
  const gone = await waitFor("ltr-miner.exe to end", 30_000, () => running("ltr-miner").length === 0).then(() => true, () => false);
  if (gone) pass(`mining stopped: ltr-miner.exe was gone ${Math.round((Date.now() - t0) / 1000)} s after Stop`);
  else {
    fail("ltr-miner.exe still runs 30 s after mining was stopped");
    for (const [pid] of running("ltr-miner")) spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"]);
  }
  const s = await appStatus();
  if (s.mining.state === "off") pass("the app's mining state is off");
  else fail(`the app's mining state after Stop is ${s.mining.state}`);
}

async function stepTestnetGuided() {
  const address = state.wallets.testnet.address;
  const guided = startGuided(state.miner, address, "guided-testnet");
  const started = Date.now();
  let text = "";
  let rate = null;
  let found = false;
  try {
    await waitFor("the guided start's hash rate", limit(300_000), () => {
      text = guided.text();
      found = /Found the Lataris desktop app's node on the testnet network/.test(text);
      rate = progressRates(text).find((r) => r > 0) ?? null;
      return found && rate !== null;
    });
  } catch (e) {
    console.log(e.message);
  }
  console.log(`ltr-miner.exe (guided) command line:\n${minerCommandLines()}`);
  await stopGuided(guided.pid);
  text = guided.text();
  console.log(`the guided start's window:\n${text.split(/\r?\n/).slice(-30).join("\n")}`);
  if (found && rate !== null) pass(`opened as File Explorer opens it, ltr-miner.exe found the app's node on the testnet network, took the address ${address} and showed a hash rate of ${rate} H/s after ${Math.round((Date.now() - started) / 1000)} s`);
  else fail(`ltr-miner.exe opened as File Explorer opens it: ${found ? "found the app's node" : "did not find the app's node"}, ${rate !== null ? `hash rate ${rate} H/s` : "no hash rate shown"}`);
  if (running("ltr-miner").length === 0) pass("the guided miner is gone after it was ended by its PID");
  else {
    fail("an ltr-miner.exe is still running after the guided start was ended");
    for (const [pid] of running("ltr-miner")) spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"]);
  }
}

// ---- the run -----------------------------------------------------------------------------------------------------

console.log(`live.mjs: ${new Date().toISOString()}, installer ${installer}, miner zip ${minerZip}, logs in ${out}`);
console.log(`Defender: ${powershell("try { $s = Get-MpComputerStatus; \"real-time $($s.RealTimeProtectionEnabled), behaviour $($s.BehaviorMonitorEnabled), signatures $($s.AntivirusSignatureVersion); exclusions: $((Get-MpPreference).ExclusionPath -join ', ')\" } catch { \"not available: $_\" }")}`);

try {
  // A. main
  ok.install = await step("A1. silent installation of the published installer", stepInstall);
  ok.firstRun = ok.install ? await step("A2. first-run screen: the default folder, the main network", stepMainFirstRun) : (skip("A2", "A1"), false);
  ok.sync = ok.firstRun ? await step("A3. the node syncs from the public seeds to the explorer's tip", stepMainSync) : (skip("A3", "A2"), false);
  ok.wallet = ok.firstRun ? await step("A4. a wallet is created, its address starts with lt1", stepMainWallet) : (skip("A4", "A2"), false);
  if (ok.firstRun) {
    await step("A5. the mining card is offered", stepMainCard);
    await step("A6. mining is never started on main", stepMainNeverMines);
  } else skip("A5 and A6", "A2");

  // B. reinstall over the running app
  if (ok.firstRun) ok.reinstall = await step("B. the same installer over the running app", stepReinstall);
  else skip("B", "A2");

  // C. testnet, an unusual data folder
  if (ok.install) {
    const closed = await step("C1. the app is quit and nothing is left", stepQuitMain);
    if (!closed) killLeftovers();
    ok.testFirstRun = await step("C2. first-run screen again: Testnet and a typed folder with spaces and accents", stepTestnetFirstRun);
    ok.testSync = ok.testFirstRun ? await step("C3. the testnet node syncs from the public seeds to the explorer's tip", stepTestnetSync) : (skip("C3", "C2"), false);
    ok.testWallet = ok.testFirstRun ? await step("C3b. a wallet is created, its address starts with tlt1", stepTestnetWallet) : (skip("C3b", "C2"), false);
    ok.testMining = ok.testWallet ? await step("C4. the published miner is accepted and mines on testnet", stepTestnetMining) : (skip("C4", "C3b"), false);
    ok.keeps = ok.testMining ? await step("C4b. mining keeps itself going: killed, crashed, restarted", stepTestnetKeepsGoing) : (skip("C4b", "C4"), false);
    if (ok.testFirstRun) {
      // Whatever happened in C4, mining is stopped here (Stop is always allowed).
      ok.stop = await step("C5. mining stops", stepTestnetStop);
      if (ok.keeps && ok.stop) await step("C5b. after Stop nothing starts by itself", stepTestnetStaysOff);
      else skip("C5b", "C4b and C5");
    }
    if (ok.testWallet && fs.existsSync(path.join(binDir, "ltr-miner.exe"))) await step("C6. the miner opened as File Explorer opens it", stepTestnetGuided);
    else skip("C6", "C4 (the accepted miner) and C3b");
  } else skip("C", "A1");

  // D. quit as a person does
  if (state.appPid && running("lataris-desktop").length > 0) await step("D. the app is quit as a person quits it", () => quitAsAPerson("after quitting"));
  else if (alive().length === 0) console.log("D: the app is not running (it was not started, or it ended): nothing to quit");
} catch (e) {
  fail(`live.mjs: ${e.message ?? e}`);
  await diagnoseLive("the run itself").catch(() => {});
} finally {
  await closeUi();
  const stray = alive();
  if (stray.length > 0) {
    console.log(`left running at the end, ended by PID: ${stray.join(", ")}`);
    killLeftovers();
  }
  lib.clearBrowserPolicy();
  // What Defender did during the run. Anything in the app's own files is a failure; the miner is reported, as defender.ps1 does.
  const found = detections();
  console.log(`Defender's detections during the run: ${found.length === 0 ? "none" : JSON.stringify(found)}`);
  const ours = found.filter((d) => (d.resources ?? []).some((r) => /Programs\\Lataris|lataris-desktop|latarisd|ltr-walletd|ltr-wallet-cli|Lataris Desktop/i.test(String(r)) && !/ltr-miner/i.test(String(r))));
  if (ours.length > 0) fail(`Microsoft Defender detected the app's own files: ${JSON.stringify(ours)}`);
  else pass("Microsoft Defender detected none of the app's own programs");
  const failed = lib.failures();
  console.log(`live.mjs: ${failed === 0 ? "all passed" : `${failed} FAILED`} after ${since()}; logs and screenshots in ${out}`);
  process.exitCode = failed === 0 ? 0 : 1;
}
