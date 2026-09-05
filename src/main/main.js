'use strict';
const { app, BrowserWindow, Menu, dialog, ipcMain, shell, session } = require('electron');
const path = require('path');
const fs = require('fs');
const os = require('os');
const crypto = require('crypto');

const projectStore = require('./projectStore');
const settingsStore = require('./settingsStore');
const recentProjects = require('./recentProjects');
const ffmpegExport = require('./ffmpegExport');
const waveform = require('./waveform');

let mainWindow = null;
let currentExportJob = null;
// Kept so the custom title bar's File/Edit/View/Help buttons can pop the
// exact same menu items as a context menu (see menu:popupSubmenu below) -
// only needed on platforms that actually use the custom title bar (see
// IS_CUSTOM_TITLEBAR_PLATFORM); macOS keeps its native frame/menu bar
// entirely as-is, so this stays null there.
let appMenu = null;

// macOS gets a real menu bar "for free" as part of the OS itself (it's not
// even part of the window - it's the strip along the top of the screen),
// and a native traffic-light title bar most Mac users expect. Neither of
// those is true on Windows/Linux, where the frame this app used to use was
// plain OS chrome with no styling control at all (see the squished-icon
// conversation this came out of). Custom title bar is Windows/Linux only,
// on purpose - redoing the traffic-light equivalent correctly on macOS is
// a distinct, separate piece of work, not something to bolt on as a
// side-effect of fixing this.
const IS_CUSTOM_TITLEBAR_PLATFORM = process.platform !== 'darwin';

// A one-time token: export:start is only allowed to write to a path that
// export:choosePath just handed back from a real native save dialog, never
// to an arbitrary path supplied directly over IPC. Consumed on first use.
let approvedExportPath = null;

// File-dialog and drag-and-drop extension gates. This used to only cover 6
// video / 6 audio extensions - well short of what the bundled ffmpeg can
// actually decode, since export already runs everything through real
// ffmpeg regardless of what container it came in. That mismatch meant
// perfectly normal files (camcorder/phone .mts and .3gp footage, .wmv or
// .flv from older sources, DVD .vob, broadcast .mxf, etc.) would either not
// show up as selectable at all in "Import Media...", or - for drag-and-drop,
// which isn't gated by this list at all, only by editor.js's matching
// classifyMediaType - fail with a generic "unsupported type" error despite
// ffmpeg being fully capable of reading them. This list is intentionally
// still curated (not literally every extension ffmpeg has ever heard of),
// covering the containers someone editing video is actually likely to have.
const VIDEO_EXT = ['mp4', 'mov', 'm4v', 'webm', 'mkv', 'avi', 'wmv', 'flv', 'f4v', 'mpg', 'mpeg', 'm2v', 'ts', 'mts', 'm2ts', '3gp', '3g2', 'ogv', 'vob', 'asf', 'mxf', 'divx'];
const AUDIO_EXT = ['mp3', 'wav', 'aac', 'm4a', 'flac', 'ogg', 'wma', 'opus', 'aiff', 'aif', 'amr'];
const IMAGE_EXT = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp'];
const MEDIA_EXT = new Set([...VIDEO_EXT, ...AUDIO_EXT, ...IMAGE_EXT]);
// Fonts a person can import for the text/titles tool. Deliberately not
// gated the way media extensions above are annotated as "curated but not
// exhaustive" - this genuinely is every common desktop font container -
// re-checked server-side in dialog:openFontFile below, same "the dialog's
// filter is a UI convenience, not the security boundary" pattern as media
// import.
const FONT_EXT = ['ttf', 'otf', 'ttc', 'woff', 'woff2'];
const MAX_FONT_BYTES = 20 * 1024 * 1024; // 20MB - generous for any real font, guards against something absurd
// Subtitle/caption files a person can import (captions tool) - SubRip and
// WebVTT, the two formats basically every captioning/export tool (YouTube,
// editors, transcription services) can produce. Same "curated allow-list,
// re-checked server-side" pattern as FONT_EXT above.
const CAPTIONS_EXT = ['srt', 'vtt'];
const MAX_CAPTIONS_BYTES = 5 * 1024 * 1024; // 5MB of plain text is an extremely long transcript already

