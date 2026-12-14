// The two switches that keep what does not exist at launch off the site: ANDROID_RELEASED (release.ts) and
// TESTNET_POOL_RUNS (links.ts). The other tests check the site as it is built; this one turns both on, in this
// file only, and checks that the Android door with its files, its check command and its steps, and the
// testnet pool's address come back on the same pages, in every language, with nothing else moving.
import { describe, expect, it, vi } from "vitest";

vi.mock("./release", async (importOriginal) => {
  const real = await importOriginal<typeof import("./release")>();
  return {
    ...real,
    ANDROID_RELEASED: true,
    FILES: [...real.FILES.filter((f) => f.os !== "android"), real.file("androidArm64"), real.file("androidX86_64")],
  };
});
vi.mock("./links", async (importOriginal) => {
  const real = await importOriginal<typeof import("./links")>();
  return { ...real, TESTNET_POOL_RUNS: true, TESTNET_SERVICES: { ...real.TESTNET_SERVICES, pool: real.TESTNET_POOL } };
});

import { LOCALES } from "./i18n/paths";
import { ANDROID_SUMS_URL, downloadUrl } from "./release";
import { pageHtml, pageText, siteHtml } from "./render.test-helpers";
import { TESTNET_POOL, WEB_WALLET_URL } from "./links";

describe("with the Android release switched on", () => {
  it("offers the Android door, its two files, its sums, its check command and its steps, in four columns", () => {
    const html = siteHtml("/download");
    const text = pageText("/download");
    const door = html.match(/<section\b[^>]*\bid="android"[\s\S]*?<\/section>/)?.[0] ?? "";
    expect(door).toContain(`href="${downloadUrl("androidArm64")}"`);
    expect(door).toContain(`href="${downloadUrl("androidX86_64")}"`);
    expect(door).toContain("Download for Android");
    expect(door).toContain(`href="${WEB_WALLET_URL}"`);
    expect(html).toContain(`href="${ANDROID_SUMS_URL}"`);
    expect(text).toContain("Android 8 or newer");
    expect(text).toContain("sha256sum -c --ignore-missing SHA256SUMS.android");
    expect(text).toContain("Allow from this source");
    expect(html.match(/<section\b[^>]*\bclass="section locker/g)).toHaveLength(4);
    expect(html).not.toContain("lockers-three");
    expect(html).not.toContain("firstrun-three");
  });

  it("does so in every language", () => {
    for (const locale of LOCALES) {
      const html = siteHtml("/download", locale);
      expect(html, locale).toContain(`href="${downloadUrl("androidArm64")}"`);
      expect(html, locale).toContain(`href="${ANDROID_SUMS_URL}"`);
      expect(html.match(/<section\b[^>]*\bclass="section locker/g), locale).toHaveLength(4);
    }
  });
});

describe("with the testnet pool switched on", () => {
  it("names the pool on Mining (its command line and its sentence) and on Testnet (its row of services)", () => {
    const { host, port } = TESTNET_POOL;
    expect(pageText("/mining")).toContain(`--network testnet --pool ${host}:${port}`);
    expect(pageText("/mining")).toContain(`a pool at ${host} on port ${port}`);
    expect(pageText("/testnet")).toContain(`${host}:${port}`);
    expect(pageHtml("/testnet")).toContain('href="/mining#pool"');
  });

  it("does so in every language", () => {
    const { host, port } = TESTNET_POOL;
    for (const locale of LOCALES) {
      expect(pageText("/mining", locale), locale).toContain(`--pool ${host}:${port}`);
      expect(pageText("/testnet", locale), locale).toContain(`${host}:${port}`);
    }
  });
});
