const test = require('node:test');
const assert = require('node:assert/strict');
const {ASSETS,detectPlatform,chooseAsset,assetURL,selectRelease}=require('./download.js');
test('Safari does not misidentify Apple Silicon as Intel',()=>{
  assert.deepEqual(detectPlatform('Mozilla Macintosh; Intel Mac OS X','MacIntel'),{os:'mac',arch:''});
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
test('only published releases with all nine matching assets are recommended',()=>{
  const make=(tag,prerelease=false)=>({tag_name:tag,prerelease,assets:ASSETS.map(a=>({name:'ReelSignal-'+tag+a.suffix,browser_download_url:'https://github.com/Valhalla-Development/ReelSignal/releases/download/'+tag+'/ReelSignal-'+tag+a.suffix}))});
  const old={tag_name:'v0.1',assets:[]};
  const pre=make('v1.0.0-rc.1',true);
  const stable=make('v1.0.0');
  assert.equal(selectRelease([old]),null);
  assert.equal(selectRelease([pre,stable]),stable);
  assert.equal(selectRelease([pre,old]),pre);
  assert.equal(assetURL({...stable,assets:[{...stable.assets[0],browser_download_url:'https://example.com/not-reelsignal'}]},ASSETS[0]),null);
});
