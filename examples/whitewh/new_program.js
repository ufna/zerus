// Input has already passed the editor's complete whitewh.team/1 validation.
function extendedMessages(plan) {
  const encoder = new TextEncoder();
  return plan.phases.some(p => p.tasks.some(job =>
    Object.hasOwn(job, "details") || encoder.encode(job.text + job.criteria).length > 108));
}

// The operator's choice is separate from the inert plan, even on import.
function validDesktopKey(key) {
  return typeof key === "string" && /^[a-z](?:[a-z0-9-]{0,22}[a-z0-9])?$/.test(key);
}

function validOperationLimit(limit) {
  return Number.isInteger(limit) && limit >= 128 && limit <= 1024;
}

function makeTeamProgram(plan, findings = false, desktopKey = "", operations = 128) {
  if (typeof findings !== "boolean") throw new Error("findings");
  if (!validOperationLimit(operations) || onePass(plan).operations > operations) throw new Error("operations");
  const slots = plan.members.length;
  if (!Number.isInteger(slots) || slots < 3 || slots > 16) throw new Error("slots");
  let source = new TextDecoder("utf-8", {fatal:true}).decode(
    Uint8Array.from(atob("__WHITEWH_SOURCE__"), c => c.charCodeAt(0)));
  const sorted = (_, v) => v && typeof v === "object" && !Array.isArray(v)
    ? Object.fromEntries(Object.keys(v).sort().map(key => [key, v[key]])) : v;
  const ascii = JSON.stringify(plan, sorted).replace(/[\x7f-\uffff]/g,
    c => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));
  // Match configure.py exactly. A callback preserves literal $&, $' and $-backtick.
  function replace(marker, value) {
    if (source.split(marker).length !== 2) throw new Error("template");
    source = source.replace(marker, () => value);
  }
  let extra = findings || extendedMessages(plan) ? ',"maxTextBytes":"1024"' : "";
  if (findings) {
    extra += ',"resultTextBytes":"384"';
    replace("\nRESULT_TEXT_BYTES = 0\n", "\nRESULT_TEXT_BYTES = 384\n");
  }
  if (operations > 128) {
    extra += ',"operationLimit":"' + operations + '"';
    replace("\nSOURCE_LIMIT = None\n", "\nSOURCE_LIMIT = " + operations + "\n");
  }
  replace('"targets":"4"', '"targets":"' + slots + '"' + extra);
  if (desktopKey !== "") {
    if (!validDesktopKey(desktopKey)) throw new Error("desktop key");
    replace('"id":"whitewh.teams","name":"WhiteWh Teams"',
            '"id":"whitewh.teams-' + desktopKey + '","name":"WhiteWh Teams / ' + desktopKey + '"');
  }
  replace("\nTARGET_COUNT = 4\n", "\nTARGET_COUNT = " + slots + "\n");
  replace("\nPLAN = None\n", "\nPLAN = json.loads(" + JSON.stringify(ascii) + ")\n");
  const bytes = new TextEncoder().encode(source);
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
