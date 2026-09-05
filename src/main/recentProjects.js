'use strict';
const fs = require('fs');
const path = require('path');
const { app } = require('electron');

// A small MRU list of project files the person has explicitly opened or
// saved-as (never the autosave slot - that's not a file they picked, see
// projectStore.js). Lets the File menu offer a "Recent Projects" submenu
// instead of only New / Open / Save As. Distinct from both projectStore.js
// (the actual project content) and settingsStore.js (app-wide preferences
// unrelated to any file path) - this is specifically an ordered list of
// paths, so it gets its own small store rather than being bolted onto
// either of those.
function recentProjectsPath() {
  return path.join(app.getPath('userData'), 'recent-projects.json');
}

const MAX_RECENT = 8;

// Every read is validated the same defensive way the rest of this app
// treats anything that round-trips through a JSON file on disk (see
// sanitizeLoadedProject in editor.js) - a hand-edited or corrupted file
// here should just quietly fall back to "no recent projects" rather than
// throwing and breaking the File menu.
function readRaw() {
  try {
    const raw = fs.readFileSync(recentProjectsPath(), 'utf8');
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((e) => e && typeof e.path === 'string' && e.path && Number.isFinite(e.openedAt));
  } catch (e) {
    return [];
  }
}

function writeRaw(list) {
  try {
    fs.mkdirSync(path.dirname(recentProjectsPath()), { recursive: true });
    fs.writeFileSync(recentProjectsPath(), JSON.stringify(list), 'utf8');
  } catch (e) {
    // Best-effort - a failure to persist the *list of recent files* isn't
    // worth surfacing to the person; the menu just won't remember it next
    // launch.
  }
}

// Pruned on every read (not just lazily on open failure): a file that's
// been moved, renamed, or deleted since it was last opened would otherwise
// sit in the menu as a dead entry indefinitely. This keeps the menu
// trustworthy - everything listed is something that will actually open -
// at the cost of a handful of sync existsSync calls, on a list capped at
// MAX_RECENT entries, only when the File menu is (re)built.
function loadRecent() {
  const list = readRaw();
  const pruned = list.filter((e) => {
    try { return fs.statSync(e.path).isFile(); } catch (e2) { return false; }
  });
  if (pruned.length !== list.length) writeRaw(pruned);
  return pruned;
}

function addRecent(filePath) {
  if (typeof filePath !== 'string' || !filePath) return loadRecent();
  const list = readRaw().filter((e) => e.path !== filePath);
  list.unshift({ path: filePath, openedAt: Date.now() });
  const capped = list.slice(0, MAX_RECENT);
  writeRaw(capped);
  return capped;
}

function removeRecent(filePath) {
  const list = readRaw().filter((e) => e.path !== filePath);
  writeRaw(list);
  return list;
}

function clearRecent() {
  writeRaw([]);
}

module.exports = { loadRecent, addRecent, removeRecent, clearRecent, MAX_RECENT };