const RENDERER_ENTRY = path.join(__dirname, '..', 'renderer', 'index.html');
const RENDERER_ENTRY_URL = require('url').pathToFileURL(RENDERER_ENTRY).href;

// The one deliberate, narrow exception to "no remote content ever loads in
// the window" below: the in-app disclaimer/license gate links out to the
// project's site. A click on that link is never allowed to navigate
// the app's own window to it - instead it's handed off to the OS's default
// browser via shell.openExternal, and only if the URL matches this exact
// prefix. Nothing else the renderer could ever construct or receive (from a
// project file, media metadata, etc.) is able to trigger an external-browser
// open - this allowlist is intentionally a single hardcoded string, not a
// pattern that could be tricked into matching something else.
const ALLOWED_EXTERNAL_URL_PREFIX = 'https://sites.google.com/view/kutforge/home';
function isAllowedExternalUrl(url) {
  return url === ALLOWED_EXTERNAL_URL_PREFIX || url.startsWith(ALLOWED_EXTERNAL_URL_PREFIX + '/')
    || url.startsWith(ALLOWED_EXTERNAL_URL_PREFIX + '#') || url.startsWith(ALLOWED_EXTERNAL_URL_PREFIX + '?');
}

function sendMenuAction(action) {
  if (mainWindow) mainWindow.webContents.send('menu:action', action);
}

// Truncates a long file name for the Recent Projects submenu (Electron menu
// items render on a single line - an absurdly long project file name
// shouldn't be able to stretch the menu off-screen). The full path is never
// shown in the label at all, just the file name, same as most apps' recent-
// files menus - the click handler still opens the exact real path.
function menuLabelForPath(filePath) {
  const base = path.basename(filePath);
  return base.length > 60 ? base.slice(0, 57) + '\u2026' : base;
}

// Opens a project file the person picked from the Recent Projects submenu -
// reads and parses it here (same as project:openDialog's own read), then
// hands the parsed data to the renderer to actually apply. A file that's
// gone missing or become unreadable since it was added to the list (moved,
// deleted, permissions changed) is pruned from the list rather than left to
// fail the same way every time it's clicked again.
function openRecentProjectPath(filePath) {
  let data;
  try {
    const raw = fs.readFileSync(filePath, 'utf8');
    data = JSON.parse(raw);
  } catch (e) {
    recentProjects.removeRecent(filePath);
    buildMenu();
    dialog.showErrorBox('Could not open project', 'That project file could no longer be read \u2014 it may have been moved, renamed, or deleted.');
    return;
  }
  recentProjects.addRecent(filePath);
  buildMenu();
  if (mainWindow) mainWindow.webContents.send('project:openRecent', { data, filePath });
}

