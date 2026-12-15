import { afterEach, describe, expect, it, vi } from "vitest";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import * as multisig from "@sqds/multisig";
import { Connection, Message, PublicKey } from "@solana/web3.js";
import { address, createNoopSigner, getBase58Encoder } from "@solana/kit";
import { getSetReserveConfigInstruction } from "@mutav-finance/mutav-protocol-solana";
import { composeVaultExport, plainConfigAction, proposalIntent, vaultAddress } from "../server/squads";
import type { ServerEnv } from "../server/env";
import { SquadsPanel, type ProposalView, type SquadsResp } from "@/components/admin/Squads";
import { squadsConfigChange, unknownTransactionAccount } from "../proposal-decode";
import { SIGNER_GROUP, type TxKind } from "../tx-kinds";

afterEach(() => {
  vi.unstubAllEnvs();
  vi.resetModules();
  vi.restoreAllMocks();
});

const MS = PublicKey.unique().toBase58();
const MEMBER = PublicKey.unique().toBase58();

const proposal = (over: Partial<ProposalView> = {}): ProposalView => ({
  index: 4n,
  transaction: MS,
  proposal: MS,
  status: "Active",
  statusAt: null,
  approvals: [],
  rejections: [],
  cancellations: [],
  stale: false,
  executable: false,
  executableAt: null,
  instructions: ["SetConfig"],
  decoded: [{ program: "mutav", programId: MS, name: "SetConfig", details: [{ label: "caps.max_tvl", value: "1 → 2 (loosens a risk cap (raised))", warn: true }, { label: "fee_take_bps", value: "2000 → 1500" }] }],
  foreign: [],
  ...over,
});

const sq = (proposals: ProposalView[]): SquadsResp => ({
  configured: true,
  adminIsVault: true,
  now: 1_000n,
  multisig: { address: MS, vault: MS, threshold: 2, timeLock: 60, members: [{ key: MEMBER, permissions: 7 }], transactionIndex: 4n, proposals },
});

const approved = proposal({ index: 5n, status: "Approved", executable: true, executableAt: 10n, approvals: [MEMBER, MS] });
const text = (html: string) => html.replace(/<[^>]+>/g, " ");

describe("/admin Squads panel is read-only", () => {
  const html = renderToStaticMarkup(<SquadsPanel sq={sq([proposal(), approved])} error={null} cluster="devnet" />);
  it("renders no Approve, Reject, Execute or Cancel button", () => {
    expect(html).not.toMatch(/<button/);
    for (const b of [">Approve<", ">Reject<", ">Execute<", ">Cancel<"]) expect(html).not.toContain(b);
  });
  it("links every open proposal to the Squads app with the verification note", () => {
    expect(html.match(/Squads v4 client \(open source\)/g)?.length).toBe(2);
    expect(html).toContain("https://github.com/Squads-Protocol/public-v4-client");
    expect(text(html)).toContain("#4");
    expect(text(html)).toContain("#5");
    expect(text(html).match(/bun run verify-proposal/g)!.length).toBeGreaterThanOrEqual(3);
    expect(html).toContain("https://github.com/mutav-finance/mutav-protocol-solana/blob/main/docs/security/verify-proposal.md");
    expect(text(html)).toMatch(/never asks a wallet to sign/);
  });
  it("shows every argument open, not folded behind Details", () => {
    expect(html).not.toContain("<details");
    expect(text(html)).toContain("caps.max_tvl: 1 → 2");
    expect(text(html)).toContain("fee_take_bps: 2000 → 1500");
  });
  it("shows a Squads config change with every argument", () => {
    const cfg = proposal({ index: 6n, instructions: [], decoded: [squadsConfigChange(multisig.PROGRAM_ID.toBase58(), [{ kind: "AddMember", key: MEMBER, permissions: 7 }, { kind: "ChangeThreshold", threshold: 1 }])], foreign: [multisig.PROGRAM_ID.toBase58()] });
    const t = text(renderToStaticMarkup(<SquadsPanel sq={sq([cfg])} error={null} cluster="devnet" />));
    expect(t).toContain(`AddMember: key: ${MEMBER}`);
    expect(t).toContain("AddMember: permissions: Initiate, Vote, Execute (mask 7)");
    expect(t).toContain("ChangeThreshold: threshold: 1 (one key alone controls the vault)");
    expect(t).toContain("SQUADS CONFIG CHANGE");
  });
  it("a localnet build renders no vote button either", async () => {
    vi.stubEnv("NEXT_PUBLIC_CLUSTER", "localnet");
    vi.resetModules();
    const { SquadsPanel: Panel } = await import("@/components/admin/Squads");
    const out = renderToStaticMarkup(<Panel sq={sq([proposal(), approved])} error={null} cluster="localnet" />);
    expect(out).not.toMatch(/<button/);
  });
  it("labels an unreadable proposal and says not to approve it", () => {
    const bad = proposal({ index: 7n, instructions: [], decoded: [unknownTransactionAccount(MS, "discriminator 00 is neither")], foreign: [MS] });
    const t = text(renderToStaticMarkup(<SquadsPanel sq={sq([bad])} error={null} cluster="devnet" />));
    expect(t).toContain("UNREADABLE PROPOSAL");
    expect(t).toMatch(/Do not approve it/);
    expect(t).not.toContain("FOREIGN INSTRUCTION");
  });
  it("no approval link for a finished proposal", () => {
    const done = renderToStaticMarkup(<SquadsPanel sq={sq([proposal({ status: "Executed" })])} error={null} cluster="devnet" />);
    expect(done).not.toContain("Squads v4 client (open source)");
  });
});

