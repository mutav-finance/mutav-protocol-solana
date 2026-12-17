/** The phases in the order a run takes them. P11 starts its timers right after P1 and is checked near the end. */
import type { Sim } from "../engine";
import { P3 } from "./capital";
import { P6, P7 } from "./claims";
import { P12 } from "./close";
import { P4 } from "./guarantees";
import { P8 } from "./incidents";
import { P5, PF } from "./money";
import { P1, P2 } from "./setup";
import { P9 } from "./slot";
import { P11, P11start } from "./soak";
import { P10 } from "./squads";

export const PHASES: [name: string, title: string, run: (sim: Sim) => Promise<void>][] = [
  ["P1", "deploy checks, protocol, products, reserve 0", P1],
  ["P11-start", "start the 24 h, 30 h, next-day and 72 h timers", P11start],
  ["P2", "every parameter, config changes, products", P2],
  ["P3", "deposits and redemptions", P3],
  ["P4", "guarantees and the coverage gate", P4],
  ["P5", "fees, income, unsolicited money", P5],
  ["P6", "claims", P6],
  ["P7", "stress: halts and an underwater reserve", P7],
  ["P8", "pause, handovers, guardians, destinations", P8],
  ["P9", "the external slot", P9],
  ["PF", "frozen accounts, on a mint the runner owns", PF],
  ["P10", "Squads: checked here, signed by the multisig members", P10],
  ["P11", "the timers that are due", P11],
  ["P12", "reclaim refusals and the last replay", P12],
];