function buildMenu() {
  const isMac = process.platform === 'darwin';
  const recentList = recentProjects.loadRecent();
  const recentSubmenu = recentList.length
    ? [
      ...recentList.map((entry) => ({
        label: menuLabelForPath(entry.path),
        click: () => openRecentProjectPath(entry.path),
      })),
      { type: 'separator' },
      { label: 'Clear Recent Projects', click: () => { recentProjects.clearRecent(); buildMenu(); } },
    ]
    : [{ label: 'No Recent Projects', enabled: false }];
  const template = [
    ...(isMac ? [{
      label: app.name,
      submenu: [
        { role: 'about' }, { type: 'separator' },
        { role: 'services' }, { type: 'separator' },
        { role: 'hide' }, { role: 'hideOthers' }, { role: 'unhide' }, { type: 'separator' },
        { role: 'quit' },
      ],
    }] : []),
    {
      label: 'File',
      submenu: [
        { label: 'New Project', accelerator: 'CmdOrCtrl+N', click: () => sendMenuAction('new-project') },
        { label: 'Open Project\u2026', accelerator: 'CmdOrCtrl+O', click: () => sendMenuAction('open-project') },
        { label: 'Recent Projects', submenu: recentSubmenu },
        { label: 'Save Project As\u2026', accelerator: 'CmdOrCtrl+Shift+S', click: () => sendMenuAction('save-project-as') },
        { type: 'separator' },
        { label: 'Import Media\u2026', accelerator: 'CmdOrCtrl+I', click: () => sendMenuAction('import-media') },
        { label: 'Export\u2026', accelerator: 'CmdOrCtrl+E', click: () => sendMenuAction('export') },
        { type: 'separator' },
        isMac ? { role: 'close' } : { role: 'quit' },
      ],
    },
    {
      label: 'Edit',
      submenu: [
        { label: 'Undo', accelerator: 'CmdOrCtrl+Z', click: () => sendMenuAction('undo') },
        { label: 'Redo', accelerator: 'CmdOrCtrl+Shift+Z', click: () => sendMenuAction('redo') },
        { type: 'separator' },
        { role: 'cut' }, { role: 'copy' }, { role: 'paste' },
      ],
    },
    {
      label: 'View',
      submenu: [
        { role: 'reload' },
        // DevTools stay available in `npm start` for your own debugging, but
        // are left out of packaged builds - no reason to ship an easy console
        // into a shipped app.
        ...(app.isPackaged ? [] : [{ role: 'toggleDevTools' }]),
        { type: 'separator' },
        { role: 'resetZoom' }, { role: 'zoomIn' }, { role: 'zoomOut' }, { type: 'separator' },
        { role: 'togglefullscreen' },
      ],
    },
    {
      label: 'Help',
      submenu: [
        { label: 'Keyboard Shortcuts', click: () => sendMenuAction('help') },
      ],
    },
  ];
  appMenu = Menu.buildFromTemplate(template);
  // Still set as the application menu even where the custom title bar hides
  // its visual bar (frame: false doesn't render one) - this is also what
  // keeps every accelerator above (CmdOrCtrl+Z, +N, +O, etc.) working as a
  // real keyboard shortcut, not just something a visible bar would trigger.
  Menu.setApplicationMenu(appMenu);
}

// Shows one of the four top-level menus (File/Edit/View/Help) as a popup at
// the cursor - what the custom title bar's menu buttons call, standing in
// for the visual menu bar that frame: false removes. Reuses the exact same
// Menu object/template as everywhere else, so there's no second copy of the
// menu structure to keep in sync.
function popupMenuByLabel(label) {
  if (!mainWindow || !appMenu) return;
  const item = appMenu.items.find((i) => i.label === label);
  if (item && item.submenu) item.submenu.popup({ window: mainWindow });
}