describe("plainConfigAction converts every Squads ConfigAction variant", () => {
  const k = PublicKey.unique();
  const k2 = PublicKey.unique();
  const cases: [multisig.generated.ConfigAction, unknown][] = [
    [{ __kind: "AddMember", newMember: { key: k, permissions: { mask: 3 } } }, { kind: "AddMember", key: k.toBase58(), permissions: 3 }],
    [{ __kind: "RemoveMember", oldMember: k }, { kind: "RemoveMember", key: k.toBase58() }],
    [{ __kind: "ChangeThreshold", newThreshold: 2 }, { kind: "ChangeThreshold", threshold: 2 }],
    [{ __kind: "SetTimeLock", newTimeLock: 86_400 }, { kind: "SetTimeLock", seconds: 86_400 }],
    [
      { __kind: "AddSpendingLimit", createKey: k, vaultIndex: 0, mint: k2, amount: 9, period: multisig.generated.Period.Week, members: [k], destinations: [k2] },
      { kind: "AddSpendingLimit", createKey: k.toBase58(), vaultIndex: 0, mint: k2.toBase58(), amount: 9n, period: 2, members: [k.toBase58()], destinations: [k2.toBase58()] },
    ],
    [{ __kind: "RemoveSpendingLimit", spendingLimit: k }, { kind: "RemoveSpendingLimit", spendingLimit: k.toBase58() }],
    [{ __kind: "SetRentCollector", newRentCollector: k }, { kind: "SetRentCollector", rentCollector: k.toBase58() }],
    [{ __kind: "SetRentCollector", newRentCollector: null }, { kind: "SetRentCollector", rentCollector: null }],
  ];
  it.each(cases.map(([a, want]) => [a.__kind, a, want] as const))("%s", (_name, a, want) => {
    expect(plainConfigAction(a)).toEqual(want);
  });
  it("an unknown variant is kept by name", () => {
    expect(plainConfigAction({ __kind: "Future" } as unknown as multisig.generated.ConfigAction)).toEqual({ kind: "Unknown", name: "Future" });
  });
});

