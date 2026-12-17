// The desktop app's release as the Download page links it. The version is the desktop app's own
// (apps/desktop/src-tauri/tauri.conf.json), read at build time: it is written nowhere else in the site, so
// a release changes one number and every link follows. The file names are those scripts/release.sh and the
// desktop bundle configs produce (docs/RELEASE.md, "What a release holds"). Plain data and addresses; the
// words around them are the page's.
import tauri from "../../desktop/src-tauri/tauri.conf.json" with { type: "json" };
import tauriMacos from "../../desktop/src-tauri/tauri.macos.conf.json" with { type: "json" };
import tauriAndroid from "../../mobile/src-tauri/tauri.conf.json" with { type: "json" };
import { REPO_URL } from "./links";

/** The desktop app's version, from its Tauri configuration. */
export const VERSION: string = tauri.version;

/** The release's tag on GitHub. */
export const TAG = `v${VERSION}`;

/** The folder of the release's files on GitHub. */
export const DOWNLOAD_BASE = `${REPO_URL}/releases/download/${TAG}/`;

/** The release's page, with its notes. */
export const RELEASE_PAGE_URL = `${REPO_URL}/releases/tag/${TAG}`;

/** The list of every file's SHA-256, signed by the maintainers. */
export const SHA256SUMS_FILE = "SHA256SUMS";

/** The oldest macOS the app runs on, from the macOS bundle configuration ("11.0" is macOS 11). */
export const MACOS_MINIMUM: string = tauriMacos.bundle.macOS.minimumSystemVersion.replace(/\.0$/, "");

/** Whether this release holds the Android files (release-android.yml's two APKs and SHA256SUMS.android). The
 * Download page offers Android only while it is true: no door, no check command, no first-run steps, and an
 * Android visitor is sent to the wallet in the browser like any other phone. Set it to true in the commit of the
 * first release that has the APKs (docs/RELEASE.md, "Android"); nothing else changes. */
export const ANDROID_RELEASED: boolean = true;

/** The macOS files' own list of SHA-256 hashes (release-desktop.yml), signed by the maintainers like SHA256SUMS: the .dmg files are in it, not in SHA256SUMS, which names the list (docs/RELEASE.md, "Assembling"). */
export const MACOS_SUMS_FILE = "SHA256SUMS.macos";

/** The Android release's own list of SHA-256 hashes (release-android.yml), signed by the maintainers like SHA256SUMS. */
export const ANDROID_SUMS_FILE = "SHA256SUMS.android";

/** Android's version names by API level, for the oldest one the app's manifest (minSdk) allows. */
const ANDROID_RELEASES: Readonly<Record<number, string>> = {
  26: "8",
  27: "8.1",
  28: "9",
  29: "10",
  30: "11",
  31: "12",
  32: "12L",
  33: "13",
  34: "14",
  35: "15",
  36: "16",
};

/** The oldest Android the app runs on, from the app's own configuration (`minSdkVersion`: 26 is Android 8). */
export const ANDROID_MINIMUM: string = (() => {
  const name = ANDROID_RELEASES[tauriAndroid.bundle.android.minSdkVersion];
  if (!name) throw new Error(`no Android release name for API level ${tauriAndroid.bundle.android.minSdkVersion}`);
  return name;
})();

/** The systems a visitor can be on, and the first-run guidance for each. */
export type Os = "windows" | "mac" | "linux" | "android";

export type FileId =
  | "windowsInstaller"
  | "windowsPrograms"
  | "windowsMiner"
  | "macArm"
  | "macIntel"
  | "linuxDeb"
  | "linuxAppImage"
  | "linuxPrograms"
  | "androidArm64"
  | "androidX86_64"
  | "androidMinerArm64"
  | "androidMinerX86_64";

export interface ReleaseFile {
  id: FileId;
  os: Os;
  /** The file's name in the release. */
  name: string;
}

/** Every file the release can hold, in the order the Download page lists them (the Android files too). */
const ALL_FILES: readonly ReleaseFile[] = [
  { id: "windowsInstaller", os: "windows", name: `Lataris_${VERSION}_x64-setup.exe` },
  { id: "windowsPrograms", os: "windows", name: `lataris-${VERSION}-x86_64-pc-windows-gnu.zip` },
  // The Windows miner: a release file of its own, not in the installer or the program zip (docs/RELEASE.md, "Windows").
  { id: "windowsMiner", os: "windows", name: `lataris-miner-${VERSION}-x86_64-pc-windows-gnu.zip` },
  { id: "macArm", os: "mac", name: `Lataris_${VERSION}_aarch64.dmg` },
  { id: "macIntel", os: "mac", name: `Lataris_${VERSION}_x64.dmg` },
  { id: "linuxDeb", os: "linux", name: `Lataris_${VERSION}_amd64.deb` },
  { id: "linuxAppImage", os: "linux", name: `Lataris_${VERSION}_amd64.AppImage` },
  { id: "linuxPrograms", os: "linux", name: `lataris-${VERSION}-x86_64-unknown-linux-gnu.tar.gz` },
  // The Android app (apps/mobile): the release's version, signed with the release key (docs/RELEASE.md, "Android").
  { id: "androidArm64", os: "android", name: `lataris-${VERSION}-arm64.apk` },
  { id: "androidX86_64", os: "android", name: `lataris-${VERSION}-x86_64.apk` },
  // Lataris Miner (apps/miner, org.lataris.miner): a separate Android app, listed in SHA256SUMS.android like the wallet's.
  { id: "androidMinerArm64", os: "android", name: `lataris-miner-${VERSION}-arm64.apk` },
  { id: "androidMinerX86_64", os: "android", name: `lataris-miner-${VERSION}-x86_64.apk` },
];

/** Every file the Download page offers, in the order it lists them: the Android files only when the release has them. */
export const FILES: readonly ReleaseFile[] = ALL_FILES.filter((f) => ANDROID_RELEASED || f.os !== "android");

const BY_ID = new Map(ALL_FILES.map((f) => [f.id, f]));

/** The file with this id. */
export function file(id: FileId): ReleaseFile {
  const f = BY_ID.get(id);
  if (!f) throw new Error(`no release file ${id}`);
  return f;
}

/** The direct link to a file of the release. */
export function downloadUrl(id: FileId): string {
  return `${DOWNLOAD_BASE}${encodeURIComponent(file(id).name)}`;
}

/** The link to the release's SHA256SUMS. */
export const SHA256SUMS_URL = `${DOWNLOAD_BASE}${SHA256SUMS_FILE}`;

/** The link to the macOS release's SHA256SUMS.macos. */
export const MACOS_SUMS_URL = `${DOWNLOAD_BASE}${MACOS_SUMS_FILE}`;

/** The link to the Android release's SHA256SUMS.android. */
export const ANDROID_SUMS_URL = `${DOWNLOAD_BASE}${ANDROID_SUMS_FILE}`;
