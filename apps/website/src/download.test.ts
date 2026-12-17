// The Download page: its version comes from the desktop app's own configuration, every link is a direct file
// of that release, the visitor's system is told apart from the browser's words (a phone included), and the
// words are plain: no hash printed, no hedge, no roadmap.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { TESTNET } from "./facts";
import { en } from "./i18n/en";
import { detectOs } from "./os";
import { siteHtml, pageText } from "./render.test-helpers";
import {
  ANDROID_MINIMUM,
  ANDROID_RELEASED,
  ANDROID_SUMS_URL,
  MACOS_SUMS_URL,
  DOWNLOAD_BASE,
  downloadUrl,
  FILES,
  file,
  MACOS_MINIMUM,
  RELEASE_PAGE_URL,
  SHA256SUMS_URL,
  TAG,
  VERSION,
} from "./release";
import { REPO, repoText } from "./repo.test-helpers";
import { WEB_WALLET_URL } from "./links";

const RELEASE = "https://github.com/lataris-network/lataris/releases/download";

describe("the release", () => {
  it("takes its version from the desktop app's configuration, and from nowhere else in the site", () => {
    const conf = JSON.parse(readFileSync(new URL("apps/desktop/src-tauri/tauri.conf.json", REPO), "utf8")) as { version: string };
    expect(VERSION).toBe(conf.version);
    expect(TAG).toBe(`v${conf.version}`);
    // No page or helper writes the version out: only release.ts reads it.
    for (const f of ["pages/Download.tsx", "components.tsx"]) {
      expect(readFileSync(new URL(f, import.meta.url), "utf8"), f).not.toContain(conf.version);
    }
  });

  it("names the files the page links (the Android ones only while the release has them), as direct links under the tag's folder", () => {
    const v = VERSION;
    const android = [
      `lataris-${v}-arm64.apk`,
      `lataris-${v}-x86_64.apk`,
      `lataris-miner-${v}-arm64.apk`,
      `lataris-miner-${v}-x86_64.apk`,
    ];
    expect(FILES.map((f) => f.name)).toEqual([
      `Lataris_${v}_x64-setup.exe`,
      `lataris-${v}-x86_64-pc-windows-gnu.zip`,
      `lataris-miner-${v}-x86_64-pc-windows-gnu.zip`,
      `Lataris_${v}_aarch64.dmg`,
      `Lataris_${v}_x64.dmg`,
      `Lataris_${v}_amd64.deb`,
      `Lataris_${v}_amd64.AppImage`,
      `lataris-${v}-x86_64-unknown-linux-gnu.tar.gz`,
      ...(ANDROID_RELEASED ? android : []),
    ]);
    // The Android files keep their names either way, so that switching them on changes nothing else.
    expect([file("androidArm64").name, file("androidX86_64").name, file("androidMinerArm64").name, file("androidMinerX86_64").name]).toEqual(
      android,
    );
    expect(DOWNLOAD_BASE).toBe(`${RELEASE}/v${v}/`);
    for (const f of FILES) expect(downloadUrl(f.id)).toBe(`${RELEASE}/v${v}/${f.name}`);
    expect(SHA256SUMS_URL).toBe(`${RELEASE}/v${v}/SHA256SUMS`);
    expect(ANDROID_SUMS_URL).toBe(`${RELEASE}/v${v}/SHA256SUMS.android`);
    expect(RELEASE_PAGE_URL).toBe(`https://github.com/lataris-network/lataris/releases/tag/v${v}`);
  });

  it("names the Android files as release-android.yml and publish_release.sh do, for the version the app declares", () => {
    const conf = JSON.parse(readFileSync(new URL("apps/mobile/src-tauri/tauri.conf.json", REPO), "utf8")) as {
      version: string;
      bundle: { android: { minSdkVersion: number } };
    };
    // The workflow stops unless the tag, Cargo.toml and this file agree, so the APKs carry the website's version.
    expect(conf.version).toBe(VERSION);
    expect(repoText("Cargo.toml")).toContain(`version = "${VERSION}"`);
    for (const abi of ["arm64", "x86_64"]) {
      // The wallet's and Lataris Miner's APKs, each in both ABIs, are signed and listed by the same workflow.
      expect(repoText(".github/workflows/release-android.yml")).toContain(`lataris-$VERSION-${abi}.apk`);
      expect(repoText(".github/workflows/release-android.yml")).toContain(`lataris-miner-$VERSION-${abi}.apk`);
    }
    // publish_release.sh builds each name from the app and the ABI: "$app-$version-$abi.apk", app lataris or lataris-miner.
    expect(repoText("scripts/publish_release.sh")).toContain("$app-$version-$abi.apk");
    expect(repoText("scripts/publish_release.sh")).toContain("lataris-miner");
    expect(repoText("scripts/publish_release.sh")).toContain("SHA256SUMS.android");
    expect(conf.bundle.android.minSdkVersion).toBe(26);
    expect(ANDROID_MINIMUM).toBe("8");
    if (ANDROID_RELEASED) expect(pageText("/download")).toContain("Android 8 or newer");
  });

  it("names the Windows miner zip as release-env.sh builds it, and the Android miner as its own app, at the release's version", () => {
    const v = VERSION;
    expect(file("windowsMiner").name).toBe(`lataris-miner-${v}-x86_64-pc-windows-gnu.zip`);
    expect(repoText("scripts/release-env.sh")).toContain("lataris-miner-$version-$RELEASE_WINDOWS_TRIPLE.zip");
    expect(repoText("scripts/release-env.sh")).toContain('RELEASE_WINDOWS_TRIPLE=x86_64-pc-windows-gnu');
    const miner = JSON.parse(readFileSync(new URL("apps/miner/src-tauri/tauri.conf.json", REPO), "utf8")) as {
      version: string;
      identifier: string;
      productName: string;
    };
    expect(miner.version).toBe(v);
    expect(miner.identifier).toBe("org.lataris.miner");
    expect(miner.productName).toBe("Lataris Miner");
  });

  it("states the macOS minimum the app's bundle sets", () => {
    const conf = JSON.parse(readFileSync(new URL("apps/desktop/src-tauri/tauri.macos.conf.json", REPO), "utf8")) as {
      bundle: { macOS: { minimumSystemVersion: string } };
    };
    expect(conf.bundle.macOS.minimumSystemVersion).toBe("11.0");
    expect(MACOS_MINIMUM).toBe("11");
    expect(pageText("/download")).toContain("macOS 11 or newer");
  });
});

