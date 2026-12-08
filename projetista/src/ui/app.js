// SPDX-License-Identifier: GPL-3.0-or-later
// Projetista user interface.
'use strict';

const $ = s => document.querySelector(s);
const $$ = s => [...document.querySelectorAll(s)];
const esc = s => String(s ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'}[c]));
// In the desktop app (Tauri) the page talks to Rust directly and uses native
// dialogs; in a browser it talks to the local server.
const TAURI = window.__TAURI__ || null;
const invoke = (cmd, args) => TAURI.core.invoke(cmd, args);
if (TAURI) document.documentElement.classList.add('is-app');
const store = {
  get(k, d) { try { const v = localStorage.getItem('projetista.' + k); return v === null ? d : JSON.parse(v); } catch (e) { return d; } },
  set(k, v) { try { localStorage.setItem('projetista.' + k, JSON.stringify(v)); } catch (e) { /* private mode */ } },
};

// ------------------------------------------------------------------ settings
// Preferences live in one localStorage entry, merged over the defaults. The settings
// drawer (gear in the top bar) edits them; every change applies at once.
const DEFAULTS = {
  lang: 'system', theme: 'system', density: 'comfortable', glass: true,
  basemap: 'satellite', labels: 'md', coords: true, coordfmt: 'dd',
  datum: '', online: true, texts: true, step: '1',
  recent: true,
};
const settings = Object.assign({}, DEFAULTS, store.get('settings', {}));
if (store.get('settings') === undefined) {
  // 0.3 kept the language and the base map in keys of their own.
  const lang = store.get('lang'), basemap = store.get('basemap');
  if (lang === 'en' || lang === 'pt') settings.lang = lang;
  if (basemap) settings.basemap = basemap;
  try { localStorage.removeItem('projetista.lang'); localStorage.removeItem('projetista.basemap'); } catch (e) { /* private mode */ }
  if (lang || basemap) store.set('settings', settings);
}
const sysLang = () => (navigator.language || 'en').toLowerCase().startsWith('pt') ? 'pt' : 'en';
const darkMq = window.matchMedia('(prefers-color-scheme: dark)');
// Theme, density, label size and the coordinate readout: pure CSS switches on <html>.
function applyLook() {
  const h = document.documentElement;
  h.dataset.theme = settings.theme === 'system' ? (darkMq.matches ? 'dark' : 'light') : settings.theme;
  h.dataset.labels = settings.labels;
  h.classList.toggle('compact', settings.density === 'compact');
  h.classList.toggle('no-coords', !settings.coords);
  h.classList.toggle('no-glass', !settings.glass);
}
applyLook();
darkMq.addEventListener('change', () => settings.theme === 'system' && applyLook());
function recent() { return settings.recent ? store.get('recent', []) : []; }

// ------------------------------------------------------------------ i18n
let LANG = settings.lang === 'system' ? sysLang() : settings.lang;
const has = k => !!(I18N[LANG] && k in I18N[LANG]);
function t(key, vars = {}) {
  const s = (I18N[LANG] && I18N[LANG][key]) ?? I18N.en[key] ?? key;
  return s.replace(/(^|[^{])\{(\w+)\}(?!\})/g, (m, pre, k) => k in vars ? pre + vars[k] : m);
}
const rerenders = [];
function applyI18n() {
  document.documentElement.lang = LANG === 'pt' ? 'pt-BR' : 'en';
  $$('[data-i18n]').forEach(el => { el.textContent = t(el.dataset.i18n); });
  $$('[data-i18n-ph]').forEach(el => { el.placeholder = t(el.dataset.i18nPh); });
  $$('[data-i18n-html]').forEach(el => { el.innerHTML = t(el.dataset.i18nHtml); });
  $$('[data-i18n-title]').forEach(el => { el.title = t(el.dataset.i18nTitle); });
  $$('.drop').forEach(d => d._paint && d._paint());
  rerenders.forEach(f => { try { f(); } catch (e) { console.warn(e); } });
}

// ------------------------------------------------------------------ basics
$$('nav button').forEach(b => b.onclick = () => show(b.dataset.t));
function show(screen) {
  $$('nav button').forEach(x => x.classList.toggle('active', x.dataset.t === screen));
  $$('.screen').forEach(s => s.classList.toggle('active', s.id === screen));
  $$('#' + screen + ' .map').forEach(el => viewers[el.id] && el.offsetParent && viewers[el.id].ensure());
  [60, 400].forEach(ms => setTimeout(() => Object.values(viewers).forEach(v => v.map && v.map.invalidateSize()), ms));
}
const current = () => $('.screen.active').id;

// A short message at the bottom; `action` adds a button, e.g. "Show in folder".
function toast(msg, err, action) {
  const el = $('#toast');
  el.innerHTML = icon(err ? 'triangle-alert' : 'circle-check') + `<span>${esc(msg)}</span>`;
  if (action) { const b = document.createElement('button'); b.textContent = action.label; b.onclick = action.run; el.appendChild(b); }
  el.className = 'toast show' + (err ? ' err' : '');
  clearTimeout(el._h); el._h = setTimeout(() => el.className = 'toast' + (err ? ' err' : ''), err ? 7000 : action ? 6500 : 4200);
}

async function api(route, body = {}) {
  if (TAURI) {
    try { return await invoke('api', {route, body}); } catch (j) {
      const e = new Error(j && j.code && has('err.' + j.code) ? t('err.' + j.code) : (j && j.error) || String(j));
      e.code = j && j.code;
      throw e;
    }
  }
  let r;
  try { r = await fetch('/api/' + route, {method: 'POST', body: JSON.stringify(body)}); } catch (e) { throw new Error(t('err.server')); }
  const j = await r.json();
  if (!r.ok) {
    const e = new Error(j.code && has('err.' + j.code) ? t('err.' + j.code) : j.error || 'error');
    e.code = j.code;
    throw e;
  }
  return j;
}

async function busy(btn, fn) {
  const html = btn.innerHTML; btn.disabled = true; btn.innerHTML = `<span class="spin"></span> ${esc(t('common.working'))}`;
  try { return await fn(); } catch (e) { toast(e.message, true); } finally { btn.disabled = false; btn.innerHTML = html; }
}

const STATUS_ICON = {ok: 'circle-check', warn: 'triangle-alert', ask: 'map-pin'};
function status(el, kind, html) {
  const lead = kind === 'busy' ? '<span class="spin"></span>' : icon(STATUS_ICON[kind] || 'info');
  el.innerHTML = html ? `<div class="status ${kind}">${lead}<div>${html}</div></div>` : '';
}

function fmtBytes(n) { return n > 1048576 ? (n / 1048576).toFixed(2) + ' MB' : (n / 1024).toFixed(1) + ' KB'; }

// ------------------------------------------------------------------ files
const files = {};
const zones = {};
function readFile(f) {
  return new Promise((ok, fail) => {
    const r = new FileReader();
    r.onload = () => ok({name: f.name, b64: r.result.split(',')[1]});
    r.onerror = fail; r.readAsDataURL(f);
  });
}
function dropzone(id, onLoad) {
  const el = document.getElementById(id), accept = el.dataset.accept;
  let chosen = null;
  el._paint = () => {
    el.innerHTML = chosen
      ? `<span class="dz">${icon('file')}</span><div><b>${esc(chosen.name)}</b>${fmtBytes(chosen.size)} · ${esc(t('drop.change'))}</div>`
      : `<span class="dz">${icon('upload')}</span><div><b>${esc(t('drop.here'))}</b>${esc(t('drop.or_click'))} (${accept.replaceAll(',', ', ')})</div>`;
  };
  el._paint();
  const inp = document.createElement('input'); inp.type = 'file'; inp.accept = accept; inp.hidden = true; document.body.appendChild(inp);
  // `f` is a browser File, or {name, path, size} from the desktop app (read by Rust).
  const use = async f => {
    if (!f) return;
    chosen = f;
    files[id] = f.path ? {name: f.name, path: f.path} : await readFile(f);
    el.classList.add('full'); el._paint();
    if (onLoad) try { await onLoad(files[id]); } catch (e) { toast(e.message, true); }
  };
  el.onclick = async () => {
    if (!TAURI) return inp.click();
    try { use(await invoke('open_file', {accept})); } catch (e) { toast(String(e.error || e), true); }
  };
  inp.onchange = () => { use(inp.files[0]); inp.value = ''; };
  el.ondragover = e => { e.preventDefault(); e.stopPropagation(); el.classList.add('over'); };
  el.ondragleave = () => el.classList.remove('over');
  el.ondrop = e => { e.preventDefault(); e.stopPropagation(); el.classList.remove('over'); $('#overlay').classList.remove('show'); use(e.dataTransfer.files[0]); };
  zones[id] = {use};
}
const baseName = p => p.split(/[\\/]/).pop();
async function save(a) {
  if (TAURI) {
    try {
      const path = await invoke('save_file', {name: a.name, b64: a.b64});
      if (path) toast(t('save.saved', {name: baseName(path)}), false, {label: t('save.show'), run: () => invoke('reveal', {path})});
    } catch (e) { toast(String(e.error || e), true); }
    return;
  }
  const bin = atob(a.b64), u = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i);
  const url = URL.createObjectURL(new Blob([u]));
  const l = document.createElement('a'); l.href = url; l.download = a.name; document.body.appendChild(l); l.click(); l.remove();
  setTimeout(() => URL.revokeObjectURL(url), 3000);
}
function offerDownload(sel, file, auto = true) {
  const el = $(sel);
  el.innerHTML = `<span class="fname">${icon('file')}<div><b>${esc(file.name)}</b><span class="muted">${fmtBytes(file.size || 0)}</span></div></span>`;
  const b = document.createElement('button'); b.className = 'btn sm'; b.innerHTML = icon('download') + esc(t(TAURI ? 'common.save' : 'common.download'));
  b.onclick = () => save(file); el.appendChild(b); el.classList.add('show');
  if (auto) save(file);
}

