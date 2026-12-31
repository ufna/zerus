// Input has already passed the editor's complete whitewh.team/1 validation.
// The only configurable source lines are the two slot counts and the inert
// string consumed by json.loads. Keep this byte-identical to configure.py.
function makeTeamProgram(plan) {
  const slots = plan.members.length;
  if (!Number.isInteger(slots) || slots < 3 || slots > 16) throw new Error("slots");
  const source = new TextDecoder("utf-8", {fatal:true}).decode(
    Uint8Array.from(atob("__WHITEWH_SOURCE__"), c => c.charCodeAt(0)));
  const sorted = (_, v) => v && typeof v === "object" && !Array.isArray(v)
    ? Object.fromEntries(Object.keys(v).sort().map(key => [key, v[key]])) : v;
  const ascii = JSON.stringify(plan, sorted).replace(/[\x7f-\uffff]/g,
    c => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));
  // Replacement callbacks keep literal $&, $' and $-backtick in task text.
  const program = source.replace('"targets":"4"', () => '"targets":"' + slots + '"')
    .replace("\nTARGET_COUNT = 4\n", () => "\nTARGET_COUNT = " + slots + "\n")
    .replace("\nPLAN = None\n", () => "\nPLAN = json.loads(" + JSON.stringify(ascii) + ")\n");
  if (!program.includes("\nPLAN = json.loads(")) throw new Error("template");
  const bytes = new TextEncoder().encode(program);
  if (bytes.length > 524288) throw new Error("program");
  return bytes;
}

function onePass(plan) {
  const slots = plan.members.length;
  const used = new Set();
  let sends = 0;
  for (const phase of plan.phases) for (const {owner, pipeline} of phase.tasks) {
    const tester = slots === 3 ? slots : 2 + ((owner - 1) % (slots - 2));
    const checks = {docs:[slots], code:[slots, tester, 1], check:[1], none:[],
                    solo:[owner], desktop:[slots, 1], release:[slots, 1]};
    for (const slot of [owner, ...checks[pipeline]]) {
      used.add(slot);
      sends++;
    }
  }
  return {starts:used.size, sends, operations:used.size + sends};
}
