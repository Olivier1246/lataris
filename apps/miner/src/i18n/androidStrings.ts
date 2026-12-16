// The notification's texts. Android reads them from res/values*/strings.xml, not from the page, so those files are
// written from the catalogues' `notification.*` keys (android.test.ts compares them and, with
// UPDATE_ANDROID_STRINGS=1, rewrites them). One source of words for the page and the notification.
import type { Catalogue } from "./t";

/** The Android resource folder of a language code. */
export function valuesFolder(code: string): string {
  if (code === "en") return "values";
  const m = /^([a-z]{2,3})-([A-Z]{2})$/.exec(code);
  return m ? `values-${m[1]}-r${m[2]}` : `values-${code}`;
}

/** A catalogue text as an Android string resource: {rate} becomes %1$s, and the characters Android reads specially are escaped. */
export function resource(text: string): string {
  const body = text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/\\/g, "\\\\")
    .replace(/'/g, "\\'")
    .replace(/"/g, '\\"')
    .replace(/%/g, "%%")
    .replace(/\{rate\}/g, "%1$s")
    .replace(/^([@?])/, "\\$1");
  return body;
}

/** The strings.xml of a language: the app's name (the same in every language) when `withName`, then the notification texts. */
export function stringsXml(catalogue: Catalogue, withName: boolean): string {
  const rows: string[] = [];
  if (withName) {
    const name = catalogue["app.product"] ?? "";
    rows.push(`    <string name="app_name">"${name}"</string>`, `    <string name="main_activity_title">"${name}"</string>`);
  }
  for (const key of Object.keys(catalogue).filter((k) => k.startsWith("notification.")).sort(byAppearance(catalogue))) {
    rows.push(`    <string name="${key.replace(".", "_")}">${resource(catalogue[key] ?? "")}</string>`);
  }
  return `<resources>\n${rows.join("\n")}\n</resources>\n`;
}

/** Keep the catalogue's own order. */
function byAppearance(catalogue: Catalogue): (a: string, b: string) => number {
  const order = Object.keys(catalogue);
  return (a, b) => order.indexOf(a) - order.indexOf(b);
}
