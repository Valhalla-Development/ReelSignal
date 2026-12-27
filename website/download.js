'use strict';
const REPO = 'https://github.com/Valhalla-Development/ReelSignal';
const ASSETS = [
  {os:'mac', arch:'universal', format:'dmg', name:'macOS', suffix:'-darwin-universal.dmg', detail:'Universal DMG · Apple Silicon and Intel'},
  {os:'windows', arch:'x86_64', format:'exe', name:'Windows · Intel / AMD', suffix:'-windows-x86_64-nsis.exe', detail:'Windows 11 · x64 installer'},
  {os:'windows', arch:'aarch64', format:'exe', name:'Windows · ARM', suffix:'-windows-aarch64-nsis.exe', detail:'Windows 11 · ARM64 installer'},
  ...['x86_64','aarch64'].flatMap(arch => [
    {os:'linux',arch,format:'deb',name:'Linux · '+(arch==='x86_64'?'Intel / AMD':'ARM64'),suffix:'-linux-'+arch+'-deb.deb',detail:'DEB · Debian / Ubuntu'},
    {os:'linux',arch,format:'rpm',name:'Linux · '+(arch==='x86_64'?'Intel / AMD':'ARM64'),suffix:'-linux-'+arch+'-rpm.rpm',detail:'RPM · Fedora'},
    {os:'linux',arch,format:'appimage',name:'Linux · '+(arch==='x86_64'?'Intel / AMD':'ARM64'),suffix:'-linux-'+arch+'-appimage.AppImage',detail:'AppImage · Portable'}
  ]),
];
const LABELS = {mac:'macOS',windows:'Windows',linux:'Linux'};

function detectPlatform(ua='', platform='', hints={}, maxTouchPoints=0) {
  const combined = [ua,platform,hints.platform].join(' ');
  if (/Android|iPhone|iPad|iPod|ChromeOS|CrOS/i.test(combined) || hints.mobile) return {os:'',arch:''};
  const os = /Windows|Win32/i.test(combined) ? 'windows' : /Macintosh|MacIntel|macOS|MacPPC/i.test(combined) ? 'mac' : /Linux/i.test(combined) ? 'linux' : '';
  // iPad Safari can advertise both a Macintosh user agent and MacIntel.
  // Leave the platform choice open when a multi-touch device looks like a Mac.
  if (!os || (os==='mac' && maxTouchPoints>1)) return {os:'',arch:''};
  const architecture = hints.architecture || '';
  const bitness = hints.bitness || '';
  const arch = (/arm|aarch64/i.test(architecture) && bitness==='64') ? 'aarch64'
    : (/x86|amd64/i.test(architecture) && bitness==='64') ? 'x86_64'
    : /aarch64|arm64/i.test(combined) ? 'aarch64'
    // Safari reports Intel for both Mac architectures. Windows browsers can also run under x64 emulation.
    : os==='linux' && /x86_64|amd64/i.test(combined) ? 'x86_64' : '';
  return {os,arch};
}

function chooseAsset(os, arch, format) {
  const effectiveFormat = os==='mac' ? 'dmg' : os==='windows' ? 'exe' : format;
  const effectiveArch = os==='mac' ? 'universal' : arch;
  return ASSETS.find(asset=>asset.os===os&&asset.arch===effectiveArch&&asset.format===effectiveFormat) || null;
}

function assetURL(release, asset, previewOrigin = null) {
  if (!asset || !Array.isArray(release?.assets) || !/^v[\w.-]+$/.test(release.tag_name)) return null;
  const name = 'ReelSignal-'+release.tag_name+asset.suffix;
  const match = release.assets.find(a=>a?.name===name);
  if (!match) return null;
  try {
    const url = new URL(match.browser_download_url);
    if (url.href===REPO+'/releases/download/'+release.tag_name+'/'+name) return url.href;
    if (previewOrigin && release.local_preview === true && new URL(previewOrigin).hostname==='127.0.0.1'
        && url.href===previewOrigin+'/preview-downloads/'+encodeURIComponent(name)) return url.href;
    return null;
  } catch { return null; }
}

function selectRelease(releases) {
  let preview=null;
  for(const release of releases) {
    if(!release || release.draft || (preview && release.prerelease)) continue;
    if(!ASSETS.every(asset=>assetURL(release,asset))) continue;
    if(!release.prerelease) return release;
    preview=release;
  }
  return preview;
}


