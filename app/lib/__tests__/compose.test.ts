import { describe, expect, it, vi } from "vitest";
import { AccountRole, address, type Address } from "@solana/kit";
import { conversionNav, externalSlotPda, findIncomeInboxAddress, findIncomeReceiptPda, findReserveAddresses, getClearFulfilHaltInstructionDataDecoder, getFulfilDepositsInstructionDataDecoder, getSetReserveConfigInstructionDataDecoder as getSetConfigInstructionDataDecoder, getSetProtocolConfigInstructionDataDecoder, navBoundsAround, LOCKED_MIN_SHARES, publishedNav, coverageFromAccounts, identifyMutavInstruction, MutavInstruction, MUTAV_PROGRAM_ADDRESS, operatorKeyPda, ASSOCIATED_TOKEN_PROGRAM_ADDRESS, findOwnerTokenAddress, TOKEN_PROGRAM_ADDRESS } from "@mutav-finance/mutav-protocol-solana";
import { fromHex } from "../serde";
import { serverEnv } from "../server/env";
import { acceptAdminRefusal, ComposeError, composeInstructions, COMPUTE_UNIT_LIMITS, DEFAULT_NAV_TOLERANCE_BPS, describeInstructions, MAX_COMPUTE_UNIT_LIMIT, queueSeqs, refuseOverlappingSetConfig, setComputeUnitLimitInstruction, SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT, unsignedTransaction, withComputeUnitLimit } from "../server/compose";
import { assertRelayable, COMPUTE_BUDGET_PROGRAM, invokedPrograms, isFullySigned, RelayRefusedError } from "../server/relay";
import type { ReserveView } from "../view";
import type { TxRequest } from "../tx-kinds";
import { config, protocol, state } from "./fixtures";

// No RPC in unit tests, except where a test sets `chain.shares`: then the
// share-account reads (request_redeem's holder check) answer from that map.
const chain = vi.hoisted(() => ({ shares: undefined as Map<string, bigint> | undefined, raw: new Map<string, Uint8Array>(), reads: [] as string[], txs: new Map<string, unknown>() }));
vi.mock("../server/chain", async (orig) => ({
  tokenAmount: (await orig<typeof import("../server/chain")>()).tokenAmount,
  READ: { commitment: "confirmed" },
  rpcFor: () => {
    if (!chain.shares) throw new Error("no rpc in unit tests");
    return {
      getTransaction: (sig: string) => ({ send: async () => chain.txs.get(sig) ?? null }),
      getAccountInfo: (at: string) => ({
        send: async () => {
          chain.reads.push(at);
          const raw = chain.raw.get(at);
          if (raw) return { context: { slot: 0n }, value: { data: [Buffer.from(raw).toString("base64"), "base64"], executable: false, lamports: 1n, owner: MUTAV_PROGRAM_ADDRESS, space: BigInt(raw.length), rentEpoch: 0n } };
          const amount = chain.shares!.get(at);
          return { context: { slot: 0n }, value: amount === undefined ? null : tokenAccount(amount) };
        },
      }),
    };
  },
}));

/** An SPL token account as getAccountInfo returns it (base64), holding `amount`. */
function tokenAccount(amount: bigint) {
  const data = new Uint8Array(165);
  new DataView(data.buffer).setBigUint64(64, amount, true);
  return { data: [Buffer.from(data).toString("base64"), "base64"], executable: false, lamports: 1n, owner: TOKEN_PROGRAM_ADDRESS, space: 165n, rentEpoch: 0n };
}

const MINT = address("BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4");
const WALLET = address("9b4N73CtqN6PWE9tvocRvGjJnSfiy94oev4wbR31xMeU");
const DEFAULT_KEY = address("11111111111111111111111111111111");
const TREASURY = address("HnDdop5PFqvVKZNujsuakwm2K5GskAUk1GxzbDSdGuMo");
const PAYMENTS = address("SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf");

async function reserve(): Promise<ReserveView> {
  const addresses = await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS });
  return {
    cluster: "localnet",
    programId: MUTAV_PROGRAM_ADDRESS,
    explorerRpc: "http://127.0.0.1:8899",
    addresses,
    protocol: protocol(),
    products: [],
    config: {
      ...config(),
      reserveMint: MINT,
      reserveTokenProgram: address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"),
      treasuryAccount: TREASURY,
      paymentsAccount: PAYMENTS,
      mutavCapitalWallet: WALLET,
      investorAllowlistRoot: new Uint8Array(32),
    } as never,
    state: state({ depositHead: 2n, nextDepositSeq: 5n } as never),
    coverage: {} as never,
    now: 0n,
    slot: 0n,
    token: { mint: MINT, mintOwner: null, freezeAuthority: null, supply: null, reserveFrozen: false },
    incomeInbox: { address: await findIncomeInboxAddress({ vaultAuthority: addresses.vaultAuthority, reserveMint: MINT, tokenProgram: TOKEN_PROGRAM_ADDRESS }), exists: true, amount: 0n },
  };
}

/** Runs `f` against an empty fake chain (no account exists): composers that read before proposing. */
async function emptyChain<T>(f: () => Promise<T>): Promise<T> {
  chain.shares = new Map();
  try {
    return await f();
  } finally {
    chain.shares = undefined;
  }
}

const lifetime = { blockhash: "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG", lastValidBlockHeight: 10n };

