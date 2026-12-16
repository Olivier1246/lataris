// Helpers of the packaged-app tests, shared by smoke.mjs (regtest: CI's windows-smoke and macos-smoke) and live.mjs
// (the published files on the real networks: .github/workflows/windows-live.yml). Waiting, the node's RPC, the wallet's
// command line, the Windows app started with WebView2's debugging port open, found over CDP and closed as a person
// closes it, the miner's zip, the miner opened as File Explorer opens it, and the diagnostics of a failed start.
// Moved here from smoke.mjs as they were; what is in `createSmoke` depends on the run's folders and platform.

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
export const IDENTIFIER = "org.lataris.desktop";
export const NODE_PORT = 47572;
export const WALLET_PORT = 47574;
export const CDP_PORT = 9222;
export const PASSWORD = "smoke-test-password-1";

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export async function waitFor(what, ms, probe) {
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

export const powershell = (command) => spawnSync("powershell", ["-NoProfile", "-Command", command], { encoding: "utf8" }).stdout?.trim() ?? "";
export const elevated = () => powershell("([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)") === "True";

export async function rpc(port, cookie, method, params = []) {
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

export const json = (text) => {
  try {
    return JSON.parse(text);
  } catch {
    return text.replace(/^"|"$/g, "");
  }
};
export const addressOf = (v) => (typeof v === "string" ? v : (v.address ?? v.addr));

export const sha256 = (file) => createHash("sha256").update(fs.readFileSync(file)).digest("hex");

export const readable = (text) => text.replace(/[\u200b\s]+/g, " ").trim();

/**
 * A hash rate as ltr-miner prints it (`si` in bins/ltr-miner/src/miner.rs: `263H/s`, `1.25 kH/s`, `4.00 MH/s`), in hashes
 * a second; null when `text` is not one.
 */
export function parseHashrate(text) {
  const m = /^\s*(\d+(?:\.\d+)?)\s*([kMGTPE]?)H\/s\s*$/.exec(text);
  if (!m) return null;
  const factor = { "": 1, k: 1e3, M: 1e6, G: 1e9, T: 1e12, P: 1e15, E: 1e18 }[m[2]];
  return Math.floor(Number(m[1]) * factor);
}

/** The hash rates of the miner's `progress hashrate="..."` lines in `text` (its output, colour codes ignored), in order. */
export function progressRates(text) {
  const plain = text.replace(/\u001b\[[0-9;]*m/g, "");
  return [...plain.matchAll(/progress\s+hashrate="([^"]+)"/g)].map((m) => parseHashrate(m[1])).filter((r) => r !== null);
}

/**
 * The tip height an explorer shows: `GET /api/summary` answers `{"tip": {"height": n, ...}, ...}`
 * (crates/ltr-explorer's Explorer::summary, apps/explorer-web/src/apidocs.ts); `/api/health`'s `height` is the
 * fallback. `fetchImpl` is for tests.
 */
export async function explorerTip(base, fetchImpl = fetch) {
  const problems = [];
  for (const route of ["/api/summary", "/api/health"]) {
    try {
      const r = await fetchImpl(`${base}${route}`, {
        headers: { "user-agent": "lataris-windows-live (GitHub Actions)", accept: "application/json" },
        signal: AbortSignal.timeout(15_000),
      });
      const text = await r.text();
      if (!r.ok) {
        problems.push(`${route}: HTTP ${r.status} ${text.slice(0, 120)}`);
        continue;
      }
      const body = JSON.parse(text);
      const height = route === "/api/summary" ? body.tip?.height : body.height;
      if (Number.isInteger(height) && height >= 0) return height;
      problems.push(`${route}: no tip height in ${text.slice(0, 120)}`);
    } catch (e) {
      problems.push(`${route}: ${e.cause?.code ?? e.message ?? e}`);
    }
  }
  throw new Error(`${base} gave no tip height (${problems.join("; ")})`);
}

/** WebView2's machine policy for extra browser arguments: honoured by an elevated app, unlike the environment. */
const policyKey = "HKLM\\Software\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments";

/**
 * The helpers bound to one run: `out` is the folder of logs and screenshots, `datadir` the regtest data folder
 * (smoke.mjs; live.mjs gives each network's folders to the helpers that take them), `windows` the platform
 * (Windows: the installer's app; otherwise macOS's `appBundle`).
 */
export function createSmoke({ out, datadir, windows, appBundle }) {
  let failures = 0;
  const pass = (m) => console.log(`PASS ${m}`);
  const fail = (m) => {
    console.log(`FAIL ${m}`);
    failures += 1;
  };

  const instdir = windows ? path.join(process.env.LOCALAPPDATA, "Programs", "Lataris") : null;
  const binDir = windows ? path.join(instdir, "bin") : path.join(appBundle, "Contents", "Resources", "bin");
  const exe = (n) => (windows ? `${n}.exe` : n);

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

  const nodeCookie = path.join(datadir, "regtest", ".cookie");
  const walletDir = path.join(datadir, "regtest", "wallet");

  /**
   * ltr-wallet-cli of the installed app, against the app's wallet service; `input` goes to its stdin. `target` is the
   * network, wallet folder and wallet service port (regtest's, unless live.mjs names others); `timeout` (ms) ends
   * a command that does not answer (none by default).
   */
  function cli(cliArgs, input, target = { network: "regtest", walletDir, port: WALLET_PORT }, timeout = undefined) {
    const r = spawnSync(path.join(binDir, exe("ltr-wallet-cli")), cliArgs, {
      input: input ?? "",
      encoding: "utf8",
      timeout,
      env: { ...process.env, LTR_NETWORK: target.network, LTR_WALLETDIR: target.walletDir, LTR_WALLET_RPCPORT: String(target.port) },
    });
    if (r.status !== 0) throw new Error(`ltr-wallet-cli ${cliArgs.join(" ")}: exit ${r.status}: ${r.stderr || r.stdout || r.error?.message}`);
    return r.stdout.trim();
  }

  /**
   * The miner's zip unpacked under `<out>/miner-zip`; the path of the one ltr-miner.exe in it. Windows' own tar.exe
   * (bsdtar, which reads zip files); Git's GNU tar earlier in PATH does not, and a failing Expand-Archive in Windows
   * PowerShell still exits 0.
   */
  function unpackMiner(minerZip) {
    const unpack = path.join(out, "miner-zip");
    fs.mkdirSync(unpack, { recursive: true });
    const tar = path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
    const r = spawnSync(tar, ["-xf", path.resolve(minerZip), "-C", unpack], { encoding: "utf8" });
    if (r.status !== 0) throw new Error(`the miner zip could not be unpacked (${tar}, exit ${r.status}): ${r.stderr || r.stdout || r.error}`);
    const found = fs.readdirSync(unpack, { recursive: true }).filter((f) => path.basename(String(f)) === "ltr-miner.exe");
    if (found.length !== 1) {
      const all = fs.readdirSync(unpack, { recursive: true }).map(String).join(", ");
      throw new Error(`the miner zip holds ${found.length} ltr-miner.exe files once unpacked (antivirus may have removed it); unpacked: ${all || "nothing"}; tar said: ${(r.stdout + r.stderr).trim() || "nothing"}`);
    }
    return path.join(unpack, String(found[0]));
  }

  /** The app's accept_miner command (the mining card's "Choose ltr-miner.exe" goes through it) for `file`, from its main window `main`. */
  const chooseMiner = (main, file) => main.evaluate((f) => window.__TAURI_INTERNALS__.invoke("accept_miner", { path: f }), file);

  /**
   * `miner` opened as File Explorer opens it: no arguments and a console window of its own (Start-Process without
   * -NoNewWindow), the address typed into it (its standard input, from a file). `tag` names the window's files in `out`.
   * Returns the miner's PID and a function that reads what its window showed so far.
   */
  function startGuided(miner, address, tag = "guided") {
    const input = path.join(out, `${tag}-input.txt`);
    // .log: the job keeps the smoke folder's logs.
    const output = path.join(out, `${tag}-output.log`);
    const errors = path.join(out, `${tag}-errors.log`);
    const pidFile = path.join(out, `${tag}-pid.txt`);
    fs.writeFileSync(input, `${address}\r\n`);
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
    const read = (f) => (fs.existsSync(f) ? fs.readFileSync(f, "utf8") : "");
    return { pid, text: () => `${read(output)}\n${read(errors)}` };
  }

  /** End the miner of `startGuided` (and anything it started) by its PID. */
  async function stopGuided(pid) {
    spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"]);
    await sleep(1_000);
  }

  /** Windows: start the installed app with WebView2's debugging port open; `flags` is the log file's open mode. */
  function startWindowsApp(flags, logName = "app.log") {
    const log = fs.openSync(path.join(out, logName), flags);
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

  return {
    pass,
    fail,
    failures: () => failures,
    instdir,
    binDir,
    exe,
    processes,
    running,
    setBrowserPolicy,
    clearBrowserPolicy,
    dataFolder,
    processTree,
    appWindows,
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
  };
}
