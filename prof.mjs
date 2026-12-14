import { execFileSync } from 'node:child_process';
import { Lua } from '@luau-rs/luau';
const BIN='./engine/target/release/qc-engine';
const build=(env)=>JSON.parse(execFileSync(BIN,['build',process.argv[2]],{encoding:'utf8',maxBuffer:1<<28,env:{...process.env,...env}}));
async function time(src,rounds){const lua=await Lua.create({sandbox:false});lua.execute('return 1');
 const t=process.hrtime.bigint();
 lua.execute(`local chunk=function()\n${src}\nend\nfor _=1,${rounds} do chunk() end`);
 return Number(process.hrtime.bigint()-t)/1e6/rounds;}
const file=process.argv[2];
const variants=[['raw',{QC_FLATTEN:'0',QC_PACK:'0'}],['pack',{QC_FLATTEN:'0'}],['full',{}]];
const best={};
for(let r=0;r<3;r++)for(const [n,e] of variants){const p=build(e);best[n]=Math.min(best[n]??1e9,await time(p.source,4));}
console.log(file);
for(const [n] of variants)console.log('  '+n.padEnd(6),best[n].toFixed(1)+'ms',(best[n]/best.raw).toFixed(2)+'x');