function recommendedAssets(platform) {
  const sameOS = ASSETS.filter(a=>a.os===platform.os);
  return platform.os==='mac' || !platform.arch ? sameOS : sameOS.filter(a=>a.arch===platform.arch);
}

if (typeof module !== 'undefined') module.exports={ASSETS,detectPlatform,chooseAsset,assetURL,selectRelease,recommendedAssets};

if (typeof document !== 'undefined') {
  const $=id=>document.getElementById(id);
  let detected=detectPlatform(navigator.userAgent,navigator.platform,navigator.userAgentData||{},navigator.maxTouchPoints);
  let pendingPlatform=null;
  let currentRelease=null;
  let releaseState='loading';
  const previewOrigin=location.hostname==='127.0.0.1'?location.origin:null;
  const trigger=$('hero-download'), quick=$('quick-download'), menu=$('download-menu'), all=$('all-downloads');
  const recommended=$('recommended-assets'), other=$('asset-list');

  function makeRow(asset) {
    const url=assetURL(currentRelease,asset,previewOrigin);
    const row=document.createElement(url?'a':'div');
    row.className='menu-entry';
    if(url){row.href=url; if(currentRelease.local_preview)row.setAttribute('download','');}
    else row.setAttribute('aria-disabled','true');
    const copy=document.createElement('span'); copy.className='entry-copy';
    const strong=document.createElement('strong'); strong.textContent=asset.os==='linux'?({deb:'Debian / Ubuntu',rpm:'Fedora',appimage:'Portable AppImage'}[asset.format]):asset.name;
    const small=document.createElement('small');
    small.textContent=asset.os==='linux'
      ? ({deb:'DEB package',rpm:'RPM package',appimage:'AppImage'}[asset.format])+' · '+(asset.arch==='aarch64'?'ARM64':'x64')
      : asset.detail;
    copy.append(strong,small);
    const arrow=document.createElement('span');arrow.className='entry-arrow';arrow.textContent=url?'↓':'';
    arrow.setAttribute('aria-hidden','true');
    row.append(copy,arrow);
    return row;
  }

  function makeGroup(label, rows, forceOpen=false) {
    const details=document.createElement('details');details.className='download-subgroup';details.open=forceOpen;
    const summary=document.createElement('summary');summary.textContent=label;
    const body=document.createElement('div');body.className='menu-group';
    details.append(summary,body);
    if(rows[0]?.os==='linux') {
      for(const arch of ['x86_64','aarch64']) {
        const filtered=rows.filter(a=>a.arch===arch);
        if(!filtered.length)continue;
        const group=document.createElement('details');group.className='download-arch';
        group.open=forceOpen&&detected.arch===arch;
        const title=document.createElement('summary');title.textContent=arch==='x86_64'?'Intel / AMD (x64)':'ARM64';
        const list=document.createElement('div');list.className='menu-group';
        list.append(...filtered.map(makeRow));group.append(title,list);body.append(group);
      }
    } else body.append(...rows.map(makeRow));
    return details;
  }

  function render() {
    const detectedLabel=LABELS[detected.os];
    $('download-label').textContent=detectedLabel?'Download for '+detectedLabel:'Download ReelSignal';
    $('hero-platform').textContent='macOS · Windows · Linux';
    $('release-fallback').hidden=Boolean(currentRelease);
    $('detection-note').hidden=all.hidden=!currentRelease;
    if(!currentRelease) {
      const loading=releaseState==='loading';
      $('release-badge').textContent=loading?'Loading':'Unavailable';
      $('release-note').textContent=loading?'Checking the latest release…'
        :releaseState==='error'?'Unable to check for downloads. Choose an installer on GitHub.'
        :'No complete installer release was found. Check available versions on GitHub.';
      quick.href=loading?'#download':REPO+'/releases';
      if(!loading) $('download-label').textContent='Browse releases';
      return;
    }
    $('release-badge').textContent=currentRelease.tag_name;
    $('detection-note').textContent=detected.os==='mac'?'Works on both Intel and Apple Silicon Macs.'
      : detectedLabel?(detected.arch?'Recommended for your computer.':'Detected '+detectedLabel+'. Choose your processor.')
      :'Choose your platform.';
    const rec=recommendedAssets(detected);
    const direct=rec.length===1 ? assetURL(currentRelease,rec[0],previewOrigin) : null;
    quick.href=direct||'#download';
    if(direct&&currentRelease.local_preview)quick.setAttribute('download','');
    else quick.removeAttribute('download');
    recommended.replaceChildren();
    if(detected.os==='linux' && rec.length)recommended.append(makeGroup('Linux',rec,true));
    else recommended.append(...rec.map(makeRow));
    const rest=ASSETS.filter(a=>!rec.includes(a));
    other.replaceChildren();
    for(const os of ['mac','windows','linux']) {
      const rows=rest.filter(a=>a.os===os);
      if(rows.length)other.append(makeGroup(LABELS[os],rows));
    }
    if(!rec.length)all.open=true;
    $('release-note').textContent=currentRelease.local_preview&&!assetURL(currentRelease,ASSETS[0],previewOrigin)&&detected.os==='mac'?'Universal Mac installer will be available shortly.':'';
    $('release-note').hidden=!$('release-note').textContent;
  }

  function positionMenu() {
    const rect=$('download').getBoundingClientRect();
    const below=window.innerHeight-rect.bottom-24;
    const above=rect.top-24;
    menu.dataset.placement=below<300 && above>below?'above':'below';
    menu.style.maxHeight=Math.max(120,Math.min(520,menu.dataset.placement==='above'?above:below))+'px';
  }
  function setOpen(open) {
    menu.hidden=!open; trigger.setAttribute('aria-expanded',String(open));
    if(open){positionMenu();menu.scrollTop=0;}
    else if(pendingPlatform){
      detected=pendingPlatform;
      pendingPlatform=null;
      render();
    }
  }
  window.addEventListener('resize',()=>{if(!menu.hidden)positionMenu()});
  trigger.addEventListener('click',()=>setOpen(menu.hidden));
  quick.addEventListener('click',event=>{
    if(quick.getAttribute('href')==='#download'){event.preventDefault();setOpen(true);}
  });
  $('nav-download').addEventListener('click',event=>{
    event.preventDefault(); trigger.scrollIntoView({block:'center',behavior:'instant'}); setOpen(true); trigger.focus({preventScroll:true});
  });
  function dismissOutside(event) {
    if(!menu.hidden && !event.target.closest('.download-control, #nav-download')) setOpen(false);
  }
  document.addEventListener('click',dismissOutside);
  document.addEventListener('focusin',dismissOutside);
  document.addEventListener('keydown',event=>{if(event.key==='Escape'&&!menu.hidden){setOpen(false);trigger.focus()}});
  trigger.hidden=false;
  render();
  if((detected.os==='windows' || detected.os==='linux') && navigator.userAgentData?.getHighEntropyValues) {
    navigator.userAgentData.getHighEntropyValues(['architecture','bitness','platform']).then(hints=>{
      const platform=detectPlatform(navigator.userAgent,navigator.platform,{...hints,mobile:navigator.userAgentData.mobile},navigator.maxTouchPoints);
      if(platform.os===detected.os && platform.arch===detected.arch) return;
      // Keep links and keyboard focus in place if detection finishes during a selection.
      if(currentRelease && !menu.hidden) pendingPlatform=platform;
      else {
        detected=platform;
        if(currentRelease) render();
      }
    }).catch(()=>{});
  }
  async function fetchRelease(url) {
    const controller=new AbortController();
    const timeout=setTimeout(()=>controller.abort(),10000);
    try {
      const response=await fetch(url,{headers:{Accept:'application/vnd.github+json'},signal:controller.signal});
      if(!response.ok)throw new Error('release request failed');
      return await response.json();
    } finally {
      clearTimeout(timeout);
    }
  }
  async function loadRelease() {
    if(previewOrigin) {
      try {
        const data=await fetchRelease('/preview-release.json');
        if(data.local_preview && ASSETS.filter(a=>a.os!=='mac').every(a=>assetURL(data,a,previewOrigin))){currentRelease=data;releaseState='done';render();return}
      } catch {}
    }
    try {
      const releases=await fetchRelease('https://api.github.com/repos/Valhalla-Development/ReelSignal/releases?per_page=15');
      currentRelease=selectRelease(releases);releaseState='done';
    } catch { releaseState='error'; }
    render();
  }
  loadRelease();
}
