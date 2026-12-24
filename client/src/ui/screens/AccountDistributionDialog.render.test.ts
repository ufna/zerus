// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { render } from "solid-js/web";
import { createComponent } from "solid-js";
import { accountDistribution, type DistributionPrompt } from "../../store/accountDistribution";
import AccountDistributionDialog from "./AccountDistributionDialog";

afterEach(() => {
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

function open(keyCopy: boolean) {
  const prompt: DistributionPrompt = {
    origin: document.createElement("button"), handle: "plan", provider: "claude", label: "Gateway",
    key_copy: keyCopy, sources: keyCopy ? [{ key: "source", label: "Desktop / Gateway" }] : [],
    machines: [{ key: "laptop", machine: "Laptop", platform: "macos", version: "1",
      blocked: null, present: false, saved: false }],
  };
  const host = document.createElement("div");
  document.body.appendChild(host);
  const start = vi.spyOn(accountDistribution, "start").mockResolvedValue(undefined);
  const dispose = render(() => createComponent(AccountDistributionDialog, { prompt }), host);
  const primary = () => host.querySelector<HTMLButtonElement>(".dlg-foot .primary")!;
  host.querySelectorAll<HTMLButtonElement>(".atm-tools button")[0].click();
  primary().click();
  return { host, primary, start, dispose };
}

it("copies the Claude API profile without a sign-in choice or asking for the key", () => {
  const { host, primary, start, dispose } = open(true);
  try {
    expect(host.textContent).toContain("API key and provider settings over SSH");
    expect(host.textContent).toContain("Laptop");
    expect(host.textContent).toContain("Desktop / Gateway");
    expect(host.textContent).not.toMatch(/sign[ -]in|terminal/i);
    expect(host.querySelector('input[type="password"], input[type="radio"]')).toBeNull();
    expect(start).not.toHaveBeenCalled();
    primary().click();
    expect(start).toHaveBeenCalledExactlyOnceWith({
      method: "copy", hosts: ["laptop"], source: "source", use_saved: false,
      label: "Gateway", profile_id: "claude-gateway", api_key: "",
    }, "plan");
  } finally { dispose(); }
});

it("retains terminal login for Claude profiles without a transferable key", () => {
  const { host, primary, start, dispose } = open(false);
  try {
    expect(host.textContent).toContain("sign in on each machine");
    primary().click();
    expect(start).toHaveBeenCalledWith(expect.objectContaining({ method: "signin" }), "plan");
  } finally { dispose(); }
});