// Members create the proposal by importing this export into the Squads app (#152).
describe("the /admin export is a vault transaction for the Squads app, never a member transaction", () => {
  const ms = PublicKey.unique().toBase58();
  const vault = vaultAddress(ms);
  const env = { cluster: "devnet", rpcUrl: "https://api.devnet.solana.com", squadsMultisig: ms, programId: "8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9" } as unknown as ServerEnv;
  const example = JSON.parse(readFileSync(join(__dirname, "../../../governance/intents/examples/set-reserve-config-max-tvl.json"), "utf8"));
  const accounts = example.transaction.instructions[0].accounts as Record<string, string>;
  const setConfig = getSetReserveConfigInstruction(
    {
      admin: createNoopSigner(address(vault)),
      protocol: address(accounts.protocol),
      reserveConfig: address(accounts.reserveConfig),
      state: address(accounts.state),
      treasuryAccount: address(accounts.treasuryAccount),
      paymentsAccount: address(accounts.paymentsAccount),
      instructionsSysvar: address(accounts.instructionsSysvar),
      eventAuthority: address(accounts.eventAuthority),
      program: address(accounts.program),
      params: [{ __kind: "MaxTvl", fields: [5_000_000_000n] }],
    },
    { programAddress: address(env.programId) },
  );

  it("is the base58 legacy message alone (Squads TX Builder import), paid and signed by the vault alone, with no Squads instruction", async () => {
    vi.spyOn(multisig.accounts.Multisig, "fromAccountAddress").mockResolvedValue({ transactionIndex: 3 } as never);
    vi.spyOn(Connection.prototype, "getLatestBlockhash").mockResolvedValue({ blockhash: PublicKey.unique().toBase58(), lastValidBlockHeight: 1 });
    const { tx, index } = await composeVaultExport(env, [setConfig]);
    expect(index).toBe(4n);
    const bytes = Uint8Array.from(getBase58Encoder().encode(tx));
    // Legacy (no version prefix bit), and the bytes are the message alone: it re-serializes to exactly them, with no signature slots.
    expect(bytes[0]! & 0x80).toBe(0);
    const m = Message.from(Buffer.from(bytes));
    expect(Uint8Array.from(m.serialize())).toEqual(bytes);
    expect(m.addressTableLookups).toEqual([]);
    const keys = m.accountKeys.map((k) => k.toBase58());
    expect(keys[0]).toBe(vault);
    expect(m.header.numRequiredSignatures).toBe(1);
    expect(keys.filter((_, i) => m.isAccountSigner(i))).toEqual([vault]);
    expect(m.instructions.map((ix) => keys[ix.programIdIndex])).toEqual([env.programId]);
  });

  it("drafts the intent verify-proposal checks, as the documented example writes it", () => {
    const intent = proposalIntent(env, 4n, "mutav set_reserve_config", [setConfig]);
    expect(intent).toMatchObject({ version: "mutav-proposal-intent/v1", cluster: "devnet", multisig: ms, index: 4, mutavProgramId: env.programId, minTimeLockSecs: 300 });
    expect(intent.transaction).toEqual({ kind: "vault", vaultIndex: 0, ephemeralSigners: 0, instructions: [{ ...example.transaction.instructions[0], remainingAccounts: [] }] });
  });

  it("drafts a token return's ATA create as verify-proposal decodes it", async () => {
    const { createAtaIdempotent } = await import("../server/compose");
    const { TOKEN_PROGRAM_ADDRESS } = await import("@mutav-finance/mutav-protocol-solana");
    const owner = address(PublicKey.unique().toBase58());
    const mint = address(PublicKey.unique().toBase58());
    const ata = await createAtaIdempotent(address(vault), owner, mint, TOKEN_PROGRAM_ADDRESS);
    const [ix] = proposalIntent(env, 4n, "x", [ata, setConfig]).transaction.instructions;
    expect(ix).toMatchObject({ program: "ata", name: "CreateIdempotent", args: {}, remainingAccounts: [] });
    expect(ix!.accounts).toMatchObject({ payer: "$vault", wallet: owner, mint });
  });

  it("refuses a non-MUTAV instruction rather than draft an intent the check would reject", () => {
    expect(() => proposalIntent(env, 4n, "x", [{ programAddress: address("11111111111111111111111111111111"), accounts: [], data: new Uint8Array() }])).toThrow(/only MUTAV instructions and an ATA create/);
  });
});

