import { type Column, Table } from "@ltr/ui-kit";
import type { ReactNode } from "react";
import { Block, DocLink, Page } from "../components";
import { DESKTOP_MIN, TESTNET } from "../facts";
import { type I18n, useI18n } from "../i18n/use";
import { WEB_WALLET_URL } from "../links";
import { type Detected, useVisitorOs } from "../os";
import {
  ANDROID_MINIMUM,
  ANDROID_RELEASED,
  ANDROID_SUMS_FILE,
  ANDROID_SUMS_URL,
  type FileId,
  FILES,
  file,
  downloadUrl,
  MACOS_MINIMUM,
  MACOS_SUMS_FILE,
  MACOS_SUMS_URL,
  type Os,
  RELEASE_PAGE_URL,
  SHA256SUMS_FILE,
  SHA256SUMS_URL,
  VERSION,
} from "../release";

/** One download link: the file's name beside it, as a caption. The visitor's own system's first file is the
 * page's one key tag. */
function FileItem({ id, label, keyTag }: { id: FileId; label: string; keyTag: boolean }) {
  return (
    <li>
      <a className={keyTag ? "button button-primary dl" : "button button-secondary dl"} href={downloadUrl(id)}>
        {label}
      </a>
      <span className="download-for">
        <code>{file(id).name}</code>
      </span>
    </li>
  );
}

/** A box door for one system: its box number, "This computer" when it is the visitor's, its requirements,
 * its installers and, under them, the command-line programs. */
function Locker({
  id,
  os,
  title,
  here,
  req,
  files,
  more,
  miner,
  alternative,
}: {
  id: string;
  os: Os;
  title: string;
  here: boolean;
  req: string;
  files: { id: FileId; label: string }[];
  more?: { id: FileId; label: string };
  /** The miner, a download of its own on this system: its links (the first is the main one) and the sentence on why. */
  miner?: { files: { id: FileId; label: string }[]; note: ReactNode };
  /** A sentence under the files, for another way to use Lataris on this system. */
  alternative?: ReactNode;
}) {
  const x = useI18n();
  return (
    <section className={here ? "section locker locker-here" : "section locker"} id={id} data-os={os} aria-labelledby={`${id}-h`}>
      <div className="locker-top">
        <span className="box-number section-number" aria-hidden="true" />
        {here && <span className="badge here-badge">{x.t("download.here")}</span>}
      </div>
      <h2 id={`${id}-h`}>{title}</h2>
      <p className="locker-req">{req}</p>
      <ul className="download-files">
        {files.map((f, i) => (
          <FileItem key={f.id} id={f.id} label={f.label} keyTag={here && i === 0} />
        ))}
      </ul>
      {more && (
        <p className="locker-more">
          <a href={downloadUrl(more.id)}>{more.label}</a>
        </p>
      )}
      {miner && (
        <div className="locker-miner">
          <p className="locker-more">
            {miner.files.map((f, i) => (
              <span key={f.id} className="locker-miner-link">
                {i > 0 && " "}
                <a href={downloadUrl(f.id)}>{f.label}</a>
              </span>
            ))}
          </p>
          <p className="locker-alt">{miner.note}</p>
        </div>
      )}
      {alternative && <p className="locker-alt">{alternative}</p>}
    </section>
  );
}

interface Row {
  id: FileId;
}

/** The table of the release's files: each file's name, and what it is for. */
const fileColumns = (x: I18n): Column<Row>[] => [
  {
    header: x.t("download.check.col.file"),
    rowHeader: true,
    cell: (r) => (
      <a href={downloadUrl(r.id)}>
        <code className="file-name">{file(r.id).name}</code>
      </a>
    ),
  },
  { header: x.t("download.check.col.for"), cell: (r) => x.t(`download.file.${r.id}`), hideNarrow: true },
];

