/**
 * One reserve as the phases drive it: its addresses under the generated
 * builders' names, its state read from the chain, builders for what recurs,
 * the exit checks of every phase, and the wind-down that frees its BRS.
 *
 * The builders take wrong amounts, accounts and signers on purpose: the app's
 * own composers (lib/server/compose.ts) refuse those before the program can.
 * Every figure an edge depends on comes from the chain through the client's
 * math mirror; nothing here remembers a balance.
 */
import { AccountRole, type Address, type Instruction, type KeyPairSigner } from "@solana/kit";
import {
  adjustmentPda, agencyKey, ANY_NAV, assetsFor, bookPda, buildAllowlist, computeCoverage, configParamsNeedRefresh, coverageFromAccounts, coverageRequired, externalSlotPda, fetchExternalSlot,
  fetchGuarantee, fetchMaybeClaimFiling, fetchMaybePendingConfigChange, fetchProtocolConfig, fetchReserveConfig, fetchVaultState, filingPda, findDepositRequestPda, findIncomeInboxAddress,
  findRedeemRequestPda, findReserveAddresses, getApproveClaimInstruction, getCancelDepositInstruction, getCancelRedeemInstruction, getClaimAssetsInstruction, getClaimSharesInstruction,
  getClearFulfilHaltInstruction, getCloseGuaranteeInstruction, getFileClaimInstruction, getFulfilDepositsInstruction, getFulfilRedeemsInstruction, getInitReserveInstruction,
  getOpenAgencyBookInstruction, getPayClaimInstruction, getPromoteReserveInstruction, getProposeConfigChangeInstruction, getRefreshInstruction, getRegisterGuaranteeInstruction,
  getRequestDepositInstruction, getRequestRedeemInstruction, getSetAllowlistRootInstruction, getSetReserveConfigInstruction, getUnpauseInstruction, getWithdrawFilingInstruction, guaranteePda,
  LOCKED_MIN_SHARES, MUTAV_PROGRAM_ADDRESS, operatorKeyPda, pendingConfigPda, productPda, publishedNav, sharesFor, TOKEN_PROGRAM_ADDRESS, U64_MAX, verifyAgencyBook, withExternalSlot,
  withPendingExternalSlot,
  type CapsInput, type ExternalSlot, type NavBounds, type PendingParam, type ProtocolConfig, type ReserveAddresses, type ReserveConfig, type ReserveParam, type VaultState,
} from "@mutav-finance/mutav-protocol-solana";
import { composeActivateConfigChange, composeCancelConfigChange, type ProductGuaranteeRef } from "../../../scripts/devnet/lib/compose";
import { ataOf, balance, collect, settlementMint, topUp } from "./bank";
import type { Sim } from "./engine";
import { replay } from "./events";
import type { Actor } from "./run";

export const PROGRAM = { programAddress: MUTAV_PROGRAM_ADDRESS };
export const NONE = "11111111111111111111111111111111" as Address;
export const STATUS = { active: 0, closed: 1, ending: 2, ended: 3, exhausted: 4 } as const;
const FLAG_PENDING_ADJUSTMENT = 2;

export const hash32 = async (s: string) => new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s)));

export type View = { protocol: ProtocolConfig; config: ReserveConfig; state: VaultState; slot: ExternalSlot | null; now: bigint };
/** A guarantee: its agency by label (one guarantee per agency label unless `seq` says otherwise) and its product. */
export type G = { agency: string; seq?: number; product?: number };
export type ClaimArgs = { leg?: number; category?: number; amount: bigint; notice: string; accruedUntil?: number };
export type Where = "reserve" | "protocol";

export async function protocolConfig(sim: Sim): Promise<ProtocolConfig> {
  const { protocol } = await findReserveAddresses(0, PROGRAM);
  return (await sim.read((o) => fetchProtocolConfig(sim.rpc, protocol, o))).data;
}

/** The accounts of a protocol-level instruction. */
export async function protocolAccounts() {
  const { protocol, eventAuthority } = await findReserveAddresses(0, PROGRAM);
  return { protocol, eventAuthority, program: MUTAV_PROGRAM_ADDRESS };
}

/** The largest `x` in [0, hi] with `fits(x)`, for a `fits` that holds up to a point and no further. */
export function largest(fits: (x: bigint) => boolean, hi: bigint): bigint {
  let lo = 0n;
  while (lo < hi) {
    const mid = (lo + hi + 1n) / 2n;
    if (fits(mid)) lo = mid;
    else hi = mid - 1n;
  }
  return lo;
}