// Drop a file anywhere: route it to the right tool.
let dragDepth = 0;
window.addEventListener('dragenter', e => { if ([...(e.dataTransfer?.types || [])].includes('Files')) { dragDepth++; $('#overlay').classList.add('show'); } });
window.addEventListener('dragleave', () => { if (--dragDepth <= 0) { dragDepth = 0; $('#overlay').classList.remove('show'); } });
window.addEventListener('dragover', e => e.preventDefault());
window.addEventListener('drop', e => {
  e.preventDefault(); dragDepth = 0; $('#overlay').classList.remove('show');
  routeFile(e.dataTransfer.files[0]);
});
function routeFile(f) {
  if (!f) return;
  const ext = f.name.split('.').pop().toLowerCase();
  const kmz = current() === 'map' ? ['map', 'map-drop'] : ['edit', 'edit-drop'];
  const table = current() === 'ppt' ? ['ppt', 'ppt-data'] : ['tools', 'pt-drop'];
  const r = {dwg: ['cad', 'cad-drop'], dxf: ['cad', 'cad-drop'], kmz, kml: kmz, pptx: ['ppt', 'ppt-template'], csv: table, json: table, txt: table}[ext];
  if (!r) return toast(t('drop.unknown', {ext}), true);
  show(r[0]); zones[r[1]].use(f);
}
// Desktop app: the window receives the dropped files' paths.
if (TAURI) {
  const {listen} = TAURI.event;
  listen('tauri://drag-enter', () => $('#overlay').classList.add('show'));
  listen('tauri://drag-leave', () => $('#overlay').classList.remove('show'));
  listen('tauri://drag-drop', async e => {
    $('#overlay').classList.remove('show');
    const path = (e.payload.paths || [])[0];
    if (path) routeFile(await invoke('stat_file', {path}));
  });
  // Web links open in the default browser; no web-page context menu.
  document.addEventListener('click', e => {
    const a = e.target.closest('a[href^="https://"]');
    if (a) { e.preventDefault(); invoke('open_url', {url: a.href}).catch(() => {}); }
  });
  document.addEventListener('contextmenu', e => { if (!e.target.closest('input, textarea')) e.preventDefault(); });
}

// ------------------------------------------------------------------ map viewer
const ESRI = 'https://server.arcgisonline.com/ArcGIS/rest/services/';
const ESRI_ATTR = 'Imagery © Esri, Maxar, Earthstar Geographics';
const tiles = (url, o = {}) => L.tileLayer(url, {maxZoom: 21, maxNativeZoom: 19, ...o});
// All from Esri's public tile services (no key needed): satellite with roads and place names, like
// Google Earth; a street map like Google Maps;
// a light map for checking colours; terrain.
const BASEMAPS = {
  satellite: {light: false, make: () => [tiles(ESRI + 'World_Imagery/MapServer/tile/{z}/{y}/{x}', {attribution: ESRI_ATTR}),
    tiles(ESRI + 'Reference/World_Transportation/MapServer/tile/{z}/{y}/{x}'),
    tiles(ESRI + 'Reference/World_Boundaries_and_Places/MapServer/tile/{z}/{y}/{x}')]},
  map: {light: true, make: () => [tiles(ESRI + 'World_Street_Map/MapServer/tile/{z}/{y}/{x}', {attribution: 'Tiles © Esri, HERE, Garmin, OpenStreetMap contributors'})]},
  light: {light: true, make: () => [tiles(ESRI + 'Canvas/World_Light_Gray_Base/MapServer/tile/{z}/{y}/{x}', {maxNativeZoom: 16, attribution: 'Tiles © Esri, HERE, Garmin, OpenStreetMap contributors'}),
    tiles(ESRI + 'Canvas/World_Light_Gray_Reference/MapServer/tile/{z}/{y}/{x}', {maxNativeZoom: 16})]},
  terrain: {light: true, make: () => [tiles(ESRI + 'World_Topo_Map/MapServer/tile/{z}/{y}/{x}', {attribution: 'Tiles © Esri'})]},
};

// Geographic (SIRGAS 2000 / WGS84) -> UTM, for the cursor readout.
function toUtm(lat, lon) {
  const a = 6378137, f = 1 / 298.257222101, k0 = 0.9996, e2 = f * (2 - f), ep = e2 / (1 - e2);
  const zone = Math.min(60, Math.floor((lon + 180) / 6) + 1), lon0 = (zone - 1) * 6 - 177;
  const p = lat * Math.PI / 180, l = (lon - lon0) * Math.PI / 180, s = Math.sin(p), c = Math.cos(p);
  const N = a / Math.sqrt(1 - e2 * s * s), T = Math.tan(p) ** 2, C = ep * c * c, A = c * l;
  const M = a * ((1 - e2 / 4 - 3 * e2 ** 2 / 64 - 5 * e2 ** 3 / 256) * p - (3 * e2 / 8 + 3 * e2 ** 2 / 32 + 45 * e2 ** 3 / 1024) * Math.sin(2 * p)
    + (15 * e2 ** 2 / 256 + 45 * e2 ** 3 / 1024) * Math.sin(4 * p) - (35 * e2 ** 3 / 3072) * Math.sin(6 * p));
  const e = 500000 + k0 * N * (A + (1 - T + C) * A ** 3 / 6 + (5 - 18 * T + T * T + 72 * C - 58 * ep) * A ** 5 / 120);
  const n = k0 * (M + N * Math.tan(p) * (A * A / 2 + (5 - T + 9 * C + 4 * C * C) * A ** 4 / 24 + (61 - 58 * T + T * T + 600 * C - 330 * ep) * A ** 6 / 720));
  return {zone, south: lat < 0, e, n: lat < 0 ? n + 10000000 : n};
}
// 7394554.3 -> "7 394 554.3", the way coordinates are written on drawings.
const spaced = (v, d = 0) => v.toFixed(d).replace(/\B(?=(\d{3})+(?!\d))/g, ' ');
function dms(v, pos, neg) {
  const a = Math.abs(v), d = Math.floor(a), m = Math.floor((a - d) * 60), s = ((a - d) * 60 - m) * 60;
  return `${d}°${String(m).padStart(2, '0')}′${s.toFixed(2).padStart(5, '0')}″${v < 0 ? neg : pos}`;
}
const kindOf = g => { const k = g.kinds || {}; return Object.keys(k).sort((a, b) => k[b] - k[a])[0] || 'point'; };

