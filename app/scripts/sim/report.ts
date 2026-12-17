/**
 * A run as one self-contained HTML file: no script, style, font or image from
 * elsewhere, so it opens from anywhere. Built from the run's own log and state,
 * which hold no key and no RPC URL.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { MATRIX, NEEDS_THE_SOAK, NO_SUCCESSFUL_STEP, type InstructionName } from "./matrix";
import type { LogLine, Run } from "./run";

const esc = (s: unknown) => String(s).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const n = (x: number) => x.toLocaleString("en-US");
const words = (name: string) => name.replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase();
const clock = (ts: string) => ts.slice(0, 19).replace("T", " ");
const span = (ms: number) => (ms < 60_000 ? `${Math.round(ms / 1000)} s` : ms < 3_600_000 ? `${Math.round(ms / 60_000)} min` : `${(ms / 3_600_000).toFixed(1)} h`);

type Tone = "good" | "bad" | "wait" | "none";
const badge = (tone: Tone, text: string) => `<span class="badge ${tone}">${{ good: "✓", bad: "✕", wait: "…", none: "–" }[tone]} ${esc(text)}</span>`;

/** The last result of each step. A step that failed, was fixed and passed later counts as passed; the log keeps every attempt. */
export function latest(log: readonly LogLine[]): { lines: LogLine[]; fixed: number } {
  const last = new Map<string, LogLine>();
  const failed = new Set<string>();
  for (const l of log) {
    const k = `${l.phase}/${l.step}`;
    if (!l.pass) failed.add(k);
    last.set(k, l);
  }
  return { lines: [...last.values()], fixed: [...failed].filter((k) => last.get(k)!.pass).length };
}

type Phases = readonly (readonly [name: string, title: string, ...rest: unknown[]])[];