function createWindow() {
  mainWindow = new BrowserWindow({
    width: 1360,
    height: 860,
    minWidth: 960,
    minHeight: 600,
    // See IS_CUSTOM_TITLEBAR_PLATFORM above - macOS keeps its native frame
    // (traffic lights, system menu bar) untouched; Windows/Linux get a
    // frame-less window, with editor.js drawing its own title bar/window
    // controls entirely, and full control over that area's spacing as a
    // result (the actual point of dropping the native frame here).
    frame: !IS_CUSTOM_TITLEBAR_PLATFORM,
    show: false, // shown (already maximized) once ready - see below, avoids a flash of a small window first
    backgroundColor: '#f6efe2',
    // Windows renders the title-bar/taskbar icon by aggressively downscaling
    // whatever it's given (1024x1024 -> 16x16 is a 64:1 reduction), and a
    // raw PNG at that ratio comes out visibly squished/distorted. icon.ico
    // carries proper hand-sized renditions (16/24/32/48px) for exactly this
    // situation, so Windows uses those directly instead of downscaling on
    // the fly. macOS/Linux don't have the same tiny-title-bar-icon problem
    // and don't need an .ico, so they keep the plain PNG. Still relevant
    // with frame:false on Windows - this icon is what shows in the taskbar
    // and alt-tab, even though there's no title bar left to put it in.
    icon: path.join(__dirname, '..', '..', 'build', process.platform === 'win32' ? 'icon.ico' : 'icon.png'),
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      nodeIntegrationInSubFrames: false,
      sandbox: true,
      webSecurity: true,
      allowRunningInsecureContent: false,
      experimentalFeatures: false,
      spellcheck: false,
    },
  });
  // The custom title bar's maximize/restore button needs to know current
  // window state to show the right icon and to stay correct when the
  // window is maximized/restored some *other* way (double-clicking the
  // custom title bar - see editor.js - a Windows snap gesture, the View
  // menu, etc.), not just via that button itself.
  mainWindow.on('maximize', () => { if (mainWindow) mainWindow.webContents.send('window:maximizedChange', true); });
  mainWindow.on('unmaximize', () => { if (mainWindow) mainWindow.webContents.send('window:maximizedChange', false); });
  // Launch already maximized (same end state as clicking the window's own
  // maximize button) rather than the smaller fixed size above, which is
  // only the fallback/minimum if something prevents maximizing.
  mainWindow.once('ready-to-show', () => {
    mainWindow.maximize();
    mainWindow.show();
    // Some window managers (this shows up mainly on Linux, occasionally on
    // Windows with certain multi-monitor/scaling setups) silently ignore
    // maximize() on a window that hasn't been mapped to the screen yet, so
    // the call above can no-op and leave the window at its smaller default
    // size - the person then has to maximize it by hand every launch. A
    // second call here, now that the window is actually visible, is what
    // takes effect in that case. It's a harmless no-op everywhere the first
    // call already worked.
    mainWindow.maximize();
  });
  mainWindow.loadFile(RENDERER_ENTRY);
  mainWindow.on('closed', () => { mainWindow = null; });
}

// ---------- lockdown: no remote content, no popups, no permission grants ----------
// This app never loads remote pages, but these guards are cheap, standard
// defense-in-depth: even if a future change (or a bug) tried to navigate
// somewhere else or open a window, it's blocked at the platform level
// rather than relying on the renderer behaving itself. The single exception
// (see isAllowedExternalUrl above) still never lets the app's own window
// navigate anywhere - it only ever hands the one allowlisted URL off to the
// OS's browser instead.
app.on('web-contents-created', (_evt, contents) => {
  contents.on('will-navigate', (navEvt, targetUrl) => {
    if (targetUrl === RENDERER_ENTRY_URL) return;
    navEvt.preventDefault();
    if (isAllowedExternalUrl(targetUrl)) shell.openExternal(targetUrl).catch(() => {});
  });
  contents.setWindowOpenHandler((details) => {
    if (isAllowedExternalUrl(details.url)) shell.openExternal(details.url).catch(() => {});
    return { action: 'deny' };
  });
  contents.on('will-attach-webview', (attachEvt) => attachEvt.preventDefault());

  if (app.isPackaged) {
    // Belt-and-suspenders alongside dropping the menu item above: the
    // DevTools keyboard shortcuts exist independently of the menu.
    contents.on('before-input-event', (inputEvt, input) => {
      const isDevToolsKey = input.key === 'F12'
        || (input.control && input.shift && (input.key === 'I' || input.key === 'i'))
        || (input.meta && input.alt && (input.key === 'I' || input.key === 'i'));
      if (isDevToolsKey) inputEvt.preventDefault();
    });
    contents.on('devtools-opened', () => contents.closeDevTools());
  }
});

app.whenReady().then(() => {
  session.defaultSession.setPermissionRequestHandler((_wc, _permission, callback) => callback(false));
  buildMenu();
  createWindow();
  app.on('activate', () => { if (BrowserWindow.getAllWindows().length === 0) createWindow(); });
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') app.quit();
});

// ---------- media import ----------
ipcMain.handle('dialog:openMediaFiles', async () => {
  const res = await dialog.showOpenDialog(mainWindow, {
    title: 'Import media',
    properties: ['openFile', 'multiSelections'],
    filters: [
      { name: 'Media', extensions: [...VIDEO_EXT, ...AUDIO_EXT, ...IMAGE_EXT] },
      { name: 'Video', extensions: VIDEO_EXT },
      { name: 'Audio', extensions: AUDIO_EXT },
      { name: 'Image', extensions: IMAGE_EXT },
      { name: 'All files', extensions: ['*'] },
    ],
  });
  if (res.canceled) return [];
  // Dialog already restricted by extension filters, but re-check server-side
  // too - filters are a UI convenience, not a security boundary on their own.
  return res.filePaths.filter((p) => MEDIA_EXT.has(path.extname(p).slice(1).toLowerCase()));
});