// /admin never asks a wallet to sign for the admin (#152; founder decision 2026-12-06).
describe("no /admin module reaches the wallet sign hook", () => {
  const root = join(__dirname, "../..");
  const read = (rel: string) => readFileSync(join(root, rel), "utf8");
  // The one exception: WalletSign, which signs non-admin kinds everywhere and admin kinds on localnet only (tested below).
  const adminFiles = [...readdirSync(join(root, "components/admin")).filter((f) => f !== "WalletSign.tsx").map((f) => `components/admin/${f}`), "app/(app)/admin/page.tsx"];
  /** Exported names of a module whose body calls useTx or useWallet. */
  const signers = (rel: string) =>
    read(rel)
      .split(/\n(?=export )/)
      .filter((chunk) => /\buse(Tx|Wallet)\(/.test(chunk))
      .map((chunk) => /^export (?:async )?(?:function|const) (\w+)/.exec(chunk)?.[1])
      .filter((n): n is string => !!n);
  const imports = (src: string) => [...src.matchAll(/import\s+(?:type\s+)?\{([^}]*)\}\s+from\s+"([^"]+)"/g)].map((m) => ({ names: m[1]!.split(",").map((n) => n.trim().split(/\s+as\s+/)[0]!.replace(/^type\s+/, "")).filter(Boolean), from: m[2]! }));
  const file = (from: string) => {
    const base = from.replace(/^@\//, "");
    for (const ext of [".tsx", ".ts"]) {
      try {
        read(base + ext);
        return base + ext;
      } catch {}
    }
    return null;
  };

  it("finds the signing components it guards against", () => {
    expect(signers("components/demo/shared.tsx")).toContain("Action");
  });

  it.each(adminFiles)("%s imports neither the hooks nor a component that calls them", (rel) => {
    const src = read(rel);
    expect(src).not.toMatch(/\buse(Tx|Wallet)\(/);
    for (const { names, from } of imports(src)) {
      expect(from).not.toMatch(/use-tx|WalletProvider/);
      const f = from.startsWith("@/") ? file(from) : null;
      // WalletSign is the guarded exception (below).
      if (!f || f === "components/admin/WalletSign.tsx") continue;
      const bad = signers(f);
      expect(names.filter((n) => bad.includes(n)), `${rel} imports ${from}`).toEqual([]);
    }
  });
});

describe("WalletSign is the only /admin wallet path: non-admin kinds on every cluster, admin kinds on localnet only (Julia 2026-12-10)", () => {
  const root = join(__dirname, "../..");
  const PAUSER = "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T";
  const GUARDIAN = "BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4";
  const reserve = { protocol: { admin: "SysvarRent111111111111111111111111111111111", pauser: PAUSER, guardians: [GUARDIAN, "11111111111111111111111111111111"], pendingPauser: "11111111111111111111111111111111", pendingAdmin: "11111111111111111111111111111111" }, config: { operator: "11111111111111111111111111111111", pendingOperator: "11111111111111111111111111111111" } };
  /** A build of WalletSign for `cluster`, with the wallet `connected` and Action stubbed to a marked button. */
  const build = async (cluster: string, connected: string | null = null) => {
    vi.stubEnv("NEXT_PUBLIC_CLUSTER", cluster);
    vi.resetModules();
    vi.doMock("@/components/WalletProvider", () => ({ useWallet: () => ({ address: connected }) }));
    vi.doMock("@/components/demo/shared", async (orig) => ({
      ...(await orig<object>()),
      useLive: () => ({ reserve }),
      Action: ({ ix, disabled }: { ix: string; disabled?: boolean }) => <button data-ix={ix} disabled={disabled} />,
    }));
    return import("@/components/admin/WalletSign");
  };
  afterEach(() => {
    vi.doUnmock("@/components/WalletProvider");
    vi.doUnmock("@/components/demo/shared");
  });
  /** Every `<WalletSign … ix="…"` and `<AdminAction … label="…"` on /admin, with its kind. */
  const uses = (tag: "WalletSign" | "AdminAction", attr: "ix" | "label") =>
    readdirSync(join(root, "components/admin")).flatMap((f) => [...readFileSync(join(root, "components/admin", f), "utf8").matchAll(new RegExp(`<${tag}\\b[^>]*?\\b${attr}=(?:"(\\w+)"|\\{(?:ixLabel\\()?"(\\w+)")`, "g"))].map((m) => (m[1] ?? m[2]) as TxKind));
  const walletKinds = [...new Set(uses("WalletSign", "ix"))];
  // Some labels name a program instruction (set_config, propose_role), not an app kind.
  const exportKinds = [...new Set(uses("AdminAction", "label"))].filter((k) => k in SIGNER_GROUP);

  it("finds the /admin actions", () => {
    expect(walletKinds).toEqual(expect.arrayContaining(["pause", "revoke_operator", "cancel_cover_adjustment", "veto_admin", "skim", "advance_queue_head"]));
    expect(exportKinds).toEqual(expect.arrayContaining(["unpause", "cancel_pending", "cancel_config_change"]));
  });
  it("no admin-multisig kind is a wallet button, and every exported kind is admin-multisig", () => {
    expect(walletKinds.filter((k) => SIGNER_GROUP[k] === "admin")).toEqual([]);
    expect(exportKinds.filter((k) => SIGNER_GROUP[k] !== "admin")).toEqual([]);
  });
  it("devnet build: a button for every non-admin /admin kind, a note for an admin one", async () => {
    const { WalletSign, LOCAL_SIGNING } = await build("devnet", PAUSER);
    expect(LOCAL_SIGNING).toBe(false);
    for (const ix of walletKinds) {
      const html = renderToStaticMarkup(<WalletSign label="x" ix={ix} request={{ kind: "refresh" }} />);
      expect(html, ix).toContain(`data-ix="${ix}"`);
    }
    const html = renderToStaticMarkup(<WalletSign label="x" ix="unpause" request={{ kind: "unpause" }}><input aria-label="field" /></WalletSign>);
    expect(html).not.toMatch(/<button|<input/);
    expect(text(html)).toMatch(/signed by the admin outside this app/);
  });
  it("devnet build: a role-key button is enabled only for a wallet holding the key", async () => {
    for (const ix of ["pause", "revoke_operator"] as const) {
      const button = async (who: string | null) => {
        const { WalletSign } = await build("devnet", who);
        return renderToStaticMarkup(<WalletSign label="x" ix={ix} request={{ kind: ix }} />);
      };
      // A guardian too (ADR 0044); never the default key of an empty slot.
      for (const who of [PAUSER, GUARDIAN]) expect(await button(who), ix).not.toMatch(/disabled/);
      for (const who of ["Vote111111111111111111111111111111111111111", "11111111111111111111111111111111"]) expect(await button(who), ix).toMatch(/disabled=""[\s\S]*holds none of those keys/);
      expect(await button(null), ix).toMatch(/connect that wallet/);
    }
  });
  it("devnet build: a permissionless button is enabled for any wallet", async () => {
    const { WalletSign } = await build("devnet", null);
    expect(renderToStaticMarkup(<WalletSign label="Skim" ix="skim" request={{ kind: "skim", account: 0 }} />)).not.toMatch(/disabled/);
  });
  it("localnet build: admin kinds get a button too", async () => {
    const { WalletSign, LOCAL_SIGNING } = await build("localnet");
    expect(LOCAL_SIGNING).toBe(true);
    expect(renderToStaticMarkup(<WalletSign label="Unpause" ix="unpause" request={{ kind: "unpause" }} />)).toContain('data-ix="unpause"');
  });
});
