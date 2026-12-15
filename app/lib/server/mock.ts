/**
 * Mock chain for UI work: fictional accounts shaped exactly like the reads in
 * chain.ts, operator.ts, investor.ts and squads.ts, so every screen renders
 * without a validator. Dev only: `NEXT_PUBLIC_MOCK_CHAIN=1` under `next dev`;
 * a production build ignores the flag. Nothing here signs or sends, and the
 * transaction routes refuse while it is on.
 */
import { getAddressDecoder, getBase58Decoder, type Address } from "@solana/kit";
import {
  agencyKey as deriveAgencyKey,
  bookPda,
  findReserveAddresses,
  guaranteePda,
  NAV_SCALE,
  coverageFromAccounts,
  productPda,
  type AgencyBook,
  type Guarantee,
  type Product,
  type ProtocolConfig,
  type ReserveConfig,
  type VaultState,
  TOKEN_PROGRAM_ADDRESS,
  LOCKED_MIN_SHARES,
} from "@mutav-finance/mutav-protocol-solana";
import { demoRefsRoot, REF, refHex, sha256 } from "../refs";
import { bytesToHex, fromHex } from "../serde";
import { reconcileListing, type GuaranteeRow, type Ledger, type ReserveView, type Row } from "../view";
import type { OperatorHistory } from "./operator";
import type { InvestorView } from "./investor";
import type { MultisigView, ProposalView } from "./squads";

export const mockEnabled = () => process.env.NODE_ENV !== "production" && process.env.NEXT_PUBLIC_MOCK_CHAIN === "1";

export class MockChainError extends Error {
  override name = "MockChainError";
  constructor() {
    super("Mock chain (NEXT_PUBLIC_MOCK_CHAIN=1): transactions are disabled; the data on screen is fictional");
  }
}

const BRL = 1_000_000n;
const DAY = 86_400n;
const ZERO = "11111111111111111111111111111111" as Address;
const PROGRAM = "8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9" as Address;

const addressOf = async (label: string) => getAddressDecoder().decode(await sha256(`mock:${label}`)) as Address;
const signatureOf = async (label: string) => {
  const a = await sha256(`mock:sig:a:${label}`);
  const b = await sha256(`mock:sig:b:${label}`);
  return getBase58Decoder().decode(new Uint8Array([...a, ...b]));
};
const bytes = async (hex: Promise<string>) => fromHex(await hex);
const zeros = (n: number) => new Uint8Array(n);
const disc = zeros(8);

type Keys = Record<"mint" | "admin" | "operator" | "pauser" | "capital" | "treasury" | "payments" | "multisig" | "member2" | "member3", Address>;

let built: Promise<{ reserve: ReserveView; ledger: Ledger; keys: Keys }> | null = null;