export const reserveParam = (p: ReserveParam): PendingParam => ({ __kind: "Reserve", fields: [p] });

export type InitOptions = {
  mint: Address;
  tokenProgram?: Address;
  caps?: Partial<CapsInput>;
  coverageRatioBps?: number;
  productMask?: bigint;
  riskBandMax?: number;
  jurisdiction?: string;
  operator?: Address;
  treasury?: Address;
  payments?: Address;
  payer?: KeyPairSigner;
  index?: number;
};

/** Capital providers on the allowlist; the outsider may end up with shares too. */
export const CAPITAL_PROVIDERS: Actor[] = ["capital", "investorA", "investorB"];
const HOLDERS: Actor[] = [...CAPITAL_PROVIDERS, "outsider"];

export class Reserve {
  /** What the composers of scripts/devnet/lib/compose.ts take. */
  readonly target: { programId: Address; reserveIndex: number };

  private constructor(readonly sim: Sim, readonly index: number, readonly addresses: ReserveAddresses, readonly mint: Address, readonly tokenProgram: Address, readonly inbox: Address) {
    this.target = { programId: MUTAV_PROGRAM_ADDRESS, reserveIndex: index };
  }

  static async at(sim: Sim, index: number, mint: Address = settlementMint(sim), tokenProgram: Address = TOKEN_PROGRAM_ADDRESS) {
    const a = await findReserveAddresses(index, PROGRAM);
    return new Reserve(sim, index, a, mint, tokenProgram, await findIncomeInboxAddress({ vaultAuthority: a.vaultAuthority, reserveMint: mint, tokenProgram }));
  }

  /** The accounts of this reserve under the generated builders' names. */
  get a() {
    const { config, ...rest } = this.addresses;
    return { ...rest, reserveConfig: config, program: MUTAV_PROGRAM_ADDRESS, reserveMint: this.mint, tokenProgram: this.tokenProgram, incomeInbox: this.inbox };
  }
  get k() {
    return this.sim.keys;
  }
  /** The settlement asset, as the custody composers take it. */
  get asset() {
    return { reserveMint: this.mint, reserveTokenProgram: this.tokenProgram };
  }

  async view(): Promise<View> {
    const { sim, addresses: a } = this;
    const protocol = (await sim.read((o) => fetchProtocolConfig(sim.rpc, a.protocol, o))).data;
    const config = (await sim.read((o) => fetchReserveConfig(sim.rpc, a.config, o))).data;
    const state = (await sim.read((o) => fetchVaultState(sim.rpc, a.state, o))).data;
    const slot = config.adapterCount > 0 ? (await sim.read(async (o) => fetchExternalSlot(sim.rpc, await externalSlotPda(a.config, PROGRAM), o))).data : null;
    return { protocol, config, state, slot, now: await sim.chainNow() };
  }

  private ratio = (v: View) => Math.max(v.config.coverageRatioBps, v.protocol.minCoverageRatioBps);

  /** The coverage snapshot a gate that takes the slot computes now. */
  coverage(v: View, brsBalance = v.state.brsBalance) {
    return coverageFromAccounts({ ...v.config, coverageRatioBps: this.ratio(v) }, v.state, { now: v.now, external: v.slot, brsBalance });
  }

  /** The most new cover `register_guarantee` takes: the largest x with coverage required ≤ stable assets. */
  maxNewCover(v: View): bigint {
    const { stableAssets } = this.coverage(v);
    return largest((x) => coverageRequired(v.state.remainingCoverTotal + x, this.ratio(v), v.state.provisions, v.config.caps.stressBuffer) <= stableAssets, stableAssets * 10n);
  }

  /** The operator this reserve's config names, or `null` when it is revoked. */
  async operator(): Promise<Actor | null> {
    const { operator } = (await this.view()).config;
    return (["operator", "operator2"] as const).find((r) => this.k[r].address === operator) ?? null;
  }

  // ------------------------------------------------------------ setup and config

