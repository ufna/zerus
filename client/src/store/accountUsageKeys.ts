import {createSignal} from "solid-js";
import {usageKeyOpen,usageKeyApply,usageKeyClose,type UsageKeyAction,type UsageKeyView,type UsageKeyValues,type UsageKeyResult} from "../bridge";
import {notify} from "./actions";
import type {Text} from "../text";
/** What the usage-key dialog shows: the edit the hub admitted and the element it opens from. */
export interface UsageKeyPrompt extends UsageKeyView {origin:HTMLElement}
interface Port {open(subscription:string,action:UsageKeyAction):Promise<UsageKeyView>;apply(handle:string,values:UsageKeyValues):Promise<UsageKeyResult>;close(handle:string):Promise<unknown>;error(text:string):void}
export function createAccountUsageKeys(port:Port) {
 const [prompt,setPrompt]=createSignal<UsageKeyPrompt>(),[busy,setBusy]=createSignal(false),[applied,setApplied]=createSignal(false),[notice,setNotice]=createSignal<Text|null>(null);let generation=0;
 const close=(handle?:string)=>{const p=prompt();if(handle&&p?.handle!==handle)return;generation++;setPrompt(undefined);if(p)void port.close(p.handle).catch(()=>{});};
 return {prompt,busy,applied,notice,close,clearNotice:()=>setNotice(null),
  async open(subscription:string,action:UsageKeyAction,origin:HTMLElement) {
   if(busy())return;close();setApplied(false);setNotice(null);const current=generation;setBusy(true);
   try {const view=await port.open(subscription,action);if(current!==generation){await port.close(view.handle);return;}setPrompt({...view,origin});}
   catch(e){if(current===generation)port.error(String(e));}finally{setBusy(false);}
  },
  // Keep the dialog visible while saving. Its cleanup uses the apply result to restore focus.
  async confirm(values:UsageKeyValues,handle:string) {
   const p=prompt();if(!p||busy()||p.handle!==handle)return;setBusy(true);
   try {
    const result = await port.apply(handle, values);
    if (prompt() === p) setApplied(true);
    setBusy(false);
    setNotice(result.notices[0] ?? null);
   } catch(e) {port.error(String(e));} finally {setBusy(false);if(prompt()?.handle===handle)setPrompt(undefined);}
  },
 };
}
export const accountUsageKeys=createAccountUsageKeys({open:usageKeyOpen,apply:usageKeyApply,close:usageKeyClose,error:text=>notify("error",text,true)});