/** The fictional reserve (ADR 0028 values): R$60k from MUTAV's capital wallet in two fills, five leases at two agencies, fees, income, one paid claim and one filed claim above the operator limit. */
async function build() {
  const now = BigInt(Math.floor(Date.now() / 1000));
  const keys = Object.fromEntries(
    await Promise.all(
      (["mint", "admin", "operator", "pauser", "capital", "treasury", "payments", "multisig", "member2", "member3"] as const).map(async (k) => [k, await addressOf(k)]),
    ),
  ) as Keys;
  const addresses = await findReserveAddresses(0, { programAddress: PROGRAM });

  // Opaque agency ids → 16-byte agency keys (ADR 0036 decision 2); no rent on-chain.
  const agencyA = await deriveAgencyKey(await bytes(refHex("mock:agency:A")));
  const agencyB = await deriveAgencyKey(await bytes(refHex("mock:agency:B")));
  const SALT = "6d6f636b".repeat(8);
  const leg = (cover: bigint, paid = 0n, provision = 0n) => ({ cover, paid, provision });
  type Over = Partial<Guarantee> & { paid?: bigint; provision?: bigint };
  const seqs = new Map<string, number>();
  const lease = async (id: string, agencyKey: Uint8Array, rent: bigint, over: Over = {}) => {
    const k = bytesToHex(agencyKey);
    const agencySeq = seqs.get(k) ?? 0;
    seqs.set(k, agencySeq + 1);
    const { paid = 0n, provision = 0n, ...rest } = over;
    const data: Guarantee = {
      discriminator: disc,
      version: 1,
      bump: 255,
      status: 0,
      prevStatus: 0,
      closeReason: 0,
      endReason: 0,
      flags: 0,
      openClaims: 0,
      liveFilings: 0,
      productId: 1,
      productVersion: 1,
      extensions: 0,
      agencySeq,
      legs: [leg(3n * rent * BRL, paid, provision), leg(2n * rent * BRL), leg(0n), leg(0n)],
      refsRoot: await bytes(demoRefsRoot(id, SALT)),
      liabilityEndTs: 0,
      closedAt: 0,
      coverAnniversaryAt: 0,
      coverAdjustedAt: 0,
      endRecordedDay: 0,
      reserved: zeros(17),
      ...rest,
    };
    return { address: await guaranteePda(addresses.config, agencyKey, agencySeq, { programAddress: PROGRAM }), agencyKey: k, data } satisfies GuaranteeRow;
  };
  const g: GuaranteeRow[] = [];
  for (const [id, ag, rent, over] of [
    ["LEASE-2026-0001", agencyA, 2_500n, { paid: 2_500n * BRL, liveFilings: 1 }],
    ["LEASE-2026-0002", agencyA, 3_200n, { provision: 3_200n * BRL, openClaims: 1, liveFilings: 1 }],
    ["LEASE-2026-0003", agencyB, 1_800n, {}],
    ["LEASE-2026-0004", agencyB, 2_000n, { status: 1, prevStatus: 3, closeReason: 1, closedAt: Number(now - 10n * DAY) }],
    // A claim above `maxClaimPerCall`: it waits for the Reserve Admin's approve_claim.
    ["LEASE-2026-0005", agencyB, 6_000n, { provision: 16_000n * BRL, openClaims: 1, liveFilings: 1 }],
  ] as const) {
    g.push(await lease(id, ag, rent, over as Over));
  }
  const gAddr = g.map((x) => x.address);
  const left = (x: GuaranteeRow) => (x.data.status !== 1 ? x.data.legs.reduce((t, l) => t + l.cover - l.paid, 0n) : 0n);
  const remainingCoverTotal = g.reduce((t, x) => t + left(x), 0n);
  const provisions = g.reduce((t, x) => t + x.data.legs.reduce((u, l) => u + l.provision, 0n), 0n);
  const books: Row<AgencyBook>[] = await Promise.all(
    [agencyA, agencyB].map(async (k) => {
      const mine = g.filter((x) => x.agencyKey === bytesToHex(k));
      const live = mine.filter((x) => x.data.status !== 1);
      return {
        address: await bookPda(addresses.config, k, { programAddress: PROGRAM }),
        data: {
          discriminator: disc,
          version: 1,
          bump: 255,
          agencyKey: k,
          guaranteeCount: live.length,
          nextAgencySeq: mine.length,
          remainingCoverSum: live.reduce((t, x) => t + left(x), 0n),
          provisionsSum: live.reduce((t, x) => t + x.data.legs.reduce((u, l) => u + l.provision, 0n), 0n),
          claimsFiledCount: mine.reduce((t, x) => t + x.data.liveFilings, 0),
          claimsPaidSum: mine.reduce((t, x) => t + x.data.legs.reduce((u, l) => u + l.paid, 0n), 0n),
          exposureLimit: 0n,
          reserved: zeros(32),
        },
      };
    }),
  );

  const fees = await Promise.all(
    (
      [
        ["INV-2026-0001", 4_000n, 40n],
        ["INV-2026-0002", 5_000n, 25n],
        ["INV-2026-0003", 3_500n, 5n],
        // More dated fees across ~90 days, so the Overview history has a shape.
        ["INV-2026-0004", 2_800n, 82n],
        ["INV-2026-0005", 3_000n, 67n],
        ["INV-2026-0006", 4_500n, 52n],
        ["INV-2026-0007", 2_200n, 33n],
        ["INV-2026-0008", 3_800n, 14n],
      ] as const
    ).map(async ([inv, gross, ago], i) => ({
      address: await addressOf(`fee:${i}`),
      blockTime: now - ago * DAY,
      data: { discriminator: disc, version: 1, bump: 255, kind: 1, refHash: await bytes(REF.invoice(inv)), period: 0, gross: gross * BRL, take: (gross * BRL) / 5n, net: gross * BRL - (gross * BRL) / 5n, slot: 400_000_000n + BigInt(i) * 1_000n, reserved: zeros(32) },
    })),
  );
  const income = [
    {
      address: await addressOf("income:0"),
      blockTime: now - 8n * DAY,
      data: { discriminator: disc, version: 1, bump: 255, kind: 0, refHash: await bytes(REF.income("NORA-202609-01")), period: 202_609, gross: 1_200n * BRL, take: 0n, net: 1_200n * BRL, slot: 400_010_000n, reserved: zeros(32) },
    },
    {
      address: await addressOf("income:1"),
      blockTime: now - 38n * DAY,
      data: { discriminator: disc, version: 1, bump: 255, kind: 0, refHash: await bytes(REF.income("NORA-202608-01")), period: 202_608, gross: 900n * BRL, take: 0n, net: 900n * BRL, slot: 400_005_000n, reserved: zeros(32) },
    },
  ];
  const notice1 = await bytes(REF.notice("NOTICE-0001"));
  const notice2 = await bytes(REF.notice("NOTICE-0002"));
  const notice3 = await bytes(REF.notice("NOTICE-0003"));
  const filing = (guarantee: string, noticeRefHash: Uint8Array, provision: bigint, ago: bigint, status: number, settlementHash: Uint8Array = zeros(32)) => ({
    discriminator: disc, version: 1, bump: 255, leg: 1, category: 1, status, flags: 0, revision: 0, provision, approvedAmount: 0n,
    filedAt: Number(now - ago * DAY), accruedUntilTs: Number(now - ago * DAY), guarantee: guarantee as Address, noticeRefHash, settlementHash, reserved: zeros(8),
  });
  const filings = [
    { address: await addressOf("filing:0"), data: filing(gAddr[0]!, notice1, 2_500n * BRL, 20n, 3, await bytes(REF.pixE2e("E1234567820261006120000demo0001"))) },
    { address: await addressOf("filing:1"), data: filing(gAddr[1]!, notice2, 3_200n * BRL, 2n, 0) },
    // Above the operator limit per payment (R$15k): not approved yet (approvedAmount 0).
    { address: await addressOf("filing:2"), data: filing(gAddr[4]!, notice3, 16_000n * BRL, 1n, 0) },
  ];

  const deposited = 50_000n * BRL;
  /** An earlier, smaller fill that opened the reserve before the main one. */
  const seedFill = 10_000n * BRL;
  const feesNet = fees.reduce((s, f) => s + f.data.net, 0n);
  const incomeNet = income.reduce((s, r) => s + r.data.net, 0n);
  const claimsPaid = filings.filter((f) => f.data.status !== 0).reduce((s, f) => s + f.data.provision, 0n);
  // ADR 0038 d1: init_reserve deposits LOCKED_MIN_SHARES at par before any fill.
  const sharesOutstanding = deposited + seedFill + LOCKED_MIN_SHARES;

  const deposits = [
    {
      address: await addressOf("deposit:1"),
      data: { discriminator: disc, version: 1, bump: 255, reserveConfig: addresses.config, owner: keys.capital, seq: 2n, assets: 10_000n * BRL, sharesOut: 0n, navAtFulfil: 0n, requestedAt: now - 1n * DAY, fulfilledAt: 0n, status: 0, minSharesOut: 0n, reserved: zeros(32) },
    },
  ];
  const redeems = [
    {
      address: await addressOf("redeem:0"),
      data: {
        discriminator: disc, version: 1, bump: 255, reserveConfig: addresses.config, owner: keys.capital, seq: 0n, shares: 5_000n * BRL, assetsOut: 0n, navAtFill: 0n,
        requestedAt: now - 3n * DAY, filledAt: 0n, status: 0, sharesFilled: 0n, minAssetsOut: 0n, reserved: zeros(32),
      },
    },
    {
      // Parked by the Reserve Admin (ADR 0030): out of the queue, the shares still owed to the owner.
      address: await addressOf("redeem:1"),
      data: {
        discriminator: disc, version: 1, bump: 255, reserveConfig: addresses.config, owner: keys.capital, seq: 1n, shares: 2_000n * BRL, assetsOut: 0n, navAtFill: 0n,
        requestedAt: now - 2n * DAY, filledAt: 0n, status: 2, sharesFilled: 0n, minAssetsOut: 0n, reserved: zeros(32),
      },
    },
  ];

  const caps = {
    maxTvl: 1_000_000n * BRL,
    maxCoverPerGuarantee: 120_000n * BRL,
    maxClaimPerCall: 15_000n * BRL,
    maxClaimPerPeriod: 20_000n * BRL,
    minRequest: 1_000n * BRL,
    maxRequest: 100_000n * BRL,
    maxNavMoveBps: 10_000,
    stressBuffer: 19_000n * BRL,
    maxQueueWaitSecs: 0n,
    maxReinstateAge: 0n,
    maxCoverAdjustBps: 0,
    reserved: zeros(30),
  };
  const config = {
    discriminator: disc, version: 1, bump: 255, authorityBump: 254, statusFlags: 0, reserveIndex: 0, protocol: addresses.protocol,
    operator: keys.operator, reserveAdmin: ZERO, reserveMint: keys.mint, reserveTokenProgram: TOKEN_PROGRAM_ADDRESS, reserveDecimals: 6, shareMint: addresses.shareMint,
    coverageRatioBps: 2_500, paymentsAccount: keys.payments, treasuryAccount: keys.treasury, investorAllowlistRoot: await sha256("mock:allowlist-root"), caps,
    featureFlags: 0n, mutavCapitalWallet: keys.capital, adapterCount: 0, adapterBitmap: 0, pendingOperator: ZERO, pendingOperatorExpiresAt: 0n, disabledOps: 0,
    kycAttester: ZERO, attestationProgram: ZERO, requiredAttestationType: zeros(32), attesterEpoch: 0, maxCoverAdjustUntil: 0n, jurisdiction: zeros(2),
    productMask: 1n, riskBandMin: 0, riskBandMax: 255, agencyRoot: zeros(32), closeDelaySecs: 0n, settleGraceSecs: 0n,
    pendingPaymentsAccount: ZERO, pendingPaymentsAt: 0n, pendingTreasuryAccount: ZERO, pendingTreasuryAt: 0n, pendingPaymentsExpiresAt: 0n, pendingTreasuryExpiresAt: 0n,
    maxHeldBps: 0, maxValueAgeSecs: 0,
    reserved: zeros(64),
  } as unknown as ReserveConfig;
  const protocol = {
    discriminator: disc, version: 1, bump: 255, paused: 0, feeTakeBps: 2_000, minCoverageRatioBps: 1_000, maxCoverAdjustBpsCeiling: 0, productCount: 1, reserveCount: 1,
    admin: keys.admin, pauser: keys.pauser, guardians: [ZERO, ZERO, ZERO], pendingAdmin: ZERO, pendingAdminReadyAt: 0n, pendingAdminExpiresAt: 0n,
    pendingPauser: ZERO, pendingPauserExpiresAt: 0n, rentCollector: keys.treasury, pendingRentCollector: ZERO, pendingRentCollectorAt: 0n, configSeq: 3n,
    pendingRentCollectorExpiresAt: 0n, reserved: zeros(32), complianceAccount: ZERO, pendingComplianceAccount: ZERO, pendingComplianceAt: 0n, pendingComplianceExpiresAt: 0n,
  } as unknown as ProtocolConfig;
  const categoryRules = new Uint8Array(32);
  for (const c of [1, 2, 7]) categoryRules[c] = 1;
  for (const c of [3, 6]) categoryRules[c] = 2;
  const endReasonRules = new Uint8Array(8);
  endReasonRules[1] = 0x81;
  endReasonRules[2] = 0x82;
  const product = {
    discriminator: disc, version: 1, bump: 255, productId: 1, productVersion: 1, kind: 1, status: 1, createdAt: now - 120n * DAY, activatedAt: now - 120n * DAY,
    legs: [
      { meaning: 1, categoryMask: 0b1000_0110, reserved: zeros(3) },
      { meaning: 2, categoryMask: 0b1101_1110, reserved: zeros(3) },
      { meaning: 0, categoryMask: 0, reserved: zeros(3) },
      { meaning: 0, categoryMask: 0, reserved: zeros(3) },
    ],
    categoryRules, adjustEnabled: 1, adjustIntervalSecs: 365n * DAY, adjustWindowSecs: 30n * DAY, adjustDelaySecs: 2n * DAY, adjustProposalLifetimeSecs: 30n * DAY,
    claimsTailSecs: 365n * DAY, paymentTermSecs: 0n, guarantorNoticeSecs: 120n * DAY, termsHash: zeros(32), endReasonRules, refSchema: 1, reserved: zeros(32),
  } as unknown as Product;

  const brsBalance = deposited + seedFill + LOCKED_MIN_SHARES + feesNet + incomeNet - claimsPaid;
  const state = {
    discriminator: disc,
    version: 1,
    bump: 255,
    mode: 0,
    brsBalance,
    remainingCoverTotal,
    coverageRequired: 0n,
    provisions,
    sharesOutstanding,
    navPerShare: NAV_SCALE,
    pendingDepositsTotal: deposits.reduce((s, d) => s + d.data.assets, 0n),
    pendingRedeemShares: redeems.reduce((s, r) => s + r.data.shares, 0n),
    claimableAssetsTotal: 0n,
    activeGuarantees: g.filter((x) => x.data.status !== 1).length,
    booksOpened: books.length,
    nextDepositSeq: 3n,
    depositHead: 2n,
    nextRedeemSeq: 2n,
    redeemHead: 0n,
    // Net of the MUTAV fee, as contribute_fees books it.
    feesInTotal: feesNet,
    feeTakeTotal: fees.reduce((s, f) => s + f.data.take, 0n),
    claimsPaidTotal: claimsPaid,
    fulfilHalted: false,
    lastRefreshTs: now - 3_600n,
    lastRefreshSlot: 400_020_000n,
    incomeTotal: incomeNet,
    // Refresh folds verified inflows into the published NAV and resets this.
    inflowNav: 0n,
    // The one paid claim, in its UTC-day bucket (day % 31) of the 31-day window.
    claimDayBuckets: Array.from({ length: 31 }, (_, i) => (BigInt(i) === ((now - 19n * DAY) / DAY) % 31n ? claimsPaid : 0n)),
    claimDayAnchor: (now - 19n * DAY) / DAY,
    depositedAssetsTotal: deposited + seedFill + LOCKED_MIN_SHARES,
    mintedSharesTotal: sharesOutstanding,
    redeemedSharesTotal: 0n,
    redeemedAssetsTotal: 0n,
    reserved: zeros(64),
  } as unknown as VaultState;
  // Stored fields the program writes at refresh, recomputed with the client's math mirror.
  const s0 = coverageFromAccounts(config, state);
  Object.assign(state, {
    coverageRequired: s0.coverageRequired,
    navPerShare: (s0.netAssets * NAV_SCALE) / sharesOutstanding,
  });

  const reserve: ReserveView = {
    cluster: "localnet",
    programId: PROGRAM,
    explorerRpc: "http://127.0.0.1:8899",
    addresses,
    protocol,
    config,
    state,
    products: [{ address: await productPda(1, 1, { programAddress: PROGRAM }), data: product }],
    coverage: coverageFromAccounts(config, state),
    now,
    slot: 400_020_500n,
    token: { mint: keys.mint, mintOwner: TOKEN_PROGRAM_ADDRESS, freezeAuthority: null, supply: 1_000_000n * BRL, reserveFrozen: false },
    incomeInbox: { address: await addressOf("income-inbox"), exists: true, amount: 300n * BRL },
    program: { programData: await addressOf("program-data"), upgradeAuthority: keys.admin },
  };
  const ledger: Ledger = {
    capitalEvents: [
      { side: "deposit", signature: await signatureOf("fill:0"), ts: now - 59n * DAY, fromSeq: 1n, toSeq: 1n, assets: deposited, shares: deposited, nav: NAV_SCALE },
      { side: "deposit", signature: await signatureOf("fill:seed"), ts: now - 88n * DAY, fromSeq: 0n, toSeq: 0n, assets: seedFill, shares: seedFill, nav: NAV_SCALE },
    ],
    claimPayments: [
      { signature: await signatureOf("pay:0"), ts: now - 19n * DAY, agencyKey: g[0]!.agencyKey, agencySeq: 0, leg: 1, amount: 2_500n * BRL, noticeRefHash: bytesToHex(notice1) },
    ],
    registrations: [{ signature: await signatureOf("reg:2"), ts: now - 30n * DAY, cover: 5n * 1_800n * BRL }],
    books,
    guarantees: g,
    listing: reconcileListing(state, books, g),
    filings: filings as never,
    fees: fees as never,
    income: income as never,
    deposits: deposits as never,
    redeems: redeems as never,
  };
  return { reserve, ledger, keys };
}