  async init(o: InitOptions): Promise<Instruction> {
    const { k } = this;
    const payer = o.payer ?? k.admin;
    const operator = o.operator ?? k.operator.address;
    return getInitReserveInstruction({
      ...this.a,
      admin: k.admin,
      payer,
      operatorKey: await operatorKeyPda(operator, PROGRAM),
      lockedSource: await ataOf(payer.address, o.mint, this.tokenProgram),
      treasuryAccount: o.treasury ?? (await ataOf(k.treasuryOwner.address, o.mint)),
      paymentsAccount: o.payments ?? (await ataOf(k.paymentsOwner.address, o.mint)),
      reserveTokenProgram: this.tokenProgram,
      reserveIndex: o.index ?? this.index,
      jurisdiction: new TextEncoder().encode(o.jurisdiction ?? "BR"),
      operator,
      mutavCapitalWallet: k.capital.address,
      coverageRatioBps: o.coverageRatioBps ?? 2_500,
      caps: { ...this.sim.amounts.caps, ...o.caps },
      productMask: o.productMask ?? 0b11n,
      riskBandMin: 0,
      riskBandMax: o.riskBandMax ?? 255,
      settleGraceSecs: 30n * 86_400n,
    });
  }

  promote = () => getPromoteReserveInstruction({ ...this.a, admin: this.k.admin });

  async setAllowlist(owners: Actor[]): Promise<Instruction> {
    return getSetAllowlistRootInstruction({ ...this.a, admin: this.k.admin, root: (await buildAllowlist(owners.map((o) => this.k[o].address))).root });
  }

  /** `refresh`, with the slot when the reserve has one (or with `adapterCount` as told). */
  async refresh(adapterCount?: number): Promise<Instruction> {
    const count = adapterCount ?? (await this.view()).config.adapterCount;
    return withExternalSlot(getRefreshInstruction(this.a), { address: this.addresses.config, adapterCount: count }, PROGRAM);
  }

  /** `set_reserve_config`, between two refreshes when a param needs one; `refresh: false` leaves them out. */
  async set(params: ReserveParam[], o: { refresh?: boolean } = {}): Promise<Instruction[]> {
    const { config } = await this.view();
    const ix = getSetReserveConfigInstruction({ ...this.a, admin: this.k.admin, treasuryAccount: config.treasuryAccount, paymentsAccount: config.paymentsAccount, params });
    if (o.refresh === false || !configParamsNeedRefresh(params)) return [ix];
    const refresh = await this.refresh(config.adapterCount);
    return [refresh, ix, refresh];
  }

  private addressOf = (where: Where) => (where === "reserve" ? this.addresses.config : this.addresses.protocol);

  /** `propose_config_change` of the reserve, the protocol, or (to be refused) any other address. */
  async propose(params: PendingParam[], where: Where | Address = "reserve"): Promise<Instruction> {
    const target = where === "reserve" || where === "protocol" ? this.addressOf(where as Where) : where;
    const ix = getProposeConfigChangeInstruction({ ...this.a, admin: this.k.admin, payer: this.k.admin, pendingConfig: await pendingConfigPda(target, PROGRAM), target, params });
    return withPendingExternalSlot(ix, this.addresses.config, params, PROGRAM);
  }

  async pending(where: Where = "reserve") {
    const p = await this.sim.read(async (o) => fetchMaybePendingConfigChange(this.sim.rpc, await pendingConfigPda(this.addressOf(where), PROGRAM), o));
    return p.exists ? p.data : null;
  }
  private async mustPend(where: Where) {
    const p = await this.pending(where);
    if (!p) throw new Error(`no config change is pending on the ${where}`);
    return p;
  }

  async activate(where: Where = "reserve", o: { refresh?: boolean } = {}): Promise<Instruction[]> {
    const p = await this.mustPend(where);
    const { config } = await this.view();
    const exposure = p.params.find((x) => x.__kind === "AgencyExposureLimit");
    const book = exposure && (await bookPda(this.addresses.config, exposure.agencyKey, PROGRAM));
    const [refresh, activate] = await composeActivateConfigChange(this.target, { reserve: config }, this.addressOf(where), p.payer, p.params, book);
    return o.refresh === false ? [activate!] : [refresh!, activate!];
  }

  /** The veto, or the protocol admin's own cancel; `slot: false` leaves the external slot out. */
  async cancelChange(by: Actor, where: Where = "reserve", o: { slot?: boolean } = {}): Promise<Instruction> {
    const p = await this.mustPend(where);
    return composeCancelConfigChange(this.target, this.addressOf(where), this.k[by], p.payer, o.slot === false ? [] : p.params);
  }

  /** Waits until the pending change can be activated. */
  async untilReady(where: Where = "reserve") {
    await this.sim.until((await this.mustPend(where)).readyAt, `the ${where}'s config change`);
  }