export function renderReport(run: Pick<Run, "config" | "state" | "readLog">, phases: Phases, madeAt = new Date()): string {
  const { config, state } = run;
  const log = run.readLog();
  const { lines, fixed } = latest(log);
  const findings = lines.filter((l) => !l.pass);
  const names = (l: LogLine) => l.ix.split("+").filter((x): x is InstructionName => x in MATRIX);
  const landed = new Set(lines.filter((l) => l.pass && l.expect === "ok" && l.sig).flatMap(names));
  const all = Object.keys(MATRIX) as InstructionName[];
  const refusals = lines.filter((l) => l.pass && l.expect !== "ok" && l.expect !== "true");
  const closed = phases.filter(([p]) => state.phases[p] === "done").length;
  const missing = all.filter((i) => !landed.has(i) && !(i in NO_SUCCESSFUL_STEP) && !(config.cluster === "localnet" && NEEDS_THE_SOAK.includes(i)));
  const complete = closed === phases.length && !missing.length;
  const [verdict, tone, why]: [string, Tone, string] = findings.length
    ? ["FINDINGS", "bad", `${n(findings.length)} check${findings.length > 1 ? "s" : ""} did not give the expected result.`]
    : complete
      ? ["PASS", "good", "Every phase finished and every check gave the expected result."]
      : ["NOT FINISHED", "wait", `No open failure, but ${closed} of ${phases.length} phases are done.`];

  const hashes = [...new Set(log.map((l) => l.exeHash))];
  const commits = [...new Set(log.map((l) => l.commit.slice(0, 8)))];
  const [from, to] = [log[0]?.ts, log.at(-1)?.ts];
  const tile = (label: string, value: string, note: string) => `<div class="tile"><h3>${label}</h3><p class="value">${value}</p><p class="note">${note}</p></div>`;

  const phaseRows = phases.map(([p, title]) => {
    const own = lines.filter((l) => l.phase === p);
    const bad = own.filter((l) => !l.pass).length;
    const s = state.phases[p];
    const status = bad ? badge("bad", `${bad} finding${bad > 1 ? "s" : ""}`) : s === "done" ? badge("good", "done") : s ? badge("wait", "not finished") : badge("none", "not run");
    const times = log.filter((l) => l.phase === p).map((l) => Date.parse(l.ts));
    const took = times.length ? span(Math.max(...times) - Math.min(...times)) : "–";
    const bar = own.length ? `<span class="bar" role="img" aria-label="${own.length - bad} of ${own.length} passed"><i style="width:${((own.length - bad) / own.length) * 100}%"></i></span>` : "";
    return `<tr><th scope="row">${esc(p)}</th><td>${esc(title)}</td><td>${status}</td><td class="num">${own.length ? `${n(own.length - bad)} / ${n(own.length)}` : "–"}</td><td class="barcell">${bar}</td><td class="num">${took}</td></tr>`;
  });

  const ixRows = all.map((i) => {
    const own = lines.filter((l) => names(l).includes(i));
    const bad = own.filter((l) => !l.pass).length;
    const reason = NO_SUCCESSFUL_STEP[i] ?? (config.cluster === "localnet" && NEEDS_THE_SOAK.includes(i) ? "needs 24 real hours: devnet only" : "");
    const status = bad ? badge("bad", "finding") : landed.has(i) ? badge("good", "ran") : reason ? badge("none", "refusals only") : badge("wait", "not yet");
    const wrong = own.filter((l) => l.pass && /\.signer-/.test(l.step)).length;
    const other = own.filter((l) => l.pass && l.expect !== "ok" && !/\.signer-/.test(l.step)).length;
    const cu = Math.max(0, ...own.filter((l) => l.expect === "ok" && l.pass && names(l).length === 1).map((l) => l.cu ?? 0));
    return `<tr><td class="num dim">${MATRIX[i].row}</td><th scope="row">${esc(words(i))}${reason ? `<small>${esc(reason)}</small>` : ""}</th><td>${status}</td><td class="num">${own.filter((l) => l.pass && l.expect === "ok").length}</td><td class="num">${other}</td><td class="num">${wrong}</td><td class="num">${cu ? n(cu) : "–"}</td></tr>`;
  });

  const findingRows = findings.map((l) => `<tr><td>${esc(l.phase)}</td><th scope="row">${esc(l.step)}</th><td>${esc(l.ix)}</td><td>${esc(l.signerRole)}</td><td>${esc(l.expect)}</td><td>${esc(l.got)}</td></tr>`);
  const checkRows = lines.map(
    (l) => `<tr data-phase="${esc(l.phase)}" data-ok="${l.pass ? 1 : 0}"><td>${esc(l.phase)}</td><th scope="row">${esc(l.step)}</th><td>${esc(l.ix)}</td><td>${esc(l.signerRole)}</td><td>${esc(l.expect)}</td><td>${l.pass ? badge("good", "passed") : badge("bad", l.got)}</td></tr>`,
  );
  const timers = Object.values(state.timers).sort((a, b) => a.due - b.due);

  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Simulation ${esc(config.name)}: ${verdict}</title>
<style>
:root{--bg:#F7F6F3;--card:#fff;--line:#D9D7D2;--ink:#1A1A1A;--ink2:#6B6860;--good:#1E7A4C;--bad:#B93636;--wait:#8A5A00;--fill:#3DAB72;color-scheme:light}
@media(prefers-color-scheme:dark){:root{--bg:#0E0F11;--card:#16181C;--line:#2A2D33;--ink:#F0F0EE;--ink2:#A0A5AE;--good:#3DAB72;--bad:#E57373;--wait:#E8A020;color-scheme:dark}}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--ink);font:15px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif}
main{max-width:1120px;margin:0 auto;padding:40px 24px 64px}h1{font-size:30px;line-height:1.2;margin:0 0 4px}h2{font-size:20px;margin:48px 0 4px}h3{font-size:13px;font-weight:500;color:var(--ink2);margin:0}
p{margin:0 0 12px}.dim,.lead,small{color:var(--ink2)}small{display:block;font-weight:400}
.verdict{border:1px solid var(--line);border-left:6px solid var(--${tone === "good" ? "good" : tone === "bad" ? "bad" : "wait"});background:var(--card);padding:20px 24px;margin:24px 0}.verdict strong{font-size:24px;display:block}.verdict p{margin:0}
.tiles{display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:12px}.tile{background:var(--card);border:1px solid var(--line);padding:16px}.value{font-size:30px;font-weight:600;line-height:1.2;margin:6px 0 2px}.note{font-size:13px;color:var(--ink2);margin:0}
.scroll{overflow-x:auto;border:1px solid var(--line);background:var(--card)}table{border-collapse:collapse;width:100%;font-size:14px}th,td{text-align:left;padding:8px 12px;border-bottom:1px solid var(--line);vertical-align:top}tbody tr:last-child>*{border-bottom:0}thead th{font-size:12px;font-weight:500;color:var(--ink2);white-space:nowrap}tbody th{font-weight:500}.num{text-align:right;font-variant-numeric:tabular-nums;white-space:nowrap}
.badge{font-size:13px;font-weight:600}.badge.good{color:var(--good)}.badge.bad{color:var(--bad)}.badge.wait{color:var(--wait)}.badge.none{color:var(--ink2)}
.barcell{min-width:120px;vertical-align:middle}.bar{display:block;height:8px;background:var(--bad)}.bar i{display:block;height:100%;background:var(--fill);border-right:2px solid var(--card)}.bar i[style="width:100%"]{border:0}
dl{display:grid;grid-template-columns:max-content 1fr;gap:4px 20px;font-size:14px;margin:0}dt{color:var(--ink2)}dd{margin:0;overflow-wrap:anywhere}
.filters{display:flex;flex-wrap:wrap;gap:12px;margin:0 0 12px}.filters label{font-size:13px;color:var(--ink2)}select,input{display:block;font:inherit;color:var(--ink);background:var(--card);border:1px solid var(--ink2);padding:6px 8px;min-width:170px}
.tall{max-height:560px;overflow:auto}.tall thead th{position:sticky;top:0;background:var(--card)}
@media print{.tall{max-height:none}.filters{display:none}}
</style></head><body><main>
<h1>MUTAV program simulation: ${esc(config.name)}</h1>
<p class="lead">${config.cluster === "localnet" ? "Rehearsal on a local validator, with throwaway keys and stand-in tokens" : "Run on Solana devnet, with a throwaway program and throwaway keys"}. Amounts are 1/${esc(config.scale)} of the pilot figures.</p>
<div class="verdict"><strong class="badge ${tone}">${verdict}</strong><p>${esc(why)}${fixed ? ` ${n(fixed)} earlier failure${fixed > 1 ? "s" : ""} passed when run again.` : ""}</p></div>
<section class="tiles">
${tile("Checks passed", `${n(lines.length - findings.length)} of ${n(lines.length)}`, "last result of each check")}
${tile("Phases done", `${closed} of ${phases.length}`, "see the table below")}
${tile("Instructions that ran", `${landed.size} of ${all.length}`, "succeeded in a real transaction")}
${tile("Refusals confirmed", n(refusals.length), `${new Set(refusals.map((l) => l.expect)).size} different error names`)}
</section>
${findings.length ? `<h2>Findings</h2><p class="dim">A finding can be a problem in the program or a mistake in the test script. Each one needs a look.</p><div class="scroll"><table><thead><tr><th>Phase</th><th>Check</th><th>Instruction</th><th>Signer</th><th>Expected</th><th>Got</th></tr></thead><tbody>${findingRows.join("")}</tbody></table></div>` : ""}
<h2>Phases</h2><p class="dim">Time includes waiting for the program's real delays.</p>
<div class="scroll"><table><thead><tr><th>Phase</th><th>What it covers</th><th>Status</th><th class="num">Passed</th><th>Share passed</th><th class="num">Time</th></tr></thead><tbody>${phaseRows.join("")}</tbody></table></div>
<h2>Instructions</h2><p class="dim">All ${all.length} instructions of the program. Compute units are the highest measured when the instruction ran without another MUTAV one; a transaction may use 1,400,000.</p>
<div class="scroll tall" tabindex="0"><table><thead><tr><th class="num">#</th><th>Instruction</th><th>Status</th><th class="num">Successes</th><th class="num">Refusals</th><th class="num">Wrong signers refused</th><th class="num">Compute units</th></tr></thead><tbody>${ixRows.join("")}</tbody></table></div>
${timers.length ? `<h2>Timers</h2><p class="dim">${config.cluster === "localnet" ? "Started, but a local validator does not run long enough to reach them." : "Real waits, checked in phase P11."}</p><div class="scroll"><table><thead><tr><th>Due (UTC)</th><th>What</th></tr></thead><tbody>${timers.map((t) => `<tr><td>${clock(new Date(t.due * 1000).toISOString())}</td><td>${esc(t.what)}</td></tr>`).join("")}</tbody></table></div>` : ""}
<h2>Every check</h2>
<div class="filters"><label>Phase<select id="p"><option value="">All</option>${phases.map(([p]) => `<option>${esc(p)}</option>`).join("")}</select></label><label>Result<select id="r"><option value="">All</option><option value="1">Passed</option><option value="0">Findings</option></select></label><label>Search<input id="q" type="search" placeholder="instruction, check, error"></label></div>
<p class="dim" id="count" aria-live="polite">${n(lines.length)} checks</p>
<div class="scroll tall" tabindex="0"><table><thead><tr><th>Phase</th><th>Check</th><th>Instruction</th><th>Signer</th><th>Expected</th><th>Result</th></tr></thead><tbody id="checks">${checkRows.join("")}</tbody></table></div>
<h2>What this run does not show</h2>
<ul class="dim"><li>An unapproved claim payment after the 60-day cooldown.</li><li>Closing old records to recover their rent, which waits at least 30 days.</li><li>The default build's 24-hour and 48-hour delays: this build shortens them to 60 seconds.</li>${config.cluster === "localnet" ? "<li>Delays of a day or more, real BRS, and real multisig signing. The devnet run covers these.</li>" : ""}</ul>
<p class="dim">The automated test suite covers the first three with a clock it can move.</p>
<h2>About this run</h2>
<dl><dt>Cluster</dt><dd>${esc(config.cluster)}</dd><dt>Program</dt><dd>${esc(config.programId)}</dd><dt>Executable hash</dt><dd>${esc(hashes.join(", ") || "–")}</dd><dt>Commit</dt><dd>${esc(commits.join(", ") || "–")}</dd><dt>First and last check</dt><dd>${from && to ? `${clock(from)} to ${clock(to)} UTC` : "–"}</dd><dt>Report made</dt><dd>${clock(madeAt.toISOString())} UTC</dd></dl>
</main><script>
(()=>{const $=i=>document.getElementById(i),rows=[...$("checks").rows],f=()=>{const p=$("p").value,r=$("r").value,q=$("q").value.trim().toLowerCase();let c=0;for(const t of rows){const s=(!p||t.dataset.phase===p)&&(!r||t.dataset.ok===r)&&(!q||t.textContent.toLowerCase().includes(q));t.hidden=!s;c+=s}$("count").textContent=c.toLocaleString("en-US")+" checks"};for(const i of["p","r","q"])$(i).addEventListener("input",f)})()
</script></body></html>
`;
}

/** Writes `report.html` in the run's folder, over the previous one, and returns its path. */
export function writeReport(run: Run, phases: Phases): string {
  const path = join(run.dir, "report.html");
  writeFileSync(path, renderReport(run, phases), { mode: 0o600 });
  return path;
}