const viewers = {};
class Viewer {
  constructor(id) { this.id = id; this.el = document.getElementById(id); this.hidden = new Set(); this.override = null; this.labels = null; viewers[id] = this; }
  ensure() {
    if (this.map) return true;
    if (typeof L === 'undefined') { this.el.innerHTML = `<div class="map-empty">${esc(t('viewer.no_leaflet'))}</div>`; return false; }
    const m = L.map(this.el, {zoomControl: false, preferCanvas: true, attributionControl: true});
    this.map = m;
    m.attributionControl.setPrefix('<a href="https://leafletjs.com">Leaflet</a>');
    L.control.zoom({position: 'topleft', zoomInText: icon('plus'), zoomOutText: icon('minus'), zoomInTitle: '+', zoomOutTitle: '−'}).addTo(m);
    // zoom to data
    const Fit = L.Control.extend({onAdd: () => {
      const d = L.DomUtil.create('div', 'leaflet-bar');
      this.fitBtn = L.DomUtil.create('a', '', d); this.fitBtn.href = '#'; this.fitBtn.innerHTML = icon('scan'); this.fitBtn.setAttribute('role', 'button');
      L.DomEvent.on(this.fitBtn, 'click', e => { L.DomEvent.preventDefault(e); L.DomEvent.stopPropagation(e); this.fit(); });
      return d;
    }});
    new Fit({position: 'topleft'}).addTo(m);
    // basemap switcher (bottom left), scale above it
    const Switch = L.Control.extend({onAdd: () => {
      this.switchEl = L.DomUtil.create('div', 'basemaps');
      L.DomEvent.disableClickPropagation(this.switchEl);
      return this.switchEl;
    }});
    new Switch({position: 'bottomleft'}).addTo(m);
    L.control.scale({imperial: false, position: 'bottomleft'}).addTo(m);
    // cursor coordinates (bottom right, above the attribution)
    const Coords = L.Control.extend({onAdd: () => { this.coordsEl = L.DomUtil.create('div', 'coords'); return this.coordsEl; }});
    new Coords({position: 'bottomright'}).addTo(m);
    m.on('mousemove', e => this.showCoords(e.latlng));
    m.on('mouseout', () => { this.coordsEl.innerHTML = ''; });
    // layers panel (top right)
    const Layers = L.Control.extend({onAdd: () => {
      this.legendEl = L.DomUtil.create('div', 'legend-box' + (store.get('layers_collapsed', false) ? ' collapsed' : ''));
      this.legendEl.style.display = 'none';
      L.DomEvent.disableClickPropagation(this.legendEl); L.DomEvent.disableScrollPropagation(this.legendEl);
      return this.legendEl;
    }});
    new Layers({position: 'topright'}).addTo(m);
    this.hint = document.createElement('div'); this.hint.className = 'map-hint'; this.el.appendChild(this.hint);
    this.setBase(settings.basemap);
    const r = recent()[0];
    m.setView(r || [-15, -52], r ? 13 : 4);
    return true;
  }
  setBase(name) {
    if (!BASEMAPS[name]) name = 'satellite';
    if (this.base) this.base.forEach(l => this.map.removeLayer(l));
    this.baseName = name;
    let warned = false;
    this.base = BASEMAPS[name].make();
    this.base.forEach(l => {
      l.on('tileerror', () => { if (!warned && !Viewer.warned) { warned = Viewer.warned = true; toast(t('viewer.no_tiles')); } });
      l.addTo(this.map);
    });
    this.el.classList.toggle('light-base', BASEMAPS[name].light);
    this.paintSwitch();
  }
  paintSwitch() {
    if (!this.switchEl) return;
    this.switchEl.innerHTML = Object.keys(BASEMAPS).map(b => `<button data-b="${b}" class="${b === this.baseName ? 'on' : ''}">${esc(t('viewer.' + b))}</button>`).join('');
    this.switchEl.querySelectorAll('button').forEach(b => b.onclick = () => {
      setSetting('basemap', b.dataset.b);
    });
    if (this.fitBtn) this.fitBtn.title = t('viewer.fit');
  }
  showCoords(ll) {
    if (!settings.coords) return;
    const u = toUtm(ll.lat, ll.lng);
    const geo = settings.coordfmt === 'dms' ? `${dms(ll.lat, 'N', 'S')}  ${dms(ll.lng, 'E', 'W')}` : `${ll.lat.toFixed(6)}°  ${ll.lng.toFixed(6)}°`;
    this.coordsEl.innerHTML = `<span>${geo}</span><span>E ${spaced(u.e, 1)}  N ${spaced(u.n, 1)}</span><span class="z">${u.zone}${u.south ? 'S' : 'N'}</span>`;
  }
  setHint(text) { if (!this.ensure()) return; this.hint.textContent = text || ''; this.hint.classList.toggle('show', !!text); }
  style(p) {
    const o = (this.override && this.override(p._group)) || {};
    return {color: o.color || p._color, weight: Math.max(2, o.width ?? p._width ?? 2), opacity: 1, lineCap: 'round', lineJoin: 'round',
      fillColor: o.color || p._fill || p._color, fillOpacity: o.fill_opacity ?? p._fill_opacity ?? .35};
  }
  show(geojson, groups, opts = {}) {
    if (!this.ensure()) return;
    this.el.querySelector('.map-empty')?.remove();
    this.data = geojson; this.groups = groups || this.groups || [];
    this.render();
    this.legend();
    if (opts.fit !== false) this.fit();
  }
  render() {
    const m = this.map;
    if (this.layer) m.removeLayer(this.layer);
    if (!this.data) return;
    const feats = this.data.features.filter(f => !this.hidden.has(f.properties._group));
    const many = feats.length > 1500;
    this.layer = L.geoJSON({type: 'FeatureCollection', features: feats}, {
      // L.geoJSON applies `style` to point markers too, so points get their own style here.
      style: f => /Point/.test(f.geometry.type)
        ? {radius: many ? 3.5 : 5, color: '#000', opacity: .8, weight: 1, fillColor: this.style(f.properties).color, fillOpacity: 1}
        : this.style(f.properties),
      pointToLayer: (f, ll) => L.circleMarker(ll),
      onEachFeature: (f, l) => {
        const p = f.properties;
        l.bindPopup(() => {
          const rows = Object.entries(p).filter(([k]) => !k.startsWith('_'));
          return `<div class="attr-h"><b>${esc(p._name || '—')}</b><span>${esc(p._group)}</span></div>` +
            (rows.length ? `<div class="attr"><table>${rows.map(([k, v]) => `<tr><td>${esc(k)}</td><td>${esc(v)}</td></tr>`).join('')}</table></div>` : '');
        }, {maxWidth: 360});
        const lab = this.labels && this.labels(p);
        if (lab && !many) l.bindTooltip(esc(lab), {permanent: true, direction: 'right', className: 'lbl', offset: [5, 0]});
      },
    }).addTo(m);
  }
  fit() {
    if (!this.layer) return;
    setTimeout(() => {
      this.map.invalidateSize();
      // Keep the data clear of the floating panel.
      const screen = this.el.parentElement, panel = screen.querySelector('.panel');
      const covered = panel && !screen.classList.contains('collapsed') && getComputedStyle(panel).position === 'absolute'
        ? panel.getBoundingClientRect().right - this.el.getBoundingClientRect().left : 0;
      try { this.map.fitBounds(this.layer.getBounds(), {paddingTopLeft: [covered + 50, 60], paddingBottomRight: [50, 60], maxZoom: 19}); } catch (e) { /* empty */ }
    }, 60);
  }
  legend() {
    this.paintSwitch();
    const g = this.groups || [];
    if (!g.length) { this.legendEl.style.display = 'none'; return; }
    this.legendEl.style.display = '';
    const rows = g.map(x => {
      const o = (this.override && this.override(x.name)) || {};
      if (o.hidden) return '';
      return `<label title="${esc(o.rename || x.name)}"><input type="checkbox" data-g="${esc(x.name)}" ${this.hidden.has(x.name) ? '' : 'checked'}>` +
        `<span class="sw ${kindOf(x)}" style="--c:${o.color || x.color}"></span><span class="nm">${esc(o.rename || x.name)}</span><span class="ct">${x.count}</span></label>`;
    }).join('');
    this.legendEl.innerHTML = `<div class="lb-head">${icon('layers')}${esc(t('viewer.layers'))} <span>${g.length}</span></div><div class="lb-body">${rows}</div>`;
    this.legendEl.querySelector('.lb-head').onclick = () => {
      const c = this.legendEl.classList.toggle('collapsed'); store.set('layers_collapsed', c);
    };
    this.legendEl.querySelectorAll('input').forEach(c => c.onchange = () => {
      c.checked ? this.hidden.delete(c.dataset.g) : this.hidden.add(c.dataset.g);
      this.render();
    });
  }
}

// Address autocomplete
function autocomplete(input, list, onPick) {
  let timer, seq = 0;
  input.addEventListener('input', () => {
    clearTimeout(timer);
    const q = input.value.trim();
    if (q.length < 4) { list.classList.remove('show'); return; }
    timer = setTimeout(async () => {
      const my = ++seq;
      try {
        const j = await api('geocode/suggest', {q});
        if (my !== seq) return;
        list.innerHTML = j.places.map((p, i) => `<div data-i="${i}">${esc(p.label)}</div>`).join('');
        list.classList.toggle('show', j.places.length > 0);
        list.querySelectorAll('div').forEach(d => d.onmousedown = () => { const p = j.places[d.dataset.i]; input.value = p.label; list.classList.remove('show'); onPick(p); });
      } catch (e) { list.classList.remove('show'); }
    }, 450);
  });
  input.addEventListener('blur', () => setTimeout(() => list.classList.remove('show'), 150));
}

// ================================================================== CAD → KMZ
const cadView = new Viewer('cad-map');
const cad = {file: null, layers: [], selected: new Set(), report: null, res: null, base: null, T0: null,
  adj: {dx: 0, dy: 0, rot: 0, scale: 1}, adjusting: false, picking: false, matching: null, pairs: [], candidates: null};
function remember(lat, lon) {
  if (!settings.recent) return;
  const r = recent().filter(p => Math.hypot(p[0] - lat, p[1] - lon) > 0.01);
  r.unshift([+lat.toFixed(5), +lon.toFixed(5)]);
  store.set('recent', r.slice(0, 10));
}

async function checkConverter() {
  try {
    const s = await api('status');
    $('#set-version').textContent = $('#set-version2').textContent = s.version;
    cad.converter = s.dwg_converter;
    rerenders.push(paintConverter); paintConverter();
  } catch (e) { /* ignore */ }
}
function paintConverter() {
  $('#cad-conv').innerHTML = cad.converter
    ? `<span class="conv" title="${esc(t('cad.conv_ok'))}"><i></i>DWG</span>`
    : `<a class="conv warn" href="https://www.opendesign.com/guestfiles/oda_file_converter" target="_blank" title="${esc(t('cad.conv_missing'))}"><i></i>DWG<span> · ${esc(t('cad.conv_get'))}</span></a>`;
}

dropzone('cad-drop', async a => {
  cad.file = a; cad.T0 = null; cad.res = null; resetAdjust(false); exitAdjust();
  $('#cad-res').classList.remove('show'); $('#cad-actions').style.display = 'none'; $('#cad-ask').style.display = 'none';
  status($('#cad-status'), 'busy', esc(t('cad.reading')));
  try {
    const j = await api('cad/layers', {file: a});
    cad.unit = j.unit_metres ?? null;
    cad.layers = j.layers; cad.selected = new Set(j.layers.map(l => l[0]));
    paintLayers();
  } catch (e) {
    status($('#cad-status'), 'warn', esc(e.message) + (e.code === 'DWG_CONVERTER_MISSING' ? `<br><a href="https://www.opendesign.com/guestfiles/oda_file_converter" target="_blank">${esc(t('cad.conv_get'))}</a>` : ''));
    return;
  }
  await locate();
});
function paintLayers() {
  $('#cad-layers-box').style.display = cad.layers.length ? '' : 'none';
  $('#cad-layers').innerHTML = cad.layers.map(([c, n]) => `<span class="chip ${cad.selected.has(c) ? 'on' : ''}" data-c="${esc(c)}">${esc(c)} <span class="muted">${n}</span></span>`).join('');
  $$('#cad-layers .chip').forEach(ch => ch.onclick = () => {
    cad.selected.has(ch.dataset.c) ? cad.selected.delete(ch.dataset.c) : cad.selected.add(ch.dataset.c);
    ch.classList.toggle('on');
  });
}
function cadBody(extra = {}) {
  const hem = $('#cad-hem').value;
  return Object.assign({
    file: cad.file,
    layers: cad.selected.size === cad.layers.length ? [] : [...cad.selected],
    skip_texts: $('#cad-skiptx').checked,
    datum: $('#cad-datum').value || null,
    zone: $('#cad-zone').value || null,
    south: hem === '' ? null : hem === 'S',
    local: $('#cad-local').checked,
    online: $('#cad-online').checked,
    recent: recent(),
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  }, extra);
}

