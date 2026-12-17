// The claims and figures of facts.ts, checked against the documents they come from, and against the pages
// that show them (on the text a reader sees).
import { readdirSync } from "node:fs";
import { formatDate, formatNumber } from "@ltr/ui-kit";
import { describe, expect, it } from "vitest";
import {
  BENCH_MACHINE,
  DESKTOP_INSTALLERS,
  DESKTOP_REQUIREMENTS,
  type DocStatus,
  HASH_RATES,
  MAIN_GENESIS,
  MINING_MACHINE,
  RAW_VERIFY,
  SWAP,
  STATUS,
  TESTNET,
  WORST_CASE,
} from "./facts";
import { MAIN_EXPLORER_URL, SEEDS, TESTNET_POOL, TESTNET_POOL_RUNS, TESTNET_SERVICES, WEB_WALLET_URL } from "./links";
import { DEVNET, formatInt, formatLtr, MAIN } from "./monetary";
import { net } from "./networks";
import { htmlText, pageHtml, pageText } from "./render.test-helpers";
import { REPO, repoText } from "./repo.test-helpers";

/** Whitespace runs (line breaks included) as one space, so a quote need not follow a document's wrapping. */
function flat(text: string): string {
  return text.replace(/\s+/g, " ");
}

/** A document's text as a reader of the rendered page would compare it: Markdown's code and emphasis marks
 * dropped, whitespace runs as one space. */
