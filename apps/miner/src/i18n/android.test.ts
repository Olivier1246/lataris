// The notification's texts in res/values*/strings.xml are the catalogues' `notification.*` keys, written out by
// androidStrings.ts. This test fails when a file is out of date; `UPDATE_ANDROID_STRINGS=1 pnpm exec vitest run android`
// rewrites them.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { resource, stringsXml, valuesFolder } from "./androidStrings";
import { catalogues, LANGUAGE_CODES, loadLanguage } from "./t";

const RES = fileURLToPath(new URL("../../src-tauri/gen/android/app/src/main/res/", import.meta.url));
const update = process.env.UPDATE_ANDROID_STRINGS === "1";

describe("the notification's strings", () => {
  it("names the resource folders as Android does", () => {
    expect([valuesFolder("en"), valuesFolder("es"), valuesFolder("pt-BR"), valuesFolder("zh-CN"), valuesFolder("sq")]).toEqual(["values", "values-es", "values-pt-rBR", "values-zh-rCN", "values-sq"]);
  });

  it("escapes what Android reads specially and keeps the rate's place", () => {
    expect(resource("It's 100% & <b> {rate}")).toBe("It\\'s 100%% &amp; &lt;b> %1$s");
    expect(resource("@home")).toBe("\\@home");
  });

  it("are the committed files, in every language, with the same format argument", async () => {
    await Promise.all(LANGUAGE_CODES.map(loadLanguage));
    for (const code of LANGUAGE_CODES) {
      const file = join(RES, valuesFolder(code), "strings.xml");
      const xml = stringsXml(catalogues[code]!, code === "en");
      if (update) {
        mkdirSync(dirname(file), { recursive: true });
        writeFileSync(file, xml);
      }
      expect(existsSync(file), `${file} exists`).toBe(true);
      expect(readFileSync(file, "utf8"), code).toBe(xml);
      expect(xml.match(/notification_mining">[^<]*%1\$s/), `${code} keeps the rate`).not.toBeNull();
    }
  });
});