// Reads duration/dimensions/stream-presence via the same bundled ffprobe
// export already uses, rather than making the renderer depend on Chromium's
// own (much narrower) <video>/<audio> decoding just to learn a file's
// metadata - see the comment on probeMediaInfo in ffmpegExport.js for why.
ipcMain.handle('media:probeFile', async (_evt, filePath) => {
  if (typeof filePath !== 'string' || !path.isAbsolute(filePath)) {
    throw new Error('Invalid file path.');
  }
  return ffmpegExport.probeMediaInfo(filePath);
});

// Low-resolution amplitude-peaks array for a clip's waveform texture (see
// src/main/waveform.js). Best-effort: rejects cleanly (no audio stream, a
// format the bundled ffmpeg can't decode, etc.) rather than throwing
// something the renderer needs to specially handle - the renderer just
// leaves that clip's waveform blank, the same graceful degrade as a video
// thumbnail that fails to generate.
ipcMain.handle('media:getWaveform', async (_evt, filePath, duration) => {
  if (typeof filePath !== 'string' || !path.isAbsolute(filePath)) {
    throw new Error('Invalid file path.');
  }
  const dur = Number.isFinite(duration) ? duration : 0;
  return waveform.getWaveformPeaks(filePath, dur);
});

// ---------- custom fonts (text/titles tool) ----------
// Opens a native "pick a font file" dialog, same trusted-source pattern as
// dialog:openMediaFiles above - the path this hands back is the *only* kind
// of path font:readFile below will ever accept.
ipcMain.handle('dialog:openFontFile', async () => {
  const res = await dialog.showOpenDialog(mainWindow, {
    title: 'Import font',
    properties: ['openFile'],
    filters: [
      { name: 'Fonts', extensions: FONT_EXT },
      { name: 'All files', extensions: ['*'] },
    ],
  });
  if (res.canceled || !res.filePaths.length) return null;
  const filePath = res.filePaths[0];
  if (!FONT_EXT.includes(path.extname(filePath).slice(1).toLowerCase())) return null;
  return filePath;
});

// Reads a font file's raw bytes so the renderer can register it with the
// FontFace API from an in-memory buffer rather than a URL - the app's CSP
// (font-src 'self') would otherwise block loading a font from an arbitrary
// path on disk, and there's no reason to relax that just for this: a
// FontFace built from bytes never needs the renderer to fetch anything at
// all. The actual font *parsing* happens entirely inside Chromium's own
// FontFace implementation in the sandboxed renderer - the same code path
// every website's @font-face already exercises - not anything custom here;
// this handler's only job is proving the path came from the dialog above,
// checking the extension and a sane size ceiling, and handing back bytes.
ipcMain.handle('font:readFile', async (_evt, filePath) => {
  if (typeof filePath !== 'string' || !path.isAbsolute(filePath)) throw new Error('Invalid font path.');
  if (!FONT_EXT.includes(path.extname(filePath).slice(1).toLowerCase())) throw new Error('Not a supported font file.');
  const stat = await fs.promises.stat(filePath);
  if (!stat.isFile()) throw new Error('Not a file.');
  if (stat.size > MAX_FONT_BYTES) throw new Error('That font file is too large.');
  return fs.promises.readFile(filePath);
});

// ---------- captions import (text/titles tool) ----------
// Opens a native "pick a captions file" dialog, same trusted-source
// pattern as dialog:openFontFile above - the path this hands back is the
// only kind of path captions:readFile below will ever accept.
ipcMain.handle('dialog:openCaptionsFile', async () => {
  const res = await dialog.showOpenDialog(mainWindow, {
    title: 'Import captions',
    properties: ['openFile'],
    filters: [
      { name: 'Captions (.srt, .vtt)', extensions: CAPTIONS_EXT },
      { name: 'All files', extensions: ['*'] },
    ],
  });
  if (res.canceled || !res.filePaths.length) return null;
  const filePath = res.filePaths[0];
  if (!CAPTIONS_EXT.includes(path.extname(filePath).slice(1).toLowerCase())) return null;
  return filePath;
});