describe("the visitor's system", () => {
  const agent = (userAgent: string, platform: string, extra: { mobile?: boolean; maxTouchPoints?: number } = {}) =>
    detectOs({ userAgent, platform, ...extra });
  const chrome = "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";

  it("finds Windows, macOS and Linux computers", () => {
    expect(agent(`Mozilla/5.0 (Windows NT 10.0; Win64; x64) ${chrome}`, "Win32")).toBe("windows");
    expect(agent(`Mozilla/5.0 (Windows NT 10.0; Win64; x64) ${chrome}`, "Windows")).toBe("windows");
    expect(agent(`Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) ${chrome}`, "MacIntel", { maxTouchPoints: 0 })).toBe("mac");
    expect(agent(`Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) ${chrome}`, "macOS", { mobile: false })).toBe("mac");
    expect(agent(`Mozilla/5.0 (X11; Linux x86_64) ${chrome}`, "Linux x86_64")).toBe("linux");
    expect(agent(`Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0`, "Linux x86_64")).toBe("linux");
  });

  it("finds an Android phone or tablet first, though Android calls itself Linux", () => {
    expect(agent(`Mozilla/5.0 (Linux; Android 14; Pixel 7) ${chrome} Mobile`, "Linux armv8l")).toBe("android");
    expect(agent(`Mozilla/5.0 (Linux; Android 14; Pixel 7) ${chrome}`, "Android", { mobile: true })).toBe("android");
    // A tablet's Chrome says Android without "Mobile".
    expect(agent(`Mozilla/5.0 (Linux; Android 14; SM-X710) ${chrome}`, "Linux armv8l", { maxTouchPoints: 5 })).toBe("android");
  });

  it("points another phone or tablet to the wallet in the browser", () => {
    expect(agent("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1", "iPhone")).toBe("phone");
    expect(agent("Mozilla/5.0 (iPad; CPU OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148", "iPad")).toBe("phone");
    // An iPad asking for the desktop site says it is a Mac, with a touch screen.
    expect(agent(`Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) ${chrome}`, "MacIntel", { maxTouchPoints: 5 })).toBe("phone");
  });

  it("marks no system it has no app for", () => {
    // A Chromebook runs the x86_64 file only through its Android layer: no door is marked.
    expect(agent(`Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) ${chrome}`, "Linux x86_64")).toBeNull();
    expect(agent("", "")).toBeNull();
  });
});

