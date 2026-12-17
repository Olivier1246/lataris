// Release keys made for a test, and SSH signatures by them in the format `ssh-keygen -Y sign -n lataris-release`
// writes (OpenSSH's PROTOCOL.sshsig, ssh-ed25519, sha512), so a test can sign the SHA256SUMS of a build it
// just made. The keys live only in the test's memory. Used by src/sw/sw.test.ts and e2e-browser/release.spec.ts.

import { createHash, generateKeyPairSync, type KeyObject, sign } from "node:crypto";

const NAMESPACE = "lataris-release";

/** An SSH `string`: its length (4 bytes, big-endian), then its bytes. */
function sshString(b: Buffer | string): Buffer {
  const bytes = typeof b === "string" ? Buffer.from(b) : b;
  const len = Buffer.alloc(4);
  len.writeUInt32BE(bytes.length);
  return Buffer.concat([len, bytes]);
}

export interface TestSigner {
  /** The name in the allowed-signers file: its signature is SHA256SUMS.<name>.sig. */
  name: string;
  /** `ssh-ed25519 AAAA… <name>`, as the worker embeds it. */
  key: string;
  /** The armored signature of `message`. */
  sign(message: Uint8Array | string): string;
}

export function testSigner(name: string): TestSigner {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32);
  const blob = Buffer.concat([sshString("ssh-ed25519"), sshString(raw)]);
  return { name, key: `ssh-ed25519 ${blob.toString("base64")} ${name}`, sign: (m) => armored(blob, privateKey, m) };
}

function armored(blob: Buffer, privateKey: KeyObject, message: Uint8Array | string): string {
  const digest = createHash("sha512").update(message).digest();
  const signed = Buffer.concat([Buffer.from("SSHSIG"), sshString(NAMESPACE), sshString(""), sshString("sha512"), sshString(digest)]);
  const signature = Buffer.concat([sshString("ssh-ed25519"), sshString(sign(null, signed, privateKey))]);
  const version = Buffer.alloc(4);
  version.writeUInt32BE(1);
  const whole = Buffer.concat([
    Buffer.from("SSHSIG"),
    version,
    sshString(blob),
    sshString(NAMESPACE),
    sshString(""),
    sshString("sha512"),
    sshString(signature),
  ]).toString("base64");
  return ["-----BEGIN SSH SIGNATURE-----", ...(whole.match(/.{1,70}/g) ?? []), "-----END SSH SIGNATURE-----", ""].join("\n");
}

/** A sha256sum line. */
export function sumLine(body: Uint8Array | string, name: string): string {
  return `${createHash("sha256").update(body).digest("hex")}  ${name}\n`;
}
