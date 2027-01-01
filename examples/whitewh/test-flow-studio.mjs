// Run with Node 20+ and a local Chrome or Chromium. No driver, web server or real browser profile.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {existsSync} from 'node:fs';
import {mkdtemp,readFile,rm} from 'node:fs/promises';
import {once} from 'node:events';
import {setTimeout as delay} from 'node:timers/promises';

const executable=process.env.CHROME || ['/usr/bin/chromium','/usr/bin/google-chrome-stable','/opt/google/chrome/chrome'].find(existsSync);
assert(executable,'Point CHROME to a local Chrome or Chromium executable.');
const home=await mkdtemp('/tmp/whitewh-studio-');
const chrome=spawn(executable,[
  '--headless','--disable-gpu','--no-first-run','--disable-sync','--disable-component-update',
  '--disable-background-networking','--host-resolver-rules=MAP * ~NOTFOUND',
  '--user-data-dir='+home+'/profile','--remote-debugging-pipe','about:blank'
],{stdio:['ignore','ignore','pipe','pipe','pipe'],env:{HOME:home,TMPDIR:home,PATH:'/usr/bin:/bin',LANG:'C.UTF-8'}});
let count=0, buf='', sessionId;
const pending=new Map(),errors=[];
chrome.stderr.resume();
chrome.stdio[4].setEncoding('utf8').on('data',data=>{
  buf+=data;
  for(let i;(i=buf.indexOf('\0'))>=0;) {
    const packet=JSON.parse(buf.slice(0,i));
    buf=buf.slice(i+1);
    if(packet.method==='Runtime.exceptionThrown') errors.push(packet.params.exceptionDetails.text);
    pending.get(packet.id)?.(packet);
  }
});
function send(method,params={},session=sessionId) {
  return new Promise((resolve,reject)=>{
    const id=++count;
    const timeout=setTimeout(()=>reject(new Error('Browser timeout on '+method)),8000);
    pending.set(id,packet=>{
      clearTimeout(timeout);
      pending.delete(id);
      if(packet.error) reject(new Error(packet.error.message)); else resolve(packet.result);
    });
    chrome.stdio[3].write(JSON.stringify({id,method,params,sessionId:session||undefined})+'\0');
  });
}
async function run(fn,...args) {
  const expression='('+fn+')(...'+JSON.stringify(args)+')';
  const reply=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});
  if(reply.exceptionDetails) throw new Error(reply.exceptionDetails.exception?.description||reply.exceptionDetails.text);
  return reply.result.value;
}
async function until(check) {
  for(let i=0;i<100;i++) {if(await check()) return;await delay(35);}
  throw new Error('Expected browser state did not appear');
}
const size=(width,height)=>send('Emulation.setDeviceMetricsOverride',{width,height,mobile:false,deviceScaleFactor:1});
try {
  const {targetId}=await send('Target.createTarget',{url:'about:blank'});
  sessionId=(await send('Target.attachToTarget',{targetId,flatten:true})).sessionId;
  await send('Runtime.enable');
  await size(1366,800);
  await send('Page.navigate',{url:new URL('flow-studio.html',import.meta.url).href});
  await until(()=>run(()=>document.querySelectorAll('.card').length===7));
  const source=()=>run(()=>{
    document.querySelector('#source').click();
    const value=JSON.parse(document.querySelector('#json').value);
    document.querySelector('#close').click();
    return value;
  });
  const click=selector=>run(s=>document.querySelector(s).click(),selector);
  const example=which=>run(value=>{
    const menu=document.querySelector('#examples');
    menu.value=value;
    menu.dispatchEvent(new Event('change'));
  },which);
  const valid=()=>run(()=>!document.querySelector('#save').disabled);
  const first=await source();
  assert.equal(first.schema,1);
  assert.equal(await valid(),true);
  assert.equal(first.nodes.find(n=>n.id==='gate').kind.otherwise,'recheck');
  assert.equal(first.edges.find(e=>e.outcome==='recheck').to,'check');
  assert.equal(first.nodes.find(n=>n.id==='gate').kind.rules[1].when[0].op,'==');
  await send('Browser.setDownloadBehavior',{behavior:'allow',downloadPath:home},null);
  await click('#save');
  const file=home+'/session-workflow.json';
  await until(()=>existsSync(file));
  assert.deepEqual(JSON.parse(await readFile(file,'utf8')),first);
  await click('[data-id="draft"]');
  await run(()=>{
    const input=document.querySelector('#edit input');
    input.value='Look at <b>literal</b> text';
    input.dispatchEvent(new Event('input'));
  });
  assert.equal(await run(()=>document.querySelector('[data-id="draft"] .name').textContent),'Look at <b>literal</b> text');
  await click('#undo');
  assert.deepEqual(await source(),first);
  await click('#redo');
  assert.equal((await source()).nodes[2].label,'Look at <b>literal</b> text');
  await click('.route button');
  await click('[data-id="finish"]');
  assert.equal(await valid(),false);
  await click('#undo');
  assert.equal(await valid(),true);
  await example('list');
  assert.equal(await valid(),true);
  assert.equal(await run(()=>document.querySelectorAll('.slot').length),2);
  assert.equal((await source()).nodes.find(n=>n.kind.type==='review').kind.reviewer.type,'role');
  await example('empty');
  await click('[aria-label="Add Agent"]');
  assert.equal((await source()).nodes.length,3);
  assert.equal(await valid(),true);
  await click('[aria-label="Delete step"]');
  assert.equal((await source()).nodes.length,2);
  await click('#undo');
  assert.equal((await source()).nodes.length,3);
  const {root}=await send('DOM.getDocument');
  const {nodeId}=await send('DOM.querySelector',{nodeId:root.nodeId,selector:'#file'});
  await send('DOM.setFileInputFiles',{nodeId,files:[file]});
  await until(()=>run(()=>document.querySelector('#examples').value==='custom'));
  assert.deepEqual(await source(),first);
  await click('#source');
  for(const text of ['{"schema":1,"schema":1}',JSON.stringify({...first,extra:true}),
      JSON.stringify({...first,nodes:Array(33).fill(first.nodes[0])}), '界'.repeat(22000)]) {
    assert(await run(value=>{
      document.querySelector('#json').value=value;
      document.querySelector('#sheet .primary').click();
      return document.querySelector('#modal').open && document.querySelector('.error').textContent;
    },text));
  }
  await click('#close');
  assert.deepEqual(await source(),first);
  await size(390,844);
  await delay(80);
  assert(await run(()=>document.documentElement.scrollWidth<=innerWidth));
  assert.deepEqual(await run(()=>performance.getEntriesByType('resource').map(e=>e.name)),[]);
  console.log('Flow Studio passed import, export, editing, validation, undo and narrow layout checks.');
  assert.deepEqual(errors,[]);
} finally {
  if(chrome.exitCode===null && chrome.pid) {
    const exited=once(chrome,'exit');
    chrome.kill('SIGTERM');
    await exited;
  }
  await rm(home,{recursive:true,force:true,maxRetries:3});
}