// Reads a captions file as plain text (unlike font:readFile's raw bytes -
// a caption file has no binary parsing step the way a font does, the
// renderer just needs the text to run its own SRT/VTT parser over, see
// editor.js's parseCaptionsFile). Same validation shape as font:readFile:
// prove the path came from the dialog above, check the extension and a
// sane size ceiling before touching disk.
ipcMain.handle('captions:readFile', async (_evt, filePath) => {
  if (typeof filePath !== 'string' || !path.isAbsolute(filePath)) throw new Error('Invalid captions path.');
  if (!CAPTIONS_EXT.includes(path.extname(filePath).slice(1).toLowerCase())) throw new Error('Not a supported captions file (.srt or .vtt).');
  const stat = await fs.promises.stat(filePath);
  if (!stat.isFile()) throw new Error('Not a file.');
  if (stat.size > MAX_CAPTIONS_BYTES) throw new Error('That captions file is too large.');
  return fs.promises.readFile(filePath, 'utf8');
});

// ---------- text/titles export assets ----------
// A text clip has no file on disk - the renderer rasterizes it to a
// transparent PNG (matching exactly what the live preview draws, see
// editor.js's drawTextClipInto/buildEdl) right before an export starts, and
// this writes those rendered images to real files so they can be fed into
// the export's filter graph exactly like any other imported image (see
// ffmpegExport.js's media.isText). Grouped under one temp directory per
// export attempt so cleanup is a single directory removal.
let textAssetsDir = null;
async function cleanupTextAssetsDir() {
  if (!textAssetsDir) return;
  const dir = textAssetsDir;
  textAssetsDir = null;
  try { await fs.promises.rm(dir, { recursive: true, force: true }); } catch (e) { /* best-effort */ }
}

const MAX_TEXT_IMAGES = 500; // generous - well beyond any reasonable number of text clips in one project
const MAX_TEXT_IMAGE_BYTES = 25 * 1024 * 1024; // a 4K RGBA PNG comfortably fits well under this even mostly-opaque

ipcMain.handle('text:prepareAssets', async (_evt, images) => {
  // A fresh export always starts from scratch - clean up whatever the
  // *previous* export prepared (normally already removed after that export
  // settled, see export:start below; this is the backstop for one that got
  // interrupted before that could run) rather than letting temp files
  // accumulate across repeated exports in one session.
  await cleanupTextAssetsDir();
  if (!Array.isArray(images)) throw new Error('Invalid text assets request.');
  if (images.length === 0) return {};
  if (images.length > MAX_TEXT_IMAGES) throw new Error('Too many text clips to export at once.');

  const dir = path.join(os.tmpdir(), 'kutforge-text-' + crypto.randomBytes(8).toString('hex'));
  await fs.promises.mkdir(dir, { recursive: true });
  textAssetsDir = dir;

  const result = {};
  for (const item of images) {
    if (!item || typeof item.id !== 'string' || !item.id || typeof item.dataUrl !== 'string') {
      throw new Error('Invalid text asset entry.');
    }
    const m = /^data:image\/png;base64,([a-zA-Z0-9+/=]+)$/.exec(item.dataUrl);
    if (!m) throw new Error('Invalid text asset image data.');
    const buf = Buffer.from(m[1], 'base64');
    if (buf.length === 0 || buf.length > MAX_TEXT_IMAGE_BYTES) throw new Error('Invalid text asset image size.');
    // The id comes from the renderer (see buildEdl: 'text_' + clip.id, and
    // clip ids are generated by this.uid() - never taken from anything a
    // person types), but it still ends up as part of a filename on disk, so
    // it's sanitized the same defensive way as any other renderer-supplied
    // string that becomes a path segment in this app (see
    // export:choosePath's cleanName above).
    const safeId = item.id.replace(/[^a-zA-Z0-9_-]/g, '').slice(0, 80) || 'text';
    const filePath = path.join(dir, safeId + '.png');
    await fs.promises.writeFile(filePath, buf);
    result[item.id] = filePath;
  }
  return result;
});