describe("the page", () => {
  const text = pageText("/download");
  const html = siteHtml("/download");
  const hrefs = [...html.matchAll(/<a\b[^>]*\bhref="([^"]+)"/g)].map((m) => (m[1] ?? "").replace(/&amp;/g, "&"));

  it("links every file of the release directly, and the installers are the doors' buttons", () => {
    for (const f of FILES) expect(hrefs, f.name).toContain(downloadUrl(f.id));
    expect(hrefs).toContain(SHA256SUMS_URL);
    expect(hrefs).toContain(MACOS_SUMS_URL);
    if (ANDROID_RELEASED) expect(hrefs).toContain(ANDROID_SUMS_URL);
    expect(hrefs).toContain(RELEASE_PAGE_URL);
    for (const f of FILES) expect(text, f.name).toContain(f.name);
  });

  it("every release link has the pattern of a file under the tag's folder", () => {
    const release = hrefs.filter((h) => h.includes("/releases/download/"));
    expect(release.length).toBeGreaterThanOrEqual(FILES.length + 1);
    for (const h of release) {
      expect(h, h).toMatch(new RegExp(`^${RELEASE}/v\\d+\\.\\d+\\.\\d+/(Lataris_[\\w.-]+|lataris-[\\w.-]+|SHA256SUMS(\\.android|\\.macos)?)$`));
    }
  });

  it("states the requirements of each system", () => {
    expect(text).toContain("Windows 10 or 11, 64-bit. Installs for your user account, with no administrator rights.");
    expect(text).toContain("macOS 11 or newer");
    expect(text).toContain("Apple silicon");
    expect(text).toContain("Intel");
    expect(text).toContain("glibc 2.35 or newer (Ubuntu 22.04 or newer, Debian 12 or newer)");
    if (ANDROID_RELEASED) expect(text).toContain("Android 8 or newer, on a phone or tablet with a 64-bit ARM processor (arm64).");
  });

  it("offers no Android door, file, check command or steps while the release has no Android files", () => {
    if (ANDROID_RELEASED) return;
    expect(html).not.toMatch(/id="android"|data-os="android"|\.apk|SHA256SUMS\.android/);
    expect(text).not.toMatch(/android|\.apk/i);
    // Three doors, in a layout of three columns.
    expect(html.match(/<section\b[^>]*\bclass="section locker/g)).toHaveLength(3);
    expect(html).toContain("lockers lockers-three");
    expect(html).toContain("firstrun firstrun-three");
  });

  it("offers Android's arm64 file as the door's button, the x86_64 file for emulators and Chromebooks under it, and the browser wallet as the other way", () => {
    if (!ANDROID_RELEASED) return;
    const door = html.match(/<section\b[^>]*\bid="android"[\s\S]*?<\/section>/)?.[0] ?? "";
    expect(door).toContain(`href="${downloadUrl("androidArm64")}"`);
    expect(door).toContain("Download for Android");
    expect(door).toContain(`href="${downloadUrl("androidX86_64")}"`);
    expect(door).toContain("For emulators and Chromebooks: the x86_64 file");
    expect(door).toContain(`href="${WEB_WALLET_URL}"`);
    expect(door).toContain("wallet in your browser");
    // The arm64 file is the only button of the door; the x86_64 one is a plain link under it.
    expect(door.match(/button button-primary|button button-secondary/g)).toHaveLength(1);
    expect(door.indexOf(downloadUrl("androidArm64"))).toBeLessThan(door.indexOf(downloadUrl("androidX86_64")));
  });

  it("offers the Windows miner under the Windows door as a link, not a button, with the reason it is separate", () => {
    const door = html.match(/<section\b[^>]*\bid="windows"[\s\S]*?<\/section>/)?.[0] ?? "";
    expect(door).toContain(`href="${downloadUrl("windowsMiner")}"`);
    expect(door).toContain("antivirus programs may flag any CPU miner");
    expect(door.match(/button button-primary|button button-secondary/g)).toHaveLength(1);
  });

  it("offers Lataris Miner under the Android door as links, arm64 first, with the reason it is not in the stores", () => {
    if (!ANDROID_RELEASED) return;
    const door = html.match(/<section\b[^>]*\bid="android"[\s\S]*?<\/section>/)?.[0] ?? "";
    expect(door).toContain(`href="${downloadUrl("androidMinerArm64")}"`);
    expect(door).toContain(`href="${downloadUrl("androidMinerX86_64")}"`);
    expect(door.indexOf(downloadUrl("androidMinerArm64"))).toBeLessThan(door.indexOf(downloadUrl("androidMinerX86_64")));
    expect(door).toContain("It is not on Google Play or the App Store");
  });

  it("checks the Android files with SHA256SUMS.android, and says how to sideload them, with the buttons Android shows", () => {
    if (!ANDROID_RELEASED) return;
    expect(text).toContain("sha256sum -c --ignore-missing SHA256SUMS.android");
    expect(text).toContain("SHA256SUMS.android");
    expect(text).toContain("Install unknown apps");
    expect(text).toContain("Allow from this source");
    expect(text).toContain("Settings");
    expect(text).toContain("Install");
  });

  it("checks a download against SHA256SUMS with each system's command, and prints no hash", () => {
    expect(text).toContain("Check your download");
    expect(text).toContain("Get-FileHash");
    expect(text).toContain("shasum -a 256");
    expect(text).toContain("sha256sum -c --ignore-missing SHA256SUMS");
    expect(html).not.toMatch(/\b[0-9a-f]{64}\b/i);
    expect(html).not.toMatch(/\b[0-9a-f]{40,}\b/i);
    expect(hrefs.some((h) => /\/docs\/RELEASE\.md$/.test(h))).toBe(true);
  });

  it("checks the macOS files against SHA256SUMS.macos, where they are listed, and says the desktop app tells of a corrected build", () => {
    expect(text).toContain("grep .dmg SHA256SUMS.macos");
    expect(text).not.toMatch(/grep \.dmg SHA256SUMS(?!\.macos)/);
    expect(text).toContain("The macOS files are listed in SHA256SUMS.macos, which the maintainers sign in the same way. Use it in place of SHA256SUMS for the .dmg files.");
    expect(text).toContain("Each release lists the SHA-256 of its files in SHA256SUMS");
    expect(text).toContain("The desktop app tells you when a corrected build of your version is out.");
  });

  it("guides the first run past SmartScreen and Gatekeeper with the exact buttons", () => {
    expect(text).toContain("Windows protected your PC");
    expect(text).toContain("More info");
    expect(text).toContain("Run anyway");
    expect(text).toContain("System Settings");
    expect(text).toContain("Privacy & Security");
    expect(text).toContain("Open Anyway");
    expect(text).toContain(`sudo apt install ./Lataris_${VERSION}_amd64.deb`);
  });

  it("says the faucet's amount, from the faucet's own parameters", () => {
    expect(TESTNET.faucet.amountLtr).toBe("1");
    expect(text).toContain("Get test coins sends you 1 LTR");
    expect(text).not.toMatch(/\b10 LTR\b/);
  });

  it("has one h1, no hedge, roadmap or audit wording, no iOS, no other coin", () => {
    expect(html.match(/<h1\b/g)).toHaveLength(1);
    expect(text).not.toMatch(
      /coming soon|planned|will be (added|available)|not yet|later|roadmap|beta|experimental|unsigned|at your own risk|no warranty|we cannot|may not work|disclaimer|financial advice/i,
    );
    expect(text).not.toMatch(/\baudit|ios\b|iphone|ipad/i);
  });

  it("sends a phone that is not an Android one to the wallet in the browser, in a plate shown once the browser says so", () => {
    expect(WEB_WALLET_URL).toBe("https://wallet.lataris.com");
    // The static rendering knows no visitor: the plate appears once the browser says it is another phone (an
    // Android one too, while there is no Android door); the Android door's own link, when there is one, is the
    // only one in the page itself.
    expect(hrefs.filter((h) => h === WEB_WALLET_URL)).toHaveLength(ANDROID_RELEASED ? 1 : 0);
    expect(html).not.toContain("phone-offer");
    expect(en["download.phone.text"]).toContain("On a phone, use the wallet in your browser.");
    expect(readFileSync(new URL("pages/Download.tsx", import.meta.url), "utf8")).toContain("download.phone.text");
  });

  it("is a page of the Use group, first in it, and in the footer's Use column", () => {
    const routes = repoText("apps/website/src/routes.ts");
    expect(routes).toContain('path: "/download"');
    expect(html).toMatch(/<h2>Use<\/h2><ul><li><a\b[^>]*\bhref="\/download"[^>]*>Download<\/a><\/li>/);
  });
});

describe("no page confines the app to Linux", () => {
  it("says neither 'Linux only' nor 'runs … on Linux' anywhere, the footer and the route table included", () => {
    const sources = ["routes.ts", "facts.ts", "components.tsx", "pages/Home.tsx", "pages/RunANode.tsx", "pages/Wallets.tsx"];
    const words = [
      ...sources.map((f) => ({ file: f, text: readFileSync(new URL(f, import.meta.url), "utf8") })),
      ...["/", "/download", "/wallets", "/run-a-node", "/faq", "/testnet", "/developers"].map((p) => ({ file: p, text: pageText(p) })),
    ];
    const bad = words.filter((w) => /Linux only|only (on|for) Linux|\bruns?\b[^.]{0,80}\bon Linux\b|for Linux, or/i.test(w.text)).map((w) => w.file);
    expect(bad).toEqual([]);
  });
});

describe("the Mining page's Windows and phone sections", () => {
  const html = siteHtml("/mining");
  const text = pageText("/mining");

  it("sends a Windows miner to the release's zip, and says the app asks for ltr-miner.exe and what to check", () => {
    expect(html).toContain(`href="${downloadUrl("windowsMiner")}"`);
    expect(text).toContain("On Windows");
    expect(text).toContain("antivirus programs may flag any CPU miner");
    expect(text).toContain("SHA-256");
    expect(text).toContain("SHA256SUMS");
    expect(text).toContain("The desktop app mines on Windows, macOS and Linux");
  });

  it("describes Lataris Miner as its own app that mines solo to a pasted address, only while charging by default", () => {
    if (!ANDROID_RELEASED) return;
    expect(text).toContain("On a phone");
    expect(text).toContain("Lataris Miner");
    expect(text).toContain("no keys");
    expect(text).toContain("only while the phone is charging");
    expect(html).toContain('href="/download#android"');
  });
});