const data = () => (built ??= build());

/** A fresh `now` on each read, so time-based labels (ages, time lock) stay current. */
export async function mockReserve(): Promise<ReserveView> {
  const { reserve } = await data();
  return { ...reserve, now: BigInt(Math.floor(Date.now() / 1000)) };
}

export async function mockLedger(): Promise<{ reserve: ReserveView; ledger: Ledger }> {
  return { reserve: await mockReserve(), ledger: (await data()).ledger };
}

export async function mockOperator(): Promise<OperatorHistory> {
  const now = BigInt(Math.floor(Date.now() / 1000));
  const rows: [string, bigint][] = [
    ["file_claim", 2n * DAY],
    ["sweep_income", 8n * DAY],
    ["settle_payout", 18n * DAY],
    ["pay_claim", 19n * DAY],
    ["file_claim", 20n * DAY],
    ["contribute_fees", 25n * DAY],
    ["register_guarantee", 30n * DAY],
    ["contribute_fees", 40n * DAY],
  ];
  return {
    activity: await Promise.all(rows.map(async ([name, ago], i) => ({ signature: await signatureOf(`op:${i}`), blockTime: now - ago, ok: true, instructions: [name] }))),
    rolesChanged: { signature: await signatureOf("set_roles"), blockTime: now - 70n * DAY },
    rolesScanned: 42,
  };
}