  /** Proposes, waits and activates: steps `9.<id>` and `10.<id>`. */
  async change(id: string, params: () => PendingParam[] | Promise<PendingParam[]>, where: Where = "reserve") {
    const { sim } = this;
    if (sim.isDone(`10.${id}`)) return;
    await sim.ok(`9.${id}`, "admin", async () => this.propose(await params(), where));
    await this.untilReady(where);
    await sim.ok(`10.${id}`, "outsider", () => this.activate(where));
  }

  // ------------------------------------------------------------ capital

  deposit = async (seq: bigint) => (await findDepositRequestPda({ config: this.addresses.config, seq }, PROGRAM))[0];
  redemption = async (seq: bigint) => (await findRedeemRequestPda({ config: this.addresses.config, seq }, PROGRAM))[0];
  shareAccount = (owner: Actor) => ataOf(this.k[owner].address, this.a.shareMint);
  sharesOf = async (owner: Actor) => balance(this.sim, await this.shareAccount(owner));

  /** `listed`: the owners of the allowlist the proof is built from. */
  async requestDeposit(owner: Actor, assets: bigint, o: { minSharesOut?: bigint; listed?: Actor[]; source?: Address } = {}): Promise<Instruction> {
    const { state } = await this.view();
    const tree = await buildAllowlist((o.listed ?? CAPITAL_PROVIDERS).map((x) => this.k[x].address));
    return getRequestDepositInstruction({
      ...this.a,
      owner: this.k[owner],
      depositRequest: await this.deposit(state.nextDepositSeq),
      source: o.source ?? (await ataOf(this.k[owner].address, this.mint)),
      assets,
      minSharesOut: o.minSharesOut ?? 0n,
      eligibility: { __kind: "Merkle", proof: tree.proofs.get(this.k[owner].address) ?? [] },
    });
  }

  async requestRedeem(owner: Actor, shares: bigint, o: { minAssetsOut?: bigint } = {}): Promise<Instruction> {
    const { state } = await this.view();
    return getRequestRedeemInstruction({
      ...this.a,
      owner: this.k[owner],
      redeemRequest: await this.redemption(state.nextRedeemSeq),
      ownerShares: await this.shareAccount(owner),
      shares,
      minAssetsOut: o.minAssetsOut ?? 0n,
      // A holder needs no proof (ADR 0023).
      eligibility: { __kind: "Merkle", proof: [] },
    });
  }

  /** Appends the request accounts of a fill or a queue advance: `seqs`, or the queue from its head. */
  async withRequests(ix: Instruction, queue: "deposit" | "redeem", seqs?: bigint[]): Promise<Instruction> {
    const { state } = await this.view();
    const [head, next] = queue === "deposit" ? [state.depositHead, state.nextDepositSeq] : [state.redeemHead, state.nextRedeemSeq];
    // A fill takes at most 8; a few closed or parked requests may sit between them.
    const list = seqs ?? Array.from({ length: Math.min(Number(next - head), 12) }, (_, i) => head + BigInt(i));
    const requests = await Promise.all(list.map(queue === "deposit" ? this.deposit : this.redemption));
    return { ...ix, accounts: [...(ix.accounts ?? []), ...requests.map((address) => ({ address, role: AccountRole.WRITABLE }))] };
  }

  async fulfilDeposits(count: number, o: { navBounds?: NavBounds } = {}): Promise<Instruction> {
    const { config } = await this.view();
    const ix = getFulfilDepositsInstruction({ ...this.a, admin: this.k.admin, count, navBounds: o.navBounds ?? ANY_NAV });
    return this.withRequests(await withExternalSlot(ix, { address: this.addresses.config, adapterCount: config.adapterCount }, PROGRAM), "deposit");
  }

  async fulfilRedeems(count: number, o: { maxAssets?: bigint; navBounds?: NavBounds; seqs?: bigint[] } = {}): Promise<Instruction> {
    const { config } = await this.view();
    const ix = getFulfilRedeemsInstruction({ ...this.a, admin: this.k.admin, count, maxAssets: o.maxAssets ?? U64_MAX, navBounds: o.navBounds ?? ANY_NAV });
    return this.withRequests(await withExternalSlot(ix, { address: this.addresses.config, adapterCount: config.adapterCount }, PROGRAM), "redeem", o.seqs);
  }