async function locate(extra = {}) {
  if (!cad.file) return toast(t('err.NO_FILE'), true);
  status($('#cad-status'), 'busy', esc(t('cad.locating')));
  try {
    const j = await api('cad/locate', cadBody(extra));
    handleLocate(j, !!(extra.reference || extra.address || extra.zone));
  } catch (e) {
    status($('#cad-status'), 'warn', esc(e.message));
  }
}

function stepText(s) {
  if (LANG !== 'en' && has('step.' + s.key)) {
    const title = t('step.' + s.key, s.vars);
    const detailed = ['fit_reference', 'zone_given', 'geodata', 'zone_in_text', 'address_in_text', 'address_in_name', 'near_recent', 'from_timezone', 'single_zone', 'geocode_failed'];
    return esc(title) + (detailed.includes(s.key) ? `<small>${esc(s.text)}</small>` : '');
  }
  return esc(s.text);
}
function stepsHtml(rep) {
  return `<details ${rep.needs_input ? 'open' : ''}><summary>${esc(t('cad.how'))}</summary><ul class="steps">` +
    rep.steps.map(s => `<li><span class="i ${s.ok ? 'y' : 'n'}">${s.ok ? '✓' : '·'}</span><span>${stepText(s)}</span></li>`).join('') + '</ul></details>';
}

function handleLocate(j, userGiven) {
  cad.report = j.report;
  const rep = j.report;
  const paint = () => {
    if (!cad.report) return;
    const r = cad.report;
    let kind = 'ok', msg = t('cad.located_' + r.confidence);
    if (r.needs_input) { kind = 'ask'; msg = t('cad.need_input'); } else if (r.confidence === 'low') kind = 'warn';
    status($('#cad-status'), kind, `<b>${esc(msg)}</b>${stepsHtml(r)}`);
  };
  paint(); cad.paintStatus = paint;
  cad.candidates = rep.candidates || [];
  if (rep.needs_input) {
    $('#cad-ask').style.display = '';
    $('#cad-actions').style.display = 'none';
    $('#cad-res').classList.remove('show');
    startPicking();
    return;
  }
  stopPicking();
  $('#cad-ask').style.display = 'none';
  showCadResult(j, true);
  if (rep.confidence !== 'low' || userGiven) remember(j.center[0], j.center[1]);
  if (rep.confidence === 'low' && cad.candidates.length > 1) drawCandidates();
}

function showCadResult(j, fresh) {
  cad.res = j;
  if (fresh) {
    cad.T0 = j.transform; cad.base = j.geojson; cad.center = j.center; cad.centerM = j.center_m;
    resetAdjust(false);
  }
  cadView.override = null;
  cadView.show(j.geojson, j.groups, {fit: fresh});
  $('#cad-actions').style.display = '';
  paintCarimbo();
  offerDownload('#cad-res', j.file, false);
}

// The result summary, laid out like the title block (carimbo) of a drawing sheet.
const DATUM_NAMES = {sirgas2000: 'SIRGAS 2000', sad69: 'SAD69', corregoalegre: 'Córrego Alegre'};
const UNIT_NAMES = [[1, 'm'], [0.001, 'mm'], [0.01, 'cm'], [0.1, 'dm'], [1000, 'km'], [0.0254, 'in'], [0.3048, 'ft']];
function unitName(tr) {
  if (tr.geographic) return '°';
  const u = cad.unit ?? Math.hypot(tr.pre.a, tr.pre.b);
  const k = UNIT_NAMES.find(([f]) => Math.abs(u / f - 1) < 0.02);
  return k ? k[1] : `${u.toPrecision(4)} m`;
}
function paintCarimbo() {
  const j = cad.res, el = $('#cad-cb');
  if (!j) { el.innerHTML = ''; return; }
  const tr = j.transform, conf = (cad.report && cad.report.confidence) || 'high', c = j.center_m || [0, 0];
  const cell = (cls, key, val, vcls = '') => `<div class="${cls}"><span>${esc(t(key))}</span><b class="${vcls}" title="${esc(val)}">${esc(val)}</b></div>`;
  el.innerHTML = '<div class="cb">' +
    cell('w3', 'cb.file', cad.file ? cad.file.name : '—') +
    cell('', 'cb.datum', DATUM_NAMES[tr.datum] || tr.datum) +
    cell('', 'cb.zone', `${tr.zone}${tr.south ? 'S' : 'N'}`, 'acc') +
    cell('', 'cb.units', unitName(tr)) +
    cell('', 'cb.confidence', t('cb.conf_' + conf), conf) +
    cell('w2', 'cb.centre', `E ${spaced(c[0])}  N ${spaced(c[1])}`) + '</div>';
}
rerenders.push(paintCarimbo);

function drawCandidates() {
  if (!cadView.ensure()) return;
  if (cadView.cands) cadView.map.removeLayer(cadView.cands);
  cadView.cands = L.layerGroup(cad.candidates.map(c => L.marker([c.lat, c.lon], {icon: L.divIcon({className: 'zone-pin', html: `<span>${c.zone}${c.south ? 'S' : 'N'}</span>`, iconSize: [0, 0]}), title: `${t('cad.zone')} ${c.zone}${c.south ? 'S' : 'N'}`})
    .on('click', e => { L.DomEvent.stopPropagation(e); stopPicking(); locate({zone: String(c.zone), south: c.south}); }))).addTo(cadView.map);
  if (!cad.res) cadView.map.fitBounds(L.latLngBounds(cad.candidates.map(c => [c.lat, c.lon])).pad(.3));
}

function startPicking() {
  if (!cadView.ensure()) return;
  cad.picking = true;
  $('#cad-map').classList.add('picking');
  cadView.setHint(t('cad.pick_hint'));
  drawCandidates();
  if (!cad.candidates.length && !cad.res) {
    const r = recent()[0];
    cadView.map.setView(r || [-15, -50], r ? 11 : 4);
  }
}
function stopPicking() {
  cad.picking = false;
  $('#cad-map').classList.remove('picking');
  cadView.setHint('');
  if (cadView.cands) { cadView.map.removeLayer(cadView.cands); cadView.cands = null; }
}
cadView.ensure();
cadView.map && cadView.map.on('click', e => {
  if (cad.picking) { stopPicking(); locate({reference: [e.latlng.lat, e.latlng.lng]}); return; }
  if (cad.matching) onMatchClick(e.latlng);
});
autocomplete($('#cad-address'), $('#cad-ac'), p => { stopPicking(); locate({reference: [p.lat, p.lon]}); });
$('#cad-address').addEventListener('keydown', e => { if (e.key === 'Enter' && e.target.value.trim()) { stopPicking(); locate({address: e.target.value.trim()}); } });
$('#cad-wrong').onclick = () => { exitAdjust(); $('#cad-ask').style.display = ''; startPicking(); $('#cad-address').focus(); };
$('#cad-rerun').onclick = () => locate();

