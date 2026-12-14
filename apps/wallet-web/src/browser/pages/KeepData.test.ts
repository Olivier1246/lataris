import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { saveWalletFile, toWalletFile } from "./KeepData";

// The wallet file leaves the page through the Web Share sheet where files can be shared, and through a
// download link where not. A stand-in navigator and document record what is asked of them.
interface Fake {
  shared: File[][];
  downloads: string[];
}

const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
// An installed home-screen app: no "Safari/" token.
const IPHONE_APP = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
const WINDOWS_CHROME = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
// What Safari sends on a Mac, and on an iPad in desktop mode: only the touch points tell them apart.
const MAC_SAFARI = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";

function fakeBrowser(opts: { canShare: boolean; shareError?: string; standalone?: boolean; userAgent?: string; touchPoints?: number }): Fake {
  const fake: Fake = { shared: [], downloads: [] };
  const nav: Record<string, unknown> = {
    userAgent: opts.userAgent ?? IPHONE,
    maxTouchPoints: opts.touchPoints ?? 5,
    canShare: opts.canShare ? () => true : () => false,
    share: (data: { files: File[] }) => {
      fake.shared.push(data.files);
      return opts.shareError ? Promise.reject(new DOMException("x", opts.shareError)) : Promise.resolve();
    },
  };
  vi.stubGlobal("navigator", nav);
  vi.stubGlobal("window", { matchMedia: (q: string) => ({ matches: opts.standalone === true && q === "(display-mode: standalone)" }) });
  vi.stubGlobal("document", {
    body: { append: () => undefined },
    createElement: () => {
      const link = {
        href: "",
        download: "",
        rel: "",
        hidden: false,
        click() {
          fake.downloads.push(link.download);
        },
        remove: () => undefined,
      };
      return link;
    },
  });
  vi.stubGlobal("URL", { createObjectURL: () => "blob:x", revokeObjectURL: () => undefined });
  return fake;
}

const file = () => toWalletFile(new Blob([new Uint8Array([1, 2, 3])], { type: "application/octet-stream" }));

describe("saving the wallet file", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("names the file lataris-wallet.ltw", () => {
    expect(file().name).toBe("lataris-wallet.ltw");
  });

  it("opens the share sheet where files can be shared, and starts it before anything is awaited", () => {
    const fake = fakeBrowser({ canShare: true });
    const pending = saveWalletFile(file());
    // Synchronously, inside the tap's user activation.
    expect(fake.shared).toHaveLength(1);
    return expect(pending).resolves.toBe("saved").then(() => expect(fake.downloads).toEqual([]));
  });

  it("shares inside the installed home-screen app, whose user agent has no Safari token", async () => {
    const fake = fakeBrowser({ canShare: true, userAgent: IPHONE_APP, standalone: true });
    expect(await saveWalletFile(file())).toBe("saved");
    expect(fake.shared).toHaveLength(1);
    expect(fake.downloads).toEqual([]);
  });

  it("shares on an iPad in desktop mode, which calls itself a Mac and has a touch screen", async () => {
    const fake = fakeBrowser({ canShare: true, userAgent: MAC_SAFARI, touchPoints: 5 });
    expect(await saveWalletFile(file())).toBe("saved");
    expect(fake.shared).toHaveLength(1);
    expect(fake.downloads).toEqual([]);
  });

  it("downloads on a Mac, which has no touch screen, though Safari there could share", async () => {
    const fake = fakeBrowser({ canShare: true, userAgent: MAC_SAFARI, touchPoints: 0 });
    expect(await saveWalletFile(file())).toBe("saved");
    expect(fake.shared).toEqual([]);
    expect(fake.downloads).toEqual(["lataris-wallet.ltw"]);
  });

  it("downloads on a desktop browser that could share, and never calls the share sheet", async () => {
    const fake = fakeBrowser({ canShare: true, userAgent: WINDOWS_CHROME });
    expect(await saveWalletFile(file())).toBe("saved");
    expect(fake.shared).toEqual([]);
    expect(fake.downloads).toEqual(["lataris-wallet.ltw"]);
  });

  it("is not an error when the person closes the sheet: nothing is saved and nothing is downloaded", async () => {
    const fake = fakeBrowser({ canShare: true, shareError: "AbortError" });
    expect(await saveWalletFile(file())).toBe("cancelled");
    expect(fake.downloads).toEqual([]);
  });

  it("asks for another tap when the browser wants a fresh one, and downloads nothing", async () => {
    const fake = fakeBrowser({ canShare: true, shareError: "NotAllowedError" });
    expect(await saveWalletFile(file())).toBe("retry");
    expect(fake.downloads).toEqual([]);
  });

  it("never falls back to the download link in an installed (standalone) window", async () => {
    const fake = fakeBrowser({ canShare: true, shareError: "NotSupportedError", standalone: true });
    expect(await saveWalletFile(file())).toBe("retry");
    expect(fake.downloads).toEqual([]);
  });

  it("uses the download link in a browser tab when the sheet cannot open for another reason", async () => {
    const fake = fakeBrowser({ canShare: true, shareError: "NotSupportedError" });
    expect(await saveWalletFile(file())).toBe("saved");
    expect(fake.downloads).toEqual(["lataris-wallet.ltw"]);
  });

  it("uses the download link where files cannot be shared", async () => {
    const fake = fakeBrowser({ canShare: false });
    expect(await saveWalletFile(file())).toBe("saved");
    expect(fake.shared).toEqual([]);
    expect(fake.downloads).toEqual(["lataris-wallet.ltw"]);
  });
});

describe("the line after a refused share sheet", () => {
  it("shows under the button on a retry and is gone when the next tap starts", async () => {
    const { renderToStaticMarkup } = await import("react-dom/server");
    const { createElement } = await import("react");
    const { TapAgain } = await import("./KeepData");
    const shown = renderToStaticMarkup(createElement(TapAgain, { show: true }));
    expect(shown).toContain('role="status"');
    expect(shown).toContain("Tap the button again to open the share sheet.");
    expect(renderToStaticMarkup(createElement(TapAgain, { show: false }))).toBe("");
  });
});