const checkCommands = (x: I18n): { os: Os; label: string; command: string }[] => [
  {
    os: "windows",
    label: x.t("download.check.windows"),
    command: `Get-FileHash .\\${file("windowsInstaller").name}\nSelect-String ${file("windowsInstaller").name} ${SHA256SUMS_FILE}`,
  },
  {
    os: "mac",
    label: x.t("download.check.mac"),
    command: `shasum -a 256 Lataris_${VERSION}_*.dmg\ngrep .dmg ${MACOS_SUMS_FILE}`,
  },
  { os: "linux", label: x.t("download.check.linux"), command: `sha256sum -c --ignore-missing ${SHA256SUMS_FILE}` },
  ...(ANDROID_RELEASED
    ? [{ os: "android" as const, label: x.t("download.check.android"), command: `sha256sum -c --ignore-missing ${ANDROID_SUMS_FILE}` }]
    : []),
];

function Check({ visitor }: { visitor: Detected | undefined }) {
  const x = useI18n();
  return (
    <section className="section" id="check" aria-labelledby="check-h">
      <span className="box-number section-number" aria-hidden="true" />
      <div className="grid-12 section-grid">
        <h2 id="check-h">{x.t("download.check.title")}</h2>
        <div className="section-main">
          <p>{x.rich("download.check.p1", { file: SHA256SUMS_FILE, url: SHA256SUMS_URL })}</p>
          <p>{x.t("download.check.p2")}</p>
          <p>{x.rich("download.check.mac.note", { file: MACOS_SUMS_FILE, url: MACOS_SUMS_URL })}</p>
          {ANDROID_RELEASED && <p>{x.rich("download.check.android.note", { file: ANDROID_SUMS_FILE, url: ANDROID_SUMS_URL })}</p>}
        </div>
        <div className="section-side commands">
          {checkCommands(x).map((c) => (
            <div key={c.os} className={visitor === c.os ? "cmd is-here" : "cmd"} data-os={c.os}>
              <p className="side-label">{c.label}</p>
              <Block>{c.command}</Block>
            </div>
          ))}
        </div>
        <div className="section-wide">
          <Table
            caption={x.t("download.check.caption", { version: VERSION })}
            columns={fileColumns(x)}
            rows={FILES.map((f) => ({ id: f.id }))}
            rowKey={(r) => r.id}
          />
          <p className="more">
            <DocLink doc="release">{x.t("download.check.signatures")}</DocLink>
          </p>
        </div>
      </div>
    </section>
  );
}

function FirstRun({ visitor }: { visitor: Detected | undefined }) {
  const x = useI18n();
  const cls = (os: Os) => (visitor === os ? "firstrun-os is-here" : "firstrun-os");
  const here = (os: Os) => visitor === os && <span className="badge here-badge">{x.t("download.here")}</span>;
  return (
    <section className="section" id="first-run" aria-labelledby="first-h">
      <span className="box-number section-number" aria-hidden="true" />
      <div className="grid-12 section-grid">
        <h2 id="first-h">{x.t("download.first.title")}</h2>
        <div className="section-main section-main-only">
          <p>{x.t("download.first.intro")}</p>
        </div>
        <div className="section-wide">
          <div className={ANDROID_RELEASED ? "firstrun" : "firstrun firstrun-three"}>
            <div className={cls("windows")} data-os="windows">
              <h3>
                Windows
                {here("windows")}
              </h3>
              <p>{x.t("download.first.windows.intro")}</p>
              <ol className="firstrun-steps">
                <li>{x.rich("download.first.windows.1")}</li>
                <li>{x.rich("download.first.windows.2", { file: file("windowsInstaller").name })}</li>
                <li>{x.rich("download.first.windows.3")}</li>
              </ol>
            </div>
            <div className={cls("mac")} data-os="mac">
              <h3>
                macOS
                {here("mac")}
              </h3>
              <p>{x.t("download.first.mac.intro")}</p>
              <ol className="firstrun-steps">
                <li>{x.t("download.first.mac.1")}</li>
                <li>{x.rich("download.first.mac.2")}</li>
                <li>{x.rich("download.first.mac.3")}</li>
                <li>{x.rich("download.first.mac.4")}</li>
              </ol>
            </div>
            <div className={cls("linux")} data-os="linux">
              <h3>
                Linux
                {here("linux")}
              </h3>
              <p>{x.t("download.first.linux.intro")}</p>
              <Block>{`sudo apt install ./${file("linuxDeb").name}`}</Block>
              <Block>{`chmod +x ${file("linuxAppImage").name}`}</Block>
            </div>
            {ANDROID_RELEASED && (
              <div className={cls("android")} data-os="android">
                <h3>
                  Android
                  {here("android")}
                </h3>
                <p>{x.t("download.first.android.intro")}</p>
                <ol className="firstrun-steps">
                  <li>{x.t("download.first.android.1")}</li>
                  <li>{x.rich("download.first.android.2")}</li>
                  <li>{x.rich("download.first.android.3")}</li>
                  <li>{x.rich("download.first.android.4")}</li>
                </ol>
              </div>
            )}
          </div>
          <p className="after-run">{x.rich("download.first.after")}</p>
          <p className="after-run">{x.rich("download.first.testnet", { amount: TESTNET.faucet.amountLtr })}</p>
        </div>
      </div>
    </section>
  );
}