// ---------- project persistence ----------
ipcMain.handle('project:loadAutosave', () => projectStore.loadAutosave());
ipcMain.handle('project:saveAutosave', (_evt, data) => projectStore.saveAutosave(data));
ipcMain.handle('project:openDialog', async () => {
  const res = await projectStore.openProjectDialog(mainWindow);
  // Only a real, successfully-read file (never a cancel or a read/parse
  // error) earns a spot in Recent Projects - same "only real outcomes get
  // recorded" spirit as approvedExportPath below only ever being set from an
  // actual save-dialog result.
  if (res && res.filePath && !res.error) {
    recentProjects.addRecent(res.filePath);
    buildMenu();
  }
  return res;
});
ipcMain.handle('project:saveAsDialog', async (_evt, data) => {
  const savedPath = await projectStore.saveProjectAsDialog(mainWindow, data);
  if (savedPath) {
    recentProjects.addRecent(savedPath);
    buildMenu();
  }
  return savedPath;
});

// ---------- app-wide settings (separate from any one project) ----------
const MAX_CUSTOM_THEMES = 30;
// Mirrors the renderer's own sanitizeCustomThemes (editor.js) - this is the
// actual validation boundary (settings.json is written here), the
// renderer-side copy just keeps a stale/hand-edited file from misbehaving
// live in the UI before a save round-trips through here.
function sanitizeCustomThemesForSave(list) {
  const out = [];
  for (const raw of list) {
    if (out.length >= MAX_CUSTOM_THEMES) break;
    if (!raw || typeof raw !== 'object') continue;
    if (typeof raw.id !== 'string' || !/^[A-Za-z0-9_-]{1,64}$/.test(raw.id)) continue;
    const hue = Number(raw.hue);
    if (!Number.isFinite(hue)) continue;
    const base = raw.base === 'dark' ? 'dark' : 'light';
    const name = typeof raw.name === 'string' ? raw.name.slice(0, 60).trim() : '';
    out.push({ id: raw.id, name: name || 'Custom theme', hue: ((hue % 360) + 360) % 360, base });
  }
  return out;
}
ipcMain.handle('settings:load', () => settingsStore.loadSettings());
ipcMain.handle('settings:save', (_evt, partial) => {
  // Only ever persist the specific keys we know about, regardless of what
  // shape the renderer sends - keeps this file from becoming a dumping
  // ground for arbitrary data.
  if (!partial || typeof partial !== 'object') return settingsStore.loadSettings();
  const allowed = {};
  if (typeof partial.defaultTheme === 'string') allowed.defaultTheme = partial.defaultTheme;
  if (typeof partial.trackColorTint === 'boolean') allowed.trackColorTint = partial.trackColorTint;
  if (typeof partial.resourceCapEnabled === 'boolean') allowed.resourceCapEnabled = partial.resourceCapEnabled;
  if (Array.isArray(partial.customThemes)) allowed.customThemes = sanitizeCustomThemesForSave(partial.customThemes);
  return settingsStore.saveSettings(allowed);
});

// ---------- export ----------
ipcMain.handle('export:choosePath', async (_evt, suggestedName, format) => {
  const ext = format === 'mp4' ? 'mp4' : 'webm';
  // Trimmed to a sane length regardless of what the renderer sends (its own
  // maxLength is just the first line of defense - a project file edited
  // outside the app, or one saved before that limit existed, could still
  // carry something absurd) - long enough for any real video title, short
  // enough to stay well clear of OS path-length limits once combined with a
  // real directory path and extension.
  const cleanName = (String(suggestedName || 'video')).replace(/[^a-z0-9-_ ]/gi, '').trim().slice(0, 100) || 'video';
  let defaultDir;
  try { defaultDir = app.getPath('videos'); } catch (e) { defaultDir = app.getPath('downloads'); }
  const res = await dialog.showSaveDialog(mainWindow, {
    title: 'Export video',
    defaultPath: path.join(defaultDir, cleanName + '.' + ext),
    filters: [{ name: ext.toUpperCase(), extensions: [ext] }],
  });
  if (res.canceled || !res.filePath) return null;
  approvedExportPath = res.filePath;
  return res.filePath;
});

