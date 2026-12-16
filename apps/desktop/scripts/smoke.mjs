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
// 7. Windows: the uninstaller runs silently and leaves neither the files, the uninstall entry nor the lataris:
//    link handler.
//
// Exit status 0 when every step passed. Playwright comes from the workspace (apps/wallet-web's
// @playwright/test, `pnpm install --frozen-lockfile` first); no browser is downloaded.

import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { findCdp } from "./cdp.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../../..");
const IDENTIFIER = "org.lataris.desktop";
const NODE_PORT = 47572;
const WALLET_PORT = 47574;
const CDP_PORT = 9222;
const PASSWORD = "smoke-test-password-1";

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

let failures = 0;
const pass = (m) => console.log(`PASS ${m}`);
const fail = (m) => {
  console.log(`FAIL ${m}`);
  failures += 1;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitFor(what, ms, probe) {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    try {
      const v = await probe();
      if (v !== undefined && v !== false) return v;
    } catch (e) {
      last = e;
    }
    await sleep(500);
  }
  throw new Error(`timed out after ${ms / 1000}s waiting for ${what}${last ? `: ${last.message ?? last}` : ""}`);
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
const instdir = windows ? path.join(process.env.LOCALAPPDATA, "Programs", "Lataris") : null;
const binDir = windows ? path.join(instdir, "bin") : path.join(appBundle, "Contents", "Resources", "bin");
const exe = (n) => (windows ? `${n}.exe` : n);
const uninstallKey = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Lataris";
// lataris: links: the installer registers the scheme for the user (and removes it on uninstall), the .app
// declares it in Info.plist (tauri.conf.json, plugins.deep-link).
const linkKey = "HKCU\\Software\\Classes\\lataris\\shell\\open\\command";

/** The running processes as [pid, image name or command]. */
function processes() {
  if (windows) {
    const csv = execFileSync("tasklist", ["/FO", "CSV", "/NH"], { encoding: "utf8" });
    return csv
      .split(/\r?\n/)
      .filter(Boolean)
      .map((l) => l.split('","').map((f) => f.replace(/^"|"$/g, "")))
      .map((f) => [Number(f[1]), f[0]]);
  }
  return execFileSync("ps", ["-axo", "pid=,comm="], { encoding: "utf8" })
    .split("\n")
    .map((l) => l.trim().match(/^(\d+)\s+(.*)$/))
    .filter(Boolean)
    .map((m) => [Number(m[1]), path.basename(m[2])]);
}
const running = (name) => processes().filter(([, n]) => n.toLowerCase() === exe(name).toLowerCase());

/** WebView2's machine policy for extra browser arguments: honoured by an elevated app, unlike the environment. */
const policyKey = "HKLM\\Software\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments";
let policySet = false;
function setBrowserPolicy(value) {
  const r = spawnSync("reg", ["add", policyKey, "/v", "*", "/t", "REG_SZ", "/d", value, "/f"], { encoding: "utf8" });
  policySet = r.status === 0;
  console.log(policySet ? `the WebView2 policy ${policyKey} is set` : `cannot set ${policyKey} (${(r.stderr || r.stdout).trim()}); the environment variable alone is left`);
}
function clearBrowserPolicy() {
  if (policySet) spawnSync("reg", ["delete", policyKey, "/v", "*", "/f"], { encoding: "utf8" });
  policySet = false;
}
const powershell = (command) => spawnSync("powershell", ["-NoProfile", "-Command", command], { encoding: "utf8" }).stdout?.trim() ?? "";
const elevated = () => powershell("([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)") === "True";

/** The app's data folder: its log is in logs/ there. */
const dataFolder = windows
  ? path.join(process.env.LOCALAPPDATA, "Lataris Desktop")
  : path.join(os.homedir(), "Library", "Application Support", "Lataris Desktop");

/** The processes whose image name starts with one of `names`, each under its parent (Windows: CIM; macOS: ps). */
function processTree(names) {
  const rows = windows
    ? [JSON.parse(powershell("Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name | ConvertTo-Json -Compress") || "[]")]
        .flat()
        .map((r) => ({ pid: r.ProcessId, ppid: r.ParentProcessId, name: r.Name }))
    : execFileSync("ps", ["-axo", "pid=,ppid=,comm="], { encoding: "utf8" })
        .split("\n")
        .map((l) => l.trim().match(/^(\d+)\s+(\d+)\s+(.*)$/))
        .filter(Boolean)
        .map((m) => ({ pid: Number(m[1]), ppid: Number(m[2]), name: path.basename(m[3]) }));
  const mine = rows.filter((r) => names.some((x) => r.name.toLowerCase().startsWith(x)));
  const ids = new Set(mine.map((r) => r.pid));
  const byPid = new Map(rows.map((r) => [r.pid, r]));
  const children = (pid) => mine.filter((r) => r.ppid === pid);
  const lines = [];
  const walk = (r, depth) => {
    lines.push(`${"  ".repeat(depth)}${r.name} (${r.pid})`);
    for (const c of children(r.pid)) walk(c, depth + 1);
  };
  // Roots: those whose parent is not one of them; the parent's name says who started them.
  for (const r of mine.filter((x) => !ids.has(x.ppid))) {
    const parent = byPid.get(r.ppid);
    lines.push(`started by ${parent ? `${parent.name} (${parent.pid})` : `a process that has ended (${r.ppid})`}:`);
    walk(r, 1);
  }
  return lines.join("\n");
}

/** The windows of process `pid` (Windows), and with `close`, WM_CLOSE to the visible one with that title. */
function appWindows(pid, close) {
  const argv = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", path.join(here, "windows.ps1"), "-ProcessId", String(pid)];
  if (close) argv.push("-Close", close);
  const r = spawnSync("powershell", argv, { encoding: "utf8" });
  return { status: r.status, output: `${r.stdout ?? ""}${r.stderr ?? ""}`.trim() };
}

/** What a failed start needs to be read from the job's log: the app's own log, the processes, how WebView2 was started. */
function diagnose() {
  try {
    console.log("---- diagnostics ----");
    const logFile = path.join(out, "app.log");
    if (fs.existsSync(logFile)) {
      const text = fs.readFileSync(logFile, "utf8");
      console.log(`app.log (${text.length} bytes):\n${text.split("\n").slice(-60).join("\n") || "(empty)"}`);
    }
    const names = ["lataris-desktop", "latarisd", "ltr-walletd", "msedgewebview2"];
    const list = processes().filter(([, n]) => names.some((x) => n.toLowerCase().startsWith(x)));
    console.log(`processes: ${list.map(([pid, n]) => `${n}(${pid})`).join(", ") || "none"}`);
    console.log(`process tree:\n${processTree(names) || "(none of them runs)"}`);
    const appLog = path.join(dataFolder, "logs", "lataris-desktop.log");
    if (fs.existsSync(appLog)) {
      const text = fs.readFileSync(appLog, "utf8");
      console.log(`the app's own log ${appLog} (${text.length} bytes, the last 80 lines):\n${text.split("\n").slice(-80).join("\n")}`);
    } else console.log(`the app's own log ${appLog} does not exist`);
    if (windows) {
      for (const [pid] of running("lataris-desktop")) console.log(`windows of lataris-desktop.exe (${pid}):\n${appWindows(pid).output || "(none)"}`);
      console.log(`this process is elevated: ${elevated()} (the app inherits that; WebView2 then ignores WEBVIEW2_* variables)`);
      console.log(`policy key: ${spawnSync("reg", ["query", policyKey], { encoding: "utf8" }).stdout?.trim() || "absent"}`);
      console.log(`WebView2 browser command lines:\n${powershell("Get-CimInstance Win32_Process -Filter \"name='msedgewebview2.exe'\" | Where-Object { $_.CommandLine -notmatch '--type=' } | ForEach-Object { $_.CommandLine }") || "(no browser process)"}`);
      console.log(`TCP ports listening in 9000-9999:\n${execFileSync("netstat", ["-ano", "-p", "TCP"], { encoding: "utf8" }).split(/\r?\n/).filter((l) => /LISTENING/.test(l) && /:9\d{3}\s/.test(l)).join("\n") || "(none)"}`);
    }
  } catch (e) {
    console.log(`diagnostics failed: ${e.message ?? e}`);
  }
}

async function rpc(port, cookie, method, params = []) {
  const auth = Buffer.from(fs.readFileSync(cookie, "utf8").trim()).toString("base64");
  const r = await fetch(`http://127.0.0.1:${port}/`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Basic ${auth}` },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const body = await r.json();
  if (body.error) throw new Error(`${method}: ${body.error.message}`);
  return body.result;
}
const nodeCookie = path.join(datadir, "regtest", ".cookie");
const walletDir = path.join(datadir, "regtest", "wallet");

/** ltr-wallet-cli of the installed app, against the app's wallet service; `input` goes to its stdin. */
function cli(cliArgs, input) {
  const r = spawnSync(path.join(binDir, exe("ltr-wallet-cli")), cliArgs, {
    input: input ?? "",
    encoding: "utf8",
    env: { ...process.env, LTR_NETWORK: "regtest", LTR_WALLETDIR: walletDir, LTR_WALLET_RPCPORT: String(WALLET_PORT) },
  });
  if (r.status !== 0) throw new Error(`ltr-wallet-cli ${cliArgs.join(" ")}: exit ${r.status}: ${r.stderr || r.stdout}`);
  return r.stdout.trim();
}
const json = (text) => {
  try {
    return JSON.parse(text);
  } catch {
    return text.replace(/^"|"$/g, "");
  }
};
const addressOf = (v) => (typeof v === "string" ? v : (v.address ?? v.addr));

const sha256 = (file) => createHash("sha256").update(fs.readFileSync(file)).digest("hex");

/**
 * 5b: the miner of the zip goes through the app's accept path, then mines on regtest. `pages` lists the
 * app's WebView2 pages over CDP, `address` is where the block's reward goes.
 */
async function minerStep(pages, address) {
  const unpack = path.join(out, "miner-zip");
  fs.mkdirSync(unpack, { recursive: true });
  // Windows' own tar.exe (bsdtar, which reads zip files); Git's GNU tar earlier in PATH does not, and a failing
  // Expand-Archive in Windows PowerShell still exits 0.
  const tar = path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
  const r = spawnSync(tar, ["-xf", path.resolve(minerZip), "-C", unpack], { encoding: "utf8" });
  if (r.status !== 0) throw new Error(`the miner zip could not be unpacked (${tar}, exit ${r.status}): ${r.stderr || r.stdout || r.error}`);
  const found = fs.readdirSync(unpack, { recursive: true }).filter((f) => path.basename(String(f)) === "ltr-miner.exe");
  if (found.length !== 1) {
    const all = fs.readdirSync(unpack, { recursive: true }).map(String).join(", ");
    throw new Error(`the miner zip holds ${found.length} ltr-miner.exe files once unpacked (antivirus may have removed it); unpacked: ${all || "nothing"}; tar said: ${(r.stdout + r.stderr).trim() || "nothing"}`);
  }
  const downloaded = path.join(unpack, String(found[0]));
  const want = sha256(downloaded);
  const installed = path.join(binDir, "ltr-miner.exe");
  if (fs.existsSync(installed)) throw new Error("ltr-miner.exe is in the installation before it was chosen");

  // The app's own window (the wallet's is another window, and the app's commands answer only the main one).
  const main = await waitFor("the app's main window", 60_000, () => pages().find((p) => /^https?:\/\/tauri\.localhost|^tauri:/.test(p.url())));
  const choose = (file) => main.evaluate((f) => window.__TAURI_INTERNALS__.invoke("accept_miner", { path: f }), file);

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
  const input = path.join(out, "guided-input.txt");
  // .log: the job keeps the smoke folder's logs.
  const output = path.join(out, "guided-output.log");
  const errors = path.join(out, "guided-errors.log");
  const pidFile = path.join(out, "guided-pid.txt");
  fs.writeFileSync(input, `${address}\r\n`);
  const before = await rpc(NODE_PORT, nodeCookie, "getblockcount");
  const q = (s) => `'${s.replaceAll("'", "''")}'`;
  // The PID through a file, and PowerShell's own output ignored: the miner inherits PowerShell's handles, so a pipe
  // from PowerShell would stay open as long as the miner runs, and waiting for its end would wait for the miner.
  const ps = spawnSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-Command",
      `(Start-Process -FilePath ${q(miner)} -RedirectStandardInput ${q(input)} -RedirectStandardOutput ${q(output)} -RedirectStandardError ${q(errors)} -PassThru).Id | Set-Content -Path ${q(pidFile)}`,
    ],
    { stdio: "ignore", timeout: 60_000 },
  );
  const pid = fs.existsSync(pidFile) ? Number.parseInt(fs.readFileSync(pidFile, "utf8").trim(), 10) : 0;
  if (!pid) throw new Error(`Start-Process did not start ltr-miner.exe (PowerShell: ${ps.status ?? ps.error?.message})`);
  let after = before;
  try {
    after = await waitFor("a block mined by the guided start", 240_000, async () => {
      const h = await rpc(NODE_PORT, nodeCookie, "getblockcount");
      return h > before ? h : false;
    });
  } catch (e) {
    console.log(e.message);
  }
  spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"]);
  await sleep(1_000);
  const read = (f) => (fs.existsSync(f) ? fs.readFileSync(f, "utf8") : "");
  const text = `${read(output)}\n${read(errors)}`;
  const found = /Found the Lataris desktop app's node on the regtest network/.test(text);
  if (after > before && found && /Mining to /.test(text)) {
    pass(`opened as File Explorer opens it, ltr-miner.exe found the app's node, took the address and mined a block (height ${before} to ${after})`);
  } else {
    console.log(`guided start's window:\n${text.split(/\r?\n/).slice(-40).join("\n")}`);
    fail(`ltr-miner.exe opened as File Explorer opens it: ${found ? "found the app's node" : "did not find the app's node"}, height ${before} to ${after}`);
  }
}