function docWords(doc: string): string {
  return flat(repoText(doc)).replace(/[`*]/g, "");
}

/** The part of `text` under the heading `heading`, up to the next heading of the same level or higher. */
function sectionOf(text: string, heading: string): string {
  const start = text.indexOf(`\n${heading}\n`);
  if (start < 0) return "";
  const level = heading.split(" ")[0] ?? "";
  const rest = text.slice(start + heading.length + 2);
  const next = rest.search(new RegExp(`^#{1,${level.length}} `, "m"));
  return next < 0 ? rest : rest.slice(0, next);
}

/** `words` are both in the document `doc` and on the page at `path`: the page says what its source says.
 * The page sets apostrophes as typographic ones (’) where the document, plain text, has straight ones. */
function sameWords(doc: string, path: string, words: string) {
  const plainWords = words.replace(/’/g, "'");
  expect(docWords(doc), `${doc} no longer says: ${plainWords}`).toContain(plainWords);
  expect(pageText(path), `${path} does not say: ${words}`).toContain(words);
}

/** The cells of the first table row of `doc` whose first cell is `first`, trimmed, bold marks removed. */
function row(doc: string, first: string, after = ""): string[] {
  const text = repoText(doc);
  const from = after ? text.indexOf(after) : 0;
  expect(from, `${doc}: no "${after}"`).toBeGreaterThanOrEqual(0);
  const line = text
    .slice(from)
    .split("\n")
    .find((l) => l.startsWith(`| ${first} |`));
  if (!line) throw new Error(`${doc}: no row "${first}" after "${after}"`);
  return line
    .split("|")
    .slice(1, -1)
    .map((c) => c.trim().replace(/\*\*/g, ""));
}

describe("every claim has its supporting words in its document", () => {
  it.each(Object.entries(STATUS))("%s", (_id, s) => {
    expect(flat(repoText(s.doc)), `${s.doc} no longer says: ${s.quote}`).toContain(flat(s.quote));
  });

  it.each(Object.entries(STATUS as Record<string, DocStatus>).filter(([, s]) => s.section !== undefined))(
    "%s: the words are in the section that reports the result",
    (_id, s) => {
      const section = sectionOf(repoText(s.doc), s.section ?? "");
      expect(section, `${s.doc}: no section "${s.section}"`).not.toBe("");
      expect(flat(section), `${s.doc}, ${s.section}: ${s.quote}`).toContain(flat(s.quote));
    },
  );

  it("claims that rest on a result quote the result, not the document's introduction", () => {
    // A first line describing a thing says nothing about whether it is done.
    for (const id of ["pos", "poolPayouts", "desktopInstallers"] as const) {
      const s: DocStatus = STATUS[id];
      expect(s.section, id).toBeDefined();
      const intro = flat(repoText(s.doc)).slice(0, 400);
      expect(intro, `${id} quotes the opening of ${s.doc}`).not.toContain(flat(s.quote));
    }
  });

  it("CI runs on GitHub: no page or claim says otherwise", () => {
    expect(STATUS.ci.status).toBe("done");
    expect(readdirSync(new URL(".github/workflows/", REPO))).toContain("check.yml");
    for (const s of Object.values(STATUS)) expect(s.quote).not.toMatch(/inactive/i);
    expect(pageText("/developers")).toContain("the gate CI runs on every push");
  });
});

describe("the pages say what the documents say", () => {
  it("mining: RandomX on the processor, the memory it needs, the pool protocol; payouts are the operator's, by hand", () => {
    expect(pageText("/mining")).toContain("Fast mining needs about 2 GB of memory");
    expect(docWords("docs/MINING.md")).toContain("Fast mining needs about 2 GB of memory");
    expect(pageText("/mining")).not.toMatch(/\bGPUs?\b/);
    expect(pageText("/mining")).toContain("The pool protocol, version 2, and the reference pool ltr-pool");
    expect(pageText("/mining")).toContain("The operator pays miners from the pool’s wallet");
    expect(pageText("/mining")).not.toMatch(/automatic(ally)? (pool )?payouts? (exist|are)/i);
    sameWords("docs/POOL.md", "/mining", "not what is still owed");
    sameWords("docs/POOL.md", "/mining", "subtracts it");
  });

  it("mining: no FPGA, GPU miner or chip is claimed", () => {
    expect(docWords("docs/MINING.md")).toContain("There is no GPU miner");
    expect(pageText("/mining")).not.toMatch(/\bFPGAs? (mine|can mine)\b/i);
  });

  it("mining: the public pool's address is the deploy kit's, and the pages name it only while the pool runs", () => {
    const { host, port } = TESTNET_POOL;
    expect(STATUS.publicPool.quote).toContain(`${host}:${port}`);
    expect(TESTNET_SERVICES.pool).toEqual(TESTNET_POOL_RUNS ? TESTNET_POOL : null);
    for (const path of ["/mining", "/testnet"]) {
      if (TESTNET_POOL_RUNS) expect(pageText(path), path).toContain(host);
      else expect(pageText(path), path).not.toContain("pool.lataris.com");
    }
    if (TESTNET_POOL_RUNS) {
      expect(pageText("/mining")).toContain(`--pool ${host}:${port}`);
      expect(pageText("/mining")).toContain(`a pool at ${host} on port ${port}`);
    } else {
      // The pool protocol's own section stays (how a pool works, `ltr-miner --pool` among its words), but not
      // where the project's pool is.
      expect(pageText("/mining")).toContain("The operator pays miners from the pool’s wallet");
      expect(pageText("/mining")).not.toMatch(/--pool testnet|the project runs a pool|port 47450/);
    }
  });

  it("the testnet: its seeds, wallet, faucet and pool, as docs/TESTNET.md names them", () => {
    const text = pageText("/testnet");
    for (const seed of TESTNET_SERVICES.seeds) {
      expect(STATUS.testnetSeeds.quote).toContain(seed);
      expect(text).toContain(seed);
    }
    for (const url of [TESTNET_SERVICES.wallet, TESTNET_SERVICES.faucet]) {
      const host = new URL(url).host;
      expect(STATUS.publicServices.quote).toContain(host);
      expect(text).toContain(host);
    }
    expect(STATUS.publicServices.quote).toContain(TESTNET_POOL.host);
    expect(pageText("/run-a-node")).toContain(TESTNET_SERVICES.seeds.join(", "));
  });

  it("the explorers: the main network's is explorer.lataris.com and the testnet's has a host of its own", () => {
    // The owner's decision of 2026-12-12 (the deploy kit's site.env still names explorer.lataris.com for the
    // testnet it deploys, and moves when main's services are added to it).
    expect(new URL(MAIN_EXPLORER_URL).host).toBe("explorer.lataris.com");
    expect(new URL(TESTNET_SERVICES.explorer).host).toBe("testnet-explorer.lataris.com");
    expect(new URL(WEB_WALLET_URL).host).toBe("wallet.lataris.com");
    expect(new URL(TESTNET_SERVICES.wallet).host).toBe("testnet-wallet.lataris.com");
    expect(pageText("/testnet")).toContain("testnet-explorer.lataris.com");
    expect(pageText("/testnet")).not.toMatch(/(?<![-\w])explorer\.lataris\.com/);
  });

  it("the desktop app: installers for Windows, macOS and Linux, main by default, no promise of other versions", () => {
    for (const path of ["/run-a-node", "/wallets", "/download"]) {
      const text = pageText(path);
      expect(text, path).toContain("Download the .deb");
      expect(text, path).toContain("Download the AppImage");
      expect(text, path).toContain(DESKTOP_REQUIREMENTS);
      expect(text, path).toContain("Apple silicon");
      expect(text, path).toContain("Intel");
      expect(text, path).not.toMatch(/versions? follows?|coming soon|Linux only|only on Linux|on Linux\./i);
    }
    for (const path of ["/run-a-node", "/wallets"]) {
      const text = pageText(path);
      expect(text, path).toContain("It joins the main network by default, with Testnet one setting away, and your keys never leave your computer.");
      expect(text, path).toContain("The Developer menu also starts a private Regtest network.");
      expect(text, path).toContain("All downloads, and how to check them");
    }
    expect(pageText("/download")).toContain("sha256sum -c --ignore-missing SHA256SUMS");
    expect(docWords("docs/DESKTOP.md")).toContain("lists them in the release's SHA256SUMS");
    expect(docWords("docs/RELEASE.md")).toContain("SHA256SUMS.<name>.sig");
    // The app's own words: the first-run screen offers Testnet first and regtest under Developer.
    expect(docWords("docs/DESKTOP.md")).toContain("regtest is under Developer");
  });

  it("SLH-DSA and hybrid outputs: active on regtest only, reserved on the testnet and main", () => {
    const text = pageText("/cryptography");
    expect(text).toContain("Output versions 0x03 and 0x04 are active on regtest");
    expect(text).toContain("On the testnet and main both versions are reserved");
    const params = repoText("crates/ltr-consensus/src/params.rs");
    expect(params).toContain("assert_eq!(params(Network::Main).slh_dsa_activation, None);");
    expect(params).toContain("assert_eq!(params(Network::Devnet).slh_dsa_activation, None);");
  });

  it("the rescue rule: a draft, not part of consensus; lost words mean frozen coins; D = 1,440", () => {
    const text = pageText("/cryptography");
    expect(STATUS.rescueGroundwork.status).toBe("draft");
    expect(text).toContain("The rescue rule is a draft, and not part of consensus.");
    expect(text).toContain("are frozen");
    expect(text).toContain(htmlText(`D blocks deep, which is ${formatNumber(1440)} blocks, about one day.`));
    expect(docWords("docs/lips/draft-rescue.md")).toContain("Nothing here is a rule of Lataris.");
  });

  it("the main network: starts at its genesis; the pages give its time only once the launch ceremony has set it", () => {
    expect(STATUS.mainLaunch.status).toBe("done");
    expect(STATUS.mainBlockGate.status).toBe("done");
    expect(STATUS.genesisCeremony.status).toBe("done");
    const when = formatDate(net("main").genesisTime);
    if (MAIN_GENESIS.provisional) {
      // Review F, M1: before the ceremony no page promises a start time, a message or a hash.
      for (const page of ["/", "/faq", "/monetary-policy"]) {
        const text = pageText(page);
        expect(text).toContain(page === "/monetary-policy" ? "it is published at launch with its start time" : "starts at its genesis, published at launch");
        expect(text).not.toContain(when);
        expect(text).not.toContain(MAIN_GENESIS.hash);
        expect(text).not.toContain(MAIN_GENESIS.message);
      }
      expect(pageText("/faq")).toContain("nodes accept main blocks only from two hours before its time");
      expect(pageText("/monetary-policy")).toContain("The main network’s genesis block is not mined");
    } else {
      expect(pageText("/faq")).toContain(htmlText(`The main network started at ${when}. Its genesis block is fixed in the code and carries that time`));
      expect(pageText("/")).toContain(htmlText(`The main network started at ${when}, from a genesis block fixed in the code.`));
      expect(pageText("/monetary-policy")).toContain("The main network’s genesis block is fixed in the code, not mined");
    }
  });

  it("the main network's genesis block: the code, SPEC, the ceremony's result and the FAQ agree", () => {
    const params = repoText("crates/ltr-consensus/src/params.rs");
    const result = JSON.parse(repoText("contrib/genesis/main-result.json"));
    expect([result.hash, result.time, result.message]).toEqual([MAIN_GENESIS.hash, MAIN_GENESIS.time, MAIN_GENESIS.message]);
    expect(params).toContain(MAIN_GENESIS.hash);
    expect(params).toContain(`pub const MAIN_GENESIS_PROVISIONAL: bool = ${MAIN_GENESIS.provisional};`);
    const spec = docWords("docs/SPEC.md");
    expect(spec).toContain(MAIN_GENESIS.hash);
    expect(spec).toContain(MAIN_GENESIS.message);
    expect(spec).toContain(String(MAIN_GENESIS.time));
    expect(MAIN_GENESIS.time).toBe(net("main").genesisTime);
    expect(new TextEncoder().encode(MAIN_GENESIS.message).length).toBeLessThanOrEqual(80);
    expect(docWords("docs/LAUNCH.md")).toContain(MAIN_GENESIS.command);
    expect(STATUS.mainFairLaunch.status).toBe("done");
    const text = pageText("/faq");
    if (MAIN_GENESIS.provisional) {
      expect(text).not.toContain(MAIN_GENESIS.command);
      return;
    }
    // The ceremony's headline: the launch's date and the Bitcoin block its result names.
    expect(MAIN_GENESIS.message).toMatch(/^Lataris genesis \d{4}-\d\d-\d\d: Bitcoin block \d+ [0-9a-f]{24,}$/);
    expect(MAIN_GENESIS.message).toContain(new Date(MAIN_GENESIS.time * 1000).toISOString().slice(0, 10));
    const digits = MAIN_GENESIS.message.split(" ").pop() ?? "";
    expect(result.bitcoin.hash.replace(/^0+/, "").startsWith(digits)).toBe(true);
    expect(MAIN_GENESIS.message).toContain(`Bitcoin block ${result.bitcoin.height} `);
    expect(text).toContain(MAIN_GENESIS.hash);
    expect(text).toContain(`“${MAIN_GENESIS.message}”`);
    expect(text).toContain(MAIN_GENESIS.command);
    expect(text).toContain("Its one output is a data carrier that cannot be spent, so nobody holds coins that were not mined.");
  });

  it("the programs run main by default: the command lines of Run a node, Mining and Wallets add no network flag", () => {
    expect(STATUS.programsDefaultMain.status).toBe("done");
    expect(repoText("bins/latarisd/src/main.rs")).toContain('default_value = "main"');
    expect(repoText("bins/ltr-miner/src/main.rs")).toContain('default_value = "main"');
    const code = (path: string) => [...pageHtml(path).matchAll(/<pre\b[\s\S]*?<\/pre>/g)].map((m) => htmlText(m[0])).join("\n");
    expect(code("/run-a-node")).toContain("target/release/latarisd &");
    expect(code("/run-a-node")).not.toMatch(/--network testnet/);
    expect(code("/wallets")).not.toMatch(/--network/);
    expect(code("/mining")).toContain("target/release/ltr-miner --address <a lt1... address> --threads 6");
    // The pool is the testnet's: its command says so (while the pool runs; none is shown otherwise).
    if (TESTNET_POOL_RUNS) expect(code("/mining")).toMatch(/--network testnet --pool testnet-pool\.lataris\.com:47450/);
    else expect(code("/mining")).not.toMatch(/--pool/);
    expect(pageText("/run-a-node")).toContain("With no --network, a node runs the main network (--network testnet runs Testnet).");
    // The networks table leads with main.
    const rows = [...pageHtml("/run-a-node").matchAll(/<th\b[^>]*scope="row"[^>]*>([^<]*)<\/th>/g)].map((m) => m[1]);
    expect(rows).toEqual(["Main", "Testnet", "Regtest"]);
    expect(SEEDS.join(", ")).toBe(TESTNET_SERVICES.seeds.join(", "));
    expect(STATUS.mainSeeds.quote).toContain("seed1.lataris.com");
  });

  it("the faucet is the testnet's alone", () => {
    expect(STATUS.faucetTestnetOnly.status).toBe("done");
    expect(pageText("/testnet")).toContain("Testnet coins are for testing and have no value.");
    // No page outside the testnet's and the app's first-run steps offers test coins as the way to start.
    for (const path of ["/", "/wallets", "/run-a-node", "/mining"]) expect(pageText(path), path).not.toMatch(/get test coins/i);
    expect(pageText("/download")).toContain("On Testnet, Get test coins sends you 1 LTR from the faucet");
  });

  it("swaps: Bitcoin, Ether and USDC, on Testnet in the desktop and Android apps, closed on the main network; no date, no contract", () => {
    expect(STATUS.swapsApps.status).toBe("done");
    expect(STATUS.swapsMainClosed.status).toBe("done");
    expect(STATUS.swapEngineNoCustody.status).toBe("done");
    expect(STATUS.swapQuote.status).toBe("done");
    expect(STATUS.swapQuote.quote).toContain(`valid ${SWAP.quoteSeconds} s`);
    expect(STATUS.swapRestore.status).toBe("done");
    expect(STATUS.swapPairsNotOpen.status).toBe("done");
    const text = pageText("/wallets");
    expect(text).toContain("Swaps are closed on the main network: there, LTR comes from mining.");
    expect(text).toContain("On Testnet you can swap LTR for Bitcoin, Ether or USDC, or the other way, in the desktop app and in the Android app.");
    expect(text).toContain("A swap started earlier can still be finished or refunded.");
    // Nothing on the page offers a swap on the main network.
    expect(text).not.toMatch(/on the main network and on Testnet/);
    expect(text).toContain("nobody holds both sides");
    expect(text).toContain("The app asks a maker for a quote, valid for 60 seconds");
    expect(text).toContain("A pair that is not open on your network shows as not open.");
    expect(text).not.toMatch(/contract|deployed|soon|\b20\d\d\b/i);
    // The FAQ names where LTR comes from: mining. A swap for it is closed on the main network and runs on Testnet.
    const faq = pageText("/faq");
    expect(faq).toContain("By mining it. Mine on your computer’s processor");
    expect(faq).toContain("Swapping Bitcoin, Ether or USDC for LTR is closed on the main network and runs on Testnet, where coins have no value");
    expect(faq).not.toContain("or by swapping for it");
    expect(faq).toContain("The project sells no LTR");
  });

  it("the networks FAQ names the prefixes and the desktop app's start on main", () => {
    expect(STATUS.desktopNetworks.status).toBe("done");
    const text = pageText("/faq");
    expect(text).toContain("Addresses start with lt1 on the main network and tlt1 on Testnet.");
    expect(text).toContain("The desktop app starts on the main network");
    expect(net("main").hrp).toBe("lt");
    expect(net("devnet").hrp).toBe("tlt");
  });

  it("node operations: pruning, asmap and the transaction proofs", () => {
    sameWords("docs/NODE.md", "/run-a-node", "--prune <MiB> deletes old block and undo files once they take more than that");
    expect(pageText("/run-a-node")).toContain("groups peers by autonomous system");
    expect(pageText("/run-a-node")).toContain("gettxoutproof");
  });

  it("--onlynet does not close the clearnet listener", () => {
    sameWords("docs/NODE.md", "/run-a-node", "It does not close the clearnet listener");
    sameWords(
      "docs/NODE.md",
      "/run-a-node",
      "with no clearnet listener, no DNS lookups, and a refusal to start with a clearnet --addnode or --connect; --i2p-only does the same on I2P",
    );
  });

  it("the SDKs: three of them, used from the repository", () => {
    const text = pageText("/developers");
    expect(text).toContain("Each is used from a copy of the repository.");
    for (const name of ["@ltr/sdk", "lataris-sdk", "lataris_sdk"]) expect(text).toContain(name);
    expect(repoText("packages/sdk-rust/Cargo.toml")).toContain('name = "lataris-sdk"');
    expect(readdirSync(new URL("packages/sdk-python/", REPO))).toContain("lataris_sdk");
    expect(docWords("packages/sdk-python/README.md")).toContain("Python 3.10 or newer");
  });
});

describe("measured figures are the documents' own", () => {
  it("hash rates: docs/MINING.md §5, row for row", () => {
    const doc = "docs/MINING.md";
    expect(flat(repoText(doc))).toContain(`**Machine:** ${MINING_MACHINE.machine}`);
    expect(flat(repoText(doc))).toContain(MINING_MACHINE.date);
    for (const r of HASH_RATES) {
      expect(row(doc, r.device, "## 5.")).toEqual([r.device, r.driver, r.rate, `\`${r.command}\``]);
    }
    const text = pageText("/mining");
    for (const r of HASH_RATES) expect(text).toContain(r.rate);
  });

  it("worst-case blocks: docs/BENCHMARKS.md, at main's block weight", () => {
    const doc = BENCH_MACHINE.doc;
    expect(repoText(doc)).toContain(`## Worst-case blocks at main's ${formatInt(MAIN.maxBlockWeight)} WU`);
    expect(flat(repoText(doc))).toContain(`**Machine:** ${BENCH_MACHINE.machine}`);
    for (const w of WORST_CASE) {
      const one = row(doc, w.label, "### Single thread");
      expect(one[1]?.startsWith(`${formatInt(w.weight)} (`), w.label).toBe(true);
      expect([one[3], one[4], one[5], one[7]], w.label).toEqual([String(w.mlDsa), String(w.slhDsa), w.cold, w.warm]);
      expect(row(doc, w.short, "### Every core")[1], w.short).toBe(w.allCores);
      expect(row(doc, w.short, "### Without SHA extensions")[1], w.short).toBe(w.softCold);
    }
    const raw = (name: string) => row(doc, name, "### One signature").slice(1).map((c) => c.split(" ")[0]);
    expect(raw("ML-DSA-65 verify, raw")).toEqual([RAW_VERIFY.mlDsa.sha, RAW_VERIFY.mlDsa.soft]);
    expect(raw("SLH-DSA-SHA2-128s verify, raw")).toEqual([RAW_VERIFY.slhDsa.sha, RAW_VERIFY.slhDsa.soft]);
  });

  it("the worst-case figures reach the page, with the slowest named", () => {
    const text = pageText("/cryptography");
    expect(text).toContain("The slowest block on one thread takes 38.2 ms ((a) P2PQH, 1-in-2-out)");
    expect(text).toContain("With software SHA-256 the slowest is 53.1 ms ((c) P2SLH, 1-in-2-out)");
    // "less than a tenth of a percent of the one-minute interval" holds for the slowest block.
    const slowest = Math.max(...WORST_CASE.map((w) => Number(w.cold)));
    expect(slowest / (MAIN.targetSpacing * 1000)).toBeLessThan(0.001);
  });

  it("the desktop installers: the newest glibc each needs, and the systems the download block names", () => {
    const doc = "docs/DESKTOP.md";
    const { deb, appImage } = DESKTOP_INSTALLERS;
    const header = repoText(doc)
      .split("\n")
      .find((l) => l.startsWith("| |") && l.includes(`\`${deb.file}\``));
    if (!header) throw new Error(`${doc}: no table of the installers`);
    const columns = header.split("|").slice(1, -1).map((c) => c.trim());
    const glibc = row(doc, "Newest glibc needed");
    const runs = row(doc, "Where it should run");
    for (const i of [deb, appImage]) {
      const at = columns.indexOf(`\`${i.file}\``);
      expect(at, `${doc}: no column ${i.file}`).toBeGreaterThan(0);
      expect(glibc[at], i.file).toMatch(new RegExp(`^${i.glibc.replace(".", "\\.")} `));
    }
    // The download block states the newer of the two, and the systems the AppImage's column names.
    const newest = [deb.glibc, appImage.glibc].sort().at(-1) ?? "";
    expect(DESKTOP_REQUIREMENTS).toContain(`glibc ${newest} or newer`);
    expect(runs[columns.indexOf(`\`${appImage.file}\``)]).toBe(
      `systems with glibc ${newest} or newer: Ubuntu 22.04 and newer, Debian 12 and newer`,
    );
    expect(DESKTOP_REQUIREMENTS).toContain("(Ubuntu 22.04 or newer, Debian 12 or newer)");
    expect(runs[columns.indexOf(`\`${deb.file}\``)]).toMatch(/^Debian 12 and newer/);
  });
});

describe("the testnet page follows docs/TESTNET.md and the parameters", () => {
  const doc = "docs/TESTNET.md";
  const dev = net("devnet");

  it("has the document's parameter table", () => {
    expect(row(doc, "block time")[1]).toBe(
      `${DEVNET.targetSpacing} s, ASERT difficulty with a ${formatInt(DEVNET.asertHalfLife)} s half-life ([DIFF-1])`,
    );
    expect(row(doc, "subsidy, maturity")[1]).toBe(
      `${formatLtr(DEVNET.initialSubsidy)} LTR per block, spendable after ${formatInt(DEVNET.coinbaseMaturity)} blocks`,
    );
    expect(row(doc, "addresses")[1]).toBe(`start \`${dev.hrp}1\` ([ADDR-1])`);
    expect(row(doc, "ports")[1]).toBe(
      `P2P ${dev.p2pPort}, node RPC ${dev.rpcPort}, wallet service ${TESTNET.walletPort}, explorer ${TESTNET.explorerPort}, faucet ${TESTNET.faucetPort}`,
    );
    expect(row(doc, "genesis")[1]).toBe(`\`${TESTNET.genesis}\``);
    // The genesis hash is the devnet's in the SPEC and the code.
    expect(repoText("docs/SPEC.md")).toContain(`devnet \`${TESTNET.genesis}\``);
    expect(repoText("crates/ltr-consensus/src/params.rs")).toContain(`"${TESTNET.genesis}"`);
  });

  it("states the faucet's documented defaults", () => {
    const text = flat(repoText(doc));
    const f = TESTNET.faucet;
    expect(text).toContain(`(${f.amountLtr} LTR by default)`);
    expect(text).toContain(`starts with ${f.powBits} zero bits`);
    expect(text).toContain(`${f.perAddress} claim per address and ${f.perNetwork} per client network`);
    expect(text).toContain(`at most ${f.hourlyBudgetLtr} LTR for everyone together per hour`);
    expect(text).toContain(`(up to ${f.batchMax})`);
    expect(text).toContain("once a minute one transaction pays every queued claim");
    expect(text).toContain("The difficulty rises with the hour's load.");
  });

  it("says what sending means: signed and recorded, not accepted by a node", () => {
    sameWords(doc, "/testnet", "Sending means signed and being broadcast, with no block holding it yet: it does not mean that a node has accepted it.");
    expect(pageText("/testnet")).not.toMatch(/once the faucet’s node has accepted/);
  });

  it("gives no time for the stamp: it has not been measured in a browser", () => {
    expect(docWords(doc)).toContain("depends on the device, and it has not been measured in a browser yet");
    expect(pageText("/testnet")).toContain("How long a stamp takes depends on the device.");
    expect(pageText("/testnet")).not.toMatch(/\b(a few|several|\d+) (milli)?seconds?\b/i);
  });

  it("joins with the wallet password read from standard input, as TESTNET.md does", () => {
    sameWords(doc, "/testnet", "call createwallet -");
    sameWords(doc, "/testnet", "(with letters in it: one made only of digits is read as a number), then Enter and Ctrl-D");
    sameWords(doc, "/testnet", "That keeps it out of your shell history and the process list.");
    // No page puts a wallet password on a command line.
    for (const path of ["/testnet", "/wallets"]) {
      expect(pageText(path), path).not.toMatch(/createwallet ['"]/);
      expect(pageText(path), path).toContain("createwallet -");
    }
  });

  it("the desktop app: extra peers as IP addresses", () => {
    expect(docWords("docs/DESKTOP.md")).toContain("up to 8 addresses, ip or ip:port");
    expect(pageText("/testnet")).toContain("as IP addresses only (ip or ip:port, not a host name)");
  });

  it("the deploy kit: two volumes, and P2P on loopback unless LTR_P2P_BIND", () => {
    sameWords(doc, "/testnet", "is published on 127.0.0.1 too, unless LTR_P2P_BIND=0.0.0.0 lets other nodes connect");
    sameWords(doc, "/testnet", "the secrets volume, the only secret the faucet container mounts");
    sameWords(
      doc,
      "/testnet",
      "go to the recovery volume, which only faucet-init mounts, so a compromise of the internet-facing faucet does not give them away",
    );
    sameWords(doc, "/testnet", "Whoever can read either volume can spend the faucet’s coins");
  });

  it("says what a reader must know first: its coins have no value, and it can be reset", () => {
    const text = pageText("/testnet");
    expect(text).toContain("Testnet coins are for testing and have no value.");
    expect(docWords(doc)).toContain("Coins on it have no value");
    expect(text).toContain("can be reset at any time");
    expect(docWords(doc)).toContain("It may be reset at any time.");
    expect(text).toContain("Use a password and recovery words that you use nowhere else.");
    expect(text).not.toMatch(/worthless|pre-launch/i);
    expect(text).toContain(dev.p2pPort.toString());
    expect(text).toContain(TESTNET.genesis);
  });
});