  async cancelDeposit(by: Actor, owner: Actor, seq: bigint): Promise<Instruction> {
    return getCancelDepositInstruction({ ...this.a, signer: this.k[by], owner: this.k[owner].address, depositRequest: await this.deposit(seq), destination: await ataOf(this.k[owner].address, this.mint) });
  }
  async cancelRedeem(by: Actor, owner: Actor, seq: bigint): Promise<Instruction> {
    return getCancelRedeemInstruction({ ...this.a, signer: this.k[by], owner: this.k[owner].address, redeemRequest: await this.redemption(seq), ownerShares: await this.shareAccount(owner) });
  }
  async claimShares(owner: Actor, seq: bigint): Promise<Instruction> {
    return getClaimSharesInstruction({ ...this.a, owner: this.k[owner], depositRequest: await this.deposit(seq), ownerShares: await this.shareAccount(owner) });
  }
  async claimAssets(owner: Actor, seq: bigint): Promise<Instruction> {
    return getClaimAssetsInstruction({ ...this.a, owner: this.k[owner], redeemRequest: await this.redemption(seq), destination: await ataOf(this.k[owner].address, this.mint) });
  }
  clearHalt = (navBounds: NavBounds = ANY_NAV) => getClearFulfilHaltInstruction({ ...this.a, admin: this.k.admin, navBounds });

  /** Request, fill and claim one deposit: steps 48, 50 and 51 under `id`. The queue must be empty. */
  async depositInto(id: string, who: Actor, amount: bigint) {
    const { sim } = this;
    if (!sim.isDone(`48.${id}`)) await topUp(sim, who, amount, this.mint);
    const seq = BigInt(await sim.once(`deposit-${id}`, async () => (await this.view()).state.nextDepositSeq));
    await sim.ok(`48.${id}`, who, () => this.requestDeposit(who, amount));
    await sim.ok(`50.${id}`, "admin", () => this.fulfilDeposits(1));
    await sim.ok(`51.${id}`, who, () => this.claimShares(who, seq));
  }

  // ------------------------------------------------------------ guarantees and claims

  agencyKey = async (label: string) => agencyKey(await hash32(`${this.sim.run.config.name}/${this.index}/${label}`));

  /** A guarantee's seeds and product, as the composers take them. */
  async ref(g: G): Promise<ProductGuaranteeRef> {
    return { agencyKey: await this.agencyKey(g.agency), agencySeq: g.seq ?? 0, productId: g.product ?? 1, productVersion: 1 };
  }
  /** A guarantee's accounts and arguments, under the generated builders' names. */
  async g(g: G) {
    const ref = await this.ref(g);
    const c = this.addresses.config;
    return {
      ...this.a,
      ...ref,
      book: await bookPda(c, ref.agencyKey, PROGRAM),
      guarantee: await guaranteePda(c, ref.agencyKey, ref.agencySeq, PROGRAM),
      product: await productPda(ref.productId, ref.productVersion, PROGRAM),
    };
  }
  guarantee = async (g: G) => (await this.sim.read(async (o) => fetchGuarantee(this.sim.rpc, (await this.g(g)).guarantee, o))).data;

  async openBook(agency: string, by: Actor = "operator", o: { payer?: Actor; key?: Uint8Array } = {}): Promise<Instruction> {
    const key = o.key ?? (await this.agencyKey(agency));
    return getOpenAgencyBookInstruction({ ...this.a, operator: this.k[by], payer: this.k[o.payer ?? "rentPayer"], agencyKey: key, book: await bookPda(this.addresses.config, key, PROGRAM) });
  }

  /** `covers`: one amount per leg, the missing ones 0. */
  async register(g: G, covers: bigint[], by: Actor = "operator", o: { riskBand?: number } = {}): Promise<Instruction> {
    const a = await this.g(g);
    return getRegisterGuaranteeInstruction({
      ...a,
      operator: this.k[by],
      payer: this.k.rentPayer,
      guaranteeId: await hash32(`guarantee/${g.agency}/${a.agencySeq}`),
      riskBand: o.riskBand ?? 0,
      refsRoot: await this.refsRoot(g),
      covers: [0, 1, 2, 3].map((i) => covers[i] ?? 0n),
    });
  }
  refsRoot = (g: G) => hash32(`refs/${g.agency}/${g.seq ?? 0}`);

  /** A book and its first guarantee: steps 31 and 32 under the agency's label. */
  async newGuarantee(g: G, covers: bigint[] | (() => Promise<bigint[]>), by: Actor = "operator") {
    await this.sim.ok(`31.${g.agency}`, by, () => this.openBook(g.agency, by));
    await this.sim.ok(`32.${g.agency}`, by, async () => this.register(g, typeof covers === "function" ? await covers() : covers, by));
  }

