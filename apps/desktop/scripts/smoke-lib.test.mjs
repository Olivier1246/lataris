// Tests for scripts/smoke-lib.mjs: the helpers smoke.mjs and live.mjs share, as far as they run on any system
// (the Windows-only ones are exercised by CI's windows-smoke and the windows-live workflow).

import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";

import { addressOf, createSmoke, explorerTip, json, parseHashrate, progressRates, readable, rpc, sha256, waitFor } from "./smoke-lib.mjs";

const servers = [];
afterEach(() => {
  servers.splice(0).forEach((s) => s.close());
  vi.restoreAllMocks();
});

describe("waitFor", () => {
  it("returns the first answer that is neither undefined nor false", async () => {
    let n = 0;
    expect(await waitFor("the third try", 5_000, () => (++n < 3 ? false : `got ${n}`))).toBe("got 3");
  });

  it("keeps the last error in the message when it times out", async () => {
    await expect(
      waitFor("a node", 700, () => {
        throw new Error("connection refused");
      }),
    ).rejects.toThrow(/timed out after 0.7s waiting for a node: connection refused/);
  });
});

describe("rpc", () => {
  it("authenticates with the cookie and returns the result, or throws the node's error", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "smoke-lib-"));
    const cookie = path.join(dir, ".cookie");
    fs.writeFileSync(cookie, "__cookie__:secret\n");
    const seen = [];
    const server = http.createServer((q, r) => {
      let body = "";
      q.on("data", (c) => (body += c));
      q.on("end", () => {
        const call = JSON.parse(body);
        seen.push([q.headers.authorization, call.method]);
        r.setHeader("content-type", "application/json");
        r.end(JSON.stringify(call.method === "bad" ? { error: { message: "no such method" } } : { result: 1234 }));
      });
    });
    servers.push(server);
    await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
    const { port } = server.address();
    expect(await rpc(port, cookie, "getblockcount")).toBe(1234);
    expect(seen[0]).toEqual([`Basic ${Buffer.from("__cookie__:secret").toString("base64")}`, "getblockcount"]);
    await expect(rpc(port, cookie, "bad")).rejects.toThrow("bad: no such method");
    fs.rmSync(dir, { recursive: true, force: true });
  });
});

describe("small helpers", () => {
  it("json reads JSON, or the text without its quotes", () => {
    expect(json('{"a":1}')).toEqual({ a: 1 });
    expect(json('"lt1abc"')).toBe("lt1abc");
    expect(json("lt1abc")).toBe("lt1abc");
  });

  it("addressOf takes a string or an object's address", () => {
    expect(addressOf("lt1x")).toBe("lt1x");
    expect(addressOf({ address: "lt1y" })).toBe("lt1y");
    expect(addressOf({ addr: "lt1z" })).toBe("lt1z");
  });

  it("readable folds white space and zero-width spaces", () => {
    expect(readable(" a​ b \n c ")).toBe("a b c");
  });

  it("sha256 is the file's SHA-256 in hex", () => {
    const f = path.join(os.tmpdir(), `smoke-lib-${process.pid}.txt`);
    fs.writeFileSync(f, "abc");
    expect(sha256(f)).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    fs.rmSync(f);
  });
});

describe("the miner's hash rate", () => {
  it("is read as ltr-miner prints it", () => {
    expect(parseHashrate("263H/s")).toBe(263);
    expect(parseHashrate("1.25 kH/s")).toBe(1_250);
    expect(parseHashrate("4.50 MH/s")).toBe(4_500_000);
    expect(parseHashrate("0H/s")).toBe(0);
    expect(parseHashrate("263")).toBeNull();
    expect(parseHashrate("fastH/s")).toBeNull();
  });

  it("is taken from the progress lines of the window's output, colour codes or not", () => {
    const text = [
      "Found the Lataris desktop app's node on the testnet network.",
      '2026-12-16T10:00:00Z  INFO ltr_miner::miner: mining cpu_threads=3',
      '2026-12-16T10:00:30Z  INFO ltr_miner::miner: progress hashrate="263H/s" accepted=0 rejected=0',
      '\u001b[2m2026\u001b[0m \u001b[32m INFO\u001b[0m progress hashrate="1.25 kH/s" accepted=0 rejected=0',
    ].join("\n");
    expect(progressRates(text)).toEqual([263, 1_250]);
    expect(progressRates("no progress here")).toEqual([]);
  });
});

describe("explorerTip", () => {
  const answer = (status, body) => async () => ({ ok: status < 400, status, text: async () => (typeof body === "string" ? body : JSON.stringify(body)) });

  it("reads the tip of /api/summary", async () => {
    const seen = [];
    const f = async (url, init) => {
      seen.push([url, init.headers["user-agent"]]);
      return answer(200, { network: "main", tip: { height: 4321, hash: "00" } })();
    };
    expect(await explorerTip("https://explorer.example", f)).toBe(4321);
    expect(seen[0][0]).toBe("https://explorer.example/api/summary");
    expect(seen[0][1]).toMatch(/windows-live/);
  });

  it("falls back to /api/health, and says what both answered when neither helps", async () => {
    const f = async (url) => (url.endsWith("/api/summary") ? answer(503, { error: "busy" })() : answer(200, { ok: true, height: 77 })());
    expect(await explorerTip("https://x", f)).toBe(77);
    await expect(explorerTip("https://x", answer(403, "blocked"))).rejects.toThrow(/\/api\/summary: HTTP 403 blocked; \/api\/health: HTTP 403 blocked/);
    await expect(explorerTip("https://x", answer(200, { tip: null }))).rejects.toThrow(/no tip height/);
  });
});

describe("createSmoke (macOS and Linux shape)", () => {
  const out = fs.mkdtempSync(path.join(os.tmpdir(), "smoke-lib-out-"));
  const lib = createSmoke({ out, datadir: path.join(out, "data"), windows: false, appBundle: path.join(out, "Lataris.app") });

  it("counts failures and prints PASS and FAIL lines", () => {
    const log = vi.spyOn(console, "log").mockImplementation(() => {});
    lib.pass("one");
    expect(lib.failures()).toBe(0);
    lib.fail("two");
    expect(lib.failures()).toBe(1);
    expect(log.mock.calls.map((c) => c[0])).toEqual(["PASS one", "FAIL two"]);
  });

  it("names the bundle's programs and the regtest folders under the data folder", () => {
    expect(lib.binDir).toBe(path.join(out, "Lataris.app", "Contents", "Resources", "bin"));
    expect(lib.exe("latarisd")).toBe("latarisd");
    expect(lib.nodeCookie).toBe(path.join(out, "data", "regtest", ".cookie"));
    expect(lib.walletDir).toBe(path.join(out, "data", "regtest", "wallet"));
  });

  it("lists the running processes by image name", () => {
    expect(lib.processes().some(([pid]) => pid === process.pid)).toBe(true);
    expect(lib.running("no-such-program")).toEqual([]);
  });
});
