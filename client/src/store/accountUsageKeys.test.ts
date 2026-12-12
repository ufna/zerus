import {describe,it,expect,vi} from "vitest";
import {createAccountUsageKeys} from "./accountUsageKeys";
import type {UsageKeyAction,UsageKeyView,UsageKeyResult} from "../bridge";
const origin={} as HTMLElement;
const key="workstation\u001fzai";
function fixture() {
 const open=vi.fn(async(_subscription:string,action:UsageKeyAction):Promise<UsageKeyView>=>({handle:"key-1",action,id:"zai",name:"Z.ai GLM Coding Plan",label:"",machine:"workstation"}));
 const apply=vi.fn(async():Promise<UsageKeyResult>=>({notices:[{source:"Z.ai Coding Plan key saved on %1.",args:[{kind:"verbatim",value:"workstation"}]}]}));
 const close=vi.fn(async()=>{}),error=vi.fn();
 return {open,apply,close,error,state:createAccountUsageKeys({open,apply,close,error})};
}
describe("usage-key dialog ownership",()=>{
 it("opens Remove for its confirmation and applies nothing by itself",async()=>{const t=fixture();await t.state.open(key,"remove",origin);expect(t.open).toHaveBeenCalledExactlyOnceWith(key,"remove");expect(t.state.prompt()?.action).toBe("remove");expect(t.apply).not.toHaveBeenCalled();t.state.close("key-1");expect(t.close).toHaveBeenCalledWith("key-1");expect(t.apply).not.toHaveBeenCalled();});
 it("submits one handle once, even from two concurrent confirms",async()=>{const t=fixture();await t.state.open(key,"add",origin);expect(t.state.prompt()?.handle).toBe("key-1");await Promise.all([t.state.confirm({label:"Work",api_key:"fixture-secret"},"key-1"),t.state.confirm({},"key-1")]);expect(t.apply).toHaveBeenCalledExactlyOnceWith("key-1",{label:"Work",api_key:"fixture-secret"});expect(t.state.notice()?.source).toBe("Z.ai Coding Plan key saved on %1.");expect(t.state.busy()).toBe(false);await t.state.confirm({},"key-1");expect(t.apply).toHaveBeenCalledTimes(1);expect(t.state.prompt()).toBeUndefined();t.state.clearNotice();expect(t.state.notice()).toBeNull();});
 it("a foreign handle neither closes nor submits the open dialog",async()=>{const t=fixture();await t.state.open(key,"replace",origin);t.state.close("other");expect(t.state.prompt()?.handle).toBe("key-1");expect(t.close).not.toHaveBeenCalled();await t.state.confirm({api_key:"fixture-secret"},"other");expect(t.apply).not.toHaveBeenCalled();expect(t.state.prompt()?.handle).toBe("key-1");});
 it("a refused apply is reported and leaves no prompt",async()=>{const t=fixture();t.apply.mockRejectedValueOnce(new Error("Accounts changed on this machine. Refresh before saving."));await t.state.open(key,"add",origin);await t.state.confirm({api_key:"fixture-secret"},"key-1");expect(t.error).toHaveBeenCalledWith("Error: Accounts changed on this machine. Refresh before saving.");expect(t.state.prompt()).toBeUndefined();expect(t.state.notice()).toBeNull();expect(t.state.busy()).toBe(false);});
 it("applied is true only after this dialog's own apply succeeded", async () => {
  const t = fixture();
  t.apply.mockRejectedValueOnce(new Error("Accounts changed on this machine. Refresh before saving."));
  await t.state.open(key, "add", origin);
  expect(t.state.applied(), "opening a dialog clears the flag").toBe(false);
  await t.state.confirm({api_key: "fixture-secret"}, "key-1");
  expect(t.state.applied(), "a refused apply leaves the flag clear").toBe(false);
  await t.state.open(key, "add", origin);
  await t.state.confirm({api_key: "fixture-secret"}, "key-1");
  expect(t.state.applied(), "a successful apply sets the flag").toBe(true);
  await t.state.open(key, "replace", origin);
  expect(t.state.applied(), "the next dialog starts with the flag clear").toBe(false);
 });
 it("a late view after navigation is closed, not shown",async()=>{const t=fixture();let resolve!:(v:UsageKeyView)=>void;t.open.mockImplementationOnce(()=>new Promise(r=>resolve=r));const pending=t.state.open(key,"add",origin);t.state.close();resolve({handle:"late",action:"add",id:"zai",name:"Z.ai Coding Plan",label:"",machine:"workstation"});await pending;expect(t.close).toHaveBeenCalledWith("late");expect(t.state.prompt()).toBeUndefined();expect(t.apply).not.toHaveBeenCalled();});
 it("keeps the dialog open while the key is applied, and closes it once nothing is busy",async()=>{const t=fixture();let finish!:(v:UsageKeyResult)=>void;t.apply.mockImplementationOnce(()=>new Promise(r=>finish=r));await t.state.open(key,"add",origin);const pending=t.state.confirm({api_key:"fixture-secret"},"key-1");await Promise.resolve();expect(t.state.busy()).toBe(true);expect(t.state.prompt()?.handle,"the dialog stays while the key is saved").toBe("key-1");await t.state.confirm({api_key:"again"},"key-1");expect(t.apply).toHaveBeenCalledTimes(1);finish({notices:[]});await pending;expect(t.state.busy()).toBe(false);expect(t.state.prompt()).toBeUndefined();expect(t.state.notice()).toBeNull();});
 it("a removal is applied only by its confirmation, with no key",async()=>{const t=fixture();await t.state.open(key,"remove",origin);await t.state.confirm({},"key-1");expect(t.apply).toHaveBeenCalledExactlyOnceWith("key-1",{});expect(t.state.prompt()).toBeUndefined();expect(t.state.busy()).toBe(false);});
});