  /** A claim filing's seeds. */
  async filingRef(g: G, notice: string) {
    return { ...(await this.ref(g)), noticeRefHash: await hash32(`notice/${this.index}/${notice}`) };
  }
  /** A claim filing's accounts and arguments. */
  async f(g: G, notice: string) {
    const ref = await this.filingRef(g, notice);
    return { ...(await this.g(g)), noticeRefHash: ref.noticeRefHash, claimFiling: await filingPda({ reserveConfig: this.addresses.config, ...ref }, PROGRAM) };
  }
  async filing(g: G, notice: string) {
    const { claimFiling } = await this.f(g, notice);
    const x = await this.sim.read((o) => fetchMaybeClaimFiling(this.sim.rpc, claimFiling, o));
    return x.exists ? x.data : null;
  }

  async fileClaim(g: G, c: ClaimArgs, by: Actor = "operator"): Promise<Instruction> {
    return getFileClaimInstruction({
      ...(await this.f(g, c.notice)),
      operator: this.k[by],
      payer: this.k.rentPayer,
      leg: c.leg ?? 1,
      category: c.category ?? 1,
      amount: c.amount,
      accruedUntilTs: c.accruedUntil ?? Number(await this.sim.chainNow()) - 3_600,
      requestCompleteTs: 0,
      debtCalcHash: await hash32(`debt/${c.notice}`),
    });
  }
  /** The amount and revision default to the filing's own. */
  async approve(g: G, notice: string, o: { amount?: bigint; revision?: number } = {}): Promise<Instruction> {
    const x = await this.filing(g, notice);
    return getApproveClaimInstruction({ ...(await this.f(g, notice)), admin: this.k.admin, amount: o.amount ?? x?.provision ?? 1n, expectedRevision: o.revision ?? x?.revision ?? 0 });
  }
  async pay(g: G, notice: string, o: { amount?: bigint; account?: Address; by?: Actor } = {}): Promise<Instruction> {
    const x = await this.filing(g, notice);
    const { config } = await this.view();
    return getPayClaimInstruction({ ...(await this.f(g, notice)), operator: this.k[o.by ?? "operator"], paymentsAccount: o.account ?? config.paymentsAccount, expectedAmount: o.amount ?? x?.provision ?? 1n });
  }
  async withdraw(g: G, notice: string, o: { amount?: bigint; revision?: number } = {}): Promise<Instruction> {
    const x = await this.filing(g, notice);
    return getWithdrawFilingInstruction({ ...(await this.f(g, notice)), admin: this.k.admin, amount: o.amount ?? x?.provision ?? 1n, expectedRevision: o.revision ?? x?.revision ?? 0 });
  }
  /** Waits until an approved payment above the period cap can be made. */
  async untilPayable(g: G, notice: string) {
    const x = await this.filing(g, notice);
    const { protocol } = await this.view();
    await this.sim.until(BigInt(x?.approvedAt ?? 0) + protocol.configDelaySecs, "the approval's delay");
  }
  async close(g: G, reason: "released" | "void", by: Actor = "operator", o: { withPending?: boolean } = {}): Promise<Instruction> {
    const a = await this.g(g);
    const pending = o.withPending ? { pending: await adjustmentPda(a.guarantee, PROGRAM), payer: this.k.rentPayer.address } : {};
    return getCloseGuaranteeInstruction({ ...a, operator: this.k[by], reason: reason === "released" ? 1 : 2, ...pending });
  }

  // ------------------------------------------------------------ exit checks and wind-down

