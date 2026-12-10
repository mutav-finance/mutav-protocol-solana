import { describe, expect, it } from "vitest";
import { address, type Address } from "@solana/kit";
import { getIncomeReceiptEncoder } from "@mutav-finance/mutav-protocol-solana";
import { newestBySlot } from "../server/chain";

describe("receipts: the slot-only scan (audit #5 I-R3-1)", () => {
  it("the scan's kind and slot offsets are the receipt layout's", () => {
    const b = new Uint8Array(
      getIncomeReceiptEncoder().encode({ version: 1, bump: 2, kind: 7, reserveConfig: address("11111111111111111111111111111111"), refHash: new Uint8Array(32), period: 0, gross: 1n, take: 2n, net: 3n, slot: 0x0102030405n, reserved: new Uint8Array(32) }),
    );
    expect(b[10]).toBe(7);
    expect(new DataView(b.buffer).getBigUint64(103, true)).toBe(0x0102030405n);
  });
  it("keeps the n highest slots, newest first", () => {
    const at = (i: number) => `So1111111111111111111111111111111111111111${i}` as Address;
    const rows = [5n, 9n, 1n, 7n].map((slot, i) => ({ address: at(i), slot }));
    expect(newestBySlot(rows, 2)).toEqual([at(1), at(3)]);
    expect(newestBySlot([], 2)).toEqual([]);
  });
});
