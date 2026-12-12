// Keccak-256 and EIP-55 (review E, L3): the vectors of the Keccak team and of EIP-55 itself.
import { describe, expect, it } from "vitest";
import { keccak256Hex, toChecksumAddress } from "./eip55";

describe("Keccak-256", () => {
  it("matches the known digests", () => {
    expect(keccak256Hex(new Uint8Array())).toBe("c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470");
    expect(keccak256Hex(new TextEncoder().encode("abc"))).toBe("4e03657aea45a94fc7d47ba826c8d667c0d1e6e33a64a036ec44f58fa12d6c45");
    // Longer than one 136-byte block (cast keccak of 200 times "a").
    expect(keccak256Hex(new Uint8Array(200).fill(0x61))).toBe("96ea54061def936c4be90b518992fdc6f12f535068a256229aca54267b4d084d");
  });
});

describe("EIP-55", () => {
  it("writes the checksum form of the specification's addresses", () => {
    for (const a of [
      "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
      "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
      "0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB",
      "0xD1220A0cf47c7B9Be7A2E6BA89F429762e7b9aDb",
    ]) {
      expect(toChecksumAddress(a.toLowerCase())).toBe(a);
      expect(toChecksumAddress(a.toUpperCase().replace("0X", "0x"))).toBe(a);
    }
  });
});