  /** The checks at the end of every phase (plan §7.0). `exact: false`: unsolicited money may still sit in the accounts. */
  async exitChecks(agencies: string[], o: { exact?: boolean; mayPend?: boolean } = {}) {
    const { sim, addresses: a } = this;
    const id = (what: string) => `57.exit-${this.index}-${what}`;
    await sim.ok(id("refresh"), "outsider", () => this.refresh());
    const v = await this.view();
    const totals: [string, Address, bigint][] = [
      ["reserve", a.reserve, v.state.brsBalance],
      ["pending-deposits", a.pendingDeposits, v.state.pendingDepositsTotal],
      ["claims", a.claims, v.state.claimableAssetsTotal],
      ["pending-redemptions", a.pendingRedemptions, v.state.pendingRedeemShares],
    ];
    for (const [name, account, booked] of totals) {
      const has = await balance(sim, account);
      await sim.check(id(name), `${name} holds its booked total`, () => (o.exact === false ? has >= booked : has === booked) || `${has} held, ${booked} booked`);
    }
    const mint = await sim.account(a.shareMint);
    const supply = mint ? Buffer.from(mint.data).readBigUInt64LE(36) : 0n;
    const shares = supply + v.state.unclaimedShares;
    await sim.check(id("shares"), "share supply + unclaimed = shares outstanding", () => shares === v.state.sharesOutstanding || `${shares}, not ${v.state.sharesOutstanding}`);

    let [cover, provisions] = [0n, 0n];
    for (const label of agencies) {
      const key = await this.agencyKey(label);
      const report = await sim.read(({ commitment }) => verifyAgencyBook(sim.rpc, { reserveConfig: a.config, agencyKey: key }, { ...PROGRAM, commitment }));
      await sim.check(id(`book-${label}`), `the book of ${label} matches its records`, () => report.ok || report.failures.join("; "));
      cover += report.book.remainingCoverSum;
      provisions += report.book.provisionsSum;
    }
    await sim.check(
      id("books"),
      "the books add up to the reserve's totals",
      () => (cover === v.state.remainingCoverTotal && provisions === v.state.provisions) || `cover ${cover} of ${v.state.remainingCoverTotal}, provisions ${provisions} of ${v.state.provisions}`,
    );

    // On the totals `refresh` just cached, so the clock does not matter.
    const counted = v.config.maxValueAgeSecs > 0;
    const c = computeCoverage({
      brsBalance: v.state.brsBalance,
      heldPar: counted ? v.state.heldParTotal : 0n,
      heldHaircut: counted ? v.state.heldValueTotal : 0n,
      remainingCoverTotal: v.state.remainingCoverTotal,
      coverageRatioBps: this.ratio(v),
      provisions: v.state.provisions,
      stressBuffer: v.config.caps.stressBuffer,
    });
    const nav = publishedNav(c.netAssets, v.state.sharesOutstanding);
    await sim.check(
      id("published"),
      "coverage, NAV and mode recomputed by the client",
      () =>
        (c.coverageRequired === v.state.coverageRequired && nav === v.state.navPerShare && c.mode === v.state.mode) ||
        `required ${c.coverageRequired}/${v.state.coverageRequired}, NAV ${nav}/${v.state.navPerShare}, mode ${c.mode}/${v.state.mode}`,
    );
    await sim.check(id("events"), "the event log has no gap and its hash matches", () => replay(sim, this));
    if (o.mayPend) return;
    await sim.check(id("pending"), "nothing is left pending by accident", async () => {
      const left = [
        (await this.pending()) && "a config change",
        (await this.pending("protocol")) && "a protocol config change",
        v.config.pendingOperator !== NONE && "an operator",
        v.config.pendingPaymentsAt !== 0n && "a payments account",
        v.config.pendingTreasuryAt !== 0n && "a treasury account",
        v.protocol.pendingAdmin !== NONE && "a protocol admin",
        v.protocol.pendingPauser !== NONE && "a pauser",
        v.protocol.paused !== 0 && "the pause",
      ].filter(Boolean);
      return left.length === 0 || left.join(", ");
    });
  }