// ---------- adjust (move / rotate / scale / match points)
const K = () => [111320 * Math.cos(cad.center[0] * Math.PI / 180), 110540];
const toLocal = ([lon, lat]) => { const [kx, ky] = K(); return [(lon - cad.center[1]) * kx, (lat - cad.center[0]) * ky]; };
const toLonLat = ([x, y]) => { const [kx, ky] = K(); return [cad.center[1] + x / kx, cad.center[0] + y / ky]; };
function adjPoint(p) {
  const a = cad.adj, r = a.rot * Math.PI / 180, c = Math.cos(r) * a.scale, s = Math.sin(r) * a.scale;
  return [c * p[0] - s * p[1] + a.dx, s * p[0] + c * p[1] + a.dy];
}
function mapCoords(g, f) {
  const m = c => typeof c[0] === 'number' ? f(c) : c.map(m);
  if (g.type === 'GeometryCollection') return {...g, geometries: g.geometries.map(x => mapCoords(x, f))};
  return {...g, coordinates: m(g.coordinates)};
}
function previewGeo() {
  return {type: 'FeatureCollection', features: cad.base.features.map(ft => ({...ft, geometry: mapCoords(ft.geometry, c => toLonLat(adjPoint(toLocal(c))))}))};
}
let raf = 0;
function preview() {
  paintAdjust();
  if (raf) return;
  raf = requestAnimationFrame(() => { raf = 0; cadView.show(previewGeo(), cad.res.groups, {fit: false}); });
}
function paintAdjust() {
  const a = cad.adj;
  $('#adj-rot').value = a.rot; $('#adj-rot-n').value = +a.rot.toFixed(3); $('#adj-rot-v').textContent = a.rot.toFixed(1) + '°';
  $('#adj-scale').value = +a.scale.toFixed(6);
  $('#adj-shift').textContent = t('adj.shift', {e: a.dx.toFixed(2), n: a.dy.toFixed(2)});
}
function resetAdjust(redraw = true) {
  cad.adj = {dx: 0, dy: 0, rot: 0, scale: 1}; cad.pairs = []; cad.matching = null; paintMatch();
  if (redraw && cad.base) preview(); else paintAdjust();
}
function enterAdjust() {
  if (!cad.base) return;
  stopPicking();
  cad.adjusting = true; $('#cad-adjust').classList.add('show'); $('#cad-map').classList.add('adjusting');
  cadView.setHint(t('adj.drag_hint'));
  preview();
}
function exitAdjust() {
  cad.adjusting = false; cad.matching = null; $('#cad-adjust').classList.remove('show'); $('#cad-map').classList.remove('adjusting');
  cadView.setHint(''); paintMatch();
}
$('#cad-adjust-btn').onclick = () => cad.adjusting ? exitAdjust() : enterAdjust();
$$('[data-nudge]').forEach(b => b.onclick = () => {
  const [x, y] = b.dataset.nudge.split(',').map(Number), step = +$('#adj-step').value;
  if (!x && !y) { cad.adj.dx = 0; cad.adj.dy = 0; } else { cad.adj.dx += x * step; cad.adj.dy += y * step; }
  preview();
});
$('#adj-rot').oninput = e => { cad.adj.rot = +e.target.value; preview(); };
$('#adj-rot-n').oninput = e => { cad.adj.rot = +e.target.value || 0; preview(); };
$('#adj-scale').oninput = e => { const v = +e.target.value; if (v > 0) { cad.adj.scale = v; preview(); } };
$('#adj-reset').onclick = () => resetAdjust();
document.addEventListener('keydown', e => {
  if (!cad.adjusting || current() !== 'cad' || ['INPUT', 'SELECT', 'TEXTAREA'].includes(document.activeElement.tagName)) return;
  const d = {ArrowUp: [0, 1], ArrowDown: [0, -1], ArrowLeft: [-1, 0], ArrowRight: [1, 0]}[e.key];
  if (!d) return;
  e.preventDefault();
  const step = +$('#adj-step').value * (e.shiftKey ? 10 : 1);
  cad.adj.dx += d[0] * step; cad.adj.dy += d[1] * step; preview();
});
// drag to move
(() => {
  const m = cadView.map; if (!m) return;
  let start = null;
  m.on('mousedown', e => {
    if (!cad.adjusting || cad.matching) return;
    start = {ll: e.latlng, dx: cad.adj.dx, dy: cad.adj.dy};
    m.dragging.disable();
  });
  m.on('mousemove', e => {
    if (!start) return;
    const [kx, ky] = K();
    cad.adj.dx = start.dx + (e.latlng.lng - start.ll.lng) * kx;
    cad.adj.dy = start.dy + (e.latlng.lat - start.ll.lat) * ky;
    preview();
  });
  const end = () => { if (start) { start = null; m.dragging.enable(); } };
  m.on('mouseup', end); m.on('mouseout', end);
})();
// match points
function paintMatch() {
  const n = cad.pairs.length;
  let msg = '';
  if (cad.matching === 'src') msg = t('adj.match_src');
  else if (cad.matching === 'dst') msg = t('adj.match_dst');
  else if (n === 1) msg = t('adj.match_one');
  else if (n > 1) msg = t('adj.match_many', {n});
  $('#adj-match-info').textContent = msg;
  if (cad.adjusting) cadView.setHint(cad.matching ? msg : t('adj.drag_hint'));
  if (cadView.matchLayer) { cadView.map.removeLayer(cadView.matchLayer); cadView.matchLayer = null; }
  if (cadView.map && cad.base && (cad.pairs.length || cad.pending)) {
    const items = [];
    cad.pairs.forEach(p => {
      items.push(L.circleMarker(toLonLat(p.dst).reverse(), {radius: 7, color: '#10b981', weight: 3, fill: false}));
    });
    if (cad.pending) items.push(L.circleMarker(toLonLat(adjPoint(cad.pending)).reverse(), {radius: 7, color: '#ef4444', weight: 3, fill: false}));
    cadView.matchLayer = L.layerGroup(items).addTo(cadView.map);
  }
}
$('#adj-match').onclick = () => { cad.matching = cad.matching ? null : 'src'; cad.pending = null; paintMatch(); };
function onMatchClick(ll) {
  if (cad.matching === 'src') {
    // snap to the nearest drawing vertex (on screen)
    const click = cadView.map.latLngToContainerPoint(ll);
    let best = null, bd = 40;
    cad.base.features.forEach(ft => mapCoords(ft.geometry, c => {
      const loc = toLocal(c), [lon, lat] = toLonLat(adjPoint(loc));
      const d = click.distanceTo(cadView.map.latLngToContainerPoint([lat, lon]));
      if (d < bd) { bd = d; best = loc; }
      return c;
    }));
    if (!best) return toast(t('adj.no_vertex'));
    cad.pending = best; cad.matching = 'dst';
  } else if (cad.matching === 'dst') {
    cad.pairs.push({src: cad.pending, dst: toLocal([ll.lng, ll.lat])});
    cad.pending = null; cad.matching = null;
    fitPairs();
  }
  paintMatch();
}
function fitPairs() {
  const P = cad.pairs, a = cad.adj;
  if (P.length === 1) {
    const r = a.rot * Math.PI / 180, c = Math.cos(r) * a.scale, s = Math.sin(r) * a.scale, [x, y] = P[0].src;
    a.dx = P[0].dst[0] - (c * x - s * y); a.dy = P[0].dst[1] - (s * x + c * y);
  } else {
    const n = P.length; let sx = 0, sy = 0, tx = 0, ty = 0;
    P.forEach(p => { sx += p.src[0]; sy += p.src[1]; tx += p.dst[0]; ty += p.dst[1]; });
    sx /= n; sy /= n; tx /= n; ty /= n;
    let na = 0, nb = 0, den = 0;
    P.forEach(p => { const x = p.src[0] - sx, y = p.src[1] - sy, u = p.dst[0] - tx, v = p.dst[1] - ty; na += x * u + y * v; nb += x * v - y * u; den += x * x + y * y; });
    if (den < 1e-9) return;
    const A = na / den, B = nb / den;
    a.rot = Math.atan2(B, A) * 180 / Math.PI; a.scale = Math.hypot(A, B);
    a.dx = tx - (A * sx - B * sy); a.dy = ty - (B * sx + A * sy);
  }
  preview();
}
$('#adj-apply').onclick = e => busy(e.currentTarget, async () => {
  const a = cad.adj, [cx, cy] = cad.centerM, r = a.rot * Math.PI / 180;
  const A = a.scale * Math.cos(r), B = a.scale * Math.sin(r);
  const transform = {...cad.T0, adjust: {a: A, b: B, tx: cx - (A * cx - B * cy) + a.dx, ty: cy - (B * cx + A * cy) + a.dy}};
  const j = await api('cad/export', {...cadBody(), transform});
  exitAdjust();
  showCadResult(j, false);
  save(j.file);
  remember(j.center[0], j.center[1]);
  toast(t('adj.applied'));
});
rerenders.push(() => Object.values(viewers).forEach(v => v.map && v.legend()));
rerenders.push(() => { cad.paintStatus && cad.paintStatus(); if (cad.adjusting) paintMatch(); paintAdjust(); });