/** With a wallet connected, it is shown as allowlisted and holding the capital wallet's position. */
export async function mockInvestor(owner: string | null): Promise<InvestorView> {
  const { reserve } = await data();
  const root = Buffer.from(reserve.config.investorAllowlistRoot).toString("hex");
  const allowlist = { root, listSize: 1, owners: [reserve.config.mutavCapitalWallet], listRoot: root };
  if (!owner) return { owner: null, allowlist: { state: null, ...allowlist }, brs: { account: "", amount: null }, shares: { account: "", amount: null } };
  return {
    owner,
    allowlist: { state: "allowlisted", ...allowlist },
    brs: { account: await addressOf(`brs-ata:${owner}`), amount: 25_000n * BRL },
    // Every share outstanding, less those escrowed in redeem requests (pending or parked).
    shares: { account: await addressOf(`share-ata:${owner}`), amount: reserve.state.sharesOutstanding - reserve.state.pendingRedeemShares },
  };
}

export async function mockSquads() {
  const { keys } = await data();
  const now = BigInt(Math.floor(Date.now() / 1000));
  const timeLock = 86_400;
  const p = async (index: bigint, status: ProposalView["status"], ago: bigint, approvals: Address[], instructions: string[]): Promise<ProposalView> => {
    const statusAt = now - ago;
    const executableAt = status === "Approved" ? statusAt + BigInt(timeLock) : null;
    return {
      index,
      transaction: await addressOf(`ms-tx:${index}`),
      proposal: await addressOf(`ms-prop:${index}`),
      status,
      statusAt,
      approvals,
      rejections: [],
      cancellations: [],
      stale: false,
      executable: executableAt !== null && now >= executableAt,
      executableAt,
      instructions,
      decoded: [],
      foreign: [],
    };
  };
  const multisig: MultisigView = {
    address: keys.multisig,
    vault: keys.admin,
    threshold: 2,
    timeLock,
    members: [
      { key: keys.member2, permissions: 7 },
      { key: keys.member3, permissions: 7 },
      { key: await addressOf("member1"), permissions: 7 },
    ],
    transactionIndex: 4n,
    staleTransactionIndex: 0n,
    proposals: [
      await p(4n, "Active", 3_600n, [keys.member2], ["set_config"]),
      await p(3n, "Approved", 2n * DAY, [keys.member2, keys.member3], ["fulfil_deposits"]),
      await p(2n, "Executed", 59n * DAY, [keys.member2, keys.member3], ["fulfil_deposits"]),
      await p(1n, "Executed", 70n * DAY, [keys.member2, keys.member3], ["set_allowlist_root"]),
    ],
  };
  return { configured: true, adminIsVault: true, multisig, now };
}