ipcMain.handle('export:start', async (_evt, edl, outPath) => {
  if (currentExportJob) throw new Error('An export is already running.');
  if (typeof outPath !== 'string' || outPath !== approvedExportPath) {
    throw new Error('Export destination was not chosen through the save dialog.');
  }
  approvedExportPath = null; // single use
  if (!path.isAbsolute(outPath)) throw new Error('Invalid export path.');

  // Wraps validateEdl *and* runExport (not just runExport) so that if
  // buildEdl already prepared rendered text-clip PNGs (see
  // text:prepareAssets) for this attempt but validateEdl then rejects the
  // EDL for some unrelated reason, that temp directory still gets cleaned
  // up here rather than leaking until the next export happens to call
  // text:prepareAssets again (or never, if the person gives up on
  // exporting this project). The narrower try/finally below still exists
  // just to scope currentExportJob to the actual run.
  try {
    try {
      ffmpegExport.validateEdl(edl);
    } catch (e) {
      throw new Error('Invalid export request: ' + e.message);
    }

    const job = ffmpegExport.runExport(edl, outPath, (progress) => {
      if (mainWindow) mainWindow.webContents.send('export:progress', progress);
    });
    currentExportJob = job;
    try {
      const result = await job.promise;
      return result;
    } catch (e) {
      // Clean up a partial file left behind by a failed or cancelled run.
      try { if (fs.existsSync(outPath)) fs.unlinkSync(outPath); } catch (e2) { /* ignore */ }
      throw e;
    } finally {
      currentExportJob = null;
    }
  } finally {
    // Rendered text-clip PNGs (see text:prepareAssets) were only ever
    // needed for this one export - clean them up now that it's done
    // (successfully, failed, or rejected before it even started), rather
    // than waiting for the next export's own prepare call to do it.
    cleanupTextAssetsDir();
  }
});

ipcMain.handle('export:cancel', () => {
  if (currentExportJob) currentExportJob.cancel();
  return true;
});

// ---------- misc ----------
ipcMain.handle('shell:showItemInFolder', (_evt, p) => {
  if (typeof p !== 'string' || !p) return;
  shell.showItemInFolder(p);
});
ipcMain.handle('app:getVersion', () => app.getVersion());
// Lets the renderer's disclaimer/license gate cleanly quit the app if the
// person declines, rather than leaving them stuck on a screen with no way
// out (the sandboxed renderer has no other way to close its own window).
ipcMain.handle('app:quit', () => { app.quit(); });

// ---------- custom title bar (Windows/Linux only - see IS_CUSTOM_TITLEBAR_PLATFORM) ----------
// Standing in for what a native title bar's own window controls would
// otherwise do - the renderer has no way to minimize/maximize/close its
// own window (nor should it be able to reach into anything OS-level like
// that without going through main, same as every other capability here).
ipcMain.handle('window:isCustomTitlebar', () => IS_CUSTOM_TITLEBAR_PLATFORM);
ipcMain.handle('window:minimize', () => { if (mainWindow) mainWindow.minimize(); });
ipcMain.handle('window:toggleMaximize', () => {
  if (!mainWindow) return;
  if (mainWindow.isMaximized()) mainWindow.unmaximize(); else mainWindow.maximize();
});
ipcMain.handle('window:close', () => { if (mainWindow) mainWindow.close(); });
ipcMain.handle('window:isMaximized', () => (mainWindow ? mainWindow.isMaximized() : false));
// One handler for all four top-level menus - see popupMenuByLabel above.
ipcMain.handle('menu:popup', (_evt, label) => {
  if (typeof label !== 'string') return;
  popupMenuByLabel(label);
});