// ================================================================== KMZ editor
const edView = new Viewer('edit-map');
const ed = {file: null, info: null, edits: {}, previewing: false};
dropzone('edit-drop', async a => {
  ed.file = a; ed.edits = {}; ed.previewing = false;
  const j = await api('kmz/open', {file: a});
  ed.info = j;
  $('#edit-panel').style.display = '';
  $('#edit-name').value = j.name;
  $('#edit-res').classList.remove('show'); $('#edit-stats').innerHTML = '';
  paintEditInfo(); paintGroups(); paintFieldChips();
  edView.override = g => ed.edits[g];
  edView.labels = p => { const e = ed.edits[p._group]; return e && e.show_labels ? (e.label_field ? p[e.label_field] : p._name) : null; };
  edView.show(j.geojson, j.groups);
  drawLegend();
});
function paintEditInfo() {
  if (!ed.info) return;
  const j = ed.info, dropped = Object.entries(j.dropped || {});
  $('#edit-info').innerHTML = t('edit.info', {n: j.geojson.features.length, g: j.groups.length, size: fmtBytes(j.size)}) +
    (dropped.length ? `<div class="log"><div class="err">${esc(t('edit.dropped', {list: dropped.map(([k, n]) => `${n} ${k}`).join(', ')}))}</div></div>` : '');
}
function paintGroups() {
  if (!ed.info) return;
  $('#edit-groups').innerHTML = ed.info.groups.map((g, i) => {
    const e = ed.edits[g.name] || {}, kind = kindOf(g);
    const fieldOpts = `<option value="">${esc(t('edit.label_name'))}</option>` + g.fields.map(f => `<option ${e.label_field === f ? 'selected' : ''}>${esc(f)}</option>`).join('');
    return `<div class="group ${e.hidden ? 'hidden-g' : ''}">
      <div class="group-top">
        <input type="color" value="${e.color || g.color}" data-i="${i}" data-k="color" title="${esc(t('edit.color'))}">
        <input type="text" value="${esc(e.rename ?? g.name)}" data-i="${i}" data-k="rename">
        <label class="check" style="margin:0;flex:0 0 auto" title="${esc(t('edit.visible'))}"><input type="checkbox" data-i="${i}" data-k="visible" ${e.hidden ? '' : 'checked'}></label>
      </div>
      <div class="muted" style="margin-top:4px">${g.count} · ${Object.entries(g.kinds).map(([k, n]) => `${n} ${t('kind.' + k)}`).join(', ')}</div>
      <div class="mini">
        ${kind !== 'point' ? `<div><label>${esc(t('edit.width'))} <span>${e.width ?? g.width}</span></label><input type="range" min="0.5" max="10" step="0.5" value="${e.width ?? g.width}" data-i="${i}" data-k="width"></div>` : ''}
        ${kind === 'polygon' ? `<div><label>${esc(t('edit.fill'))} <span>${Math.round((e.fill_opacity ?? g.fill_opacity) * 100)}%</span></label><input type="range" min="0" max="1" step="0.05" value="${e.fill_opacity ?? g.fill_opacity}" data-i="${i}" data-k="fill_opacity"></div>` : ''}
        ${kind === 'point' ? `<div><label>${esc(t('edit.icon'))}</label><select data-i="${i}" data-k="icon"><option value="">${esc(t('edit.keep'))}</option>${ed.info.icons.map(ic => `<option ${e.icon === ic.name ? 'selected' : ''} value="${ic.name}">${esc(t('icon.' + ic.name))}</option>`).join('')}</select></div>` : ''}
        <div><label>${esc(t('edit.label'))}</label><select data-i="${i}" data-k="label_field">${fieldOpts}</select></div>
        <div><label class="check" style="margin-top:18px"><input type="checkbox" data-i="${i}" data-k="show_labels" ${e.show_labels === false ? '' : (e.show_labels ? 'checked' : '')}> ${esc(t('edit.show_labels'))}</label></div>
      </div></div>`;
  }).join('');
  $$('#edit-groups [data-k]').forEach(el => el.oninput = el.onchange = () => {
    const g = ed.info.groups[el.dataset.i], e = ed.edits[g.name] = ed.edits[g.name] || {}, k = el.dataset.k;
    if (k === 'visible') { e.hidden = !el.checked; el.closest('.group').classList.toggle('hidden-g', e.hidden); }
    else if (k === 'show_labels') e.show_labels = el.checked;
    else if (k === 'width' || k === 'fill_opacity') { e[k] = +el.value; const span = el.previousElementSibling.querySelector('span'); span.textContent = k === 'width' ? el.value : Math.round(el.value * 100) + '%'; }
    else if (k === 'rename') e.rename = el.value;
    else e[k] = el.value || undefined;
    edLive();
  });
}
function paintFieldChips() {
  if (!ed.info) return;
  const fields = Object.keys(ed.info.fields).filter(f => !f.startsWith('_'));
  ed.drop = ed.drop || new Set();
  $('#edit-fields').innerHTML = fields.length ? fields.map(f => `<span class="chip ${ed.drop.has(f) ? 'bad' : ''}" data-f="${esc(f)}">${esc(f)}</span>`).join('') : `<span class="muted">${esc(t('edit.no_fields'))}</span>`;
  $$('#edit-fields .chip').forEach(c => c.onclick = () => { ed.drop.has(c.dataset.f) ? ed.drop.delete(c.dataset.f) : ed.drop.add(c.dataset.f); c.classList.toggle('bad'); });
}
function edLive() {
  if (ed.previewing) { ed.previewing = false; edView.show(ed.info.geojson, ed.info.groups, {fit: false}); }
  edView.override = g => ed.edits[g];
  edView.render(); edView.legend(); drawLegend();
}
$('#simp').oninput = e => $('#simp-v').textContent = e.target.value + ' m';
['lg-on', 'lg-title', 'lg-pos'].forEach(id => document.getElementById(id).addEventListener('input', drawLegend));
function drawLegend() {
  const cv = $('#legend-canvas');
  if (!ed.info || !$('#lg-on').checked) { cv.style.display = 'none'; return; }
  cv.style.display = '';
  paintLegend(cv, 2);
}
// Google Earth shows the overlay at its native pixel size, so the exported image is drawn at 1×.
function legendPng() {
  const cv = document.createElement('canvas');
  paintLegend(cv, 1);
  return cv.toDataURL('image/png');
}
function paintLegend(cv, S) {
  const items = ed.info.groups.filter(g => !(ed.edits[g.name] || {}).hidden).map(g => {
    const e = ed.edits[g.name] || {};
    return {name: e.rename || g.name, color: e.color || g.color, kind: kindOf(g)};
  });
  const title = $('#lg-title').value, pad = 14, rowH = 24, font = '14px Segoe UI, Arial, sans-serif';
  const c = cv.getContext('2d'); c.font = font;
  const w = Math.ceil(Math.max(c.measureText(title).width + 10, ...items.map(i => c.measureText(i.name).width + 44), 120) + pad * 2);
  const h = pad * 2 + (title ? 26 : 0) + items.length * rowH;
  cv.width = w * S; cv.height = h * S; cv.style.width = w + 'px';
  c.scale(S, S);
  c.fillStyle = 'rgba(255,255,255,0.93)'; c.strokeStyle = '#cfd5e3'; c.lineWidth = 1;
  c.beginPath(); c.roundRect ? c.roundRect(.5, .5, w - 1, h - 1, 10) : c.rect(.5, .5, w - 1, h - 1); c.fill(); c.stroke();
  let y = pad;
  if (title) { c.fillStyle = '#151a2d'; c.font = 'bold 15px Segoe UI, Arial, sans-serif'; c.fillText(title, pad, y + 14); y += 26; }
  c.font = font;
  items.forEach(it => {
    const cy = y + rowH / 2;
    c.fillStyle = it.color; c.strokeStyle = it.color;
    if (it.kind === 'line') { c.lineWidth = 4; c.beginPath(); c.moveTo(pad, cy); c.lineTo(pad + 26, cy); c.stroke(); }
    else if (it.kind === 'polygon') { c.globalAlpha = .45; c.fillRect(pad + 2, cy - 8, 22, 16); c.globalAlpha = 1; c.lineWidth = 2; c.strokeRect(pad + 2, cy - 8, 22, 16); }
    else { c.beginPath(); c.arc(pad + 13, cy, 7, 0, Math.PI * 2); c.fill(); c.strokeStyle = '#fff'; c.lineWidth = 2; c.stroke(); }
    c.fillStyle = '#151a2d'; c.fillText(it.name, pad + 36, cy + 5);
    y += rowH;
  });
}
function editsBody() {
  const groups = {};
  Object.entries(ed.edits).forEach(([k, e]) => {
    const g = {...e};
    if (g.rename !== undefined && g.rename.trim() === k) delete g.rename;
    if (g.label_field === '') delete g.label_field;
    groups[k] = g;
  });
  return {
    name: $('#edit-name').value, groups,
    simplify_m: +$('#simp').value, decimals: +$('#decimals').value,
    drop_fields: [...(ed.drop || [])], drop_descriptions: $('#drop-desc').checked,
    legend: $('#lg-on').checked ? {title: $('#lg-title').value, position: $('#lg-pos').value, png_b64: legendPng()} : null,
  };
}
async function runEdit(download) {
  if (!ed.file) throw new Error(t('err.NO_FILE'));
  drawLegend();
  const j = await api('kmz/edit', {file: ed.file, edits: editsBody()});
  const r = j.report;
  $('#edit-stats').innerHTML = `<div class="cb">
    <div><span>${esc(t('edit.st_items'))}</span><b>${r.placemarks_in} → ${r.placemarks_out}</b></div>
    <div><span>${esc(t('edit.st_vertices'))}</span><b>${spaced(r.vertices_in)} → ${spaced(r.vertices_out)}</b></div>
    <div><span>${esc(t('edit.st_size'))}</span><b>${fmtBytes(j.size_in)} → ${fmtBytes(j.size_out)}</b></div></div>`;
  ed.previewing = true;
  edView.override = null;
  edView.show(j.geojson, j.groups, {fit: false});
  if (download) offerDownload('#edit-res', j.file);
}
$('#edit-preview').onclick = e => busy(e.currentTarget, () => runEdit(false));
$('#edit-go').onclick = e => busy(e.currentTarget, () => runEdit(true));
rerenders.push(() => { paintEditInfo(); paintGroups(); paintFieldChips(); });