  /**
   * Frees the reserve's BRS: voids every guarantee that can close, pays the
   * rest of the cover out to the (throwaway) payments account, redeems every
   * holder and hands the money back to the bank. It reads the chain at every
   * step, so it can stop and start anywhere, and it says what it cannot free.
   */
  async windDown(guarantees: G[]) {
    const { sim } = this;
    const soft = { tolerate: true };
    sim.say(`  wind-down of reserve ${this.index}`);
    if ((await this.view()).protocol.paused) await sim.act("unpause", "admin", getUnpauseInstruction({ ...this.a, admin: this.k.admin }), soft);
    if (await this.pending()) await sim.act("cancel the pending config change", "admin", await this.cancelChange("admin"), soft);

    const by = await this.operator();
    if (by) {
      const last: { g: G; notice: string }[] = [];
      for (const g of guarantees) {
        const x = await this.guarantee(g).catch(() => null);
        if (!x || x.status === STATUS.closed || x.status === STATUS.exhausted) continue;
        if (x.status === STATUS.active && x.openClaims === 0 && x.legs.every((l) => l.paid === 0n)) {
          await sim.act(`void ${g.agency}`, by, await this.close(g, "void", by, { withPending: (x.flags & FLAG_PENDING_ADJUSTMENT) !== 0 }), soft);
          continue;
        }
        // It has payments, or its claims tail is open: file the rest of its cover, so it can be paid out and released.
        for (const [i, l] of x.legs.entries()) {
          const left = l.cover - l.paid - l.provision;
          const notice = `wind-down-${g.agency}-${i}-${l.paid}`;
          if (left > 0n && (await sim.act(`file the last ${Number(left) / 1e6} of ${g.agency}`, by, await this.fileClaim(g, { leg: i + 1, amount: left, notice, accruedUntil: 1 }, by), soft))) last.push({ g, notice });
        }
      }
      for (const c of last) await sim.act(`approve ${c.notice}`, "admin", await this.approve(c.g, c.notice), soft);
      for (const c of last) {
        await this.untilPayable(c.g, c.notice);
        await sim.act(`pay ${c.notice}`, by, await this.pay(c.g, c.notice, { by }), soft);
      }
      for (const g of guarantees) if ((await this.guarantee(g).catch(() => null))?.status === STATUS.exhausted) await sim.act(`release ${g.agency}`, by, await this.close(g, "released", by), soft);
    }
    await this.redeemEveryone();
    await collect(sim, this.mint);
    const left = (await this.view()).state.brsBalance - LOCKED_MIN_SHARES;
    if (left > 0n) sim.say(`    ${Number(left) / 1e6} stays in reserve ${this.index} beyond the locked shares`);
  }

  private async redeemEveryone() {
    const { sim } = this;
    const soft = { tolerate: true };
    await sim.act("refresh", "outsider", await this.refresh(), soft);
    if ((await this.view()).state.fulfilHalted) await sim.act("clear the halt", "admin", this.clearHalt(), soft);
    for (const owner of HOLDERS) {
      for (;;) {
        const v = await this.view();
        const c = this.coverage(v);
        const shares = await this.sharesOf(owner);
        // One unit under each limit, for the rounding of the two conversions.
        const most = [v.config.caps.maxRequest, c.freeCapital, c.liquidBudget].reduce((m, x) => (x < m ? x : m)) - 1n;
        if (shares === 0n || most <= 0n) break;
        const some = sharesFor(most, v.state.sharesOutstanding, c.netAssets);
        const take = shares < some ? shares : some;
        if (assetsFor(take, v.state.sharesOutstanding, c.netAssets) === 0n) break;
        const seq = v.state.nextRedeemSeq;
        if (!(await sim.act(`${owner} redeems ${Number(take) / 1e6} shares`, owner, await this.requestRedeem(owner, take), soft))) break;
        if (!(await sim.act("fill it", "admin", await this.fulfilRedeems(1), soft))) break;
        await sim.act(`${owner} collects`, owner, await this.claimAssets(owner, seq), soft);
      }
    }
  }
}

/** A phase's own reserve: opened, promoted, allowlisted, with its new-cover budget and `deposits` filled and claimed. */
export async function freshReserve(sim: Sim, o: Omit<InitOptions, "mint"> & { mint?: Address; deposits?: [Actor, bigint][] } = {}): Promise<Reserve> {
  const mint = o.mint ?? settlementMint(sim);
  const index = Number(await sim.once("reserve", async () => (await protocolConfig(sim)).reserveCount));
  sim.reserve = index;
  const r = await Reserve.at(sim, index, mint);
  if (!sim.isDone("2.init")) {
    await topUp(sim, "admin", LOCKED_MIN_SHARES, mint);
    for (const who of ["treasuryOwner", "paymentsOwner", "operator"] as const) await topUp(sim, who, 0n, mint);
  }
  await sim.ok("2.init", "admin", () => r.init({ ...o, mint }));
  await sim.ok("3.promote", "admin", () => r.promote());
  await sim.ok("13.root", "admin", () => r.setAllowlist(CAPITAL_PROVIDERS));
  // `init_reserve` has no field for the budget; from 0 it is a tightening, so it applies at once.
  await sim.ok("8.new-cover-budget", "admin", () => r.set([{ __kind: "MaxNewCoverPerPeriod", fields: [sim.amounts.newCoverBudget] }]));
  for (const [i, [who, amount]] of (o.deposits ?? []).entries()) await r.depositInto(`base-${i}`, who, amount);
  return r;
}
