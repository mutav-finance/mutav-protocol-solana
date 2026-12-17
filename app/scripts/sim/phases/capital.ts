/** P3: the deposit and redemption queues, rows 48 to 56. The reserve has no guarantee, so NAV per share stays at 1. */
import { ANY_NAV, assetsFor, getAdvanceQueueHeadInstruction, NAV_SCALE, sharesFor, U64_MAX } from "@mutav-finance/mutav-protocol-solana";
import { topUp } from "../bank";
import type { Sim } from "../engine";
import { CAPITAL_PROVIDERS, freshReserve, reserveParam } from "../reserve";
import type { Actor } from "../run";
import { transferToken } from "../token-ix";

const DEPOSIT_QUEUE = 1;
const REDEEM_QUEUE = 2;
/** Bounds no NAV near 1 is inside. */
const FAR = { min: 2n * NAV_SCALE, max: 3n * NAV_SCALE };

export async function P3(sim: Sim) {
  const { at, caps } = sim.amounts;
  // No stress buffer: the TVL cap is lowered to a few requests below, and the buffer may not exceed it.
  const r = await freshReserve(sim, { caps: { stressBuffer: 0n } });
  const [min, max] = [caps.minRequest as bigint, caps.maxRequest as bigint];
  const one = at(1_500);
  for (const who of CAPITAL_PROVIDERS) if (!sim.isDone("48.12")) await topUp(sim, who, one * 5n, r.mint);
  const outsiderAccount = await topUp(sim, "outsider", 0n, r.mint);
  const state = async () => (await r.view()).state;

  // 48 request_deposit.
  await sim.refused("48.not-allowlisted", "outsider", () => r.requestDeposit("outsider", min), "NotAllowlisted");
  await sim.refused("48.below-the-minimum", "capital", () => r.requestDeposit("capital", min - 1n), "RequestTooSmall");
  await sim.refused("48.above-the-maximum", "capital", () => r.requestDeposit("capital", max + 1n), "RequestTooLarge");
  await sim.refused("48.from-another-account", "capital", () => r.requestDeposit("capital", min, { source: outsiderAccount }), "Unauthorized");
  // 0 and 2 ask for more shares than the price gives; 3 is parked, 4 is cancelled, 5 to 12 fill in one batch.
  const owners: Actor[] = ["capital", "investorA", "investorB", "capital", "investorA", "capital", "investorA", "investorB", "capital", "investorA", "investorB", "capital", "investorA"];
  for (const [seq, who] of owners.entries()) await sim.ok(`48.${seq}`, who, () => r.requestDeposit(who, one, { minSharesOut: seq === 0 || seq === 2 ? one * 2n : 0n }));

  // 50 fulfil_deposits.
  await sim.refused("50.count-0", "admin", () => r.fulfilDeposits(0), "InvalidParameter");
  await sim.refused("50.count-9", "admin", () => r.fulfilDeposits(9), "InvalidParameter");
  await sim.refused("50.price-limit-at-the-head", "admin", () => r.fulfilDeposits(1), "PriceLimitNotMet");
  await sim.ok("49.owner", "capital", () => r.cancelDeposit("capital", "capital", 0n));
  await sim.refused("50.nav-out-of-bounds", "admin", () => r.fulfilDeposits(1, { navBounds: FAR }), "NavOutOfBounds");
  await sim.refused("50.inverted-bounds", "admin", () => r.fulfilDeposits(1, { navBounds: { min: 2n, max: 1n } }), "InvalidParameter");
  await sim.refused("51.pending", "investorA", () => r.claimShares("investorA", 1n), "InvalidRequestStatus");

  // 56 advance_queue_head: over the closed head, then nowhere.
  const advance = (queue: number) => r.withRequests(getAdvanceQueueHeadInstruction({ ...r.a, queue, max: 8 }), queue === REDEEM_QUEUE ? "redeem" : "deposit");
  await sim.refused("56.queue-0", "outsider", () => advance(0), "InvalidParameter");
  await sim.ok("56.deposits", "outsider", () => advance(DEPOSIT_QUEUE));
  await sim.check("56.deposit-head", "the head moved past the closed request and stopped at a live one", async () => (await state()).depositHead === 1n || `head ${(await state()).depositHead}`);

  // 50 the TVL cap: one unit short, then exactly enough. Raising it waits the delay.
  const fits = async (short: bigint) => (await state()).brsBalance + one - short;
  await sim.ok("8.tvl-one-short", "admin", async () => r.set([{ __kind: "MaxTvl", fields: [await fits(1n)] }]));
  await sim.refused("50.tvl-one-over", "admin", () => r.fulfilDeposits(1), "TvlCapExceeded");
  await r.change("tvl-exact", async () => [reserveParam({ __kind: "MaxTvl", fields: [await fits(0n)] })]);
  // 1 fills; 2 stops the batch on its price limit, and nothing is refused.
  await sim.ok("50.exact-cap-then-a-price-limit", "admin", () => r.fulfilDeposits(2));
  await sim.check("50.one-filled", "one request filled and the head waits at the price limit", async () => (await state()).depositHead === 2n || `head ${(await state()).depositHead}`);
  await sim.refused("49.already-filled", "investorA", () => r.cancelDeposit("investorA", "investorA", 1n), "InvalidRequestStatus");
  await r.change("tvl-pilot", () => [reserveParam({ __kind: "MaxTvl", fields: [caps.maxTvl as bigint] })]);

  await sim.ok("49.price-limited-owner", "investorB", () => r.cancelDeposit("investorB", "investorB", 2n));
  await sim.ok("49.protocol-admin-parks", "admin", () => r.cancelDeposit("admin", "capital", 3n));
  await sim.refused("49.parked-twice", "admin", () => r.cancelDeposit("admin", "capital", 3n), "InvalidRequestStatus");
  await sim.ok("49.owner-in-the-middle", "investorA", () => r.cancelDeposit("investorA", "investorA", 4n));
  await sim.ok("50.batch-of-8", "admin", () => r.fulfilDeposits(8, { navBounds: ANY_NAV }));
  await sim.check("50.fifo", "every live request filled, the parked one skipped", async () => (await state()).depositHead === 13n || `head ${(await state()).depositHead}`);
  await sim.ok("49.parked-owner-collects", "capital", () => r.cancelDeposit("capital", "capital", 3n));
  for (const seq of [1, 5, 6, 7, 8, 9, 10, 11, 12]) await sim.ok(`51.${seq}`, owners[seq]!, () => r.claimShares(owners[seq]!, BigInt(seq)));
  await sim.check("50.nav", "NAV per share moved by rounding only, never down", async () => {
    const { navPerShare } = (await r.view()).state;
    return (navPerShare >= NAV_SCALE && navPerShare <= NAV_SCALE + 1_000n) || String(navPerShare);
  });

  // 52 request_redeem.
  const worth = async (assets: bigint) => {
    const v = await r.view();
    return sharesFor(assets, v.state.sharesOutstanding, r.coverage(v).netAssets) + 1n;
  };
  const part = at(1_100);
  await sim.refused("52.below-the-minimum", "investorA", async () => r.requestRedeem("investorA", await worth(min / 2n)), "RequestTooSmall");
  // The outsider was never allowlisted: it holds shares someone sent it, first too few to leave with, then enough.
  if (!sim.isDone("52.exit-below-a-tenth")) await giveShares(sim, r, "investorB", "outsider", await worth(min / 20n));
  await sim.refused("52.exit-below-a-tenth", "outsider", async () => r.requestRedeem("outsider", await r.sharesOf("outsider")), "RequestTooSmall");
  if (!sim.isDone("52.exit-off-the-allowlist")) await giveShares(sim, r, "investorB", "outsider", await worth(min / 2n));
  // Redemption 0: a full exit below the minimum, off the allowlist.
  await sim.ok("52.exit-off-the-allowlist", "outsider", async () => r.requestRedeem("outsider", await r.sharesOf("outsider")));

  // 55, 53, 54 one at a time.
  await sim.refused("55.not-filled", "outsider", () => r.claimAssets("outsider", 0n), "InvalidRequestStatus");
  await sim.refused("54.count-0", "admin", () => r.fulfilRedeems(0), "InvalidParameter");
  await sim.refused("54.count-9", "admin", () => r.fulfilRedeems(9), "InvalidParameter");
  await sim.refused("54.nav-out-of-bounds", "admin", () => r.fulfilRedeems(1, { navBounds: FAR }), "NavOutOfBounds");
  await sim.refused("54.above-max-assets", "admin", () => r.fulfilRedeems(1, { maxAssets: 1n }), "InsufficientFreeCapital");
  await sim.ok("54.first", "admin", () => r.fulfilRedeems(1));
  await sim.refused("53.already-filled", "outsider", () => r.cancelRedeem("outsider", "outsider", 0n), "InvalidRequestStatus");
  await sim.ok("55.first", "outsider", () => r.claimAssets("outsider", 0n));

  // 1 asks for more than the price gives, 2 is parked, 3 to 10 fill in one batch.
  const holders: Actor[] = ["capital", "investorA", "investorA", "capital", "investorA", "investorB", "capital", "investorA", "investorB", "capital", "investorA"];
  for (const [i, who] of holders.slice(1).entries()) {
    const seq = i + 1;
    await sim.ok(`52.${seq}`, who, async () => r.requestRedeem(who, await worth(seq > 2 ? part : min), { minAssetsOut: seq === 1 ? U64_MAX : 0n }));
  }
  await sim.refused("54.price-limit-at-the-head", "admin", () => r.fulfilRedeems(1), "PriceLimitNotMet");
  await sim.refused("54.strict-order", "admin", () => r.fulfilRedeems(1, { seqs: [3n] }), "QueueOrderViolation");
  await sim.ok("53.owner", "investorA", () => r.cancelRedeem("investorA", "investorA", 1n));
  await sim.ok("53.protocol-admin-parks", "admin", () => r.cancelRedeem("admin", "investorA", 2n));
  await sim.refused("53.parked-twice", "admin", () => r.cancelRedeem("admin", "investorA", 2n), "InvalidRequestStatus");
  await sim.ok("56.redemptions", "outsider", () => advance(REDEEM_QUEUE));
  await sim.check("56.redeem-head", "the head moved past the closed and the parked request", async () => (await state()).redeemHead === 3n || `head ${(await state()).redeemHead}`);
  await sim.ok("54.batch-of-8", "admin", () => r.fulfilRedeems(8));
  for (let seq = 3; seq <= 10; seq++) await sim.ok(`55.${seq}`, holders[seq]!, () => r.claimAssets(holders[seq]!, BigInt(seq)));
  await sim.ok("53.parked-owner-collects", "investorA", () => r.cancelRedeem("investorA", "investorA", 2n));

  // 13 an owner taken off the allowlist cannot deposit with the old proof, and can still leave.
  await sim.ok("13.without-investor-a", "admin", () => r.setAllowlist(["capital", "investorB"]));
  await sim.refused("48.old-proof", "investorA", () => r.requestDeposit("investorA", min), "NotAllowlisted");
  await sim.ok("52.removed-owner-leaves", "investorA", async () => r.requestRedeem("investorA", await r.sharesOf("investorA")));
  await sim.ok("54.removed-owner", "admin", () => r.fulfilRedeems(1));
  await sim.ok("55.removed-owner", "investorA", () => r.claimAssets("investorA", 11n));

  // Last, because both only loosen back through the delay: the request maximum and the deposit stop.
  await sim.ok("8.max-request-at-the-minimum", "admin", () => r.set([{ __kind: "MaxRequest", fields: [min] }]));
  await sim.refused("52.above-the-maximum", "capital", async () => r.requestRedeem("capital", await largestHolding(r, min)), "RequestTooLarge");
  await sim.ok("8.deposit-stop", "admin", () => r.set([{ __kind: "DisabledOps", fields: [1] }]));
  await sim.refused("48.deposits-stopped", "capital", () => r.requestDeposit("capital", min, { listed: ["capital", "investorB"] }), "DepositsStopped");
  await sim.refused("50.deposits-stopped", "admin", () => r.fulfilDeposits(1), "DepositsStopped");
  await r.exitChecks([]);
  await r.windDown([]);
}

type R = Awaited<ReturnType<typeof freshReserve>>;

/** Tops `to` up to `shares`, from another holder: a plain share transfer, outside the program. */
async function giveShares(sim: Sim, r: R, from: Actor, to: Actor, shares: bigint) {
  const account = await topUp(sim, to, 0n, r.a.shareMint);
  const has = await r.sharesOf(to);
  if (has < shares) await sim.act(`${from} sends ${to} shares`, from, transferToken(await r.shareAccount(from), r.a.shareMint, account, sim.keys[from], shares - has));
}

/** Shares of `capital` worth more than `limit`: all it holds. Throws when it holds too little to test the edge. */
async function largestHolding(r: R, limit: bigint) {
  const shares = await r.sharesOf("capital");
  const v = await r.view();
  if (assetsFor(shares, v.state.sharesOutstanding, r.coverage(v).netAssets) <= limit) throw new Error(`capital's ${shares} shares are worth at most the request maximum ${limit}: nothing to refuse`);
  return shares;
}
