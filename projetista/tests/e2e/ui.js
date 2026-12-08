// SPDX-License-Identifier: GPL-3.0-or-later
// End-to-end check of the user interface.
//
//   cargo run -- ui --no-browser &
//   node tests/e2e/ui.js [http://127.0.0.1:7878] [screenshot-dir]
//
// Needs Playwright (`npm i -g playwright` or any global install with Chromium).
'use strict';
const path = require('path');
const fs = require('fs');
const {chromium} = require('playwright');

const URL = process.argv[2] || 'http://127.0.0.1:7878';
const SHOTS = process.argv[3];
const EX = path.join(__dirname, '..', '..', 'examples');
const scale = SHOTS ? 2 : 1;

function check(cond, msg) {
  if (!cond) throw new Error('FAILED: ' + msg);
  console.log('ok -', msg);
}

(async () => {
  const browser = await chromium.launch();
  const ctx = await browser.newContext({viewport: {width: 1440, height: 900}, deviceScaleFactor: scale, acceptDownloads: true, locale: 'en-US', timezoneId: 'America/Sao_Paulo'});
  const page = await ctx.newPage();
  const errors = [];
  const tileHosts = new Set();
  page.on('request', r => { const h = new globalThis.URL(r.url()).host; if (/arcgisonline/.test(h)) tileHosts.add(r.url().split('/services/')[1].split('/MapServer')[0]); });
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', m => { if (m.type() === 'error' && !/tile|Failed to load resource/i.test(m.text())) errors.push(m.text()); });
  const shot = async name => { if (SHOTS) { fs.mkdirSync(SHOTS, {recursive: true}); await page.evaluate(() => document.querySelector('#toast').classList.remove('show')); await page.waitForTimeout(300); await page.screenshot({path: path.join(SHOTS, name + '.png')}); } };
  const upload = async (zone, file) => {
    const [chooser] = await Promise.all([page.waitForEvent('filechooser'), page.click('#' + zone)]);
    await chooser.setFiles(path.join(EX, file));
  };
  const navText = t => page.textContent(`nav [data-t=${t}] span`).then(x => x.trim());
  const html = () => page.evaluate(() => ({theme: document.documentElement.dataset.theme, cls: document.documentElement.className}));
  const drawerOpen = () => page.evaluate(() => document.documentElement.classList.contains('settings-open'));
  // Change one setting through the gear, then close the drawer.
  const setting = async fn => { await page.click('#settings-btn'); await page.waitForTimeout(250); await fn(); await page.keyboard.press('Escape'); await page.waitForTimeout(250); };
  const setLang = l => setting(() => page.selectOption('#set-lang', l));

  await page.goto(URL, {waitUntil: 'domcontentloaded'});
  await page.evaluate(() => localStorage.clear());
  await page.reload({waitUntil: 'domcontentloaded'});
  check(await navText('cad') === 'CAD' && /CAD → KMZ/.test(await page.textContent('section#cad .panel-head')), 'English UI loads');
  check((await html()).theme === 'light', 'theme follows the system (light) by default');
  check(await page.$$eval('[data-icon]:not(:has(svg))', e => e.length) === 0, 'every icon painted');
  await page.waitForTimeout(1200);
  check(tileHosts.has('World_Imagery') && tileHosts.has('Reference/World_Transportation'), 'satellite with road labels is the default base map');
  await page.click('#cad-map .basemaps [data-b=map]');
  await page.waitForTimeout(800);
  check(tileHosts.has('World_Street_Map'), 'street map basemap loads');
  await page.reload({waitUntil: 'domcontentloaded'});
  check(await page.getAttribute('#cad-map .basemaps button.on', 'data-b') === 'map', 'basemap choice remembered');
  await page.click('#cad-map .basemaps [data-b=satellite]');
  const box = await page.locator('#cad-map').boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  const readout = await page.textContent('#cad-map .coords');
  check(/E [\d ]+\.\d\s+N [\d ]+\.\d/.test(readout) && /^\d+[SN]$/.test(await page.textContent('#cad-map .coords .z')), 'cursor coordinates shown: ' + readout);

  // ---- settings drawer
  check(await page.$('.lang') === null, 'no language toggle in the top bar');
  await page.click('#settings-btn');
  await page.waitForTimeout(300);
  check(await drawerOpen() && await page.isVisible('#set-lang'), 'gear opens the settings drawer');
  check(/^\d+\.\d+\.\d+$/.test(await page.textContent('#set-version')), 'version shown in settings');
  check(await page.inputValue('#set-basemap') === 'satellite', 'base map setting follows the on-map switch');
  await page.keyboard.press('Escape');
  await page.waitForTimeout(300);
  check(!await drawerOpen(), 'Esc closes the settings drawer');
  await setting(() => page.click('#set-coordfmt [data-v=dms]'));
  await page.mouse.move(box.x + box.width / 2 + 5, box.y + box.height / 2);
  const dmsText = await page.textContent('#cad-map .coords');
  check(/\d+°\d\d′[\d.]+″[NS]/.test(dmsText), 'coordinates in degrees-minutes-seconds: ' + dmsText);
  await setting(() => page.click('#set-coordfmt [data-v=dd]'));
  await setting(() => page.click('#set-coords'));
  check(!await page.isVisible('#cad-map .coords'), 'cursor coordinates can be hidden');
  await setting(() => page.click('#set-coords'));
  await setting(() => page.selectOption('#set-datum', 'sad69'));
  check(await page.inputValue('#cad-datum') === 'sad69', 'default datum preselected for new drawings');
  await setting(() => page.selectOption('#set-datum', ''));
  await setting(() => page.click('#set-density [data-v=compact]'));
  check((await html()).cls.includes('compact'), 'compact density applied');
  await setting(() => page.click('#set-density [data-v=comfortable]'));

  // ---- CAD: local-coordinate drawing is placed with zero input
  await upload('cad-drop', 'network_local.dxf');
  await page.waitForSelector('#cad-status .status.ok', {timeout: 20000});
  check(/Located automatically/.test(await page.textContent('#cad-status')), 'local drawing located automatically');
  check(await page.isVisible('#cad-actions'), 'adjust actions visible');
  const cb = await page.textContent('#cad-cb');
  check(/UTM zone\s*23S/.test(cb) && /SIRGAS 2000/.test(cb), 'title-block summary shows datum and zone: ' + cb.replace(/\s+/g, ' '));
  await page.waitForTimeout(800);
  await shot('cad-located');
  await page.click('#settings-btn');
  await page.waitForTimeout(400);
  await shot('settings');
  await page.keyboard.press('Escape');

  // ---- the floating panel can be hidden to see the whole map
  await page.click('section#cad .panel-toggle');
  await page.waitForTimeout(400);
  check(await page.evaluate(() => document.querySelector('section#cad').classList.contains('collapsed')), 'panel hides');
  await page.click('section#cad .panel-toggle');
  await page.waitForTimeout(400);
  await setting(() => page.click('#set-glass'));
  check((await html()).cls.includes('no-glass'), 'transparency can be turned off');
  await setting(() => page.click('#set-glass'));

  // ---- adjust: nudge east 10 m twice, rotate 5°, then apply
  await page.click('#cad-adjust-btn');
  check(await page.isVisible('#cad-adjust'), 'adjust panel opens');
  await page.selectOption('#adj-step', '10');
  await page.click('[data-nudge="1,0"]');
  await page.click('[data-nudge="1,0"]');
  await page.fill('#adj-rot-n', '5');
  await page.dispatchEvent('#adj-rot-n', 'input');
  check(/20\.00 m east/.test(await page.textContent('#adj-shift')), 'nudges accumulate (20 m east)');
  await page.waitForTimeout(500);
  await shot('cad-adjust');
  const [dl] = await Promise.all([page.waitForEvent('download'), page.click('#adj-apply')]);
  check(dl.suggestedFilename().endsWith('.kmz'), 'adjusted KMZ downloaded: ' + dl.suggestedFilename());
  const recent = await page.evaluate(() => JSON.parse(localStorage.getItem('projetista.recent') || '[]'));
  check(recent.length > 0, 'location remembered for next time');

  // ---- CAD: UTM drawing without zone is placed using the recent project
  await page.evaluate(() => { document.querySelector('#cad-status').innerHTML = ''; });
  await upload('cad-drop', 'network_utm.dxf');
  await page.waitForFunction(() => /Located|Best guess|Everything/.test(document.querySelector('#cad-status').textContent), null, {timeout: 20000});
  const st = await page.textContent('#cad-status');
  check(/zone 23S/i.test(st) && /Located|Best guess/.test(st), 'UTM drawing without zone placed from priors: ' + st.replace(/\s+/g, ' ').slice(0, 300));

  // ---- privacy: recent locations off, then cleared
  const saved = () => page.evaluate(() => JSON.parse(localStorage.getItem('projetista.recent') || '[]').length);
  await setting(async () => { await page.click('#set-recent'); await page.click('#set-clear'); });
  check(await saved() === 0, 'saved locations cleared');
  await page.evaluate(() => { document.querySelector('#cad-status').innerHTML = ''; });
  await upload('cad-drop', 'network_local.dxf');
  await page.waitForSelector('#cad-status .status.ok', {timeout: 20000});
  check(await saved() === 0, 'nothing remembered while recent locations are off');
  await setting(() => page.click('#set-recent'));

  // ---- KMZ editor
  await page.click('nav [data-t=edit]');
  await upload('edit-drop', 'network.kmz');
  await page.waitForSelector('#edit-groups .group');
  const groups = await page.$$eval('#edit-groups .group-top input[type=text]', els => els.map(e => e.value));
  check(groups.includes('POLES') && groups.includes('LV_NETWORK'), 'editor lists folders: ' + groups.join(', '));
  const idx = groups.indexOf('POLES');
  await page.fill(`#edit-groups input[data-i="${idx}"][data-k=rename]`, 'Poles');
  await page.$eval(`#edit-groups input[data-i="${idx}"][data-k=color]`, el => { el.value = '#ff0000'; el.dispatchEvent(new Event('input')); });
  const gi = groups.indexOf('GRID');
  await page.uncheck(`#edit-groups input[data-i="${gi}"][data-k=visible]`);
  await page.check('#lg-on');
  await page.fill('#lg-title', 'Network extension');
  await page.dispatchEvent('#lg-title', 'input');
  await page.evaluate(() => { document.querySelector('#simp').closest('details').open = true; });
  await page.fill('#simp', '1');
  await page.dispatchEvent('#simp', 'input');
  check(await page.isVisible('#legend-canvas'), 'legend preview drawn');
  const [dl2] = await Promise.all([page.waitForEvent('download'), page.click('#edit-go')]);
  check(dl2.suggestedFilename().endsWith('.kmz'), 'edited KMZ downloaded');
  const stats = await page.textContent('#edit-stats');
  check(/15 → 13/.test(stats), 'hidden folder removed (stats: ' + stats.replace(/\s+/g, ' ').trim() + ')');
  const kmzPath = path.join(require('os').tmpdir(), 'projetista-e2e.kmz');
  await dl2.saveAs(kmzPath);
  const zip = fs.readFileSync(kmzPath);
  check(zip.includes(Buffer.from('files/legend.png')), 'legend image packed in the KMZ');
  check(zip.length > 0, 'KMZ written');
  await page.waitForTimeout(600);
  await shot('editor');

  // ---- Rules mapper with the English rules file
  await page.click('nav [data-t=map]');
  await upload('map-drop', 'network.kmz');
  await page.waitForSelector('#rules .rule');
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), page.click('#map-open')]);
  await chooser.setFiles(path.join(EX, 'rules.json'));
  await page.waitForFunction(() => document.querySelectorAll('#rules .rule').length === 3);
  const [dl3] = await Promise.all([page.waitForEvent('download'), page.click('#map-go')]);
  check(dl3.suggestedFilename().endsWith('.kmz'), 'mapped KMZ downloaded');
  const table = await page.textContent('#map-table');
  check(/Critical poles\s*3/.test(table), 'rules counted: ' + table.replace(/\s+/g, ' '));
  await page.waitForTimeout(600);
  await shot('mapper');

  // ---- Presentations
  await page.click('nav [data-t=ppt]');
  await upload('ppt-template', 'template.pptx');
  await upload('ppt-data', 'poles.csv');
  await page.waitForSelector('#ppt-ph .chip');
  check(await page.$$eval('#ppt-ph .chip.bad', e => e.length) === 0, 'all template fields have a column');
  await page.check('[name=ppt-mode][value=rep]');
  const [dl4] = await Promise.all([page.waitForEvent('download'), page.click('#ppt-go')]);
  check(dl4.suggestedFilename().endsWith('.pptx'), 'presentation built');
  await shot('presentations');

  // ---- Tools
  await page.click('nav [data-t=tools]');
  await page.fill('#co-text', '333400 7394600 23S');
  await page.selectOption('#co-datum', 'sad69');
  await page.click('#co-go');
  await page.waitForSelector('#co-res table');
  check(/29183/.test(await page.textContent('#co-res')), 'SAD69 coordinate converted');
  await upload('pt-drop', 'poles.csv');
  await page.waitForSelector('#pt-op', {state: 'visible'});
  check(await page.inputValue('#pt-type') === 'utm', 'UTM columns detected in spreadsheet');
  await page.fill('#pt-zone', '23');
  const [dl5] = await Promise.all([page.waitForEvent('download'), page.click('#pt-go')]);
  check(dl5.suggestedFilename().endsWith('.kmz'), 'points KMZ downloaded');
  await page.waitForTimeout(600);
  await shot('tools');

  // ---- Portuguese
  await setLang('pt');
  check(await navText('tools') === 'Ferramentas', 'PT-BR setting translates the menu');
  await page.click('nav [data-t=cad]');
  await page.waitForTimeout(800);
  check(/Camadas/.test(await page.textContent('#cad-map .legend-box')), 'map layers panel translated');
  check(/Como foi localizado/.test(await page.textContent('#cad-status')), 'location steps translated');
  check(/Fuso UTM/.test(await page.textContent('#cad-cb')), 'title-block summary translated');
  await page.click('#settings-btn');
  check(/Configurações/.test(await page.textContent('#settings')), 'settings drawer translated');
  await page.keyboard.press('Escape');
  await shot('cad-pt');

  // ---- dark theme survives a reload
  await setLang('en');
  await setting(() => page.click('#set-theme [data-v=dark]'));
  check((await html()).theme === 'dark', 'dark theme applied');
  await page.reload({waitUntil: 'domcontentloaded'});
  check((await html()).theme === 'dark' && await navText('tools') === 'Tools', 'theme and language remembered after reload');
  await upload('cad-drop', 'network_local.dxf');
  await page.waitForSelector('#cad-status .status.ok', {timeout: 20000});
  await page.waitForTimeout(1200);
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await shot('dark');
  await page.setViewportSize({width: 1000, height: 700});
  await page.waitForTimeout(500);
  await shot('narrow');
  await page.setViewportSize({width: 1440, height: 900});

  const emoji = (await page.evaluate(() => document.body.innerText)).match(/(?![©®™])\p{Extended_Pictographic}/gu);
  check(!emoji, 'no emoji in the interface' + (emoji ? ': ' + emoji.join(' ') : ''));
  check(errors.length === 0, 'no console errors' + (errors.length ? ': ' + errors.join(' | ') : ''));
  await browser.close();
})().catch(e => { console.error(e); process.exit(1); });