// ================================================================== Rules mapper
const mapView = new Viewer('map-map');
const OPS = ['equals', 'not_equals', 'in', 'not_in', 'contains', 'starts_with', 'gt', 'lt', 'gte', 'lte', 'empty', 'regex'];
const PT_OPS = {igual: 'equals', diferente: 'not_equals', em: 'in', fora: 'not_in', contem: 'contains', comeca: 'starts_with', maior: 'gt', menor: 'lt', maior_igual: 'gte', menor_igual: 'lte', vazio: 'empty'};
const COLORS = ['#ef4444', '#f59e0b', '#10b981', '#3b82f6', '#8b5cf6', '#ec4899', '#14b8a6', '#f97316'];
let fieldsMap = {}, rules = [];
dropzone('map-drop', async a => {
  const j = await api('kmz/open', {file: a});
  fieldsMap = j.fields;
  $('#map-info').innerHTML = esc(t('map.info', {n: j.geojson.features.length, f: Object.keys(fieldsMap).length})) + ' ' +
    Object.keys(fieldsMap).map(c => `<span class="tag" style="margin:2px">${esc(c)}</span>`).join(' ');
  mapView.show(j.geojson, j.groups);
  if (!rules.length) newRule();
  paintRules();
});
function newRule() { rules.push({name: t('map.rule_n', {n: rules.length + 1}), color: COLORS[rules.length % COLORS.length], mode: 'all', label: '', conds: [{field: '', op: 'equals', value: ''}]}); }
function paintRules() {
  const names = Object.keys(fieldsMap);
  const fieldOpts = sel => `<option value="">${esc(t('map.field'))}</option>` + names.map(n => `<option ${n === sel ? 'selected' : ''}>${esc(n)}</option>`).join('') + (sel && !names.includes(sel) ? `<option selected>${esc(sel)}</option>` : '');
  $('#rules').innerHTML = rules.map((r, i) => `
  <div class="rule" style="border-left-color:${r.color}">
    <div class="rule-top">
      <input type="color" value="${r.color}" data-i="${i}" data-k="color">
      <input type="text" value="${esc(r.name)}" data-i="${i}" data-k="name">
      <button class="x" title="${esc(t('map.delete'))}" data-del="${i}">✕</button>
    </div>
    ${r.raw ? `<label class="f">${esc(t('map.raw'))}</label><textarea data-i="${i}" data-k="raw">${esc(JSON.stringify(r.raw, null, 1))}</textarea>` : `
    <div class="row" style="margin-top:8px">
      <select data-i="${i}" data-k="mode"><option value="all" ${r.mode === 'all' ? 'selected' : ''}>${esc(t('map.all'))}</option><option value="any" ${r.mode === 'any' ? 'selected' : ''}>${esc(t('map.any'))}</option></select>
      <select data-i="${i}" data-k="label"><option value="">${esc(t('map.label_orig'))}</option>${names.map(n => `<option ${n === r.label ? 'selected' : ''} value="${esc(n)}">${esc(t('map.label_field', {f: n}))}</option>`).join('')}</select>
    </div>
    ${r.conds.map((c, j) => `
      <div class="cond">
        <select data-i="${i}" data-j="${j}" data-k="field">${fieldOpts(c.field)}</select>
        <select data-i="${i}" data-j="${j}" data-k="op">${OPS.map(o => `<option value="${o}" ${o === c.op ? 'selected' : ''}>${esc(t('op.' + o))}</option>`).join('')}</select>
        ${c.op === 'empty' ? '<span></span>' : `<input type="text" list="vl-${i}-${j}" data-i="${i}" data-j="${j}" data-k="value" value="${esc(c.value)}" placeholder="${esc(c.op === 'in' || c.op === 'not_in' ? t('map.values') : t('map.value'))}">
        <datalist id="vl-${i}-${j}">${(fieldsMap[c.field] || []).map(v => `<option value="${esc(v)}">`).join('')}</datalist>`}
        <button class="x" data-i="${i}" data-dc="${j}" title="${esc(t('map.remove_cond'))}">✕</button>
      </div>`).join('')}
    <button class="btn sec sm" style="margin-top:9px" data-nc="${i}">${esc(t('map.add_cond'))}</button>`}
  </div>`).join('');
  $$('#rules [data-k]').forEach(el => el.oninput = el.onchange = () => {
    const r = rules[el.dataset.i], k = el.dataset.k;
    if (el.dataset.j !== undefined) { r.conds[el.dataset.j][k] = el.value; if (k !== 'value') paintRules(); }
    else if (k === 'raw') { try { r.raw = JSON.parse(el.value); el.style.borderColor = ''; } catch (e) { el.style.borderColor = 'var(--err)'; } }
    else { r[k] = el.value; if (k === 'color') el.closest('.rule').style.borderLeftColor = el.value; }
  });
  $$('[data-del]').forEach(b => b.onclick = () => { rules.splice(b.dataset.del, 1); paintRules(); });
  $$('[data-nc]').forEach(b => b.onclick = () => { rules[b.dataset.nc].conds.push({field: '', op: 'equals', value: ''}); paintRules(); });
  $$('[data-dc]').forEach(b => b.onclick = () => { rules[b.dataset.i].conds.splice(b.dataset.dc, 1); paintRules(); });
}
function condJson(c) {
  let v = c.value;
  if (c.op === 'in' || c.op === 'not_in') v = String(c.value).split(/[,;]/).map(s => s.trim()).filter(Boolean);
  else if (c.op === 'empty') v = true;
  else if (['gt', 'lt', 'gte', 'lte'].includes(c.op)) v = parseFloat(String(c.value).replace(',', '.'));
  return {field: c.field, [c.op]: v};
}
function rulesJson() {
  return {first_match: $('#map-first').checked, keep_unmatched: $('#map-rest').checked,
    rules: rules.map(r => ({name: r.name, color: r.color, label: r.label || undefined, if: r.raw || {[r.mode]: r.conds.filter(c => c.field).map(condJson)}}))};
}
function importRules(j) {
  $('#map-first').checked = !!(j.first_match ?? j.primeira_regra);
  $('#map-rest').checked = (j.keep_unmatched ?? j.manter_resto) !== false;
  const canon = k => ({e: 'all', ou: 'any', campo: 'field'}[k] || PT_OPS[k] || k);
  rules = (j.rules || j.regras || []).map((r, i) => {
    const color = r.color || r.cor;
    const base = {name: r.name || r.nome, color: color && color.startsWith('#') ? color : COLORS[i % COLORS.length], label: r.label || r.rotulo || '', mode: 'all', conds: []};
    const cond = r.if || r.se || {};
    const keys = Object.keys(cond).map(canon);
    const mode = keys.includes('all') ? 'all' : keys.includes('any') ? 'any' : null;
    const list = mode ? cond[Object.keys(cond)[keys.indexOf(mode)]] : [cond];
    const simple = Array.isArray(list) && list.every(c => Object.keys(c).length === 2 && Object.keys(c).map(canon).includes('field'));
    if (!simple) return {...base, raw: cond};
    base.mode = mode || 'all';
    base.conds = list.map(c => {
      const fk = Object.keys(c).find(k => canon(k) === 'field'), ok = Object.keys(c).find(k => k !== fk);
      return {field: c[fk], op: canon(ok), value: Array.isArray(c[ok]) ? c[ok].join(', ') : String(c[ok])};
    });
    return base;
  });
  paintRules();
}
$('#map-new').onclick = () => { newRule(); paintRules(); };
$('#map-save').onclick = () => save({name: 'rules.json', b64: btoa(unescape(encodeURIComponent(JSON.stringify(rulesJson(), null, 2))))});
$('#map-open').onclick = () => {
  const inp = document.createElement('input'); inp.type = 'file'; inp.accept = '.json';
  inp.onchange = async () => { try { importRules(JSON.parse(await inp.files[0].text())); toast(t('map.loaded')); } catch (e) { toast(t('map.bad_rules'), true); } };
  inp.click();
};
$('#map-go').onclick = e => busy(e.currentTarget, async () => {
  if (!files['map-drop']) throw new Error(t('err.NO_FILE'));
  const j = await api('map', {file: files['map-drop'], rules: rulesJson()});
  const color = Object.fromEntries(rules.map(r => [r.name, r.color]));
  $('#map-table').innerHTML = `<table><tr><th>${esc(t('map.rule'))}</th><th class="num">${esc(t('map.items'))}</th></tr>` +
    j.counts.map(([n, c]) => `<tr><td><span class="chip" style="cursor:default"><span class="dot" style="background:${color[n] || '#9e9e9e'}"></span>${esc(n === 'Unmatched' ? t('map.unmatched') : n)}</span></td><td class="num">${c}</td></tr>`).join('') + '</table>';
  mapView.show(j.geojson, j.groups);
  offerDownload('#map-res', j.file);
});
rerenders.push(() => { if (rules.length) paintRules(); });

// ================================================================== Presentations
let placeholders = [], columns = [];
function checkPlaceholders() {
  if (!placeholders.length) return;
  const cols = new Set([...columns.map(c => c.toLowerCase()), '_n', 'total_items', 'total_itens']);
  $('#ppt-ph').innerHTML = `<p class="muted" style="margin-top:10px">${esc(t(columns.length ? 'ppt.ph_check' : 'ppt.ph'))}</p><div class="chips">` +
    placeholders.map(m => `<span class="chip ${columns.length && !cols.has(m.toLowerCase()) ? 'bad' : 'on'}">{{${esc(m)}}}</span>`).join('') + '</div>';
}
dropzone('ppt-template', async a => {
  const j = await api('slides/info', {template: a});
  placeholders = j.placeholders;
  $('#ppt-slide').innerHTML = Array.from({length: j.slides}, (_, i) => `<option value="${i + 1}" ${i === Math.min(1, j.slides - 1) ? 'selected' : ''}>${i + 1}</option>`).join('');
  if (!placeholders.length) $('#ppt-ph').innerHTML = `<div class="log"><div class="err">${esc(t('ppt.no_ph'))}</div></div>`;
  checkPlaceholders();
});
dropzone('ppt-data', async a => {
  const j = await api('data/info', {data: a});
  columns = j.columns;
  $('#ppt-cols').innerHTML = `<p class="muted" style="margin-top:10px">${esc(t('ppt.rows', {n: j.rows}))}</p><div class="chips">` + columns.map(c => `<span class="chip">${esc(c)}</span>`).join('') + '</div>';
  checkPlaceholders();
});
$$('[name=ppt-mode]').forEach(r => r.onchange = () => {
  const rep = $('[name=ppt-mode]:checked').value === 'rep';
  $('#ppt-op-rep').style.display = rep ? '' : 'none'; $('#ppt-op-many').style.display = rep ? 'none' : '';
});
$('#ppt-go').onclick = e => busy(e.currentTarget, async () => {
  if (!files['ppt-template']) throw new Error(t('ppt.need_template'));
  if (!files['ppt-data']) throw new Error(t('ppt.need_data'));
  const rep = $('[name=ppt-mode]:checked').value === 'rep';
  const j = await api('slides', {template: files['ppt-template'], data: files['ppt-data'], repeat_slide: rep ? +$('#ppt-slide').value : 0, name: $('#ppt-name').value});
  const list = j.files.length > 6 ? [...j.files.slice(0, 5), t('ppt.more', {n: j.files.length - 5})] : j.files;
  $('#ppt-log').innerHTML = `<div class="ok">${esc(rep ? t('ppt.done_rep', {n: j.count}) : t('ppt.done_many', {n: j.count}))}</div>` + list.map(f => `<div>${esc(f)}</div>`).join('');
  offerDownload('#ppt-res', j.file);
});
rerenders.push(checkPlaceholders);

