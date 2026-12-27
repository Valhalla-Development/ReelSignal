const test = require('node:test');
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {runInNewContext} = require('node:vm');
const {ASSETS,detectPlatform,chooseAsset,assetURL,selectRelease}=require('./download.js');
const html=readFileSync(join(__dirname,'index.html'),'utf8');
const script=readFileSync(join(__dirname,'download.js'),'utf8');
const releasesURL='https://github.com/Valhalla-Development/ReelSignal/releases';
const make=(tag,prerelease=false)=>({tag_name:tag,prerelease,assets:ASSETS.map(a=>{
  const name='ReelSignal-'+tag+a.suffix;
  return {name,browser_download_url:releasesURL+'/download/'+tag+'/'+name};
})});

function page(fetch,navigator={platform:'MacIntel'}) {
  const element=()=>({
    handlers:{}, children:[], dataset:{}, style:{},
    append(...rows){this.children.push(...rows)},
    replaceChildren(...rows){this.children=rows},
    setAttribute(key,value){this[key]=value},
    removeAttribute(key){delete this[key]},
    getAttribute(key){return this[key]},
    addEventListener(type,listener){this.handlers[type]=listener},
    getBoundingClientRect(){return {top:200,bottom:250}},
    focus(){this.focused=true},
  });
  const elements=Object.fromEntries([...html.matchAll(/<[^>]+\bid="([^"]+)"[^>]*>/g)].map(([tag,id])=>
    [id,{...element(),hidden:/\bhidden\b/.test(tag),href:tag.match(/href="([^"]+)"/)?.[1]}]));
  const document={...element(),getElementById:id=>elements[id],createElement:element};
  const timers=new Map();
  runInNewContext(script,{
    navigator,document,window:{...element(),innerHeight:800},location:{hostname:'example.test'},
    fetch,URL,AbortController,
    setTimeout(fn,ms){timers.set(fn,ms);return fn},clearTimeout(fn){timers.delete(fn)},
  });
  return {elements,document,timers};
}
const rendered=()=>new Promise(resolve=>setImmediate(resolve));

test('static download controls work when the browser cannot run the script',()=>{
  for(const id of ['nav-download','quick-download','release-fallback']) {
    const tag=html.match(new RegExp('<a [^>]*id="'+id+'"[^>]*>'))[0];
    assert.equal(tag.match(/href="([^"]+)"/)[1],releasesURL);
  }
  assert.match(html,/<button [^>]*id="hero-download"[^>]*\bhidden\b/);
});
test('a stalled release body times out and leaves a working manual download',async()=>{
  let signal;
  const {elements,timers}=page(async(_url,options)=>{
    signal=options.signal;
    return {ok:true,json:()=>new Promise((_,reject)=>signal.addEventListener('abort',()=>reject(new Error('timeout'))))};
  });
  await rendered();
  assert.equal(timers.size,1);
  const [[expire,delay]]=timers;
  assert.ok(delay>0&&delay<=10000);
  expire();
  await rendered();
  assert.equal(signal.aborted,true);
  assert.equal(elements['quick-download'].href,releasesURL);
  assert.equal(elements['release-fallback'].hidden,false);
  assert.equal(elements['all-downloads'].hidden,true);
  assert.match(elements['release-note'].textContent,/unable/i);
});
test('an unavailable or incomplete feed offers GitHub Releases instead of disabled rows',async()=>{
  for(const response of [{ok:false},{ok:true,json:async()=>[{assets:[]}]}]) {
    const {elements,timers}=page(async()=>response);
    await rendered();
    assert.equal(elements['quick-download'].href,releasesURL);
    assert.equal(elements['release-fallback'].hidden,false);
    assert.equal(elements['recommended-assets'].children.length,0);
    assert.equal(timers.size,0);
  }
});
test('a complete release routes Mac visitors to the exact universal installer',async()=>{
  const release=make('v1.0.1');
  const {elements,timers}=page(async()=>({ok:true,json:async()=>[release]}));
  await rendered();
  assert.equal(elements['quick-download'].href,assetURL(release,ASSETS[0]));
  assert.equal(elements['release-fallback'].hidden,true);
  assert.equal(elements['hero-download'].hidden,false);
  assert.equal(elements['recommended-assets'].children.length,1);
  assert.equal(timers.size,0);
});
test('late CPU detection keeps the open chooser stable until keyboard dismissal',async()=>{
  const release=make('v1.0.1');
  let resolve;
  const {elements,document}=page(async()=>({ok:true,json:async()=>[release]}),{
    platform:'Win32',userAgentData:{getHighEntropyValues:()=>new Promise(done=>{resolve=done})},
  });
  await rendered();
  const trigger=elements['hero-download'],menu=elements['download-menu'];
  const rows=elements['recommended-assets'];
  elements['quick-download'].handlers.click({preventDefault(){}});
  assert.equal(menu.hidden,false);
  const choices=[...rows.children];
  assert.equal(choices.length,2);
  resolve({architecture:'arm',bitness:'64',platform:'Windows'});
  await rendered();
  assert.equal(rows.children[0],choices[0]);
  assert.equal(rows.children[1],choices[1]);
  document.handlers.keydown({key:'Escape'});
  assert.equal(trigger.focused,true);
  assert.equal(trigger['aria-expanded'],'false');
  assert.equal(menu.hidden,true);
  assert.equal(elements['quick-download'].href,assetURL(release,ASSETS[2]));
  trigger.handlers.click();
  document.handlers.focusin({target:{closest:()=>null}});
  assert.equal(menu.hidden,true);
});
test('universal and mobile downloads avoid unnecessary CPU identification',async()=>{
  let requests=0;
  for(const platform of ['MacIntel','iPhone']) {
    const {elements}=page(async()=>({ok:true,json:async()=>[make('v1.0.1')]}),{
      platform,userAgentData:{getHighEntropyValues:async()=>{requests++;return {}}},
    });
    await rendered();
    assert.equal(elements['all-downloads'].open===true,platform==='iPhone');
  }
  assert.equal(requests,0);
});
test('each Linux package link names its CPU even outside its disclosure group',async()=>{
  const {elements}=page(async()=>({ok:true,json:async()=>[make('v1.0.1')]}),{platform:'Linux'});
  await rendered();
  const links=[];
  function visit(node) {
    if(node.href) links.push(node);
    node.children.forEach(visit);
  }
  visit(elements['recommended-assets']);
  assert.equal(links.length,6);
  for(const link of links) {
    const [,detail]=link.children[0].children;
    assert.match(detail.textContent,link.href.includes('aarch64')?/ARM64/:/x64/);
    assert.equal(link.children[1]['aria-hidden'],'true');
  }
});
test('Safari does not misidentify Apple Silicon as Intel',()=>{
  assert.deepEqual(detectPlatform('Mozilla Macintosh; Intel Mac OS X','MacIntel'),{os:'mac',arch:''});
});
test('desktop-mode iPad Safari does not offer a one-click Mac installer',()=>{
  const mac='Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15) AppleWebKit/605.1.15 Version/17.4 Safari/605.1.15';
  assert.deepEqual(detectPlatform(mac,'MacIntel',{},5),{os:'',arch:''});
  assert.deepEqual(detectPlatform(mac,'MacIntel',{},0),{os:'mac',arch:''});
  assert.deepEqual(detectPlatform('Windows NT 10.0','Win32',{},10),{os:'windows',arch:''});
});
test('browser architecture hints map both Windows targets',()=>{
  assert.deepEqual(detectPlatform('Windows NT 10.0','Win32',{architecture:'arm',bitness:'64'}),{os:'windows',arch:'aarch64'});
  assert.deepEqual(detectPlatform('Windows NT 10.0','Win32',{architecture:'x86',bitness:'64'}),{os:'windows',arch:'x86_64'});
});
test('Linux defaults to known CPU where reliable; no mobile download guessing',()=>{
  assert.deepEqual(detectPlatform('X11; Linux x86_64'),{os:'linux',arch:'x86_64'});
  assert.deepEqual(detectPlatform('Linux aarch64'),{os:'linux',arch:'aarch64'});
  assert.deepEqual(detectPlatform('Linux Android 15'),{os:'',arch:''});
});
test('exactly nine installers, including a universal Mac package',()=>{
  assert.equal(ASSETS.length,9);
  for(const asset of ASSETS) assert.equal(chooseAsset(asset.os,asset.arch,asset.format),asset);
  assert.equal(chooseAsset('mac','aarch64','dmg'),chooseAsset('mac','x86_64','dmg'));
});
test('download URLs must match the selected version, package and origin exactly',()=>{
  const asset=ASSETS[0], tag='v1.0.1', name='ReelSignal-'+tag+asset.suffix;
  const origin='http://127.0.0.1:4321';
  const expected='https://github.com/Valhalla-Development/ReelSignal/releases/download/'+tag+'/'+name;
  const resolve=(url,preview=false)=>assetURL({tag_name:tag,local_preview:preview,
    assets:[{name,browser_download_url:url}]},asset,origin);
  assert.equal(resolve(expected),expected);
  for(const wrong of [
    expected.replace('/v1.0.1/','/v1.0.0/'), expected.replace(asset.suffix,ASSETS[1].suffix),
    expected.replace('github.com','user@github.com'), expected+'?other', expected+'#other',
  ]) assert.equal(resolve(wrong),null);
  const local=origin+'/preview-downloads/'+name;
  assert.equal(resolve(local),null);
  assert.equal(resolve(local,true),local);
  assert.equal(resolve(local+'?other',true),null);
});
test('only published releases with all nine matching assets are recommended',()=>{
  const old={tag_name:'v0.1',assets:[]};
  const pre=make('v1.0.0-rc.1',true);
  const stable=make('v1.0.0');
  assert.equal(selectRelease([old]),null);
  assert.equal(selectRelease([pre,stable]),stable);
  assert.equal(selectRelease([pre,old]),pre);
  assert.equal(selectRelease([null,{...stable,draft:true},pre,old,stable]),stable);
  assert.equal(selectRelease([stable,{get assets(){assert.fail('Older releases are unnecessary')}}]),stable);
  assert.equal(assetURL({...stable,assets:[{...stable.assets[0],browser_download_url:'https://example.com/not-reelsignal'}]},ASSETS[0]),null);
});