let app = null;
let appPid = 0;

/** Windows: start the installed app with WebView2's debugging port open; `flags` is the app.log open mode. */
function startWindowsApp(flags) {
  const log = fs.openSync(path.join(out, "app.log"), flags);
  return spawn(path.join(instdir, "lataris-desktop.exe"), [], {
    stdio: ["ignore", log, log],
    env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${CDP_PORT}` },
  });
}

/** Windows: connect Playwright to the app's WebView2 and return its main window's page. */
async function connectMainWindow() {
  const { chromium } = createRequire(path.join(repo, "apps/wallet-web/package.json"))("@playwright/test");
  const cdp = await waitFor("WebView2's debugging port", 120_000, async () => {
    const { base, errors } = await findCdp(CDP_PORT);
    if (!base) throw new Error(errors.join("; "));
    return base;
  });
  const browser = await chromium.connectOverCDP(cdp);
  const main = await waitFor("the app's main window", 60_000, () =>
    browser.contexts().flatMap((c) => c.pages()).find((p) => /^https?:\/\/tauri\.localhost|^tauri:/.test(p.url())));
  return { browser, main };
}

const readable = (text) => text.replace(/[\u200b\s]+/g, " ").trim();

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

/** Close the app as a user does and wait for it, latarisd and ltr-walletd to be gone. */
async function closeApp(pid) {
  // Windows: WM_CLOSE to the app's main window, which is what the close button sends. Not `taskkill /PID`:
  // that posts WM_CLOSE to every top-level window of the process, the hidden ones its libraries keep for
  // their own use (the event loop's message target, the single-instance and tray windows) too, and a
  // default close destroys those; and not with /T, which gives up on the app itself because WebView2's
  // helpers have no window to close.
  if (windows) {
    const closed = appWindows(pid, "Lataris");
    console.log(`the app's windows, and the close:\n${closed.output}`);
    if (closed.status !== 0) throw new Error(`the app's main window could not be closed (${closed.status})`);
  } else spawnSync("osascript", ["-e", 'tell application "Lataris" to quit'], { stdio: "inherit" });
  const gone = () => ["lataris-desktop", "latarisd", "ltr-walletd"].every((n) => running(n).length === 0);
  await waitFor("the app, latarisd and ltr-walletd to exit", 60_000, gone);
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
  console.log(`smoke.mjs: ${failures === 0 ? "all passed" : `${failures} FAILED`}; logs and screenshots in ${out}`);
  process.exitCode = failures === 0 ? 0 : 1;
}
