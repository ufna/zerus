// All state comes from the same private export. Selecting a build cannot dispatch it.
function checks(area) {
  const data = plan.measurements;
  area.replaceChildren();
  if (!data?.items.length) {
    const empty = element(area,"div",undefined,"check-empty");
    element(empty,"h2",data ? "No measured builds yet" : "Builds were left out of this export");
    element(empty,"p",data ? "Measured builds appear here after the operator reserves a run. Session verdicts are in the task history."
      : "Include test results and budgets by exporting with the --measurements option.");
    return;
  }
  const duration = ms => ms == null ? "—" : ms < 1000 ? ms+" ms" : (ms/1000).toFixed(2)+" s";
  const label = s => s.replaceAll("_"," ").replace(/^./, c => c.toUpperCase());
  const mode = {worker:"Separate worker",local:"Local run",build_reuse:"Reused build",verdict_reuse:"Reused verdict"};
  const failed = b => b.verdict !== "pass" || b.status !== "applied";
  const repeated = b => b.steps.some(s => s.attempts.length > 1);
  const list = element(area,"div",undefined,"checks-list");
  const tools = element(list,"div",undefined,"checks-tools");
  const heading = element(tools,"div");
  element(heading,"h2","Measured builds");
  element(heading,"p",data.truncated ? "Latest 64 requests" : "Newest first");
  const filter = element(tools,"select");
  filter.setAttribute("aria-label","Filter builds");
  const filters = [
    ["All", () => true], ["Needs attention",failed], ["Test retries",repeated],
    ["Reused",b => b.verdict !== null && (b.mode.endsWith("_reuse") || b.reusedObjects > 0)], ["Separate worker",b => b.mode === "worker"]
  ];
  for (const [title,match] of filters) {
    const n = data.items.filter(match).length;
    const option = element(filter,"option",title+" ("+n+")");
    option.disabled = !n;
  }
  const results = element(list,"div");

  function row(parent,step) {
    const block = element(parent,"div",undefined,"checks-step");
    const title = element(block,"div");
    element(title,"strong",step.name);
    const text = step.state === "flaky" ? "Passed on retry, still blocked" : label(step.state);
    element(title,"span",text,"step-outcome");
    block.dataset.state = step.state;
    const right = element(block,"div",undefined,"step-time");
    element(right,"strong",step.state === "reused" ? "Cached" : duration(step.durationMs));
    element(right,"span","Limit "+step.seconds+" s / "+step.memoryMiB+" MiB");
    if (step.attempts.length > 1) {
      const tries = element(block,"ol");
      for (const a of step.attempts) {
        const code = a.exit == null ? "" : " / exit "+a.exit;
        element(tries,"li",label(a.state)+" / "+duration(a.durationMs)+code);
      }
    }
  }
  function draw() {
    results.replaceChildren();
    const shown = data.items.filter(filters[filter.selectedIndex][1]);
    for (const [index,b] of shown.entries()) {
      const earlier = b.generation !== plan.generation;
      const task = !earlier && originals.find(t => t.id === b.task);
      const item = element(results,"details",undefined,"checks-item");
      item.open = !index;
      if (task) {
        if (!index) select(task.id);
        item.ontoggle = () => {
          if (item.open && item.isConnected && pressed("checks")) select(task.id);
        };
      }
      const summary = element(item,"summary");
      const heading = element(summary,"div");
      element(heading,"strong","#"+b.task+" / Attempt "+b.attempt+(task ? "  "+task.title : ""));
      element(heading,"span",[
        earlier ? "Earlier activation" : "",b.verdict === null ? "Requested" : mode[b.mode],
        b.recheck ? "Full recheck" : b.full ? "Full" : "Affected",
        b.measuredAt ? new Date(b.measuredAt*1000).toISOString().slice(0,16).replace("T"," ")+" UTC" : ""
      ].filter(Boolean).join(" / "));
      const tag = element(summary,"div",undefined,"checks-result");
      const result = b.verdict === "pass" ? "Passed" : b.verdict === "fail" ? "Failed" : "No verdict";
      element(tag,"strong",result);
      element(tag,"span",b.status === "applied" ? "Result recorded" : "Delivery "+label(b.status).toLowerCase());
      tag.dataset.tone = failed(b) ? "inspect" : "pass";
      const body = element(item,"div",undefined,"checks-body");
      for (const step of b.steps) row(body,step);
      const note = element(body,"div",undefined,"checks-note");
      if (b.objectCount) element(note,"span",b.reusedObjects == null ?
        "No completed link recorded." :
        "Reused "+b.reusedObjects+" of "+b.objectCount+" objects. Linked again.");
      if (b.resourceWaitMs != null) element(note,"span","Queue wait "+duration(b.resourceWaitMs));
      if (b.mode === "verdict_reuse" && b.verdict !== null) element(note,"span","Cached verdict. No new test run.");
      if (b.status !== "applied") element(note,"span","No confirmation that the team applied this result.");
      if (task) button(note,"Show task #"+task.id,() => {
        select(task.id);
        $("inspector").scrollIntoView({block:"nearest"});
      });
      const ref = element(body,"details",undefined,"checks-id");
      element(ref,"summary","Request identity");
      element(ref,"p","Activation "+b.generation);
      element(ref,"code",b.admissionSha256);
    }
  }
  filter.onchange = draw;
  draw();
  element(list,"p","Results describe individual measurements. Task acceptance is recorded separately in the plan.","checks-caption");
}
