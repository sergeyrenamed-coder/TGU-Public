// Build-time import of data from one fixed upstream tree. Never invoke vendor scripts.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
import assert from 'node:assert/strict';
const revision = '7c8937de28e0cf6534e565f2ee3820450018e7f0';
const source = path.resolve(process.argv[2]);
const output = path.resolve('installer/generated');
const git = (...args) => execFileSync('git', ['-C', source, ...args], {encoding:'utf8'}).trim();
const hash = data => crypto.createHash('sha256').update(data).digest('hex');
const read = file => fs.readFileSync(path.join(source,file),'utf8').replace(/\r/g,'');
const write = (file,data) => {
  const dst = path.join(output,file);
  fs.mkdirSync(path.dirname(dst),{recursive:true});
  fs.writeFileSync(dst,data);
};
function importPresets() {
  const service = read('service.bat');
  const get = re => {
    const m = service.match(re);
    if (!m) throw Error('Unsupported upstream service format');
    return m[1];
  };
  const action = get(/^call :youtube_ws_mode ws-disorder "([^"]+)"$/mi);
  const vars = {
    GameFilterTCP:get(/^set "GameFilterTCP=(\d+)"$/mi),
    GameFilterUDP:get(/^set "GameFilterUDP=(\d+)"$/mi),
    YoutubeWSOptions:get(/^set "YoutubeWSOptions=(--.+)"$/mi),
    YoutubeWSProfile:get(/^set "YoutubeWSProfile=(--.+)"$/mi).replace('%YoutubeWSActions%',action),
    LISTS:'..\\lists\\', LUA:'..\\lua\\', BIN:'.\\'
  };
  const presets = {};
  for (let i=0; i<=14; i++) {
    const label = i === 0 ? 'General' : i === 1 ? 'ALT' : 'ALT' + i;
    const script = read(i === 0 ? 'general.bat' : 'general (' + label + ').bat');
    const line = script.replace(/\^\s*\n/g,' ').split('\n').find(l=>/^start .*"%BIN%winws2\.exe" /i.test(l));
    assert(line, label);
    const raw = line.split('"%BIN%winws2.exe" ')[1].replace(/%(\w+)%/g,(_,name)=>vars[name]??'%');
    assert(!/[%^&|<>!\r\n]/.test(raw), label);
    const tokens = raw.match(/(?:[^\s"]+|"[^"]*")+/g);
    const args = tokens.map(t=>t.replaceAll('"',''));
    assert(args.length > 10 && args.every(x=>x.startsWith('--') && !x.includes('://')), label);
    assert(args.join(' ').length < 28000);
    presets['flowseal-'+i]=args;
  }
  return presets;
}
const profiles = importPresets();
if (process.argv.includes('--test-import')) {
  console.log('Validated preset count:',Object.keys(profiles).length);
  process.exit(0);
}
assert.equal(git('rev-parse','HEAD'),revision);
assert.equal(git('status','--porcelain'),'');
const files={};
const add=(name, data=fs.readFileSync(path.join(source,name)))=>{
  assert(/^(bin|lua|lists)\/[\w.-]+$/.test(name) && data.length>0 && data.length<16777216,name);
  files[name]=hash(data);
  if (!name.endsWith('.exe') && !name.endsWith('.dll') && !name.endsWith('.sys')) write('packet/'+name,data);
};
const binaries=['winws2.exe','cygwin1.dll','WinDivert.dll','WinDivert64.sys'];
for(const name of binaries) add('bin/'+name);
for(const m of read('lua/blobs.lua').matchAll(/"([\w.-]+\.bin)"/gi)) add('bin/'+m[1]);
for(const name of ['blobs','zapret-lib','zapret-antidpi','wssize-compensate','wssize-retry','quic-upgrade']) add('lua/'+name+'.lua');
for(const name of ['list-general','list-google','list-exclude','ipset-exclude','ipset-all']) add('lists/'+name+'.txt');
add('lists/ipset-exclude-user.txt',Buffer.from('203.0.113.113/32\n'));
for(const name of ['list-general-user','list-exclude-user']) add('lists/'+name+'.txt',Buffer.from('domain.example.abc\n'));
for(const args of Object.values(profiles)) for(const arg of args) {
  for(const entry of arg.matchAll(/\.\.\\((?:lists|lua)\\[\w.-]+)/g)) assert(files[entry[1].replaceAll('\\','/')], entry[1]);
}
const data=Buffer.from(JSON.stringify({revision,files,profiles},null,2)+'\n');
write('packet/catalog.json',data);
write('packet/LICENSE-Flowseal.txt',fs.readFileSync(path.join(source,'LICENSE.txt')));
write('packet/SOURCE.txt','Flowseal 2.0.0\nhttps://github.com/Flowseal/zapret-discord-youtube/tree/'+revision+
  '\nTGU imports the General and ALT profiles as data. Windows binaries are bundled at build time from that pinned revision.\n');
const defines=binaries.map((name,i)=>'#define Hash'+i+' "'+files['bin/'+name]+'"').join('\n');
write('vendor.iss','#define VendorRev "'+revision+'"\n'+defines+'\n');
fs.appendFileSync(process.env.GITHUB_ENV,'TGU_PACKET_CATALOG_SHA256='+hash(data)+'\n');
console.log('Pinned packet catalog',hash(data),'files',Object.keys(files).length,'profiles',Object.keys(profiles).length);
