// The graph uses the whole plan. A single phase starts at its own boundary,
// so dependencies in earlier phases do not inflate its internal paths.
function schedule(nodes, phases, weight = t => t.minutes) {
  const waves = new Map(), costs = new Map(), chains = new Map();
  let end = 0, peak = 0;
  for (const t of nodes.slice().sort((a,b) => a.phase - b.phase || a.id - b.id)) {
    const deps = phases[t.phase - 1].barrier ?
      nodes.filter(p => p.phase < t.phase || t.deps.includes(p.id)).map(p => p.id) :
      t.deps.filter(id => costs.has(id));
    const wave = 1 + Math.max(0, ...deps.map(n => waves.get(n)));
    waves.set(t.id, wave);
    peak = Math.max(peak, wave);
    const prev = deps.reduce((best,n) => !best || costs.get(n) > costs.get(best) ? n : best, 0);
    const cost = weight(t) + (costs.get(prev) || 0);
    costs.set(t.id, cost);
    chains.set(t.id, [...(chains.get(prev) || []), t.id]);
    if (!end || cost > costs.get(end)) end = t.id;
  }
  return {waves, peak, duration: costs.get(end) || 0, chain: chains.get(end) || []};
}

function phaseProfile(tasks, phases, number, roles) {
  const nodes = tasks.filter(t => t.phase === number);
  const planned = schedule(nodes, phases);
  const valid = n => Number.isSafeInteger(n) && n >= 0;
  const sum = spans => spans.length ? spans.reduce((s,v) => s + v.seconds,0) : null;
  const spans = [], finished = new Map();
  for (const t of nodes) {
    const runs = t.timing?.spans ?? [];
    for (const s of runs) spans.push({...s, task:t.id, earlier:s.attempt < t.attempt});
    if (t.state === "Accepted" && !t.timing?.incomplete &&
        runs.every(s => valid(s.seconds)) && runs.some(s => s.kind === "work")) {
      finished.set(t.id, {work:sum(runs.filter(s => s.kind === "work")), all:sum(runs)});
    }
  }
  const workOnPath = planned.chain.length && planned.chain.every(n => finished.has(n)) ?
    planned.chain.reduce((s,n) => s + finished.get(n).work,0) : null;
  const measured = nodes.length && finished.size === nodes.length ?
    schedule(nodes, phases, t => finished.get(t.id).all) : null;
  const recorded = spans.filter(s => valid(s.seconds));
  const checks = recorded.filter(s => s.slot && s.kind !== "work");
  const longestCheck = checks.reduce((best,s) => !best || s.seconds > best.seconds ? s : best, null);
  const rework = sum(recorded.filter(s => s.kind === "work" && s.earlier));
  const gates = sum(recorded.filter(s => !s.slot));

  // Merge intervals across slots before counting any gap. A phase with
  // unfinished stages has no final window or reliable uncovered duration.
  let window = null, gaps = null;
  if (measured && recorded.every(s => valid(s.offset) && valid(s.offset + s.seconds))) {
    window = gaps = 0;
    for (const s of recorded.sort((a,b) => a.offset - b.offset)) {
      gaps += Math.max(0,s.offset - window);
      window = Math.max(window,s.offset + s.seconds);
    }
  }
  const owners = nodes.some(t => t.owner === null) ? [...roles, null] : roles;
  const members = owners.map((name,i) => {
    const assigned = nodes.filter(t => t.owner === name);
    const runs = spans.filter(s => s.slot === i + 1);
    const ended = recorded.filter(s => s.slot === i + 1);
    return {name:name ?? "Unassigned", runs, estimate:assigned.reduce((n,t) => n + t.minutes,0),
      work:sum(ended.filter(s => s.kind === "work")), checks:sum(ended.filter(s => s.kind !== "work"))};
  });
  return {planned, workOnPath, measured, window, gaps, rework, gates, longestCheck, members,
    gateRuns:spans.filter(s => !s.slot), total:nodes.length, accepted:nodes.filter(t => t.state === "Accepted").length};
}
