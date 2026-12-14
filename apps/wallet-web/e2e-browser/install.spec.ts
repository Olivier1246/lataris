// The browser wallet's install path on a phone. On an iPhone (a Safari user agent, not installed) the welcome
// screen opens with the "Install the wallet first" plate above the doors; inside an installed app (the
// display-mode media feature) it does not; and where the browser offers installation (the beforeinstallprompt
// event, Android and desktop Chromium) the kit's install dock shows. Chromium plays all three: only the user
// agent, the media feature and the event differ.

import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { answerCheck, heading, loadState, openContext, PASSWORD, setPasswordAndCreate, toCheck } from "./harness";

const s = loadState();
const IPHONE =
  "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
const IPHONE_CHROME =
  "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0 Mobile/15E148 Safari/604.1";
const PLATE = ".install-first";
const DOCK = ".pwa-dock-install";

/** The welcome screen of a fresh visitor (no wallet in this browser). */
async function welcome(context: BrowserContext): Promise<Page> {
  const page = await context.newPage();
  await page.goto("/");
  await expect(page.getByRole("heading", { level: 1, name: "Set up your wallet" })).toBeVisible({ timeout: 90_000 });
  return page;
}

test.describe("the install path of the browser wallet", () => {
  test("an iPhone browser that has not installed the wallet is told to install first, above the doors", async ({ browser }) => {
    for (const userAgent of [IPHONE, IPHONE_CHROME]) {
      const context = await openContext(browser, s, { userAgent, viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
      const page = await welcome(context);
      const plate = page.locator(PLATE);
      await expect(plate).toBeVisible();
      await expect(plate).toContainText("Install the wallet first");
      await expect(plate).toContainText("tap Share, then Add to Home Screen");
      await expect(plate).toContainText("stays in this tab");
      // Above the doors: the plate comes before the first door in the page.
      const before = await page.evaluate(
        ([a, b]) => !!(document.querySelector(a!)!.compareDocumentPosition(document.querySelector(b!)!) & Node.DOCUMENT_POSITION_FOLLOWING),
        [PLATE, ".welcome-doors"],
      );
      expect(before).toBe(true);
      await context.close();
    }
  });

  test("inside the installed app there is no plate", async ({ browser }) => {
    const context = await openContext(browser, s, { userAgent: IPHONE, viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
    // The display-mode media feature, as an installed app reports it.
    await context.addInitScript(() => {
      const real = window.matchMedia.bind(window);
      window.matchMedia = (query: string) => {
        const m = real(query);
        if (!/display-mode:\s*standalone/.test(query)) return m;
        return new Proxy(m, { get: (t, k) => (k === "matches" ? true : Reflect.get(t, k) instanceof Function ? (Reflect.get(t, k) as Function).bind(t) : Reflect.get(t, k)) });
      };
    });
    const page = await welcome(context);
    expect(await page.evaluate(() => matchMedia("(display-mode: standalone)").matches)).toBe(true);
    await expect(page.locator(PLATE)).toHaveCount(0);
    await context.close();
  });

  test("a desktop or Android browser gets no iPhone plate, and the install dock when the browser offers installation", async ({ browser }) => {
    const context = await openContext(browser, s, { viewport: { width: 390, height: 844 } });
    const page = await welcome(context);
    await expect(page.locator(PLATE)).toHaveCount(0);
    await expect(page.locator(DOCK)).toHaveCount(0);
    await page.evaluate(() => window.dispatchEvent(new Event("beforeinstallprompt", { cancelable: true })));
    const dock = page.locator(DOCK);
    await expect(dock).toBeVisible();
    await expect(dock).toContainText("Install the app");
    await expect(dock).toContainText("from your desktop or home screen");
    // Turned down, it goes away.
    await dock.getByRole("button", { name: "Not now" }).click();
    await expect(dock).toHaveCount(0);
    await context.close();
  });

  test("the wallet file: a refused share sheet shows the tap-again line, the next tap shares and clears it", async ({ browser }) => {
    const context = await openContext(browser, s, { userAgent: IPHONE, viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
    await context.addInitScript(() => {
      // Only an iPhone or iPad shares (any other device downloads). The browser keeps nothing by itself, so the keep-data screen comes first; its share sheet refuses once
      // (no fresh tap), then works. The calls are counted on window.
      Object.defineProperty(navigator.storage, "persist", { value: () => Promise.resolve(false), configurable: true });
      Object.defineProperty(navigator.storage, "persisted", { value: () => Promise.resolve(false), configurable: true });
      const w = window as unknown as { __shares: number };
      w.__shares = 0;
      Object.defineProperty(navigator, "canShare", { value: () => true, configurable: true });
      Object.defineProperty(navigator, "share", {
        value: () => (++w.__shares === 1 ? Promise.reject(new DOMException("needs a tap", "NotAllowedError")) : Promise.resolve()),
        configurable: true,
      });
    });
    const page = await context.newPage();
    const words = await toCheck(page);
    await answerCheck(page, words);
    await heading(page, "Set a password");
    await setPasswordAndCreate(page, PASSWORD, { keepData: "stay" });
    await heading(page, "Keep a copy of your wallet");
    const line = page.getByText("Tap the button again to open the share sheet.");
    const save = page.getByRole("button", { name: "Download wallet file" });
    await expect(line).toHaveCount(0);
    await save.click();
    await expect(line).toBeVisible();
    await expect(line).toHaveAttribute("role", "status");
    await expect(page.getByText("Wallet file saved.")).toHaveCount(0);
    await save.click();
    await expect(page.getByText("Wallet file saved.").first()).toBeVisible();
    await expect(line).toHaveCount(0);
    expect(await page.evaluate(() => (window as unknown as { __shares: number }).__shares)).toBe(2);
    await context.close();
  });
});