describe("compose", () => {
  it("fills queue seqs from the head, bounded by the next seq", () => {
    expect(queueSeqs(2n, 5n, 8)).toEqual([2n, 3n, 4n]);
    expect(queueSeqs(2n, 5n, 1)).toEqual([2n]);
    expect(queueSeqs(5n, 5n, 3)).toEqual([]);
  });

  it("refresh takes no remaining account on a reserve with no slot", async () => {
    const r = await reserve();
    const [ix] = await composeInstructions({ kind: "refresh" }, WALLET, { reserve: r });
    // protocol, reserve config, state, the four token accounts, event authority, program.
    expect(ix!.accounts!.length).toBe(9);
  });

  it("refresh and the fills take the external slot first, read-only; a config change for it takes it writable (ADR 0043)", async () => {
    const base = await reserve();
    const slot = await externalSlotPda(address(base.addresses.config), { programAddress: MUTAV_PROGRAM_ADDRESS });
    // 2,000 in BRS and 1,000 in custody, for 1,000 shares.
    const external = { value: 1_000_000_000n, postedAt: 90n, maxAgeSecs: 60, markdownBps: 0, capBps: 10_000, haircutBps: 0, flags: 0 };
    const r = {
      ...base,
      now: 100n,
      external,
      config: { ...base.config, adapterCount: 1, maxValueAgeSecs: 60 },
      state: { ...base.state, brsBalance: 2_000_000_000n, sharesOutstanding: 1_000_000_000n, redeemHead: 1n, nextRedeemSeq: 2n },
    } as unknown as ReserveView;
    const accounts = async (req: TxRequest) => describeInstructions(await composeInstructions(req, WALLET, { reserve: r }))[0]!.accounts;
    expect((await accounts({ kind: "refresh" })).slice(9)).toMatchObject([{ address: slot, writable: false }]);
    // The slot, then the three pending requests.
    expect((await accounts({ kind: "fulfil_deposits", count: 8 })).slice(-4)[0]).toMatchObject({ address: slot, writable: false });
    expect((await accounts({ kind: "fulfil_redeems", count: 1, maxAssets: 1n })).slice(-2)[0]).toMatchObject({ address: slot, writable: false });
    // The bounds are around the NAV that counts the slot.
    const fill = (await composeInstructions({ kind: "fulfil_deposits", count: 1 }, WALLET, { reserve: r }))[0]!;
    expect(getFulfilDepositsInstructionDataDecoder().decode(fill.data!).navBounds).toEqual(navBoundsAround(conversionNav(1_000_000_000n, 3_000_000_000n), DEFAULT_NAV_TOLERANCE_BPS));

    // The veto and the activation of a pending raise.
    const { getPendingConfigChangeEncoder, pendingConfigPda } = await import("@mutav-finance/mutav-protocol-solana");
    const at = await pendingConfigPda(address(r.addresses.config), { programAddress: MUTAV_PROGRAM_ADDRESS });
    const params = [{ __kind: "ExternalMarkdown" as const, from: 5, to: 0 }];
    chain.shares = new Map();
    chain.raw.set(at, new Uint8Array(getPendingConfigChangeEncoder().encode({ version: 1, bump: 255, target: address(r.addresses.config), readyAt: 100n, expiresAt: 200n, payer: TREASURY, params })));
    try {
      for (const kind of ["veto_config_change", "activate_config_change"] as const) {
        const ixs = await composeInstructions({ kind, target: "reserve" }, WALLET, { reserve: r, env: serverEnv({}) });
        expect(describeInstructions(ixs).at(-1)!.accounts.at(-1)).toMatchObject({ address: slot, writable: true });
      }
    } finally {
      chain.shares = undefined;
      chain.raw.clear();
    }
  });

  it("fulfil_deposits appends the request PDAs from the head, writable", async () => {
    const r = await reserve();
    const [ix] = await composeInstructions({ kind: "fulfil_deposits", count: 8 }, WALLET, { reserve: r });
    const d = describeInstructions([ix!])[0]!;
    expect(d.accounts.slice(-3).every((a) => a.writable && !a.signer)).toBe(true);
    expect(d.accounts.filter((a) => a.signer).map((a) => a.address)).toEqual([WALLET]);
  });

  it("set_config is sparse: one param per changed field, a refresh before and after when c changes", async () => {
    const r = await reserve();
    const nav = r.config.caps.maxNavMoveBps - 1;
    const ixs = await composeInstructions({ kind: "set_reserve_config", maxNavMoveBps: nav }, WALLET, { reserve: r });
    expect(ixs.map((ix) => identifyMutavInstruction(ix.data!))).toEqual([MutavInstruction.Refresh, MutavInstruction.SetReserveConfig, MutavInstruction.Refresh]);
    const d = getSetConfigInstructionDataDecoder().decode(ixs[1]!.data!);
    expect(d.params).toEqual([{ __kind: "MaxNavMoveBps", fields: [nav] }]);
    // A lower c is a loosening (ADR 0038 d7): proposed, not set.
    const lower = await emptyChain(() => composeInstructions({ kind: "set_reserve_config", coverageRatioBps: r.protocol.minCoverageRatioBps }, WALLET, { reserve: r }));
    expect(lower.map((ix) => identifyMutavInstruction(ix.data!))).toEqual([MutavInstruction.ProposeConfigChange]);
    // A change that needs no refresh is set_reserve_config alone.
    const only = await composeInstructions({ kind: "set_reserve_config", caps: { maxTvl: 1n } }, WALLET, { reserve: r });
    expect(only.map((ix) => identifyMutavInstruction(ix.data!))).toEqual([MutavInstruction.SetReserveConfig]);
    // Below the protocol floor: refused before the program does.
    await expect(composeInstructions({ kind: "set_reserve_config", coverageRatioBps: 1_500 }, WALLET, { reserve: { ...r, protocol: protocol({ minCoverageRatioBps: 2_000 }) } })).rejects.toThrow(/protocol floor/);
  });

  it("set_roles handles a pending handover: refuses the same key, cancels another one first", async () => {
    const r = await reserve();
    const op = address("HnDdop5PFqvVKZNujsuakwm2K5GskAUk1GxzbDSdGuMo");
    const other = address("BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4");
    const pa = address("SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf");
    const req = { kind: "set_roles", operator: op, pauser: pa } as const;
    const pendingFor = (key: Address, expiresAt: bigint): ReserveView => ({
      ...r,
      now: 100n,
      protocol: protocol({ admin: WALLET, pauser: pa }),
      config: { ...r.config, pendingOperator: key, pendingOperatorExpiresAt: expiresAt },
    });
    await expect(composeInstructions(req, WALLET, { reserve: pendingFor(op, 200n) })).rejects.toThrow(/awaiting accept_operator/);
    const kinds = async (v: ReserveView) => (await emptyChain(() => composeInstructions(req, WALLET, { reserve: v }))).map((ix) => identifyMutavInstruction(ix.data!));
    // The operator is the reserve's (ADR 0033): propose_operator, cancel_pending_operator.
    expect(await kinds(pendingFor(other, 200n))).toEqual([MutavInstruction.CancelPendingOperator, MutavInstruction.ProposeOperator]);
    // Expired: simply replaced.
    expect(await kinds(pendingFor(other, 99n))).toEqual([MutavInstruction.ProposeOperator]);
    expect(await kinds(pendingFor(op, 99n))).toEqual([MutavInstruction.ProposeOperator]);
    // The pauser is the protocol's: propose_role into an empty seat.
    expect(await kinds({ ...pendingFor(op, 99n), protocol: protocol({ admin: WALLET, pauser: DEFAULT_KEY }) })).toEqual([MutavInstruction.ProposeOperator, MutavInstruction.ProposeRole]);
    // A set pauser is first revoked with the config delay (audit #5 NEW-P2-1).
    const v = { ...pendingFor(op, 99n), protocol: protocol({ admin: WALLET, pauser: other }) };
    expect(await kinds(v)).toEqual([MutavInstruction.ProposeOperator, MutavInstruction.ProposeConfigChange]);
    const { getProposeConfigChangeInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    const ixs = await emptyChain(() => composeInstructions(req, WALLET, { reserve: v }));
    expect(getProposeConfigChangeInstructionDataDecoder().decode(ixs[1]!.data!).params).toEqual([{ __kind: "RevokePauser", old: other }]);
  });

  it("clear_fulfil_halt defaults to bounds around the published NAV, fills around the conversion NAV", async () => {
    const base = await reserve();
    const halt = async (v: ReserveView) => getClearFulfilHaltInstructionDataDecoder().decode((await composeInstructions({ kind: "clear_fulfil_halt" }, WALLET, { reserve: v }))[0]!.data!).navBounds;
    // No shares: the program publishes no NAV, so there are no default bounds.
    await expect(halt(base)).rejects.toThrow(ComposeError);
    const v: ReserveView = { ...base, state: { ...base.state, brsBalance: 2_000n * 1_000_000n, sharesOutstanding: 1_000n * 1_000_000n } };
    const sol = coverageFromAccounts(v.config, v.state);
    expect(await halt(v)).toEqual(navBoundsAround(publishedNav(sol.netAssets, v.state.sharesOutstanding), DEFAULT_NAV_TOLERANCE_BPS));
    const fill = (await composeInstructions({ kind: "fulfil_deposits", count: 1 }, WALLET, { reserve: v }))[0]!;
    expect(getFulfilDepositsInstructionDataDecoder().decode(fill.data!).navBounds).toEqual(navBoundsAround(conversionNav(v.state.sharesOutstanding, sol.netAssets), DEFAULT_NAV_TOLERANCE_BPS));
  });

  it("cancel_redeem is signed by the investor and returns the shares to it", async () => {
    const r = await reserve();
    const [ix] = await composeInstructions({ kind: "cancel_redeem", seq: 0n }, WALLET, { reserve: r });
    const d = describeInstructions([ix!])[0]!;
    expect(d.accounts.filter((a) => a.signer).map((a) => a.address)).toEqual([WALLET]);
    expect(d.accounts[1]!.address).toBe(WALLET);
  });

  it("set_config writes the NAV-move bound, after a refresh", async () => {
    const r = await reserve();
    const ixs = await composeInstructions({ kind: "set_reserve_config", maxNavMoveBps: 500 }, WALLET, { reserve: r });
    expect(ixs.map((x) => identifyMutavInstruction(x.data!))).toEqual([MutavInstruction.Refresh, MutavInstruction.SetReserveConfig, MutavInstruction.Refresh]);
    const ix = ixs[1]!;
    const d = getSetConfigInstructionDataDecoder().decode(ix.data!);
    expect(d.params).toEqual([{ __kind: "MaxNavMoveBps", fields: [500] }]);
    // set_reserve_config takes the state account, for the cached coverage_required (#29).
    expect(ix.accounts![3]!.address).toBe((await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS })).state);
    await expect(composeInstructions({ kind: "set_reserve_config", maxNavMoveBps: 10_001 }, WALLET, { reserve: r })).rejects.toThrow(/max_nav_move_bps/);
  });

  it("composes the general admin instructions, each signed by the right key", async () => {
    const r = await reserve();
    const op = "HnDdop5PFqvVKZNujsuakwm2K5GskAUk1GxzbDSdGuMo";
    const pa = "BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4";
    for (const req of [
      { kind: "set_roles", operator: op, pauser: pa },
      { kind: "propose_destination", destination: 1, account: pa },
      { kind: "propose_admin", key: pa },
      { kind: "revoke_operator" },
    ] as const) {
      const [ix] = await composeInstructions(req, WALLET, { reserve: r });
      const d = describeInstructions([ix!])[0]!;
      // propose_operator names the admin as the marker's payer too (audit #5 AV-P2-2).
      expect([req.kind, [...new Set(d.accounts.filter((a) => a.signer).map((a) => a.address))]]).toEqual([req.kind, [WALLET]]);
    }
    await expect(composeInstructions({ kind: "set_roles", operator: op, pauser: op }, WALLET, { reserve: r })).rejects.toThrow(/distinct/);
    await expect(composeInstructions({ kind: "propose_destination", destination: 1, account: r.config.treasuryAccount }, WALLET, { reserve: r })).rejects.toThrow(/treasury/);
  });

  it("set_reserve_config writes each flow's own fields and refuses merged caps out of bound; the fee take is protocol-wide", async () => {
    const r = await reserve();
    const [ix] = await composeInstructions({ kind: "set_reserve_config", caps: { maxTvl: r.config.caps.maxTvl - 1n } }, WALLET, { reserve: r });
    const d = getSetConfigInstructionDataDecoder().decode(ix!.data!);
    expect(d.params).toEqual([{ __kind: "MaxTvl", fields: [r.config.caps.maxTvl - 1n] }]);
    const [p] = await composeInstructions({ kind: "set_protocol_config", feeTakeBps: 1_500, minCoverageRatioBps: 1_000 }, WALLET, { reserve: r });
    expect(identifyMutavInstruction(p!.data!)).toBe(MutavInstruction.SetProtocolConfig);
    // Sparse: the floor already holds 1_000, so only the take is written.
    expect(getSetProtocolConfigInstructionDataDecoder().decode(p!.data!).params).toEqual([{ __kind: "FeeTakeBps", fields: [1_500] }]);
    await expect(composeInstructions({ kind: "set_protocol_config", feeTakeBps: 3_001 }, WALLET, { reserve: r })).rejects.toThrow(/fee_take_bps/);
    await expect(composeInstructions({ kind: "set_protocol_config", feeTakeBps: 2_000 }, WALLET, { reserve: r })).rejects.toThrow(/nothing to change/);
    await expect(composeInstructions({ kind: "set_reserve_config", caps: { minRequest: r.config.caps.maxRequest + 1n } }, WALLET, { reserve: r })).rejects.toThrow(/min_request/);
  });

  it("set_config refuses a locked cap from the request: no param 113 (A-R3-10)", async () => {
    const r = await reserve();
    for (const caps of [{ maxCoverAdjustBps: 450 }, { stressBuffer: 1n }, { maxQueueWaitSecs: 1n }, { maxReinstateAge: 1n }]) {
      await expect(composeInstructions({ kind: "set_reserve_config", caps } as never, WALLET, { reserve: r })).rejects.toThrow(/not editable from the app/);
    }
    const [ix] = await composeInstructions({ kind: "set_reserve_config", caps: { maxTvl: r.config.caps.maxTvl - 1n } }, WALLET, { reserve: r });
    expect(getSetConfigInstructionDataDecoder().decode(ix!.data!).params.map((p) => p.__kind)).toEqual(["MaxTvl"]);
  });

  it("cancel_cover_adjustment: the operator, the pauser or a guardian signs it directly (NEW-R3-6)", async () => {
    const r = await reserve();
    const pauser = TREASURY;
    r.config = { ...r.config, operator: PAYMENTS } as never;
    r.protocol = protocol({ pauser });
    const key = { agencyKey: "07".repeat(16), agencySeq: 3 };
    // Only the signer check runs before the PendingAdjustment read (no RPC here).
    await expect(composeInstructions({ kind: "cancel_cover_adjustment", ...key }, WALLET, { reserve: r })).rejects.toThrow(/operator, the pauser or a guardian/);
    await expect(composeInstructions({ kind: "cancel_cover_adjustment", agencyKey: "07", agencySeq: 3 }, pauser, { reserve: r })).rejects.toThrow(/16 bytes/);
    await expect(composeInstructions({ kind: "cancel_cover_adjustment", ...key }, pauser, { reserve: r })).rejects.toThrow(/no rpc in unit tests/);
  });

  it("set_config shows approvers exactly which fields differ from on-chain", async () => {
    const r = await reserve();
    const ixs = await composeInstructions({ kind: "set_reserve_config", caps: { maxTvl: r.config.caps.maxTvl - 1n } }, WALLET, { reserve: r });
    const [d] = describeInstructions(ixs, r);
    expect(d!.changes).toEqual([{ field: "caps.max_tvl", from: String(r.config.caps.maxTvl), to: String(r.config.caps.maxTvl - 1n) }]);
    // Nothing to change: refused, so no empty proposal is made.
    await expect(composeInstructions({ kind: "set_reserve_config" }, WALLET, { reserve: r })).rejects.toThrow(/nothing to change/);
    // Other instructions carry no diff.
    expect(describeInstructions(await composeInstructions({ kind: "unpause" }, WALLET, { reserve: r }), r)[0]!.changes).toBeUndefined();
    // A protocol write diffs against ProtocolConfig.
    const [p] = describeInstructions(await composeInstructions({ kind: "set_protocol_config", feeTakeBps: 1_500 }, WALLET, { reserve: r }), r);
    expect(p!.changes).toEqual([{ field: "fee_take_bps", from: "2000", to: "1500" }]);
  });

  it("refuses a second set_config while one is live in the multisig", () => {
    const p = (index: bigint, status: string, instructions: string[]) => ({ index, status, instructions });
    expect(() => refuseOverlappingSetConfig([p(4n, "Executed", ["SetReserveConfig"]), p(3n, "Active", ["SetReserveConfig"])])).toThrow(/execute, reject or cancel proposal #3 first/);
    expect(() => refuseOverlappingSetConfig([p(5n, "Approved", ["Unpause", "SetReserveConfig"])])).toThrow(/#5/);
    expect(() => refuseOverlappingSetConfig([p(6n, "Active", ["SetProtocolConfig"])])).toThrow(/#6/);
    expect(() => refuseOverlappingSetConfig([p(3n, "Executed", ["SetReserveConfig"]), p(2n, "Cancelled", ["SetReserveConfig"]), p(1n, "Active", ["FulfilDeposits"])])).not.toThrow();
    // A3: a stale Active one can no longer pass; a stale Approved one still executes.
    expect(() => refuseOverlappingSetConfig([{ ...p(2n, "Active", ["SetReserveConfig"]), stale: true }])).not.toThrow();
    expect(() => refuseOverlappingSetConfig([{ ...p(2n, "Approved", ["SetReserveConfig"]), stale: true }])).toThrow(/#2/);
  });

  it("sweep_income moves the statement from the income inbox, signed by the operator only", async () => {
    const r = await reserve();
    const incomeRefHash = "17".repeat(32);
    const [ix] = await composeInstructions({ kind: "sweep_income", incomeRefHash, period: 202_610, amount: 1_500_000_000n }, WALLET, { reserve: r });
    const d = describeInstructions([ix!])[0]!;
    // The operator signs (and pays rent for the receipt); nobody else does.
    expect(new Set(d.accounts.filter((a) => a.signer).map((a) => a.address))).toEqual(new Set([WALLET]));
    const addrs = d.accounts.map((a) => a.address);
    const [receipt] = await findIncomeReceiptPda({ reserveConfig: r.addresses.config as never, incomeRefHash: fromHex(incomeRefHash) });
    expect(addrs).toContain(receipt);
    expect(addrs).toContain(r.incomeInbox.address);
    expect(addrs).toContain(r.addresses.reserve);
    // Inbox and reserve are written; the vault authority signs the transfer by CPI, not here.
    expect(d.accounts.find((a) => a.address === r.incomeInbox.address)).toMatchObject({ writable: true, signer: false });
    expect(d.accounts.find((a) => a.address === r.addresses.vaultAuthority)).toMatchObject({ signer: false });
    await expect(composeInstructions({ kind: "sweep_income", incomeRefHash, period: 202_613, amount: 1n }, WALLET, { reserve: r })).rejects.toThrow(/YYYYMM/);
  });

  it("request_deposit refuses a wallet outside the allowlist", async () => {
    const r = await reserve();
    await expect(composeInstructions({ kind: "request_deposit", assets: 1n }, WALLET, { reserve: r, allowlist: [] })).rejects.toThrow(/not in ALLOWLIST/);
  });

  it("request_redeem carries a proof that verifies against the on-chain root", async () => {
    const r = await reserve();
    const { buildAllowlist } = await import("@mutav-finance/mutav-protocol-solana");
    const tree = await buildAllowlist([WALLET, TREASURY]);
    r.config = { ...r.config, investorAllowlistRoot: tree.root };
    r.state = { ...r.state, nextRedeemSeq: 4n };
    const [ix] = await composeInstructions({ kind: "request_redeem", shares: 2_000_000_000n }, WALLET, { reserve: r, allowlist: [WALLET, TREASURY], ownerShares: null });
    const d = describeInstructions([ix!])[0]!;
    expect(d.accounts.filter((a) => a.signer).map((a) => a.address)).toEqual([WALLET]);
    await expect(composeInstructions({ kind: "request_redeem", shares: 1n }, PAYMENTS, { reserve: r, allowlist: [WALLET, TREASURY], ownerShares: null })).rejects.toThrow(/not in ALLOWLIST/);
    await expect(composeInstructions({ kind: "request_redeem", shares: 1n }, WALLET, { reserve: r, allowlist: [WALLET], ownerShares: null })).rejects.toThrow(/does not hash/);
  });

  it("request_redeem: a holder outside the allowlist composes with an empty proof (ADR 0023)", async () => {
    const r = await reserve();
    const { buildAllowlist, getRequestRedeemInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    r.config = { ...r.config, investorAllowlistRoot: (await buildAllowlist([WALLET, TREASURY])).root };
    r.state = { ...r.state, nextRedeemSeq: 4n };
    const listed = [WALLET, TREASURY];
    // PAYMENTS is not listed: with shares it may exit, as the program skips the eligibility check.
    const [ix] = await composeInstructions({ kind: "request_redeem", shares: 1_000n }, PAYMENTS, { reserve: r, allowlist: listed, ownerShares: 5_000n });
    const data = getRequestRedeemInstructionDataDecoder().decode(ix!.data!);
    expect(data.eligibility).toEqual({ __kind: "Merkle", proof: [] });
    expect(data.shares).toBe(1_000n);
    expect(describeInstructions([ix!])[0]!.accounts.filter((a) => a.signer).map((a) => a.address)).toEqual([PAYMENTS]);
    // Without shares (or no share account) it still needs a proof, which a non-listed wallet cannot build.
    await expect(composeInstructions({ kind: "request_redeem", shares: 1n }, PAYMENTS, { reserve: r, allowlist: listed, ownerShares: 0n })).rejects.toThrow(/not in ALLOWLIST/);
    await expect(composeInstructions({ kind: "request_redeem", shares: 1n }, PAYMENTS, { reserve: r, allowlist: listed, ownerShares: null })).rejects.toThrow(/not in ALLOWLIST/);
  });

  it("request_redeem: without an injected balance, compose reads the share account the instruction passes", async () => {
    const r = await reserve();
    const { buildAllowlist, getRequestRedeemInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    r.config = { ...r.config, investorAllowlistRoot: (await buildAllowlist([WALLET, TREASURY])).root };
    r.state = { ...r.state, nextRedeemSeq: 4n };
    const listed = [WALLET, TREASURY];
    const ata = await findOwnerTokenAddress({ owner: PAYMENTS, mint: address(r.addresses.shareMint), tokenProgram: TOKEN_PROGRAM_ADDRESS });
    const env = serverEnv({});
    try {
      // PAYMENTS (not listed) holds shares in its share ATA: an empty proof, and the instruction's owner_shares is that ATA.
      chain.shares = new Map([[ata, 5_000n]]);
      chain.reads = [];
      const [ix] = await composeInstructions({ kind: "request_redeem", shares: 1_000n }, PAYMENTS, { reserve: r, allowlist: listed, env });
      expect(chain.reads).toEqual([ata]);
      expect(getRequestRedeemInstructionDataDecoder().decode(ix!.data!).eligibility).toEqual({ __kind: "Merkle", proof: [] });
      expect(ix!.accounts!.map((a) => a.address)).toContain(ata);
      // Empty or missing share account: a proof is needed, which a non-listed wallet cannot build.
      chain.shares = new Map([[ata, 0n]]);
      await expect(composeInstructions({ kind: "request_redeem", shares: 1n }, PAYMENTS, { reserve: r, allowlist: listed, env })).rejects.toThrow(/not in ALLOWLIST/);
      chain.shares = new Map();
      await expect(composeInstructions({ kind: "request_redeem", shares: 1n }, PAYMENTS, { reserve: r, allowlist: listed, env })).rejects.toThrow(/not in ALLOWLIST/);
    } finally {
      chain.shares = undefined;
    }
  });

  it("cancels and claims are signed by the owner only, with no proof", async () => {
    const r = await reserve();
    for (const kind of ["cancel_deposit", "cancel_redeem", "claim_assets"] as const) {
      const ixs = await composeInstructions({ kind, seq: 3n }, WALLET, { reserve: r });
      const signers = describeInstructions(ixs).flatMap((d) => d.accounts.filter((a) => a.signer).map((a) => a.address));
      expect(new Set(signers)).toEqual(new Set([WALLET]));
    }
  });

  it("composes an unsigned transaction that the relay refuses until signed", async () => {
    const r = await reserve();
    const ixs = await composeInstructions({ kind: "refresh" }, WALLET, { reserve: r });
    const tx = unsignedTransaction(WALLET, ixs, lifetime);
    expect(invokedPrograms(tx)).toEqual([MUTAV_PROGRAM_ADDRESS]);
    expect(isFullySigned(tx)).toBe(false);
    const policy = { mutav: MUTAV_PROGRAM_ADDRESS, squadsProgram: "SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf", squadsMultisig: null };
    expect(() => assertRelayable(tx, policy)).toThrow(/not fully signed/);
    expect(() => assertRelayable(tx, { ...policy, mutav: WALLET })).toThrow(RelayRefusedError);
  });

  it("puts SetComputeUnitLimit first for the kinds that can come near 200k CU (opt-level z)", async () => {
    const r = await reserve();
    const fill = await composeInstructions({ kind: "fulfil_deposits", count: 8 }, WALLET, { reserve: r });
    const ixs = withComputeUnitLimit({ kind: "fulfil_deposits", count: 8 }, fill);
    expect(ixs).toHaveLength(fill.length + 1);
    expect(ixs[0]!.programAddress).toBe(COMPUTE_BUDGET_PROGRAM);
    // SetComputeUnitLimit = 2, then the u32 units.
    expect(Array.from(ixs[0]!.data!)).toEqual([2, ...new Uint8Array(new Uint32Array([COMPUTE_UNIT_LIMITS.fulfil_deposits!]).buffer)]);
    expect(ixs.slice(1)).toEqual(fill);
    const tx = unsignedTransaction(WALLET, ixs, lifetime);
    expect(invokedPrograms(tx)).toEqual([COMPUTE_BUDGET_PROGRAM, MUTAV_PROGRAM_ADDRESS]);
    // Kinds well under the default go unchanged.
    const claim = await composeInstructions({ kind: "claim_shares", seq: 3n }, WALLET, { reserve: r });
    expect(withComputeUnitLimit({ kind: "claim_shares", seq: 3n }, claim)).toBe(claim);
    for (const k of ["fulfil_deposits", "fulfil_redeems", "refresh", "set_reserve_config", "pay_claim"] as const) {
      expect(COMPUTE_UNIT_LIMITS[k]).toBeGreaterThan(0);
    }
    // The measured limits (scripts/devnet/lib/compute.ts): pay_claim 97,817 CU worst → 170k; the refresh bundle 228,609 → 345k.
    expect(COMPUTE_UNIT_LIMITS.pay_claim).toBe(170_000);
    expect(COMPUTE_UNIT_LIMITS.set_reserve_config).toBe(345_000);
    for (const units of [...Object.values(COMPUTE_UNIT_LIMITS), SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT]) {
      expect(units).toBeLessThanOrEqual(MAX_COMPUTE_UNIT_LIMIT);
    }
    expect(() => setComputeUnitLimitInstruction(MAX_COMPUTE_UNIT_LIMIT + 1)).toThrow(/compute-unit limit/);
    expect(() => setComputeUnitLimitInstruction(0)).toThrow(/compute-unit limit/);
  });

  it("request_deposit and request_redeem carry the owner's price limits (0 = none)", async () => {
    const r = await reserve();
    const { buildAllowlist, getRequestDepositInstructionDataDecoder, getRequestRedeemInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    r.config = { ...r.config, investorAllowlistRoot: (await buildAllowlist([WALLET])).root };
    r.state = { ...r.state, nextRedeemSeq: 4n };
    const ctx = { reserve: r, allowlist: [WALLET], ownerShares: null };
    const [dep] = await composeInstructions({ kind: "request_deposit", assets: 5n, minSharesOut: 4n }, WALLET, ctx);
    expect(getRequestDepositInstructionDataDecoder().decode(dep!.data!).minSharesOut).toBe(4n);
    const [dep0] = await composeInstructions({ kind: "request_deposit", assets: 5n }, WALLET, ctx);
    expect(getRequestDepositInstructionDataDecoder().decode(dep0!.data!).minSharesOut).toBe(0n);
    const [red] = await composeInstructions({ kind: "request_redeem", shares: 5n, minAssetsOut: 3n }, WALLET, ctx);
    expect(getRequestRedeemInstructionDataDecoder().decode(red!.data!).minAssetsOut).toBe(3n);
    await expect(composeInstructions({ kind: "request_redeem", shares: 5n, minAssetsOut: -1n }, WALLET, ctx)).rejects.toThrow(/price limit/);
  });

  it("accept_role is signed by the proposed key itself, before it expires", async () => {
    const r = await reserve();
    r.now = 100n;
    r.config = { ...r.config, pendingOperator: WALLET, pendingOperatorExpiresAt: 200n } as never;
    const [ix] = await composeInstructions({ kind: "accept_role", role: 1 }, WALLET, { reserve: r });
    expect(identifyMutavInstruction(ix!.data!)).toBe(MutavInstruction.AcceptOperator);
    const d = describeInstructions([ix!])[0]!;
    expect(d.accounts.filter((a) => a.signer).map((a) => a.address)).toEqual([WALLET]);
    // The operator acceptance carries both money accounts for the ownership check.
    expect(d.accounts.map((a) => a.address)).toEqual(expect.arrayContaining([TREASURY, PAYMENTS]));
    await expect(composeInstructions({ kind: "accept_role", role: 1 }, PAYMENTS, { reserve: r })).rejects.toThrow(/not the proposed operator/);
    await expect(composeInstructions({ kind: "accept_role", role: 2 }, WALLET, { reserve: r })).rejects.toThrow(/no pauser handover/);
    r.now = 201n;
    await expect(composeInstructions({ kind: "accept_role", role: 1 }, WALLET, { reserve: r })).rejects.toThrow(/expired/);
    // ADR 0040: the operator accepts only from the config delay on, 72 h before the expiry.
    r.config = { ...r.config, pendingOperatorExpiresAt: 201n + 72n * 3_600n + 1n } as never;
    await expect(composeInstructions({ kind: "accept_role", role: 1 }, WALLET, { reserve: r })).rejects.toThrow(/opens at 202/);
  });

  it("cancel_pending is an admin instruction (the operator's is the reserve's own)", async () => {
    const r = await reserve();
    const [ix] = await composeInstructions({ kind: "cancel_pending", role: 3 }, WALLET, { reserve: r });
    expect(identifyMutavInstruction(ix!.data!)).toBe(MutavInstruction.CancelPending);
    const [op] = await composeInstructions({ kind: "cancel_pending", role: 1 }, WALLET, { reserve: r });
    expect(identifyMutavInstruction(op!.data!)).toBe(MutavInstruction.CancelPendingOperator);
  });

  it("the admin handover: propose_admin, then accept_admin by the new key from 24 h later, until it expires", async () => {
    const r = await reserve();
    r.protocol = protocol({ admin: WALLET });
    const [p] = await composeInstructions({ kind: "propose_admin", key: PAYMENTS }, WALLET, { reserve: r });
    expect(identifyMutavInstruction(p!.data!)).toBe(MutavInstruction.ProposeAdmin);
    await expect(composeInstructions({ kind: "propose_admin", key: WALLET }, WALLET, { reserve: r })).rejects.toThrow(/already the admin/);
    r.protocol = protocol({ admin: WALLET, pendingAdmin: PAYMENTS, pendingAdminReadyAt: 100n, pendingAdminExpiresAt: 200n });
    // A live pending admin for another key is cancelled first, in the same proposal.
    r.now = 50n;
    expect((await composeInstructions({ kind: "propose_admin", key: TREASURY }, WALLET, { reserve: r })).map((ix) => identifyMutavInstruction(ix.data!))).toEqual([MutavInstruction.CancelPending, MutavInstruction.ProposeAdmin]);
    await expect(composeInstructions({ kind: "accept_admin" }, PAYMENTS, { reserve: r })).rejects.toThrow(/opens at 100/);
    r.now = 100n;
    const [a] = await composeInstructions({ kind: "accept_admin" }, PAYMENTS, { reserve: r });
    expect(identifyMutavInstruction(a!.data!)).toBe(MutavInstruction.AcceptAdmin);
    expect(describeInstructions([a!])[0]!.accounts.filter((x) => x.signer).map((x) => x.address)).toEqual([PAYMENTS]);
    // The accepting key's operator marker rides along, read-only, whatever the reserve count (audit #5 AV-P2-2).
    r.protocol = { ...r.protocol, reserveCount: 2 };
    const [a2] = await composeInstructions({ kind: "accept_admin" }, PAYMENTS, { reserve: r });
    const o = { programAddress: address(r.programId) };
    expect(a2!.accounts!.slice(-1)).toEqual([{ address: await operatorKeyPda(PAYMENTS, o), role: AccountRole.READONLY }]);
    await expect(composeInstructions({ kind: "accept_admin" }, TREASURY, { reserve: r })).rejects.toThrow(/not the proposed admin/);
    expect(acceptAdminRefusal(r.protocol, PAYMENTS, 201n)).toMatch(/expired/);
  });

  it("destinations: propose (admin), activate (anyone, between ready and expiry), veto", async () => {
    const r = await reserve();
    const NEW = address("7EYnhQoR9YM3N7UoaKRoA44Uy8JeaZV3qyouov87awMs");
    await expect(composeInstructions({ kind: "activate_destination", destination: 1 }, WALLET, { reserve: r })).rejects.toThrow(/no payments change is pending/);
    r.config = { ...r.config, pendingPaymentsAccount: NEW, pendingPaymentsAt: 100n, pendingPaymentsExpiresAt: 100n + 72n * 3_600n } as never;
    r.now = 99n;
    await expect(composeInstructions({ kind: "activate_destination", destination: 1 }, WALLET, { reserve: r })).rejects.toThrow(/ready at 100/);
    r.now = 100n;
    const [act] = await composeInstructions({ kind: "activate_destination", destination: 1 }, WALLET, { reserve: r });
    expect(identifyMutavInstruction(act!.data!)).toBe(MutavInstruction.ActivatePendingDestination);
    // Permissionless: no signer.
    expect(describeInstructions([act!])[0]!.accounts.some((a) => a.signer)).toBe(false);
    expect(describeInstructions([act!])[0]!.accounts.map((a) => a.address)).toEqual(expect.arrayContaining([NEW, TREASURY]));
    r.now = 100n + 72n * 3_600n + 1n;
    await expect(composeInstructions({ kind: "activate_destination", destination: 1 }, WALLET, { reserve: r })).rejects.toThrow(/expired/);
    const [veto] = await composeInstructions({ kind: "cancel_destination", destination: 1 }, TREASURY, { reserve: r });
    expect(identifyMutavInstruction(veto!.data!)).toBe(MutavInstruction.CancelPendingDestination);
    // A live pending one for another account is cancelled first by a new proposal.
    r.now = 100n;
    expect((await composeInstructions({ kind: "propose_destination", destination: 1, account: WALLET }, WALLET, { reserve: r })).map((ix) => identifyMutavInstruction(ix.data!))).toEqual([
      MutavInstruction.CancelPendingDestination,
      MutavInstruction.ProposeDestination,
    ]);
    await expect(composeInstructions({ kind: "propose_destination", destination: 1, account: NEW }, WALLET, { reserve: r })).rejects.toThrow(/already proposed/);
    // The compliance account: other_account is the new key's OperatorKey marker, at propose and activate.
    const o = { programAddress: address(r.programId) };
    const [prop] = await composeInstructions({ kind: "propose_destination", destination: 4, account: NEW }, WALLET, { reserve: r });
    expect(prop!.accounts!.slice(4, 6).map((m) => m.address)).toEqual([NEW, await operatorKeyPda(NEW, o)]);
    r.protocol = { ...r.protocol, pendingComplianceAccount: NEW, pendingComplianceAt: 100n, pendingComplianceExpiresAt: 100n + 72n * 3_600n } as never;
    const [act4] = await composeInstructions({ kind: "activate_destination", destination: 4 }, WALLET, { reserve: r });
    expect(act4!.accounts!.slice(3, 5).map((m) => m.address)).toEqual([NEW, await operatorKeyPda(NEW, o)]);
  });

  it("pay_claim and settle_payout name the guarantee by agency key and seq (no chain read)", async () => {
    const { filingPda, guaranteePda, bookPda, getPayClaimInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const agencyKey = "0a".repeat(16);
    const notice = "05".repeat(32);
    const [pay] = await composeInstructions({ kind: "pay_claim", agencyKey, agencySeq: 4, amount: 7n, noticeRefHash: notice }, WALLET, { reserve: r });
    const d = getPayClaimInstructionDataDecoder().decode(pay!.data!);
    expect(d).toMatchObject({ agencySeq: 4, expectedAmount: 7n });
    const config = address(r.addresses.config);
    const key = fromHex(agencyKey);
    const addrs = describeInstructions([pay!])[0]!.accounts.map((a) => a.address);
    expect(addrs).toEqual(
      expect.arrayContaining([await bookPda(config, key, { programAddress: MUTAV_PROGRAM_ADDRESS }), await guaranteePda(config, key, 4, { programAddress: MUTAV_PROGRAM_ADDRESS }), await filingPda({ reserveConfig: config, agencyKey: key, agencySeq: 4, noticeRefHash: fromHex(notice) }, { programAddress: MUTAV_PROGRAM_ADDRESS }), PAYMENTS]),
    );
    expect(withComputeUnitLimit({ kind: "pay_claim", agencyKey, agencySeq: 4, amount: 7n, noticeRefHash: notice }, [pay!])[0]!.data).toEqual(setComputeUnitLimitInstruction(170_000).data);
    const [settle] = await composeInstructions({ kind: "settle_payout", agencyKey, agencySeq: 4, noticeRefHash: notice, pixE2eHash: "06".repeat(32) }, WALLET, { reserve: r });
    expect(identifyMutavInstruction(settle!.data!)).toBe(MutavInstruction.SettlePayout);
    await expect(composeInstructions({ kind: "pay_claim", agencyKey, agencySeq: -1, amount: 7n, noticeRefHash: notice }, WALLET, { reserve: r })).rejects.toThrow(/u32/);
  });

  it("register_guarantee opens the agency book first when it is missing, at seq 0, with the newest active product", async () => {
    const { agencyKey, getRegisterGuaranteeInstructionDataDecoder, productPda } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const req = { kind: "register_guarantee", id: "01".repeat(32), agencyId: "02".repeat(32), refsHash: "03".repeat(32), defaultCover: 10n, exitCover: 5n } as const;
    await expect(composeInstructions(req, WALLET, { reserve: r, env: serverEnv({}) })).rejects.toThrow(/no rpc|no active product/);
    r.products = [{ address: await productPda(1, 1, { programAddress: MUTAV_PROGRAM_ADDRESS }), data: { productId: 1, productVersion: 1, status: 1 } as never }];
    try {
      chain.shares = new Map();
      // Plan D28: a separate rent payer signs with the operator; never the operator key.
      for (const rentPayer of [undefined, WALLET]) await expect(composeInstructions(req, WALLET, { reserve: r, env: serverEnv({}), rentPayer })).rejects.toThrow(/separate rent payer/);
      const ixs = await composeInstructions(req, WALLET, { reserve: r, env: serverEnv({}), rentPayer: TREASURY });
      expect(ixs.map((ix) => identifyMutavInstruction(ix.data!))).toEqual([MutavInstruction.OpenAgencyBook, MutavInstruction.RegisterGuarantee]);
      for (const ix of ixs) expect(ix.accounts!.some((m) => m.address === TREASURY)).toBe(true);
      const d = getRegisterGuaranteeInstructionDataDecoder().decode(ixs[1]!.data!);
      expect(d).toMatchObject({ agencySeq: 0, productId: 1, productVersion: 1, covers: [10n, 5n, 0n, 0n] });
      expect(Uint8Array.from(d.agencyKey)).toEqual(await agencyKey(fromHex("02".repeat(32))));
    } finally {
      chain.shares = undefined;
    }
  });

  it("A9: set_allowlist_root composes the server's ALLOWLIST and refuses a different list", async () => {
    const r = await reserve();
    const { buildAllowlist, getSetAllowlistRootInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    const [ix] = await composeInstructions({ kind: "set_allowlist_root" }, WALLET, { reserve: r, allowlist: [WALLET, TREASURY] });
    expect(Array.from(getSetAllowlistRootInstructionDataDecoder().decode(ix!.data!).root)).toEqual(Array.from((await buildAllowlist([WALLET, TREASURY])).root));
    await expect(composeInstructions({ kind: "set_allowlist_root", owners: [TREASURY, WALLET] }, WALLET, { reserve: r, allowlist: [WALLET, TREASURY] })).resolves.toHaveLength(1);
    await expect(composeInstructions({ kind: "set_allowlist_root", owners: [WALLET] }, WALLET, { reserve: r, allowlist: [WALLET, TREASURY] })).rejects.toThrow(/differ from the server's ALLOWLIST/);
    await expect(composeInstructions({ kind: "set_allowlist_root" }, WALLET, { reserve: r, allowlist: [] })).rejects.toThrow(/ALLOWLIST is empty/);
  });

  it("fulfil_deposits stops before a head owner who is off the current allowlist", async () => {
    const r = await reserve();
    const { buildAllowlist } = await import("@mutav-finance/mutav-protocol-solana");
    r.config = { ...r.config, investorAllowlistRoot: (await buildAllowlist([WALLET])).root };
    const dep = (seq: bigint, owner: string) => ({ address: `D${seq}`, data: { status: 0, seq, owner, assets: 1n, minSharesOut: 0n } });
    const ledger = (owners: string[]) => ({ guarantees: [], deposits: owners.map((o, i) => dep(2n + BigInt(i), o)) }) as never;
    // Seqs 2, 3 listed; 4 de-listed: fill 2, with the PDAs of seqs 2 and 3 only.
    const [ix] = await composeInstructions({ kind: "fulfil_deposits", count: 8 }, WALLET, { reserve: r, allowlist: [WALLET], ledger: ledger([WALLET, WALLET, TREASURY]) });
    expect(getFulfilDepositsInstructionDataDecoder().decode(ix!.data!).count).toBe(2);
    expect(describeInstructions([ix!])[0]!.accounts.filter((a) => a.writable && !a.signer).length).toBeGreaterThanOrEqual(2);
    const all = await composeInstructions({ kind: "fulfil_deposits", count: 8 }, WALLET, { reserve: r, allowlist: [WALLET], ledger: ledger([WALLET, WALLET, WALLET]) });
    expect(getFulfilDepositsInstructionDataDecoder().decode(all[0]!.data!).count).toBe(8);
    await expect(composeInstructions({ kind: "fulfil_deposits", count: 8 }, WALLET, { reserve: r, allowlist: [WALLET], ledger: ledger([TREASURY]) })).rejects.toThrow(/seq 2 at the head .* not on the current allowlist/);
    await expect(composeInstructions({ kind: "fulfil_deposits", count: 8 }, WALLET, { reserve: r, allowlist: [TREASURY], ledger: ledger([WALLET]) })).rejects.toThrow(/does not hash/);
  });
});

describe("compose: approve_claim (ADR 0021)", () => {
  const KEY = "0b".repeat(16);
  const SEQ = 2;
  const NOTICE = new Uint8Array(32).fill(9);
  async function ids() {
    const { filingPda, guaranteePda } = await import("@mutav-finance/mutav-protocol-solana");
    const config = (await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS })).config;
    const g = await guaranteePda(config, fromHex(KEY), SEQ, { programAddress: MUTAV_PROGRAM_ADDRESS });
    return { g, filing: await filingPda({ reserveConfig: config, agencyKey: fromHex(KEY), agencySeq: SEQ, noticeRefHash: NOTICE }, { programAddress: MUTAV_PROGRAM_ADDRESS }) };
  }
  async function filingRow(over: Record<string, unknown> = {}) {
    const { g, filing } = await ids();
    return { address: filing as string, data: { guarantee: g, noticeRefHash: NOTICE, leg: 1, status: 0, provision: 15_000n * 1_000_000n, approvedAmount: 0n, revision: 2, ...over } as never };
  }

  it("binds the amount to the filing's provision and the revision to its revision; the admin signs", async () => {
    const { getApproveClaimInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const f = await filingRow();
    const { g } = await ids();
    const [ix] = await composeInstructions({ kind: "approve_claim", agencyKey: KEY, agencySeq: SEQ, filing: f.address }, PAYMENTS, { reserve: r, ledger: { filings: [f] } });
    expect(identifyMutavInstruction(ix!.data!)).toBe(MutavInstruction.ApproveClaim);
    const d = getApproveClaimInstructionDataDecoder().decode(ix!.data!);
    expect(d.amount).toBe(15_000n * 1_000_000n);
    expect(d.expectedRevision).toBe(2);
    expect(Uint8Array.from(d.noticeRefHash)).toEqual(NOTICE);
    const acc = describeInstructions([ix!])[0]!.accounts;
    expect(acc.map((a) => a.address).slice(0, 6)).toEqual([PAYMENTS, r.addresses.protocol, r.addresses.config, r.addresses.state, g, f.address]);
    expect(acc.filter((a) => a.signer).map((a) => a.address)).toEqual([PAYMENTS]);
    expect(acc[5]!.writable).toBe(true);
  });

  it("refuses a claim within the per-call cap, already approved, paid, or under another guarantee", async () => {
    const r = await reserve();
    const run = async (over: Record<string, unknown>, agencySeq = SEQ) => {
      const f = await filingRow(over);
      return composeInstructions({ kind: "approve_claim", agencyKey: KEY, agencySeq, filing: f.address }, PAYMENTS, { reserve: r, ledger: { filings: [f] }, env: serverEnv({}) });
    };
    // Within the cap: refused outside the cover cooldown, approvable inside it (ADR 0032 rule 4b).
    const { GUARANTEE_DISCRIMINATOR } = await import("@mutav-finance/mutav-protocol-solana");
    const withCoverAdjustedAt = async (ts: number) => {
      const b = new Uint8Array(192);
      b.set(GUARANTEE_DISCRIMINATOR as Uint8Array, 0);
      new DataView(b.buffer).setUint32(169, ts, true);
      chain.raw.set((await ids()).g, b);
    };
    const small = { provision: 10_000n * 1_000_000n, filedAt: 1_000 + 60 * 86_400 };
    chain.shares = new Map();
    try {
      await withCoverAdjustedAt(0);
      await expect(run(small)).rejects.toThrow(/within the operator's limit/);
      await withCoverAdjustedAt(1_000);
      await expect(run(small)).rejects.toThrow(/within the operator's limit/);
      await withCoverAdjustedAt(1_001);
      await expect(run(small)).resolves.toHaveLength(1);
    } finally {
      chain.shares = undefined;
      chain.raw.clear();
    }
    await expect(run({ approvedAmount: 15_000n * 1_000_000n })).rejects.toThrow(/already approved/);
    await expect(run({ status: 1 })).rejects.toThrow(/only a filed, unpaid claim/);
    await expect(run({}, SEQ + 1)).rejects.toThrow(/belongs to guarantee/);
    // A row whose notice does not derive to its address.
    const f = await filingRow({ noticeRefHash: new Uint8Array(32).fill(1) });
    await expect(composeInstructions({ kind: "approve_claim", agencyKey: KEY, agencySeq: SEQ, filing: f.address }, PAYMENTS, { reserve: r, ledger: { filings: [f] } })).rejects.toThrow(/not the claim filing PDA/);
  });
});

describe("compose: ADR 0038 admin actions", () => {
  const KEY = "0d".repeat(16);
  const PAYER = address("HnDdop5PFqvVKZNujsuakwm2K5GskAUk1GxzbDSdGuMo");
  /** Runs `f` with the fake chain holding `raw` accounts. */
  async function withChain<T>(raw: [string, Uint8Array][], f: () => Promise<T>): Promise<T> {
    chain.shares = new Map();
    for (const [k, v] of raw) chain.raw.set(k, v);
    try {
      return await f();
    } finally {
      chain.shares = undefined;
      chain.raw.clear();
    }
  }
  async function pending(target: string, readyAt: bigint, params: unknown[]) {
    const { getPendingConfigChangeEncoder, pendingConfigPda } = await import("@mutav-finance/mutav-protocol-solana");
    const at = await pendingConfigPda(address(target), { programAddress: MUTAV_PROGRAM_ADDRESS });
    const data = new Uint8Array(getPendingConfigChangeEncoder().encode({ version: 1, bump: 255, target: address(target), readyAt, expiresAt: readyAt + 259_200n, payer: PAYER, params: params as never }));
    return [at as string, data] as [string, Uint8Array];
  }
  async function book(limit: bigint) {
    const { bookPda, getAgencyBookEncoder } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const at = await bookPda(address(r.addresses.config), fromHex(KEY), { programAddress: MUTAV_PROGRAM_ADDRESS });
    const data = new Uint8Array(
      getAgencyBookEncoder().encode({ version: 1, bump: 255, agencyKey: fromHex(KEY), guaranteeCount: 1, nextAgencySeq: 1, remainingCoverSum: 5n, provisionsSum: 0n, claimsFiledCount: 0, claimsPaidSum: 0n, exposureLimit: limit, reserved: new Uint8Array(186) } as never),
    );
    return [at as string, data] as [string, Uint8Array];
  }
  const env = serverEnv({});

  it("activate_config_change: once ready and before expiry, a refresh first for a reserve change, rent back to its payer", async () => {
    const r = { ...(await reserve()), now: 1_000n };
    const p = await pending(r.addresses.config, 1_000n, [{ __kind: "Reserve", fields: [{ __kind: "MaxTvl", fields: [9n] }] }]);
    const ixs = await withChain([p], () => composeInstructions({ kind: "activate_config_change", target: "reserve" }, WALLET, { reserve: r, env }));
    expect(ixs.map((ix) => identifyMutavInstruction(ix.data!))).toEqual([MutavInstruction.Refresh, MutavInstruction.ActivateConfigChange]);
    const acc = describeInstructions([ixs[1]!])[0]!.accounts.map((a) => a.address);
    expect(acc).toContain(p[0]);
    expect(acc).toContain(PAYER);
    await expect(withChain([p], () => composeInstructions({ kind: "activate_config_change", target: "reserve" }, WALLET, { reserve: { ...r, now: 999n }, env }))).rejects.toThrow(/ready at 1000/);
    await expect(withChain([p], () => composeInstructions({ kind: "activate_config_change", target: "reserve" }, WALLET, { reserve: { ...r, now: 1_000n + 259_201n }, env }))).rejects.toThrow(/expired/);
    await expect(withChain([], () => composeInstructions({ kind: "activate_config_change", target: "protocol" }, WALLET, { reserve: r, env }))).rejects.toThrow(/no protocol config change is pending/);
    // An agency limit names its book.
    const { bookPda } = await import("@mutav-finance/mutav-protocol-solana");
    const q = await pending(r.addresses.config, 1_000n, [{ __kind: "AgencyExposureLimit", agencyKey: fromHex(KEY), limit: 0n }]);
    const [, ix] = await withChain([q], () => composeInstructions({ kind: "activate_config_change", target: "reserve" }, WALLET, { reserve: r, env }));
    expect(describeInstructions([ix!])[0]!.accounts.map((a) => a.address)).toContain(await bookPda(address(r.addresses.config), fromHex(KEY), { programAddress: MUTAV_PROGRAM_ADDRESS }));
  });

  it("activate_config_change of a protocol guardian change carries the new key's operator marker (audit #5 AV-P2-2)", async () => {
    const r = { ...(await reserve()), now: 1_000n };
    const p = await pending(r.addresses.protocol, 1_000n, [{ __kind: "Guardian", slot: 0, key: PAYER, old: DEFAULT_KEY }]);
    const ixs = await withChain([p], () => composeInstructions({ kind: "activate_config_change", target: "protocol" }, WALLET, { reserve: r, env }));
    expect(ixs.map((ix) => identifyMutavInstruction(ix.data!))).toEqual([MutavInstruction.ActivateConfigChange]);
    const acc = describeInstructions(ixs)[0]!.accounts.map((a) => a.address);
    expect(acc.slice(-1)).toEqual([await operatorKeyPda(PAYER, { programAddress: MUTAV_PROGRAM_ADDRESS })]);
  });

  it("cancel_config_change (admin, Squads) and veto_config_change (pauser or guardian, direct): the signer vetoes, the payer gets the rent", async () => {
    const r = await reserve();
    const p = await pending(r.addresses.protocol, 5n, [{ __kind: "Protocol", fields: [{ __kind: "FeeTakeBps", fields: [1] }] }]);
    for (const kind of ["cancel_config_change", "veto_config_change"] as const) {
      const [ix] = await withChain([p], () => composeInstructions({ kind, target: "protocol" }, WALLET, { reserve: r, env }));
      expect(identifyMutavInstruction(ix!.data!)).toBe(MutavInstruction.CancelConfigChange);
      const acc = describeInstructions([ix!])[0]!.accounts;
      expect(acc.filter((a) => a.signer).map((a) => a.address)).toEqual([WALLET]);
      expect(acc.map((a) => a.address)).toContain(PAYER);
    }
  });

  it("veto_config_change refuses the key a role param removes until expiry (audit #5 NEW-P2-1)", async () => {
    const r = { ...(await reserve()), now: 10n };
    const other = address("BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4");
    for (const param of [{ __kind: "Guardian", slot: 1, key: DEFAULT_KEY, old: WALLET }, { __kind: "RevokePauser", old: WALLET }]) {
      const p = await pending(r.addresses.protocol, 5n, [param]);
      const veto = (signer: Address, now = 10n) => withChain([p], () => composeInstructions({ kind: "veto_config_change", target: "protocol" }, signer, { reserve: { ...r, now }, env }));
      await expect(veto(WALLET)).rejects.toThrow(/removes your key/);
      expect(await veto(other)).toHaveLength(1);
      expect(await veto(WALLET, 5n + 259_200n)).toHaveLength(1);
    }
  });

  it("withdraw_filing binds the amount to the provision and the revision; a paid claim is refused", async () => {
    const { filingPda, guaranteePda, getWithdrawFilingInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const notice = new Uint8Array(32).fill(3);
    const cfg = (await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS })).config;
    const filing = (await filingPda({ reserveConfig: cfg, agencyKey: fromHex(KEY), agencySeq: 1, noticeRefHash: notice }, { programAddress: MUTAV_PROGRAM_ADDRESS })) as string;
    const row = (status: number) => ({ address: filing, data: { guarantee: await_g, noticeRefHash: notice, leg: 1, status, provision: 7n, approvedAmount: 0n, revision: 4 } as never });
    const await_g = await guaranteePda(cfg, fromHex(KEY), 1, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const [ix] = await composeInstructions({ kind: "withdraw_filing", agencyKey: KEY, agencySeq: 1, filing }, WALLET, { reserve: r, ledger: { filings: [row(0)] } });
    const d = getWithdrawFilingInstructionDataDecoder().decode(ix!.data!);
    expect([d.amount, d.expectedRevision, d.agencySeq]).toEqual([7n, 4, 1]);
    await expect(composeInstructions({ kind: "withdraw_filing", agencyKey: KEY, agencySeq: 1, filing }, WALLET, { reserve: r, ledger: { filings: [row(1)] } })).rejects.toThrow(/only a filed, unpaid claim/);
    await expect(composeInstructions({ kind: "withdraw_filing", agencyKey: KEY, agencySeq: 2, filing }, WALLET, { reserve: r, ledger: { filings: [row(0)] } })).rejects.toThrow(/belongs to guarantee/);
  });

  it("set_agency_exposure_limit: a first or lower limit is set at once; a raise or 0 is proposed under delay", async () => {
    const { getSetAgencyExposureLimitInstructionDataDecoder, getProposeConfigChangeInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const run = async (limit: bigint, current: bigint) => withChain([await book(current)], () => composeInstructions({ kind: "set_agency_exposure_limit", agencyKey: KEY, limit }, WALLET, { reserve: r, env }));
    const [first] = await run(100n, 0n);
    expect(identifyMutavInstruction(first!.data!)).toBe(MutavInstruction.SetAgencyExposureLimit);
    expect(getSetAgencyExposureLimitInstructionDataDecoder().decode(first!.data!).limit).toBe(100n);
    const [lower] = await run(50n, 100n);
    expect(identifyMutavInstruction(lower!.data!)).toBe(MutavInstruction.SetAgencyExposureLimit);
    for (const loose of [200n, 0n]) {
      const [ix] = await run(loose, 100n);
      expect(identifyMutavInstruction(ix!.data!)).toBe(MutavInstruction.ProposeConfigChange);
      const p = getProposeConfigChangeInstructionDataDecoder().decode(ix!.data!).params[0]!;
      expect(p.__kind === "AgencyExposureLimit" && p.limit).toBe(loose);
    }
    await expect(run(100n, 100n)).rejects.toThrow(/already 100/);
    await expect(withChain([], () => composeInstructions({ kind: "set_agency_exposure_limit", agencyKey: KEY, limit: 1n }, WALLET, { reserve: r, env }))).rejects.toThrow(/has no book/);
  });

  it("A-R3-1 (#190): every admin kind composes to instructions the proposal decoder decodes, each with its arguments", async () => {
    const { ADMIN_KINDS } = await import("../tx-kinds");
    const { decodeInstruction } = await import("../proposal-decode");
    const { filingPda, guaranteePda, productPda, findDepositRequestPda, findRedeemRequestPda } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const cfg = address(r.addresses.config);
    // A live reserve always holds its locked shares (ADR 0038 d1), so it publishes a NAV.
    r.state = { ...r.state, redeemHead: 0n, nextRedeemSeq: 1n, sharesOutstanding: LOCKED_MIN_SHARES };
    r.products = [
      {
        address: await productPda(1, 1, { programAddress: MUTAV_PROGRAM_ADDRESS }),
        data: { productId: 1, productVersion: 1, status: 1, kind: 1, legs: [1, 0, 0, 0].map((meaning) => ({ meaning, categoryMask: 1 })), categoryRules: new Uint8Array(32), adjustEnabled: 0, adjustIntervalSecs: 0n, adjustWindowSecs: 0n, adjustDelaySecs: 0n, adjustProposalLifetimeSecs: 0n, claimsTailSecs: 1n, paymentTermSecs: 1n, guarantorNoticeSecs: 1n, termsHash: new Uint8Array(32), endReasonRules: new Uint8Array(8), refSchema: 1 } as never,
      },
    ];
    const notice = new Uint8Array(32).fill(5);
    const filing = (await filingPda({ reserveConfig: cfg, agencyKey: fromHex(KEY), agencySeq: 1, noticeRefHash: notice }, { programAddress: MUTAV_PROGRAM_ADDRESS })) as string;
    const g = await guaranteePda(cfg, fromHex(KEY), 1, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const [dep] = await findDepositRequestPda({ config: cfg, seq: 3n }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const [red] = await findRedeemRequestPda({ config: cfg, seq: 0n }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const ledger = {
      filings: [{ address: filing, data: { guarantee: g, noticeRefHash: notice, leg: 1, status: 0, provision: 15_000n * 1_000_000n, approvedAmount: 0n, revision: 1 } as never }],
      deposits: [{ address: dep as string, data: { owner: WALLET, status: 0, seq: 3n } as never }],
      redeems: [{ address: red as string, data: { owner: WALLET, status: 0, seq: 0n } as never }],
    };
    const claim = { agencyKey: KEY, agencySeq: 1, filing };
    const NEW = address("Stake11111111111111111111111111111111111111");
    r.protocol = { ...r.protocol, complianceAccount: address("SysvarRent111111111111111111111111111111111") };
    // The original transfers the returns name (audit #5 R5T-2): NEW sent 5 BRS / 5 shares / 5 lamports in.
    const { getBase58Decoder } = await import("@solana/kit");
    const sig = (b: number) => getBase58Decoder().decode(new Uint8Array(64).fill(b));
    const [SIG_BRS, SIG_SHARES, SIG_SOL] = [sig(1), sig(2), sig(3)];
    const auth = r.addresses.vaultAuthority;
    const tokenTx = (mint: string) => ({
      blockTime: 0,
      meta: { err: null, preBalances: [0, 0], postBalances: [0, 0], preTokenBalances: [{ accountIndex: 0, mint, owner: NEW, uiTokenAmount: { amount: "5" } }, { accountIndex: 1, mint, owner: auth, uiTokenAmount: { amount: "0" } }], postTokenBalances: [{ accountIndex: 0, mint, owner: NEW, uiTokenAmount: { amount: "0" } }, { accountIndex: 1, mint, owner: auth, uiTokenAmount: { amount: "5" } }] },
      transaction: { message: { accountKeys: [address("Vote111111111111111111111111111111111111111"), r.addresses.reserve] } },
    });
    chain.txs.set(SIG_BRS, tokenTx(MINT));
    chain.txs.set(SIG_SHARES, tokenTx(r.addresses.shareMint));
    chain.txs.set(SIG_SOL, { blockTime: 0, meta: { err: null, preBalances: [10, 0], postBalances: [5, 5] }, transaction: { message: { accountKeys: [NEW, r.addresses.state] } } });
    // One request per admin kind; the config writes and the exposure limit both ways (at once, and under the delay).
    const reqs: Record<string, TxRequest[]> = {
      fulfil_deposits: [{ kind: "fulfil_deposits", count: 1 }],
      fulfil_redeems: [{ kind: "fulfil_redeems", count: 1, maxAssets: 1n }],
      unpause: [{ kind: "unpause" }],
      clear_fulfil_halt: [{ kind: "clear_fulfil_halt" }],
      set_protocol_config: [{ kind: "set_protocol_config", feeTakeBps: r.protocol.feeTakeBps - 1 }, { kind: "set_protocol_config", feeTakeBps: r.protocol.feeTakeBps + 1 }],
      set_reserve_config: [{ kind: "set_reserve_config", caps: { maxTvl: r.config.caps.maxTvl - 1n } }, { kind: "set_reserve_config", caps: { maxTvl: r.config.caps.maxTvl + 1n } }],
      set_allowlist_root: [{ kind: "set_allowlist_root" }],
      set_roles: [{ kind: "set_roles", operator: NEW, pauser: address("Vote111111111111111111111111111111111111111") }],
      cancel_pending: [{ kind: "cancel_pending", role: 3 }],
      propose_admin: [{ kind: "propose_admin", key: NEW }],
      propose_destination: [{ kind: "propose_destination", destination: 1, account: NEW }],
      create_product: [{ kind: "create_product", productId: 1, version: 2 }],
      activate_product: [{ kind: "activate_product", productId: 1, version: 2 }],
      retire_product: [{ kind: "retire_product", productId: 1, version: 1 }],
      approve_claim: [{ kind: "approve_claim", ...claim }],
      approve_claims: [{ kind: "approve_claims", claims: [claim] }],
      park_deposit: [{ kind: "park_deposit", seq: 3n }],
      park_redeem: [{ kind: "park_redeem", seq: 0n }],
      cancel_config_change: [{ kind: "cancel_config_change", target: "reserve" }],
      withdraw_filing: [{ kind: "withdraw_filing", ...claim }],
      set_agency_exposure_limit: [{ kind: "set_agency_exposure_limit", agencyKey: KEY, limit: 50n }, { kind: "set_agency_exposure_limit", agencyKey: KEY, limit: 200n }],
      classify_unsolicited: [{ kind: "classify_unsolicited", amount: 5n }],
      book_unsolicited: [{ kind: "book_unsolicited", amount: 5n, refHash: "11".repeat(32), backstop: false }, { kind: "book_unsolicited", amount: 5n, refHash: "22".repeat(32), backstop: true }],
      return_unsolicited: [
        { kind: "return_unsolicited", source: "unsolicited", amount: 5n, transferSig: SIG_BRS },
        { kind: "return_unsolicited", source: "pending_redemptions_surplus", amount: 5n, burn: true, transferSig: SIG_SHARES },
        { kind: "return_unsolicited", source: "lamports", amount: 5n, transferSig: SIG_SOL, from: r.addresses.state },
      ],
    };
    expect(Object.keys(reqs).sort()).toEqual([...ADMIN_KINDS].sort());
    const pend = await pending(r.addresses.config, 5n, [{ __kind: "Reserve", fields: [{ __kind: "MaxTvl", fields: [9n] }] }]);
    const dctx = { programId: r.programId, configAddress: r.addresses.config, protocolAddress: r.addresses.protocol, config: { protocol: r.protocol, config: r.config } };
    const seen = new Set<MutavInstruction>();
    for (const req of Object.values(reqs).flat()) {
      // Only the veto needs a pending change; a propose is refused while one waits (below).
      const raw = req.kind === "cancel_config_change" ? [pend, await book(100n)] : [await book(100n)];
      const ixs = await withChain(raw, () => composeInstructions(req, WALLET, { reserve: r, env, allowlist: [WALLET], ledger }));
      for (const ix of ixs) {
        // A token return creates the compliance account's ATA first (checked below).
        if (ix.programAddress !== r.programId) continue;
        const kind = identifyMutavInstruction(ix.data!);
        seen.add(kind);
        const d = decodeInstruction({ programId: ix.programAddress, accounts: (ix.accounts ?? []).map((m) => m.address), data: new Uint8Array(ix.data!) }, dctx);
        const where = `${req.kind} → ${d.name}`;
        expect(d.details.filter((x) => /not an admin instruction|could not be decoded/.test(x.value)), where).toEqual([]);
        expect(d.details.filter((x) => x.label === "reserve" || x.label === "protocol"), where).toEqual([]);
        // Refresh (a bundled crank) takes no arguments; every other instruction shows at least one.
        if (kind !== MutavInstruction.Refresh) expect(d.details.length, where).toBeGreaterThan(0);
        if (kind === MutavInstruction.ProposeConfigChange) {
          expect(d.details.find((x) => x.label === "target")!.warn, where).toBe(false);
          expect(d.details.filter((x) => x.label !== "target").every((x) => x.warn && /applies after config_delay_secs/.test(x.value)), where).toBe(true);
        }
      }
    }
    expect(seen).toContain(MutavInstruction.ProposeConfigChange);
    expect(seen).toContain(MutavInstruction.SetAgencyExposureLimit);
    // Audit #5 R5T-2 (design B): a token return goes to the compliance account's associated token
    // account, SOL to the compliance account itself; a burn has no `to`; with no compliance account, refused.
    const { findOwnerTokenAddress } = await import("@mutav-finance/mutav-protocol-solana");
    const rets = async (q: TxRequest, reserve = r) => await withChain([await book(100n)], () => composeInstructions(q, WALLET, { reserve, env, allowlist: [WALLET], ledger }));
    const ret = async (q: TxRequest, reserve = r) => (await rets(q, reserve)).at(-1)!;
    type Ret = Extract<TxRequest, { kind: "return_unsolicited" }>;
    const [brs, shares, sol] = reqs.return_unsolicited! as Ret[];
    const C = r.protocol.complianceAccount;
    const ata = await findOwnerTokenAddress({ owner: C, mint: MINT as never, tokenProgram: TOKEN_PROGRAM_ADDRESS });
    expect((await ret(brs!)).accounts![6]!.address).toBe(ata);
    expect((await ret(sol!)).accounts![6]!.address).toBe(C);
    expect((await ret(shares!)).accounts![6]!.address).toBe(MUTAV_PROGRAM_ADDRESS);
    // The ATA may not exist yet: a token return creates it first, idempotently, the signer (the vault) paying;
    // SOL and a burn need none.
    const [create, back] = await rets(brs!);
    expect([create!.programAddress, [...create!.data!], create!.accounts!.map((m) => m.address).slice(0, 4)]).toEqual([ASSOCIATED_TOKEN_PROGRAM_ADDRESS, [1], [WALLET, ata, C, MINT]]);
    expect(identifyMutavInstruction(back!.data!)).toBe(MutavInstruction.ReturnUnsolicited);
    expect(decodeInstruction({ programId: create!.programAddress, accounts: create!.accounts!.map((m) => m.address), data: new Uint8Array(create!.data!) }, dctx).details.some((x) => x.warn)).toBe(false);
    expect((await rets(sol!)).length).toBe(1);
    expect((await rets(shares!)).length).toBe(1);
    await expect(ret(brs!, { ...r, protocol: { ...r.protocol, complianceAccount: address("11111111111111111111111111111111") } })).rejects.toThrow(/no compliance account is set/);
    // More than the transfer brought in.
    await expect(ret({ ...brs!, amount: 6n })).rejects.toThrow(/above what the transfer brought in \(5\)/);
    // Audit #5 R5T-5: a second proposal for the same target would fail after the vote; refused, naming the pending one.
    await expect(withChain([pend], () => composeInstructions(reqs.set_reserve_config![1]!, WALLET, { reserve: r, env }))).rejects.toThrow(/reserve config change is already pending \(ready_at 1970-01-01 00:00:05 UTC/);
    const prot = await pending(r.addresses.protocol, 7n, [{ __kind: "RevokePauser", old: PAYER }]);
    await expect(withChain([prot], () => composeInstructions(reqs.set_roles![0]!, WALLET, { reserve: { ...r, protocol: protocol({ admin: WALLET, pauser: PAYER }) }, env }))).rejects.toThrow(/protocol config change is already pending/);
  });

  it("the new kinds sign as their roles say", async () => {
    const { expectedSigner } = await import("../tx-kinds");
    const { roleOf } = await import("../roles");
    expect(["cancel_config_change", "withdraw_filing", "set_agency_exposure_limit"].map((k) => expectedSigner(k as never))).toEqual(["admin", "admin", "admin"]);
    expect(expectedSigner("activate_config_change")).toBe("anyone");
    for (const k of ["veto_config_change", "pause", "revoke_operator"] as const) expect(expectedSigner(k)).toBe("admin, pauser or guardian");
    expect(roleOf("veto_config_change")).toBe("admin");
  });
});

describe("compose: approve_claims, the daily batch", () => {
  const KEY = "0c".repeat(16);
  async function row(seq: number) {
    const { filingPda, guaranteePda } = await import("@mutav-finance/mutav-protocol-solana");
    const config = (await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS })).config;
    const notice = new Uint8Array(32).fill(seq + 1);
    const g = await guaranteePda(config, fromHex(KEY), seq, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const address = (await filingPda({ reserveConfig: config, agencyKey: fromHex(KEY), agencySeq: seq, noticeRefHash: notice }, { programAddress: MUTAV_PROGRAM_ADDRESS })) as string;
    return { address, data: { guarantee: g, noticeRefHash: notice, leg: 1, status: 0, provision: 15_000n * 1_000_000n + BigInt(seq), approvedAmount: 0n, revision: seq } as never };
  }

  it("one approve_claim per claim, in order, up to the per-proposal maximum", async () => {
    const { getApproveClaimInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    const { MAX_APPROVALS_PER_PROPOSAL } = await import("../tx-kinds");
    const r = await reserve();
    const rows = await Promise.all([0, 1, 2, 3, 4].map(row));
    const claims = rows.map((f, i) => ({ agencyKey: KEY, agencySeq: i, filing: f.address }));
    const ixs = await composeInstructions({ kind: "approve_claims", claims: claims.slice(0, 4) }, PAYMENTS, { reserve: r, ledger: { filings: rows } });
    expect(ixs.map((ix) => getApproveClaimInstructionDataDecoder().decode(ix.data!)).map((d) => [d.agencySeq, d.amount, d.expectedRevision])).toEqual(
      [0, 1, 2, 3].map((i) => [i, 15_000n * 1_000_000n + BigInt(i), i]),
    );
    expect(MAX_APPROVALS_PER_PROPOSAL).toBe(4);
    await expect(composeInstructions({ kind: "approve_claims", claims }, PAYMENTS, { reserve: r, ledger: { filings: rows } })).rejects.toThrow(/at most 4 approvals/);
    await expect(composeInstructions({ kind: "approve_claims", claims: [] }, PAYMENTS, { reserve: r })).rejects.toThrow(/no claim/);
    await expect(composeInstructions({ kind: "approve_claims", claims: [claims[0]!, claims[0]!] }, PAYMENTS, { reserve: r, ledger: { filings: rows } })).rejects.toThrow(/listed twice/);
    // One bad claim refuses the whole batch.
    const paid = { ...rows[1]!, data: { ...(rows[1]!.data as object), status: 1 } as never };
    await expect(composeInstructions({ kind: "approve_claims", claims: claims.slice(0, 2) }, PAYMENTS, { reserve: r, ledger: { filings: [rows[0]!, paid] } })).rejects.toThrow(/only a filed, unpaid claim/);
  });
});

describe("compose: the admin parks a request (ADR 0030) and anyone advances the head", () => {
  const OWNER = address("7EYnhQoR9YM3N7UoaKRoA44Uy8JeaZV3qyouov87awMs");
  const VAULT = PAYMENTS;

  it("park_deposit / park_redeem: signer = the vault, owner = the request's owner, its token account", async () => {
    const { findDepositRequestPda, findRedeemRequestPda } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const config = address(r.addresses.config);
    const [dep] = await findDepositRequestPda({ config, seq: 3n }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const [red] = await findRedeemRequestPda({ config, seq: 1n }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const ledger = { deposits: [{ address: dep as string, data: { owner: OWNER, status: 0, seq: 3n } as never }], redeems: [{ address: red as string, data: { owner: OWNER, status: 0, seq: 1n } as never }] };

    const [d] = await composeInstructions({ kind: "park_deposit", seq: 3n }, VAULT, { reserve: r, ledger });
    expect(identifyMutavInstruction(d!.data!)).toBe(MutavInstruction.CancelDeposit);
    const da = describeInstructions([d!])[0]!.accounts;
    expect(da.filter((a) => a.signer).map((a) => a.address)).toEqual([VAULT]);
    expect(da[1]!.address).toBe(OWNER);
    expect(da[5]!.address).toBe(dep);
    expect(da[6]!.address).toBe(await findOwnerTokenAddress({ owner: OWNER, mint: MINT, tokenProgram: TOKEN_PROGRAM_ADDRESS }));

    const [x] = await composeInstructions({ kind: "park_redeem", seq: 1n }, VAULT, { reserve: r, ledger });
    expect(identifyMutavInstruction(x!.data!)).toBe(MutavInstruction.CancelRedeem);
    const xa = describeInstructions([x!])[0]!.accounts;
    expect(xa.filter((a) => a.signer).map((a) => a.address)).toEqual([VAULT]);
    expect(xa[1]!.address).toBe(OWNER);
    expect(xa[6]!.address).toBe(await findOwnerTokenAddress({ owner: OWNER, mint: address(r.addresses.shareMint), tokenProgram: TOKEN_PROGRAM_ADDRESS }));

    const parked = { ...ledger, deposits: [{ ...ledger.deposits[0]!, data: { owner: OWNER, status: 2, seq: 3n } as never }] };
    await expect(composeInstructions({ kind: "park_deposit", seq: 3n }, VAULT, { reserve: r, ledger: parked })).rejects.toThrow(/not pending/);
  });

  it("advance_queue_head: no signer, the request PDAs from the head read-only, max = their count", async () => {
    const { getAdvanceQueueHeadInstructionDataDecoder, findDepositRequestPda } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve(); // deposit head 2, next 5
    const [ix] = await composeInstructions({ kind: "advance_queue_head", queue: "deposit" }, WALLET, { reserve: r });
    expect(getAdvanceQueueHeadInstructionDataDecoder().decode(ix!.data!)).toMatchObject({ queue: 1, max: 3 });
    const acc = describeInstructions([ix!])[0]!.accounts;
    expect(acc.some((a) => a.signer)).toBe(false);
    const config = address(r.addresses.config);
    const pdas = await Promise.all([2n, 3n, 4n].map(async (seq) => (await findDepositRequestPda({ config, seq }, { programAddress: MUTAV_PROGRAM_ADDRESS }))[0]));
    expect(acc.slice(-3).map((a) => a.address)).toEqual(pdas);
    expect(acc.slice(-3).every((a) => !a.writable)).toBe(true);
    await expect(composeInstructions({ kind: "advance_queue_head", queue: "redeem" }, WALLET, { reserve: { ...r, state: { ...r.state, redeemHead: 0n, nextRedeemSeq: 0n } } })).rejects.toThrow(/queue is empty/);
    await expect(composeInstructions({ kind: "advance_queue_head", queue: "deposit", max: 0 }, WALLET, { reserve: r })).rejects.toThrow(/max must be/);
  });
});

describe("compose: amend_refs and file_claim (ADR 0036 decision 15c; plan step 2.10)", () => {
  const KEY = "0c".repeat(16);
  const SEQ = 1;
  const ROOT = "aa".repeat(32);
  /** A `Guarantee` account: product 1 v1, `status`, `flags`, `refs_root`. */
  async function guarantee(status: number, flags = 0) {
    const { GUARANTEE_DISCRIMINATOR, guaranteePda } = await import("@mutav-finance/mutav-protocol-solana");
    const b = new Uint8Array(192);
    b.set(GUARANTEE_DISCRIMINATOR as Uint8Array, 0);
    b[8] = 1;
    b[10] = status;
    b[14] = flags;
    b.set([1, 0, 1, 0], 19);
    b.set([1, 0, 0, 0], 25);
    b.set(fromHex(ROOT), 125);
    const at = await guaranteePda((await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS })).config, fromHex(KEY), SEQ, { programAddress: MUTAV_PROGRAM_ADDRESS });
    chain.raw.set(at, b);
  }
  async function run<T>(f: () => Promise<T>): Promise<T> {
    chain.shares = new Map();
    try {
      return await f();
    } finally {
      chain.shares = undefined;
      chain.raw.clear();
    }
  }
  const amend = (over: Record<string, unknown> = {}) => ({ kind: "amend_refs", agencyKey: KEY, agencySeq: SEQ, expectedRefsRoot: ROOT, newRefsRoot: "bb".repeat(32), reason: 3, ...over }) as const;

  it("amend_refs composes the operator instruction with the root the operator saw", async () => {
    const { getAmendRefsInstructionDataDecoder } = await import("@mutav-finance/mutav-protocol-solana");
    const r = await reserve();
    const [ix] = await run(async () => {
      await guarantee(0);
      return composeInstructions(amend(), WALLET, { reserve: r, env: serverEnv({}) });
    });
    expect(identifyMutavInstruction(ix!.data!)).toBe(MutavInstruction.AmendRefs);
    const d = getAmendRefsInstructionDataDecoder().decode(ix!.data!);
    expect({ seq: d.agencySeq, reason: d.reason, expected: Buffer.from(d.expectedRefsRoot).toString("hex"), next: Buffer.from(d.newRefsRoot).toString("hex") }).toEqual({ seq: SEQ, reason: 3, expected: ROOT, next: "bb".repeat(32) });
  });

  it("amend_refs refuses a closed guarantee, a pending adjustment, a stale root and an unknown reason", async () => {
    const r = await reserve();
    const env = serverEnv({});
    const refused = (status: number, flags: number, req: object, why: RegExp) =>
      run(async () => {
        await guarantee(status, flags);
        await expect(composeInstructions(req as never, WALLET, { reserve: r, env })).rejects.toThrow(why);
      });
    await refused(1, 0, amend(), /closed/);
    await refused(0, 2, amend(), /pending/);
    await refused(0, 0, amend({ expectedRefsRoot: "ab".repeat(32) }), /changed since you read/);
    await refused(0, 0, amend({ reason: 5 }), /reason/);
  });

  it("record_liability_end accepts a past end: the program starts the tail after the recording day (audit #5 L-P1-1)", async () => {
    const { productPda } = await import("@mutav-finance/mutav-protocol-solana");
    const r = { ...(await reserve()), now: BigInt(20_000 * 86_400) };
    r.products = [{ address: await productPda(1, 1, { programAddress: MUTAV_PROGRAM_ADDRESS }), data: { productId: 1, productVersion: 1, status: 1, endReasonRules: [0, 1 << 7, 0, 0, 0, 0, 0, 0] } as never }];
    const out = await run(async () => {
      await guarantee(0);
      return composeInstructions({ kind: "record_liability_end", agencyKey: KEY, agencySeq: SEQ, reason: 1, ts: 1 }, WALLET, { reserve: r, env: serverEnv({}) });
    });
    expect(out).toHaveLength(1);
  });

  it("file_claim sends the debt calculation commitment and accrued-until it is given, never defaults", async () => {
    const { getFileClaimInstructionDataDecoder, productPda } = await import("@mutav-finance/mutav-protocol-solana");
    const r = { ...(await reserve()), now: 1_800_000_000n };
    r.products = [{ address: await productPda(1, 1, { programAddress: MUTAV_PROGRAM_ADDRESS }), data: { productId: 1, productVersion: 1, status: 1 } as never }];
    const req = { kind: "file_claim", agencyKey: KEY, agencySeq: SEQ, leg: 1, amount: 5n, noticeRefHash: "09".repeat(32), debtCalcHash: "0d".repeat(32), accruedUntilTs: 1_799_000_000 } as const;
    const [ix] = await run(async () => {
      await guarantee(0);
      return composeInstructions(req, WALLET, { reserve: r, env: serverEnv({}), rentPayer: TREASURY });
    });
    expect(ix!.accounts!.some((m) => m.address === TREASURY)).toBe(true);
    const d = getFileClaimInstructionDataDecoder().decode(ix!.data!);
    expect(Buffer.from(d.debtCalcHash).toString("hex")).toBe("0d".repeat(32));
    expect(d.accruedUntilTs).toBe(1_799_000_000);
    for (const accruedUntilTs of [0, 1_800_000_001, 1.5]) {
      await run(async () => {
        await guarantee(0);
        await expect(composeInstructions({ ...req, accruedUntilTs }, WALLET, { reserve: r, env: serverEnv({}) })).rejects.toThrow(/accrued-until/);
      });
    }
  });
});