/**
 * The Download page: the systems (Windows, macOS, Linux and, once the release has its APKs, Android: ANDROID_RELEASED
 * in release.ts) as a row of box doors, the visitor's own marked and its first file the one key tag; a visitor on
 * another kind of phone or tablet is pointed to the wallet in the browser instead (Android's door offers it too, and
 * while there is no Android door an Android visitor is pointed there like any other phone). Then how to check a
 * download and what to do when the system stops the app at its first run. Every link goes to a file of the release
 * the desktop app's own version names.
 */
export function DownloadPage() {
  const detected = useVisitorOs();
  const visitor: Detected | undefined = !ANDROID_RELEASED && detected === "android" ? "phone" : detected;
  const x = useI18n();
  return (
    <Page
      path="/download"
      contents={false}
      className="download-page"
      lede={x.t("download.lede")}
      note={
        <p className="release-line">
          {x.rich("download.version", { version: VERSION, url: RELEASE_PAGE_URL })} {x.t("download.corrected")}
        </p>
      }
    >
      {visitor === "phone" && (
        <div className="notice phone-offer">
          <p className="phone-offer-text">{x.rich("download.phone.text")}</p>
          <a className="button button-primary" href={WEB_WALLET_URL}>
            {x.t("download.phone.button")}
          </a>
        </div>
      )}

      <div className={ANDROID_RELEASED ? "lockers" : "lockers lockers-three"}>
        <Locker
          id="windows"
          os="windows"
          title="Windows"
          here={visitor === "windows"}
          req={x.t("download.windows.req")}
          files={[{ id: "windowsInstaller", label: x.t("dd.windows.download") }]}
          more={{ id: "windowsPrograms", label: x.t("download.windows.programs") }}
          miner={{ files: [{ id: "windowsMiner", label: x.t("download.windows.miner") }], note: x.t("download.windows.miner.note") }}
        />
        <Locker
          id="macos"
          os="mac"
          title="macOS"
          here={visitor === "mac"}
          req={x.t("download.mac.req", { version: MACOS_MINIMUM })}
          files={[
            { id: "macArm", label: x.t("download.mac.arm") },
            { id: "macIntel", label: x.t("download.mac.intel") },
          ]}
        />
        <Locker
          id="linux"
          os="linux"
          title="Linux"
          here={visitor === "linux"}
          req={x.t("dd.linux.caption", DESKTOP_MIN)}
          files={[
            { id: "linuxDeb", label: x.t("dd.linux.deb") },
            { id: "linuxAppImage", label: x.t("dd.linux.appimage") },
          ]}
          more={{ id: "linuxPrograms", label: x.t("download.linux.programs") }}
        />
        {ANDROID_RELEASED && (
          <Locker
            id="android"
            os="android"
            title="Android"
            here={visitor === "android"}
            req={x.t("download.android.req", { version: ANDROID_MINIMUM })}
            files={[{ id: "androidArm64", label: x.t("download.android.apk") }]}
            more={{ id: "androidX86_64", label: x.t("download.android.x86") }}
            miner={{
              files: [
                { id: "androidMinerArm64", label: x.t("download.android.miner") },
                { id: "androidMinerX86_64", label: x.t("download.android.miner.x86") },
              ],
              note: x.t("download.android.miner.note"),
            }}
            alternative={x.rich("download.android.browser")}
          />
        )}
      </div>

      <Check visitor={visitor} />
      <FirstRun visitor={visitor} />
    </Page>
  );
}