// ================================================================== Tools
const coordTable = rows => `<table style="margin-top:14px"><tr><th>Datum</th><th>Lat / Lon</th><th>UTM</th><th>EPSG</th></tr>` +
  rows.map(l => `<tr><td><b>${esc(l.datum)}</b></td><td>${l.lat}<br>${l.lon}</td><td>${esc(l.utm)}</td><td>${l.epsg}</td></tr>`).join('') + '</table>';
const mapsLink = (lat, lon) => `<p class="muted"><a href="https://maps.google.com/?q=${lat},${lon}" target="_blank">${esc(t('tools.open_maps'))} ↗</a></p>`;
$('#co-go').onclick = e => busy(e.currentTarget, async () => {
  const j = await api('coord', {text: $('#co-text').value, datum: $('#co-datum').value});
  $('#co-res').innerHTML = coordTable(j.rows) + mapsLink(j.rows[0].lat, j.rows[0].lon);
});
$('#co-text').onkeydown = e => e.key === 'Enter' && $('#co-go').click();
async function geocodeShow(address) {
  const j = await api('geocode', {address});
  $('#ge-res').innerHTML = `<p class="muted" style="margin-top:14px">${esc(j.place.label)}</p>` + coordTable(j.rows) + mapsLink(j.place.lat, j.place.lon);
}
$('#ge-go').onclick = e => busy(e.currentTarget, () => geocodeShow($('#ge-address').value));
autocomplete($('#ge-address'), $('#ge-ac'), p => geocodeShow(p.label).catch(err => toast(err.message, true)));
$('#ge-address').addEventListener('keydown', e => e.key === 'Enter' && $('#ge-go').click());

dropzone('qt-drop');
$('#qt-go').onclick = e => busy(e.currentTarget, async () => {
  if (!files['qt-drop']) throw new Error(t('err.NO_FILE'));
  const j = await api('takeoff', {file: files['qt-drop'], scale: +$('#qt-scale').value || null});
  const n = v => v ? v.toLocaleString(LANG === 'pt' ? 'pt-BR' : 'en', {maximumFractionDigits: 2}) : '';
  $('#qt-res').innerHTML = `<table style="margin-top:14px"><tr><th>${esc(t('tools.layer'))}</th><th>${esc(t('tools.block'))}</th><th class="num">${esc(t('tools.count'))}</th><th class="num">${esc(t('tools.length'))}</th><th class="num">${esc(t('tools.area'))}</th></tr>` +
    j.rows.map(r => `<tr><td>${esc(r.layer)}</td><td>${esc(r.block)}</td><td class="num">${r.count}</td><td class="num">${n(r.length_m)}</td><td class="num">${n(r.area_m2)}</td></tr>`).join('') + '</table>';
  const b = document.createElement('button'); b.className = 'btn sec sm'; b.style.marginTop = '12px'; b.textContent = t('tools.csv');
  b.onclick = () => save(j.file); $('#qt-res').appendChild(b);
});

const ptView = new Viewer('pt-map');
dropzone('pt-drop', async a => {
  const j = await api('data/info', {data: a});
  const opts = (sel, none) => (none ? `<option value="">${esc(none)}</option>` : '') + j.columns.map(c => `<option ${c === sel ? 'selected' : ''}>${esc(c)}</option>`).join('');
  const find = re => j.columns.find(c => re.test(c)) || '';
  $('#pt-op').style.display = '';
  const reE = /^(e|x|este|leste|east|easting|utm_?e|coord_?e)$/i, reN = /^(n|y|norte|north|northing|utm_?n|coord_?n)$/i;
  const utm = !find(/^lat/i) && find(reE);
  $('#pt-type').value = utm ? 'utm' : 'geo'; ptType();
  $('#pt-a').innerHTML = opts(utm ? find(reE) : find(/^lat/i));
  $('#pt-b').innerHTML = opts(utm ? find(reN) : find(/^(lon|lng|long)/i));
  $('#pt-name').innerHTML = opts(find(/^(nome|name|id|codigo|código|code)$/i), t('tools.row_number'));
  $('#pt-group').innerHTML = opts('', t('tools.no_group'));
});
function ptType() {
  const utm = $('#pt-type').value === 'utm';
  $('#pt-utm').style.display = utm ? '' : 'none';
  $('#pt-la').textContent = t(utm ? 'tools.col_e' : 'tools.col_lat');
  $('#pt-lb').textContent = t(utm ? 'tools.col_n' : 'tools.col_lon');
}
$('#pt-type').onchange = ptType;
$('#pt-go').onclick = e => busy(e.currentTarget, async () => {
  if (!files['pt-drop']) throw new Error(t('err.NO_FILE'));
  const utm = $('#pt-type').value === 'utm';
  const j = await api('points', {file: files['pt-drop'], col_a: $('#pt-a').value, col_b: $('#pt-b').value,
    zone: utm ? $('#pt-zone').value : '', hemisphere: $('#pt-hem').value, datum: $('#pt-datum').value, name: $('#pt-name').value, group_by: $('#pt-group').value});
  $('#pt-log').innerHTML = `<div class="ok">${esc(j.message)}</div>`;
  $('#pt-map').style.display = '';
  ptView.show(j.geojson, j.groups);
  offerDownload('#pt-res', j.file);
});
rerenders.push(() => $('#pt-op').style.display !== 'none' && ptType());

// ------------------------------------------------------------------ quit + start
$('#quit').onclick = async () => {
  if (!confirm(t('side.quit_confirm'))) return;
  try { await api('quit'); } catch (e) { /* server already gone */ }
  document.body.innerHTML = `<div style="margin:auto;text-align:center;color:var(--muted);font:600 15px var(--f-head);text-transform:uppercase;letter-spacing:.1em">${esc(t('side.closed'))}</div>`;
};

// ------------------------------------------------------------------ settings drawer
function setSetting(k, v) {
  settings[k] = v;
  store.set('settings', settings);
  if (k === 'lang') { LANG = v === 'system' ? sysLang() : v; applyI18n(); }
  if (['theme', 'density', 'labels', 'coords', 'glass'].includes(k)) applyLook();
  if (k === 'basemap') Object.values(viewers).forEach(w => w.map && w.setBase(v));
  if (['datum', 'online', 'texts', 'step'].includes(k)) applyDrawingDefaults();
  paintSettings();
}
// Defaults for every new drawing; the CAD options can still override them per drawing.
function applyDrawingDefaults() {
  $('#cad-datum').value = settings.datum;
  $('#cad-online').checked = settings.online;
  $('#cad-skiptx').checked = !settings.texts;
  $('#adj-step').value = settings.step;
}
function paintSettings() {
  $$('#settings select').forEach(el => { el.value = String(settings[el.id.slice(4)]); });
  $$('#settings .switch input').forEach(el => { el.checked = !!settings[el.id.slice(4)]; });
  $$('#settings .seg').forEach(g => g.querySelectorAll('button').forEach(b => {
    const on = b.dataset.v === settings[g.id.slice(4)];
    b.classList.toggle('on', on); b.setAttribute('aria-checked', on);
  }));
  $('#set-saved-n').textContent = t('set.saved_n', {n: store.get('recent', []).length});
  $('#set-clear').disabled = !store.get('recent', []).length;
}
$$('#settings select').forEach(el => el.onchange = () => setSetting(el.id.slice(4), el.value));
$$('#settings .switch input').forEach(el => el.onchange = () => setSetting(el.id.slice(4), el.checked));
$$('#settings .seg button').forEach(b => { b.setAttribute('role', 'radio'); b.onclick = () => setSetting(b.parentElement.id.slice(4), b.dataset.v); });
$('#set-clear').onclick = () => {
  try { localStorage.removeItem('projetista.recent'); } catch (e) { /* private mode */ }
  paintSettings(); toast(t('set.cleared'));
};
$('#set-reset').onclick = () => {
  if (!confirm(t('set.reset_confirm'))) return;
  ['settings', 'recent', 'layers_collapsed'].forEach(k => { try { localStorage.removeItem('projetista.' + k); } catch (e) { /* private mode */ } });
  location.reload();
};
const settingsOpen = () => document.documentElement.classList.contains('settings-open');
function openSettings(open) {
  document.documentElement.classList.toggle('settings-open', open);
  $('#settings').setAttribute('aria-hidden', String(!open));
  if (open) { paintSettings(); setTimeout(() => $('#settings-close').focus(), 60); } else $('#settings-btn').focus();
}
$('#settings-btn').onclick = () => openSettings(!settingsOpen());
$('#settings-close').onclick = () => openSettings(false);
$('#settings-scrim').onclick = () => openSettings(false);
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && settingsOpen()) { e.stopImmediatePropagation(); openSettings(false); }
}, true);
rerenders.push(paintSettings);

// Hide or show the floating panel to see the whole map.
$$('.panel-toggle').forEach(b => b.onclick = () => {
  b.parentElement.classList.toggle('collapsed');
  setTimeout(() => Object.values(viewers).forEach(v => v.map && v.map.invalidateSize()), 320);
});

applyDrawingDefaults();
paintIcons();
applyI18n();
checkConverter();
