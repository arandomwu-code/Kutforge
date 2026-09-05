const html = htm.bind(preact.h);

class VideoEditor extends preact.Component {
  state = {
    // Gate shown on every launch, before anything else in the app runs -
    // see componentDidMount/agreeToDisclaimer. Not persisted anywhere on
    // purpose: it's meant to appear every time, not just on first run.
    disclaimerAgreed: false,
    disclaimerChecked: false,
    projectName: 'My Video',
    // Drives the "Saved Xm ago" indicator next to the project name (see
    // renderHeader/saveStatusVm) - saveStatus cycles 'idle' -> 'saving' ->
    // 'saved' (or 'error') each time saveProjectDebounced's timer actually
    // fires; lastSavedAt is only ever set on a confirmed-successful write,
    // so it always reflects the last time the project was ACTUALLY written
    // to disk, not just the last time a save was attempted.
    saveStatus: 'idle',
    lastSavedAt: null,
    aspect: (this.props && this.props.defaultAspect) || '16:9',
    // Whether the person has ever explicitly picked an aspect ratio
    // (dropdown click) this project, vs. it still being whatever the
    // default/auto-detected value is - see nearestAspectKey/
    // appendMediaToTrack for the one-time auto-detect this guards.
    aspectUserSet: false,
    selectedClipIds: [],
    media: [],
    // Custom fonts imported for the text/titles tool - referenced by path
    // on disk, same "never copied into the project" philosophy as media
    // (see hydrateFontsFromSaved). Distinct from `media`: these aren't
    // placed on the timeline themselves, they're just made available to
    // pick from a text clip's font list.
    fonts: [],
    tracks: [
      { id: 'v2', type: 'video', name: 'Video 2', muted: false },
      { id: 'v1', type: 'video', name: 'Video 1', muted: false },
      { id: 'a1', type: 'audio', name: 'Audio 1', muted: false },
    ],
    clips: [],
    selectedClipId: null,
    playhead: 0,
    isPlaying: false,
    zoom: 50,
    showExport: false,
    showHelp: false,
    exportRunning: false,
    exportDone: false,
    exportError: null,
    exportSavedNote: '',
    exportProgress: 0,
    exportResolution: '1080p',
    exportFormat: 'mp4',
    exportSpeed: 'balanced',
    // Empty until the export dialog is first opened, at which point it's
    // seeded from the project name - but once the person types their own
    // value, it's never silently overwritten again (see openExport).
    exportFileName: '',
    exportFps: parseInt((this.props && this.props.defaultExportFps) || '60', 10),
    exportPhase: '',
    canUndo: false,
    canRedo: false,
    // Set only while actively dragging a clip (move or trim) if the current
    // pointer position is close enough to snap to the playhead or another
    // clip's edge - drives the thin snap-indicator line in the timeline.
    // Cleared on mouseup. See computeSnapCandidates/applySnap below.
    snappedX: null,
    // The preview <canvas>'s own on-screen box, in pixels relative to its
    // offsetParent (the preview stage's position:relative container) -
    // kept in sync by a ResizeObserver (see setPreviewCanvas) rather than
    // measured on demand, because the canvas is sized by its own intrinsic
    // width/height plus max-width/max-height:92% CSS, not a fixed size
    // this component controls directly, so its rendered box can change on
    // a window resize, an aspect-ratio switch, or a side panel opening -
    // none of which otherwise touch this component's own state. Drives
    // previewTextBox in render(), the move/resize overlay drawn on top of
    // a selected, currently-visible text clip. Starts all-zero (width 0
    // means "not measured yet") so that overlay stays hidden until the
    // first real measurement lands, instead of flashing at the wrong spot.
    previewRect: { left: 0, top: 0, width: 0, height: 0 },
    toast: null,
    contextMenu: null,
    theme: 'cream',
    defaultTheme: 'cream',
    // User-created themes (see deriveCustomTheme) - {id, name, hue, base}.
    // Loaded from app settings in loadSettings, never from a project file.
    customThemes: [],
    // Transient (not persisted) draft state for the "create/edit custom
    // theme" panel in the Theme menu - null when that panel is closed.
    // {editingId: string|null, name, hue, base}
    themeEditorDraft: null,
    trackColorTint: true,
    resourceCapEnabled: false,
    appVersion: '',
    showThemeMenu: false,
    showAspectMenu: false,
    showAdjustMenu: false,
    // Custom title bar (Windows/Linux only) - see main.js's
    // IS_CUSTOM_TITLEBAR_PLATFORM and componentDidMount below.
    isCustomTitlebar: false,
    isMaximized: false,
  };

  currentTime = 0;
  mediaElsByClip = {};
  imageEls = {};
  // clip.id -> offscreen <canvas> reused every frame for chroma-keyed
  // clips (see drawClipInto/chromaKeyedCanvas) - plain instance dict, same
  // reasoning as mediaElsByClip/imageEls above; cleaned up alongside
  // mediaElsByClip wherever a clip is deleted.
  chromaKeyCanvases = {};
  trackLaneEls = {};
  // ---------- waveforms ----------
  // audioPeaksByMedia/waveformCanvasEls/clipWaveformParams are all plain
  // instance dicts, not React state, same reasoning as mediaElsByClip/
  // imageEls above: peaks data can be a few thousand numbers per media item
  // and is purely a rendering concern (redrawn imperatively into a <canvas>,
  // see drawWaveformCanvas), not something that needs to trigger a Preact
  // re-render on its own.
  audioPeaksByMedia = {}; // mediaId -> { bucketsPerSecond, data: number[] }
  waveformCanvasEls = {}; // clipId -> <canvas> element
  clipWaveformParams = {}; // clipId -> { mediaId, inPoint, duration, zoom, color } - rebuilt fresh every renderVals() call

  // ---------- transition-picker preview swatches ----------
  // transitionType -> <canvas> element for the small looping animated
  // preview shown next to each option in the Transition picker (see
  // renderFadePanel/startTransitionPreviewLoop) - same "plain instance
  // dict, not Preact state" reasoning as the waveform canvases above.
  transitionPreviewCanvasEls = {};

  // ---------- text/titles ----------
  // Font families already registered with document.fonts this session -
  // guards against re-registering (and re-reading the file over IPC for)
  // the same custom font twice, e.g. if hydrateFontsFromSaved runs again
  // after re-opening the same project.
  _loadedFontFamilies = new Set();
  undoStack = [];
  redoStack = [];
  dragCtx = null;
  scrubbing = false;
  _idCounter = 0;
  _uiSyncCounter = 0;
  _saveTimer = null;
  _toastTimer = null;
  timelineContentEl = null;
  previewCanvasEl = null;
  currentProjectPath = null;

  uid = () => 'id' + (++this._idCounter) + Math.random().toString(36).slice(2, 7);

  fmtTime = (seconds) => {
    if (!isFinite(seconds) || seconds < 0) seconds = 0;
    const h = Math.floor(seconds / 3600);
    const m = Math.floor((seconds % 3600) / 60);
    const s = Math.floor(seconds % 60);
    if (h > 0) return h + ':' + String(m).padStart(2, '0') + ':' + String(s).padStart(2, '0');
    return m + ':' + String(s).padStart(2, '0');
  };

  fmtBytes = (bytes) => {
    if (bytes > 1e9) return (bytes / 1e9).toFixed(1) + ' GB';
    if (bytes > 1e6) return (bytes / 1e6).toFixed(0) + ' MB';
    return Math.max(1, Math.round(bytes / 1e3)) + ' KB';
  };

  totalDuration = () => {
    let max = 0;
    this.state.clips.forEach(c => { max = Math.max(max, c.start + c.duration); });
    return max;
  };

  // ---------- lifecycle ----------
  componentDidMount() {
    // Project/settings loading (and everything else that makes this a
    // working editor rather than an empty shell) only starts once the
    // disclaimer/license gate has been agreed to - see agreeToDisclaimer().
    window.addEventListener('mousemove', this.handleWindowMouseMove);
    window.addEventListener('mouseup', this.handleWindowMouseUp);
    window.addEventListener('keydown', this.handleKeyDown);
    window.addEventListener('click', this.handleGlobalClick);
    window.kutforgeAPI.onMenuAction(this.handleMenuAction);
    window.kutforgeAPI.onOpenRecentProject(this.handleOpenRecentProject);
    window.kutforgeAPI.onExportProgress(this.handleExportProgress);
    window.kutforgeAPI.getAppVersion().then(v => this.setState({ appVersion: v })).catch(() => {});
    // The custom title bar (Windows/Linux - see main.js) needs to know both
    // whether it should render at all, and the window's current maximized
    // state, to show the right maximize-vs-restore icon and stay correct if
    // the window gets maximized/restored some other way (double-clicking
    // the title bar itself, a Windows snap gesture, the View menu, etc.),
    // not just via its own button.
    window.kutforgeAPI.isCustomTitlebar().then(v => this.setState({ isCustomTitlebar: v })).catch(() => {});
    window.kutforgeAPI.isWindowMaximized().then(v => this.setState({ isMaximized: v })).catch(() => {});
    window.kutforgeAPI.onWindowMaximizedChange(v => this.setState({ isMaximized: v }));
    // Keeps the "Saved Xm ago" header text (see saveStatusVm) advancing on
    // its own even while nothing else in the app is happening - a plain
    // forceUpdate rather than a setState, since there's no actual state to
    // change here (lastSavedAt itself hasn't moved, only how long ago it
    // reads), and a setState would risk re-triggering componentDidUpdate's
    // own change-detection logic for no reason.
    this._saveStatusTickId = setInterval(() => this.forceUpdate(), 20000);
    // Test-only hook: lets the Playwright smoke harness (test/ui_smoke.js)
    // reach into the running component to drive/inspect state directly for
    // things that are impractical through real UI events alone (e.g.
    // asserting on exact clip geometry). Gated behind a window flag that's
    // never set by the packaged app or its index.html, so this is dead code
    // in production - only a harness that explicitly sets
    // window.__KUTFORGE_TEST__ before the script loads can reach it.
    if (window.__KUTFORGE_TEST__) window.__kfInstance = this;
  }

  // ---------- disclaimer / license gate ----------
  toggleDisclaimerChecked = () => this.setState(s => ({ disclaimerChecked: !s.disclaimerChecked }));

  agreeToDisclaimer = () => {
    if (!this.state.disclaimerChecked) return;
    this.setState({ disclaimerAgreed: true });
    this.initAsync();
    this.drawOnce();
  };

  declineDisclaimer = () => {
    if (window.kutforgeAPI.quitApp) window.kutforgeAPI.quitApp();
  };

  // ---------- custom title bar (Windows/Linux only) ----------
  minimizeWindow = () => window.kutforgeAPI.minimizeWindow();
  toggleMaximizeWindow = () => window.kutforgeAPI.toggleMaximizeWindow();
  closeWindow = () => window.kutforgeAPI.closeWindow();
  popupMenu = (label) => window.kutforgeAPI.popupMenu(label);

  handleMenuAction = (action) => {
    if (!this.state.disclaimerAgreed) return; // gate not yet agreed to - ignore native menu actions too
    if (action === 'undo') this.undo();
    else if (action === 'redo') this.redo();
    else if (action === 'import-media') this.triggerFileInput();
    else if (action === 'export') this.openExport();
    else if (action === 'new-project') this.newProject();
    else if (action === 'open-project') this.openProjectFromDisk();
    else if (action === 'save-project-as') this.saveProjectAs();
    else if (action === 'help') this.setState(s => ({ showHelp: !s.showHelp }));
  };

  componentWillUnmount() {
    window.removeEventListener('mousemove', this.handleWindowMouseMove);
    window.removeEventListener('mouseup', this.handleWindowMouseUp);
    window.removeEventListener('keydown', this.handleKeyDown);
    window.removeEventListener('click', this.handleGlobalClick);
    if (this.timelineScrollEl && this._wheelHandler) this.timelineScrollEl.removeEventListener('wheel', this._wheelHandler);
    if (this.tracksAreaEl && this._tracksAreaScrollHandler) this.tracksAreaEl.removeEventListener('scroll', this._tracksAreaScrollHandler);
    cancelAnimationFrame(this.rafId);
    if (this._fadeRafId != null) cancelAnimationFrame(this._fadeRafId);
    this.stopTransitionPreviewLoop();
    if (this._saveStatusTickId != null) clearInterval(this._saveStatusTickId);
    if (this._previewResizeObserver) { this._previewResizeObserver.disconnect(); this._previewResizeObserver = null; }
  }

  handleGlobalClick = () => { if (this.state.contextMenu || this.state.showThemeMenu || this.state.showAspectMenu) this.setState({ contextMenu: null, showThemeMenu: false, showAspectMenu: false }); };

  componentDidUpdate(prevProps, prevState) {
    const changed = prevState.clips !== this.state.clips || prevState.tracks !== this.state.tracks ||
      prevState.media !== this.state.media || prevState.aspect !== this.state.aspect;
    if (changed || prevState.projectName !== this.state.projectName) this.saveProjectDebounced();
    if (changed && !this._loopActive) this.drawOnce();
    // Waveform canvases are redrawn imperatively (see drawWaveformCanvas) -
    // a clip's own on-screen *position* moves for free via ordinary CSS
    // (the canvas is a plain child of the clip's own positioned div), but
    // its *content* (which slice of the source audio to show, at what
    // pixel density) depends on duration/inPoint/zoom, none of which have
    // their own dedicated change-tracking here - so this just redraws
    // whenever the clip list or zoom level changed at all, rather than
    // trying to diff exactly what moved. Cheap enough in practice (a few
    // hundred px of per-clip canvas width) not to need finer-grained
    // tracking.
    if (prevState.clips !== this.state.clips || prevState.zoom !== this.state.zoom) this.drawAllWaveforms();
    // Transition-picker preview swatches (see drawTransitionPreviewStatic):
    // each swatch redraws its own still poster frame the moment it mounts
    // (previewRef) using the theme active at that instant, so a theme
    // switch while the picker happens to be open is the one other time
    // they need a nudge to stay in sync with the new colors.
    if (prevState.theme !== this.state.theme) this.redrawAllTransitionPreviewStatics();
  }

  // ---------- waveforms ----------
  // Kicks off a best-effort peaks fetch for one media item - never awaited
  // by its caller, never throws into the caller's own flow. A file with no
  // audio, or one the bundled ffmpeg can't decode, just rejects quietly and
  // that media's clips stay plain color blocks, the same graceful degrade
  // the sidebar thumbnail already uses when Chromium's <video> can't decode
  // a file ffprobe reads fine.
  requestWaveform = (mediaId, filePath, duration) => {
    window.kutforgeAPI.getWaveform(filePath, duration).then((peaks) => {
      this.audioPeaksByMedia[mediaId] = peaks;
      this.redrawWaveformsForMedia(mediaId);
    }).catch(() => { /* no usable audio for this file - leave it plain */ });
  };

  redrawWaveformsForMedia = (mediaId) => {
    Object.keys(this.clipWaveformParams).forEach((clipId) => {
      if (this.clipWaveformParams[clipId].mediaId === mediaId) this.drawWaveformCanvas(clipId);
    });
  };

  drawAllWaveforms = () => {
    Object.keys(this.clipWaveformParams).forEach((clipId) => this.drawWaveformCanvas(clipId));
  };

  // Draws one clip's waveform slice into its own <canvas> (a plain
  // absolutely-positioned child of the clip's own div - see
  // renderTimelinePanel - so it's automatically clipped to the clip's
  // rounded corners and never needs repositioning itself as the clip moves,
  // only redrawing when its content actually needs to change). Reads the
  // canvas's own layout size (clientWidth/Height) rather than recomputing
  // duration*zoom, since the clip div - and this canvas, sized to 100% of
  // it - has its own minimum-width floor for very short clips (see
  // renderVals) that duplicating here could drift out of sync with.
  drawWaveformCanvas = (clipId) => {
    const canvas = this.waveformCanvasEls[clipId];
    const params = this.clipWaveformParams[clipId];
    if (!canvas || !params) return;
    const cssW = canvas.clientWidth || Math.max(1, Math.round(params.duration * params.zoom));
    const cssH = canvas.clientHeight || 48;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const pxW = Math.max(1, Math.round(cssW * dpr));
    const pxH = Math.max(1, Math.round(cssH * dpr));
    if (canvas.width !== pxW) canvas.width = pxW;
    if (canvas.height !== pxH) canvas.height = pxH;
    const ctx = canvas.getContext('2d');
    ctx.clearRect(0, 0, pxW, pxH);
    const peaks = this.audioPeaksByMedia[params.mediaId];
    if (!peaks || !peaks.data || !peaks.data.length) return;
    const { data, bucketsPerSecond } = peaks;
    const total = data.length;
    ctx.fillStyle = params.color || 'rgba(255,255,255,0.4)';
    const mid = pxH / 2;
    for (let x = 0; x < pxW; x++) {
      const tSec = params.inPoint + (x / pxW) * params.duration;
      let idx = Math.floor(tSec * bucketsPerSecond);
      if (idx < 0) idx = 0; else if (idx >= total) idx = total - 1;
      const amp = data[idx] || 0;
      const barH = Math.max(1, amp * pxH * 0.92);
      ctx.fillRect(x, mid - barH / 2, 1, barH);
    }
  };

  initAsync = async () => {
    await this.loadSettings();
    await this.loadProject();
  };

  // ---------- app-wide settings ----------
  loadSettings = async () => {
    try {
      const settings = await window.kutforgeAPI.loadSettings();
      this.setState({
        defaultTheme: (settings && settings.defaultTheme) || 'cream',
        trackColorTint: settings && typeof settings.trackColorTint === 'boolean' ? settings.trackColorTint : true,
        resourceCapEnabled: settings && typeof settings.resourceCapEnabled === 'boolean' ? settings.resourceCapEnabled : false,
        // settings.json is a local file, but it's still data read back off
        // disk rather than a value this session wrote a moment ago - same
        // "coerce or drop, don't trust the shape" treatment a loaded
        // project file gets (sanitizeLoadedProject and friends), just for
        // a much smaller/simpler shape.
        customThemes: this.sanitizeCustomThemes(settings && settings.customThemes),
      });
    } catch (e) { /* keep the built-in defaults */ }
  };

  MAX_CUSTOM_THEMES = 30;

  sanitizeCustomThemes = (list) => {
    if (!Array.isArray(list)) return [];
    const out = [];
    for (const raw of list) {
      if (out.length >= this.MAX_CUSTOM_THEMES) break;
      if (!raw || typeof raw !== 'object') continue;
      if (typeof raw.id !== 'string' || !/^[A-Za-z0-9_-]{1,64}$/.test(raw.id)) continue;
      const hue = Number(raw.hue);
      if (!Number.isFinite(hue)) continue;
      const base = raw.base === 'dark' ? 'dark' : 'light';
      const name = typeof raw.name === 'string' ? raw.name.slice(0, 60).trim() : '';
      out.push({ id: raw.id, name: name || 'Custom theme', hue: ((hue % 360) + 360) % 360, base });
    }
    return out;
  };

  setDefaultTheme = (key) => {
    this.setState({ defaultTheme: key });
    window.kutforgeAPI.saveSettings({ defaultTheme: key }).catch(() => {});
    this.showToast('"' + this.resolveTheme(key).label + '" set as default theme');
  };

  toggleTrackColorTint = (e) => {
    e.stopPropagation();
    const value = !this.state.trackColorTint;
    this.setState({ trackColorTint: value });
    window.kutforgeAPI.saveSettings({ trackColorTint: value }).catch(() => {});
  };

  // Whatever the person leaves this set to before starting an export becomes
  // the new default for next time too - same "sticky toggle" pattern as
  // trackColorTint above.
  toggleResourceCap = () => {
    const value = !this.state.resourceCapEnabled;
    this.setState({ resourceCapEnabled: value });
    window.kutforgeAPI.saveSettings({ resourceCapEnabled: value }).catch(() => {});
  };

  // ---------- persistence ----------
  // Media is referenced by its real path on disk (no browser sandbox to
  // work around), so a project is just a small JSON document - no blob
  // store needed. componentDidUpdate() below autosaves it to a file in the
  // app's userData folder on every change, and it's reloaded on startup.
  // "Open Project..." / "Save Project As..." (File menu) work the same way
  // but let the person pick where the .kutforgeproj.json file lives.
  // Generous but bounded - same reasoning as MAX_SAVED_FONTS just below:
  // a project file is arbitrary JSON from disk (hand-edited, corrupted, or
  // crafted), and without a cap here a media array with an absurd entry
  // count would get mapped into `imageEls`/`requestWaveform` calls and
  // rendered into that many sidebar cards with nothing to stop it -
  // exactly the failure mode MAX_SAVED_FONTS/MAX_TEXT_CLIPS already guard
  // against for fonts and text clips. 2000 imported media files in one
  // project is already far beyond realistic use.
  MAX_LOADED_MEDIA = 2000;
  hydrateMediaFromSaved = (savedMedia) => {
    // savedMedia is expected to be an array of { id, path, ... } - but a
    // project file is just JSON on disk, so nothing guarantees that: it
    // could be hand-edited, come from a future/older version of the app, or
    // (via File > Open Project, which accepts any .json) not be a Kutforge
    // project at all. Silently drop anything that isn't array-shaped or
    // that's missing the fields the rest of the app assumes exist, rather
    // than letting a malformed file throw here - a throw this early runs
    // before any state is touched, so it would otherwise make "Open
    // Project..." fail with no explanation and no recovery.
    const list = Array.isArray(savedMedia) ? savedMedia : [];
    const validList = list.filter(m => m && typeof m === 'object' && typeof m.id === 'string' && typeof m.path === 'string');
    const truncated = validList.length > this.MAX_LOADED_MEDIA;
    const media = validList
      .slice(0, this.MAX_LOADED_MEDIA)
      .map(m => ({ ...m, url: window.kutforgeAPI.pathToFileUrl(m.path) }));
    // This wholesale-replaces the project's media list (this is only ever
    // called from applyLoadedProject - opening a project or reloading the
    // autosave), so the previous project's decoded Image objects are about
    // to become unreachable from state.media. But imageEls is a plain
    // instance dict, not React state, so nothing else clears it - without
    // resetting it here, every image from every project ever opened in this
    // running app session stays referenced (and un-garbage-collectable)
    // forever, growing the longer the app is used. Resetting it here, right
    // before repopulating with the new project's own images, is what
    // actually lets the old ones go.
    this.imageEls = {};
    // Same reasoning as imageEls just above: a plain instance dict keyed by
    // the *previous* project's mediaIds, which would otherwise sit there
    // unreachable-but-unreleased for the rest of the session every time a
    // project is opened/reloaded.
    this.audioPeaksByMedia = {};
    media.forEach(m => {
      if (m.type === 'image') {
        const img = new Image();
        img.src = m.url;
        this.imageEls[m.id] = img;
      } else {
        // Unlike buildMediaItem (fresh import, where probeMediaFile's
        // hasAudio result is trusted to skip the request entirely for a
        // silent file), a saved project's media entry might predate the
        // hasAudio field altogether (an older autosave/project file) - so
        // this always attempts it rather than gating on a flag that might
        // not exist. A file with no audio just rejects quietly either way
        // (see requestWaveform).
        this.requestWaveform(m.id, m.path, m.duration);
      }
    });
    return { media, truncated };
  };

  // Mirrors hydrateMediaFromSaved: a saved project's `fonts` list is just
  // {id, name, family, path} JSON, so it's validated defensively the same
  // way, then each one is re-registered with document.fonts by reading its
  // bytes over IPC again (see importFont) - best-effort per font, so one
  // font whose file has since moved or been deleted doesn't stop the rest
  // of the project (or its other fonts) from loading.
  // Capped the same defensive way as buildEdl's MAX_TEXT_CLIPS - a project
  // file with an absurd number of font entries would otherwise fire that
  // many readFontFile IPC round-trips on every load (each one at least a
  // filesystem stat, even for entries that fail fast). 200 imported fonts
  // in one project is already far beyond realistic use.
  MAX_SAVED_FONTS = 200;
  hydrateFontsFromSaved = (savedFonts) => {
    const list = Array.isArray(savedFonts) ? savedFonts : [];
    const fonts = list.filter(f => f && typeof f === 'object'
      && typeof f.id === 'string' && f.id
      && typeof f.name === 'string'
      && typeof f.family === 'string' && f.family
      && typeof f.path === 'string' && f.path)
      .slice(0, this.MAX_SAVED_FONTS);
    fonts.forEach(f => this.registerFontFamily(f.family, f.path));
    return fonts;
  };

  // Defensive validation for anything that ends up here from disk (an
  // autosave that predates a field, a hand-edited or corrupted project
  // file, or a completely unrelated .json someone picked in the Open
  // Project dialog). Every field is individually checked and coerced to a
  // safe default rather than trusting the saved shape - the goal is that a
  // bad project file can only ever fail to load cleanly, never throw
  // partway through and leave the editor in a broken, half-applied state.
  // Same defensive cap as MAX_LOADED_MEDIA/MAX_SAVED_FONTS, sized to match
  // ffmpegExport.js's own MAX_CLIPS (5000) - no point letting more clips
  // load into the editor than an export could ever actually accept.
  MAX_LOADED_CLIPS = 5000;
  sanitizeLoadedProject = (saved) => {
    if (!saved || typeof saved !== 'object') throw new Error('not a project file');
    // Collected instead of toasted immediately at each individual
    // truncation point below (media/tracks/clips) - showToast just
    // overwrites state.toast, and all of these run synchronously in the
    // same tick, so a file that happens to trip more than one cap at once
    // would otherwise have every notice but the last silently clobbered
    // before it ever painted. One combined toast at the end can't lose one.
    const truncationNotes = [];
    const { media, truncated: mediaTruncated } = this.hydrateMediaFromSaved(saved.media);
    if (mediaTruncated) truncationNotes.push(`media (kept the first ${this.MAX_LOADED_MEDIA})`);
    const validMediaIds = new Set(media.map(m => m.id));
    const tracksIn = Array.isArray(saved.tracks) ? saved.tracks : null;
    const validTracksIn = (tracksIn || [])
      .filter(t => t && typeof t === 'object' && typeof t.id === 'string' && (t.type === 'video' || t.type === 'audio'));
    // Same per-type cap addVideoTrack/addAudioTrack already enforce when a
    // person adds tracks by hand (MAX_TRACKS_PER_TYPE) - a loaded project
    // shouldn't be able to end up with more of either type than the UI
    // itself would ever let you create. Keeps the first N of each type in
    // file order, which for video tracks is also stack order (index 0 =
    // topmost), so this can't reorder what's visible, only trim from the
    // bottom of an oversized stack.
    let videoTrackCount = 0, audioTrackCount = 0, videoTracksTruncated = false, audioTracksTruncated = false;
    const tracks = validTracksIn.filter((t) => {
      if (t.type === 'video') {
        if (videoTrackCount >= this.MAX_TRACKS_PER_TYPE) { videoTracksTruncated = true; return false; }
        videoTrackCount++; return true;
      }
      if (audioTrackCount >= this.MAX_TRACKS_PER_TYPE) { audioTracksTruncated = true; return false; }
      audioTrackCount++; return true;
    }).map(t => ({ id: t.id, type: t.type, name: typeof t.name === 'string' ? t.name : (t.type === 'video' ? 'Video' : 'Audio'), muted: !!t.muted }));
    // Named per type that actually got trimmed - a project with 40 video
    // tracks and 2 audio tracks shouldn't be told "audio was trimmed too"
    // when it wasn't.
    if (videoTracksTruncated && audioTracksTruncated) {
      truncationNotes.push(`tracks (kept the first ${this.MAX_TRACKS_PER_TYPE} video and ${this.MAX_TRACKS_PER_TYPE} audio)`);
    } else if (videoTracksTruncated) {
      truncationNotes.push(`video tracks (kept the first ${this.MAX_TRACKS_PER_TYPE})`);
    } else if (audioTracksTruncated) {
      truncationNotes.push(`audio tracks (kept the first ${this.MAX_TRACKS_PER_TYPE})`);
    }
    const validTrackIds = new Set(tracks.map(t => t.id));
    const fonts = this.hydrateFontsFromSaved(saved.fonts);
    const validFontIds = new Set(fonts.map(f => f.id));
    const clipsIn = Array.isArray(saved.clips) ? saved.clips : [];
    const validClipsIn = clipsIn.filter(c => {
      if (!c || typeof c !== 'object' || typeof c.id !== 'string' || !validTrackIds.has(c.trackId)
        || !Number.isFinite(c.start) || !Number.isFinite(c.duration)) return false;
      if (c.type === 'text') return true; // no mediaId to validate - see sanitizeTextClip below
      return validMediaIds.has(c.mediaId);
    });
    if (validClipsIn.length > this.MAX_LOADED_CLIPS) truncationNotes.push(`clips (kept the first ${this.MAX_LOADED_CLIPS})`);
    const clips = validClipsIn.slice(0, this.MAX_LOADED_CLIPS)
      .map(c => c.type === 'text' ? this.sanitizeTextClip(c, validFontIds) : this.sanitizeMediaClip(c));
    if (truncationNotes.length) {
      this.showToast(`This project was too large to load in full, so it was trimmed: ${truncationNotes.join('; ')}.`);
    }
    return {
      projectName: typeof saved.projectName === 'string' && saved.projectName.trim() ? saved.projectName : 'My Video',
      theme: typeof saved.theme === 'string' ? saved.theme : this.state.defaultTheme,
      aspect: this.ASPECT_RATIOS.some(a => a.key === saved.aspect) ? saved.aspect : '16:9',
      aspectUserSet: true, // a saved project's aspect was already chosen (or auto-detected) - never re-auto-detect over it
      // Falls back to the built-in starter tracks (rather than an empty
      // array) if the file had none valid - every project needs at least
      // one video and one audio track for clips to live on.
      tracks: tracks.length ? tracks : [
        { id: 'v2', type: 'video', name: 'Video 2', muted: false },
        { id: 'v1', type: 'video', name: 'Video 1', muted: false },
        { id: 'a1', type: 'audio', name: 'Audio 1', muted: false },
      ],
      media, fonts, clips,
    };
  };

  // A text clip's `text.fontId` might reference a custom font that didn't
  // survive hydrateFontsFromSaved (missing file, failed to parse, etc.) -
  // rather than reject the whole clip (sanitizeLoadedProject's normal
  // per-field-coerce approach, not "drop the object"), fall it back to the
  // default built-in font, same graceful degrade as removeFont.
  // fontSize/content are also clamped here, not just relied on to already
  // be in range - the live UI (the size slider's min/max, the textarea's
  // maxlength) only bounds what *that UI* can produce, but a project file
  // is arbitrary JSON from disk (hand-edited, corrupted, or an older/newer
  // app version) and drawTextClipInto has no clamp of its own: an
  // unclamped fontSize like 1e9 would ask canvas to lay out and rasterize
  // a font sized a fraction of the way to infinity, and an unbounded
  // content string (no spaces to wrap on) would hand fillText a
  // multi-megabyte single "word" - both cheap ways for a bad file to hang
  // or crash the tab. Same defensive spirit as the rest of
  // sanitizeLoadedProject.
  // Non-text (video/audio/image) clips loaded from a project file get the
  // same defensive-clamp treatment sanitizeTextClip gives text clips below -
  // in particular `speed`, which the live editor/preview trusts directly
  // (syncMediaElements sets it as playbackRate, trim/split math divides by
  // it) with no clamp of its own. validateEdl already rejects an
  // out-of-range/non-finite/non-positive speed at export time, so this only
  // matters for a hand-edited or corrupted project file loaded into the
  // live UI - but there it could otherwise produce NaN/negative/backwards
  // seeking before export ever runs. Range matches validateEdl's own
  // MIN_CLIP_SPEED/MAX_CLIP_SPEED ([0.1, 8]); falls back to 1 (normal
  // speed) rather than dropping the clip. inPoint is likewise clamped to a
  // non-negative finite number, falling back to 0.
  sanitizeMediaClip = (c) => {
    const speed = Number.isFinite(c.speed) ? Math.max(0.1, Math.min(8, c.speed)) : 1;
    const inPoint = Number.isFinite(c.inPoint) && c.inPoint >= 0 ? c.inPoint : 0;
    const ck = (c.chromaKey && typeof c.chromaKey === 'object') ? c.chromaKey : {};
    const chromaKey = {
      enabled: !!ck.enabled,
      color: /^#[0-9a-fA-F]{6}$/.test(ck.color) ? ck.color : '#00b140',
      similarity: Number.isFinite(ck.similarity) ? Math.max(1, Math.min(100, ck.similarity)) : 40,
      blend: Number.isFinite(ck.blend) ? Math.max(0, Math.min(100, ck.blend)) : 8,
    };
    const dn = (c.denoise && typeof c.denoise === 'object') ? c.denoise : {};
    const denoise = {
      enabled: !!dn.enabled,
      strength: Number.isFinite(dn.strength) ? Math.max(0, Math.min(100, dn.strength)) : 40,
    };
    return { ...c, speed, inPoint, chromaKey, denoise };
  };

  // Caps how many keyframe points a hand-edited/corrupt project file can
  // load per property - matches MAX_KEYFRAMES_PER_PROP, the same cap the
  // live UI enforces when adding keyframes one at a time (see
  // setTextKeyframeValueAtPlayhead), so a loaded file can never end up in
  // a state the UI itself couldn't have produced.
  sanitizeTextKeyframeArray = (arr, maxT, vMin, vMax) => {
    if (!Array.isArray(arr)) return [];
    const out = [];
    for (const k of arr) {
      if (!k || typeof k !== 'object') continue;
      if (!Number.isFinite(k.t) || !Number.isFinite(k.v)) continue;
      const t = Math.max(0, Math.min(maxT, k.t));
      const v = Math.max(vMin, Math.min(vMax, k.v));
      out.push({ t, v });
      if (out.length >= this.MAX_KEYFRAMES_PER_PROP) break;
    }
    return this.sortKeyframesInPlace(out);
  };

  sanitizeTextClip = (c, validFontIds) => {
    const text = (c.text && typeof c.text === 'object') ? c.text : {};
    const fontId = (this.builtinFonts[text.fontId] || validFontIds.has(text.fontId)) ? text.fontId : 'figtree';
    const fontSize = Number.isFinite(text.fontSize) ? Math.max(1, Math.min(40, text.fontSize)) : 7;
    const bgOpacity = Number.isFinite(text.bgOpacity) ? Math.max(0, Math.min(100, text.bgOpacity)) : 55;
    const opacity = Number.isFinite(text.opacity) ? Math.max(0, Math.min(100, text.opacity)) : 100;
    const content = typeof text.content === 'string' ? text.content.slice(0, 2000) : 'Text';
    // Same clamp the live drag handler applies (updateTextDragFromEvent) -
    // a hand-edited or otherwise corrupt project file shouldn't be able to
    // push the free-drag offset somewhere drawTextClipInto never clamps.
    const offsetX = Number.isFinite(text.offsetX) ? Math.max(-48, Math.min(48, text.offsetX)) : 0;
    const offsetY = Number.isFinite(text.offsetY) ? Math.max(-48, Math.min(48, text.offsetY)) : 0;
    // Keyframe times are clamped to this clip's own (already-validated,
    // see sanitizeLoadedProject) duration - a keyframe past the end of its
    // own clip could never be reached by any local time drawTextClipInto
    // ever computes.
    const maxT = Number.isFinite(c.duration) ? Math.max(0, c.duration) : 0;
    const kfIn = (text.keyframes && typeof text.keyframes === 'object') ? text.keyframes : {};
    const keyframes = {
      offsetX: this.sanitizeTextKeyframeArray(kfIn.offsetX, maxT, -48, 48),
      offsetY: this.sanitizeTextKeyframeArray(kfIn.offsetY, maxT, -48, 48),
      fontSize: this.sanitizeTextKeyframeArray(kfIn.fontSize, maxT, 1, 40),
      opacity: this.sanitizeTextKeyframeArray(kfIn.opacity, maxT, 0, 100),
    };
    return { ...c, mediaId: null, text: { ...this.defaultTextProps(), ...text, fontId, fontSize, bgOpacity, opacity, content, offsetX, offsetY, keyframes } };
  };

  applyLoadedProject = (saved) => {
    if (!saved) return;
    const clean = this.sanitizeLoadedProject(saved);
    this.undoStack = []; this.redoStack = [];
    this.setState({
      projectName: clean.projectName, theme: clean.theme, aspect: clean.aspect, aspectUserSet: clean.aspectUserSet,
      tracks: clean.tracks, media: clean.media, fonts: clean.fonts, clips: clean.clips,
      selectedClipId: null, selectedClipIds: [], canUndo: false, canRedo: false,
    });
    this.seek(0);
  };

  loadProject = async () => {
    try {
      const saved = await window.kutforgeAPI.loadAutosavedProject();
      if (saved) this.applyLoadedProject(saved);
      else this.setState({ theme: this.state.defaultTheme }); // first launch, no project yet
    } catch (e) { /* ignore corrupt/missing save */ }
  };

  currentProjectSnapshot = () => {
    const { projectName, aspect, tracks, clips, media, fonts, theme } = this.state;
    const mediaMeta = media.map(({ url, ...rest }) => rest);
    return { projectName, aspect, tracks, clips, media: mediaMeta, fonts, theme };
  };

  saveProjectDebounced = () => {
    clearTimeout(this._saveTimer);
    this._saveTimer = setTimeout(() => {
      this.setState({ saveStatus: 'saving' });
      window.kutforgeAPI.saveAutosavedProject(this.currentProjectSnapshot())
        .then(() => this.setState({ saveStatus: 'saved', lastSavedAt: Date.now() }))
        // A failed autosave shouldn't throw into the caller (componentDidUpdate) or
        // silently look identical to a successful one - the indicator switches to
        // an explicit "Autosave failed" instead, see saveStatusVm.
        .catch(() => this.setState({ saveStatus: 'error' }));
    }, 1000);
  };

  // Turns saveStatus/lastSavedAt into the label/tooltip/color the header
  // shows next to the project name (renderHeader) - Google Docs-style
  // "Saved a few minutes ago" wording. Called fresh on every render, plus
  // on a slow standalone tick (see componentDidMount's _saveStatusTickId)
  // so the relative wording keeps advancing even while nothing else is
  // changing (idle, nothing to redraw for any other reason).
  saveStatusVm = () => {
    const { saveStatus, lastSavedAt } = this.state;
    if (saveStatus === 'saving') {
      return { label: 'Saving…', title: 'Autosaving your project now', color: 'rgba(var(--ink-rgb),0.55)' };
    }
    if (saveStatus === 'error') {
      return { label: 'Autosave failed', title: 'The last autosave attempt failed - your latest changes may not be saved to disk yet', color: '#a83232' };
    }
    if (!lastSavedAt) return { label: '', title: '', color: 'rgba(var(--ink-rgb),0.55)' };
    const secs = Math.max(0, Math.floor((Date.now() - lastSavedAt) / 1000));
    const label = secs < 60 ? 'Saved just now'
      : secs < 3600 ? `Saved ${Math.floor(secs / 60)}m ago`
      : 'Saved at ' + new Date(lastSavedAt).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
    return { label, title: 'Last autosaved at ' + new Date(lastSavedAt).toLocaleTimeString(), color: 'rgba(var(--ink-rgb),0.5)' };
  };

  newProject = () => {
    if (!confirm('Start a new project? Unsaved changes to the current one will be lost.')) return;
    this.undoStack = []; this.redoStack = [];
    this.currentProjectPath = null;
    // Same leak this is fixing in hydrateMediaFromSaved: imageEls is a
    // plain instance dict, not React state, so clearing state.media below
    // doesn't release the Image objects it held on its own - without this,
    // every image from every project worked on in this session stays
    // referenced forever. mediaElsByClip is reset too, defensively - Preact
    // already cleans that one up itself as the old clips' <video>/<audio>
    // elements unmount, but there's no downside to being explicit here
    // rather than relying on that timing.
    this.imageEls = {};
    this.mediaElsByClip = {};
    this.audioPeaksByMedia = {};
    this.setState({
      projectName: 'My Video', media: [], fonts: [], clips: [], selectedClipId: null, selectedClipIds: [],
      theme: this.state.defaultTheme, aspectUserSet: false,
      tracks: [
        { id: 'v2', type: 'video', name: 'Video 2', muted: false },
        { id: 'v1', type: 'video', name: 'Video 1', muted: false },
        { id: 'a1', type: 'audio', name: 'Audio 1', muted: false },
      ],
      canUndo: false, canRedo: false,
    });
    this.seek(0);
  };

  openProjectFromDisk = async () => {
    const res = await window.kutforgeAPI.openProjectDialog();
    if (!res) return;
    if (res.error) { this.showToast(res.error); return; }
    // res.data is only guaranteed to be valid JSON (see projectStore.js) -
    // not a valid Kutforge project. applyLoadedProject/sanitizeLoadedProject
    // validate the shape defensively, but this catch is the backstop: it's
    // what turns "picked the wrong .json file" into a clear toast instead
    // of the Open action silently doing nothing.
    try {
      this.applyLoadedProject(res.data);
      this.currentProjectPath = res.filePath;
    } catch (e) {
      this.showToast('That file doesn\u2019t look like a valid Kutforge project.');
    }
  };

  saveProjectAs = async () => {
    const savedPath = await window.kutforgeAPI.saveProjectAsDialog(this.currentProjectSnapshot());
    if (savedPath) { this.currentProjectPath = savedPath; this.showToast('Project saved'); }
  };

  // Fired from the native File > Recent Projects submenu (see main.js's
  // openRecentProjectPath) - main has already read+parsed the file; this
  // just applies it the same defensive way Open Project… does, since a
  // recent-projects entry is just as capable of pointing at a file that's
  // since become invalid (hand-edited, from a future app version, etc.) as
  // one picked fresh from the file dialog.
  handleOpenRecentProject = ({ data, filePath }) => {
    if (!this.state.disclaimerAgreed) return; // gate not yet agreed to - ignore, same as handleMenuAction
    try {
      this.applyLoadedProject(data);
      this.currentProjectPath = filePath;
    } catch (e) {
      this.showToast('That file doesn’t look like a valid Kutforge project.');
    }
  };

  // ---------- media import ----------
  handleNameChange = (e) => this.setState({ projectName: e.target.value });
  // If they clear the name entirely and click away, fall back to a sensible
  // default rather than leaving the project visibly nameless - matches the
  // same "never leaves a name field blank" behavior as the export dialog's
  // file-name field below.
  handleNameBlur = () => {
    if (!this.state.projectName.trim()) this.setState({ projectName: 'My Video' });
  };

  triggerFileInput = async () => {
    const paths = await window.kutforgeAPI.openMediaDialog();
    if (paths && paths.length) this.addFiles(paths);
  };
  handleSidebarDrop = (e) => {
    e.preventDefault();
    const files = Array.from(e.dataTransfer.files || []);
    const paths = files.map(f => window.kutforgeAPI.getPathForFile(f)).filter(Boolean);
    if (paths.length) this.addFiles(paths);
  };
  handleSidebarDragOver = (e) => e.preventDefault();

  addFiles = async (paths) => {
    for (const p of paths) {
      try {
        const item = await this.buildMediaItem(p);
        this.setState(s => ({ media: [...s.media, item] }));
      } catch (e) {
        this.showToast('Could not import ' + this.basename(p));
      }
    }
  };

  basename = (p) => (p || '').split(/[\\/]/).pop();

  classifyMediaType = (p) => {
    const ext = this.basename(p).split('.').pop().toLowerCase();
    // Keep this list in sync with VIDEO_EXT/AUDIO_EXT in main.js - that one
    // gates the "Import Media..." dialog, this one is what actually decides
    // how a file gets handled (and is the *only* gate for drag-and-drop,
    // which bypasses the dialog's filter entirely).
    if (['mp4', 'mov', 'm4v', 'webm', 'mkv', 'avi', 'wmv', 'flv', 'f4v', 'mpg', 'mpeg', 'm2v', 'ts', 'mts', 'm2ts', '3gp', '3g2', 'ogv', 'vob', 'asf', 'mxf', 'divx'].includes(ext)) return 'video';
    if (['mp3', 'wav', 'aac', 'm4a', 'flac', 'ogg', 'wma', 'opus', 'aiff', 'aif', 'amr'].includes(ext)) return 'audio';
    if (['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp'].includes(ext)) return 'image';
    return null;
  };

  // Media is referenced by its path on disk - the file is never copied.
  // Duration/width/height come from the bundled ffprobe (via
  // window.kutforgeAPI.probeMediaFile), not from the HTML5 <video>/<audio>
  // element - ffprobe understands essentially everything the export
  // pipeline can already decode, while Chromium's own media element only
  // recognizes a much narrower set of formats. That element is still used
  // for the sidebar thumbnail (best-effort only - a file ffprobe reads fine
  // but Chromium can't decode still imports correctly, just without a
  // preview thumbnail; the sidebar already shows a placeholder for that).
  buildMediaItem = (filePath) => new Promise((resolve, reject) => {
    const id = this.uid();
    const name = this.basename(filePath);
    const url = window.kutforgeAPI.pathToFileUrl(filePath);
    const type = this.classifyMediaType(filePath);
    if (type === 'video') {
      window.kutforgeAPI.probeMediaFile(filePath).then((info) => {
        const duration = info.duration > 0 ? info.duration : 5;
        const width = info.width > 0 ? info.width : 1920;
        const height = info.height > 0 ? info.height : 1080;
        // Known up front from the same probe that already got duration/
        // dimensions - skip the (otherwise pointless) waveform request
        // entirely for footage that has no audio stream at all.
        if (info.hasAudio) this.requestWaveform(id, filePath, duration);
        let done = false;
        // Tracks the best (brightest) frame found across every candidate
        // seek point tried below, so that even if every candidate turns
        // out to still be inside a fade, the safety timer/onerror paths
        // fall back to whatever's least-blank rather than throwing away
        // real work and returning no thumbnail at all.
        let bestThumb = null, bestBrightness = -1;
        const finish = (thumb) => { if (done) return; done = true; resolve({ id, name, type: 'video', path: filePath, url, duration, width, height, thumb, hasAudio: !!info.hasAudio }); };
        // A file that ffprobe can read but Chromium's <video> can't decode
        // at all (onerror, or nothing ever fires) should still import
        // successfully - metadata already came from ffprobe above, so the
        // only thing at stake here is the thumbnail, which just stays
        // empty in that case rather than blocking the import.
        const safetyTimer = setTimeout(() => finish(bestThumb), 4000);
        const v = document.createElement('video');
        v.preload = 'metadata'; v.muted = true; v.src = url;
        let fallbackTimer = null;
        let candidateTimes = [];
        let candidateIdx = 0;
        // Cheap average-brightness check on a just-captured frame, so a
        // frame that's still essentially black (mid fade-in, a logo card
        // that hasn't faded up yet, etc) can be told apart from real
        // content and retried at a later point in the clip instead of
        // being accepted as the thumbnail. Sampling every 28th byte (7th
        // pixel) keeps this fast even at the larger capture size below.
        // Canvas is same-origin (a local file:// video, same as every
        // other capture here) so getImageData can't throw for taint
        // reasons - the catch is only a defensive fallback.
        const sampleBrightness = (cvs) => {
          try {
            const { data } = cvs.getContext('2d').getImageData(0, 0, cvs.width, cvs.height);
            let total = 0, count = 0;
            for (let i = 0; i < data.length; i += 28) { total += (data[i] + data[i + 1] + data[i + 2]) / 3; count++; }
            return count ? total / count : 255;
          } catch (e) { return 255; } // can't tell -> treat as fine, don't force a pointless retry
        };
        const grab = () => {
          // Both the onseeked handler and the setTimeout fallback below call
          // grab() - normally only one of them needs to actually do
          // anything (whichever wins the race), but this guard used to live
          // only inside finish(), *after* the expensive work. That meant
          // the common case (seek finishes well under 500ms, which is
          // virtually always true for local files) still paid for a full
          // canvas draw + JPEG encode (toDataURL, synchronous and
          // main-thread-blocking) a second time, 500ms later, purely to
          // have its result thrown away - doubling the real cost of
          // importing every single video for no benefit. Checking here,
          // before doing any of that work, is what actually skips it.
          if (done) return;
          if (fallbackTimer != null) { clearTimeout(fallbackTimer); fallbackTimer = null; }
          try {
            const cvs = document.createElement('canvas');
            // The sidebar card is ~206 CSS px wide (250px sidebar minus its
            // own padding and the card's), shown via background-size:cover,
            // so on a HiDPI/retina display (devicePixelRatio 2) it needs
            // roughly 400+ real pixels of source width to look sharp rather
            // than upscaled and soft - the old 160px cap was well under
            // that even at 1x. THUMB_TARGET_W is capped at 2x
            // devicePixelRatio the same way drawWaveformCanvas already
            // does, so an unusually high-DPI display doesn't push this
            // arbitrarily high (these get embedded as data URLs in every
            // autosave, so size still matters, just not as much as
            // legibility does).
            const thumbDpr = Math.min(2, window.devicePixelRatio || 1);
            const scale = Math.min((200 * thumbDpr) / width, 1);
            cvs.width = Math.max(1, Math.round(width * scale));
            cvs.height = Math.max(1, Math.round(height * scale));
            const cx = cvs.getContext('2d');
            cx.drawImage(v, 0, 0, cvs.width, cvs.height);
            const brightness = sampleBrightness(cvs);
            if (brightness > bestBrightness) { bestBrightness = brightness; bestThumb = cvs.toDataURL('image/jpeg', 0.82); }
            // Below ~12/255 average is effectively still black (a real,
            // non-fading dark scene - night exteriors, a dim interior -
            // practically never averages this low across the whole
            // frame). A fade-in/logo card that hasn't finished fading up
            // yet almost always does. If there's another candidate left,
            // try it instead of settling for a black thumbnail.
            const stillBlank = brightness < 12;
            const hasMoreCandidates = candidateIdx < candidateTimes.length - 1;
            if (!stillBlank || !hasMoreCandidates) { clearTimeout(safetyTimer); finish(bestThumb); return; }
            candidateIdx++;
            v.currentTime = candidateTimes[candidateIdx];
            fallbackTimer = setTimeout(grab, 500);
          } catch (e) { clearTimeout(safetyTimer); finish(bestThumb); }
        };
        v.onloadedmetadata = () => {
          // Seeking to a fixed 1s mark (the very old behavior) often
          // landed squarely inside a fade-in, logo, or black intro frame.
          // A single fixed percentage (10%) turned out to still not be
          // enough for footage with a longer fade/title card, so this now
          // tries a short list of points spread across the clip - 10%
          // (floored at 1s, capped at 5s so the common case stays fast),
          // then 25%, 50%, and 75% - and grab() (above) only stops early
          // once a candidate comes back with real (non-black) content,
          // falling back to whichever candidate was brightest if every
          // single one is still dark.
          const dur = v.duration || duration;
          const clamp = (t) => Math.max(0, Math.min(t, Math.max(0, dur - 0.05)));
          const firstSeek = dur > 0 ? Math.min(5, Math.max(1, dur * 0.1)) : 1;
          candidateTimes = [clamp(firstSeek), clamp(dur * 0.25), clamp(dur * 0.5), clamp(dur * 0.75)]
            // De-dupes candidates a short clip's clamping collapses onto
            // the same point - no reason to re-seek to somewhere already
            // captured.
            .filter((t, i, arr) => arr.indexOf(t) === i);
          candidateIdx = 0;
          try { v.currentTime = candidateTimes[0]; v.onseeked = grab; } catch (e) { grab(); }
          fallbackTimer = setTimeout(grab, 500);
        };
        v.onerror = () => { clearTimeout(safetyTimer); finish(bestThumb); };
      }).catch((e) => reject(e));
    } else if (type === 'audio') {
      window.kutforgeAPI.probeMediaFile(filePath).then((info) => {
        const duration = info.duration > 0 ? info.duration : 5;
        if (info.hasAudio) this.requestWaveform(id, filePath, duration);
        resolve({ id, name, type: 'audio', path: filePath, url, duration, width: 0, height: 0, thumb: null, hasAudio: !!info.hasAudio });
      }).catch((e) => reject(e));
    } else if (type === 'image') {
      const img = new Image();
      img.onload = () => { this.imageEls[id] = img; resolve({ id, name, type: 'image', path: filePath, url, duration: 5, width: img.naturalWidth, height: img.naturalHeight, thumb: url }); };
      img.onerror = () => reject(new Error('image load error'));
      img.src = url;
    } else {
      reject(new Error('unsupported type'));
    }
  });

  // Media import (addFiles/buildMediaItem above) has never gone through
  // pushHistory/undo - it's not clip/track state, it's the separate list of
  // files the project knows about. Removal mirrors that on purpose, rather
  // than calling pushHistory here: pushHistory only ever snapshots
  // {tracks, clips}, never media, so undoing this would put the clips this
  // removes back on the timeline while leaving the media itself gone -
  // clips quietly pointing at nothing. The confirm() below is the safety
  // net instead of undo, same as newProject/removeTrack use it for their
  // own not-undoable actions.
  removeMedia = (media) => {
    const usingClips = this.state.clips.filter(c => c.mediaId === media.id);
    const msg = usingClips.length > 0
      ? `Remove "${media.name}"? This also removes ${usingClips.length} clip${usingClips.length === 1 ? '' : 's'} using it from the timeline. This can\u2019t be undone.`
      : `Remove "${media.name}" from this project? This can\u2019t be undone.`;
    if (!confirm(msg)) return;
    delete this.imageEls[media.id];
    // Same leak class as imageEls above: audioPeaksByMedia is a plain
    // instance dict keyed by mediaId, not React state, so it wouldn't
    // otherwise be released just because state.media no longer references
    // this id - the (potentially several-thousand-sample) peaks array
    // would sit there for the rest of the session.
    delete this.audioPeaksByMedia[media.id];
    this.setState(s => {
      const removedClipIds = new Set(s.clips.filter(c => c.mediaId === media.id).map(c => c.id));
      return {
        media: s.media.filter(m => m.id !== media.id),
        clips: s.clips.filter(c => c.mediaId !== media.id),
        selectedClipId: removedClipIds.has(s.selectedClipId) ? null : s.selectedClipId,
        selectedClipIds: (s.selectedClipIds || []).filter(id => !removedClipIds.has(id)),
      };
    });
  };

  appendMediaAuto = (media) => {
    const wantsAudio = media.type === 'audio';
    const track = this.state.tracks.find(t => (t.type === 'audio') === wantsAudio);
    if (!track) { this.showToast('No ' + (wantsAudio ? 'audio' : 'video') + ' track available'); return; }
    this.appendMediaToTrack(media, track.id);
  };

  // Fields every clip carries beyond the basics (start/duration/inPoint/volume/muted):
  // color filters (neutral = no visible change), fade in/out durations (0 =
  // no fade), and an optional transitionIn (a crossfade/wipe/slide blended
  // with whichever clip immediately precedes this one on the same track).
  // Kept as a small helper so every place a clip gets created stays consistent.
  defaultClipExtras = () => ({
    filters: { brightness: 100, contrast: 100, saturation: 100, blur: 0, grayscale: 0, sepia: 0, vignette: 0 },
    fadeIn: 0, fadeOut: 0,
    transitionIn: { type: 'none', duration: 0, fromClipId: null },
    // Playback speed - 1 = normal. Only meaningful for video/audio clips
    // (see setClipSpeed/PLAYBACK_SPEEDS); present on every clip type for
    // consistency with the rest of this object, same as filters/fades are.
    speed: 1,
    // Background removal (chroma/green-screen key) - only meaningful for
    // video/image clips (see isChromaKeyable). similarity/blend are 0-100
    // UI percentages, converted to ffmpeg colorkey's own 0-1 range at
    // export (pushClipSegment) and to a 0-1 pixel-distance threshold in the
    // live preview (chromaKeyImageData) - same "one shared formula, two
    // renderers" approach the transition swatches use.
    chromaKey: { enabled: false, color: '#00b140', similarity: 40, blend: 8 },
    // Background noise removal - only meaningful for a clip with real audio
    // (see isDenoisable). Export-only: it runs through ffmpeg's afftdn
    // filter (see pushAudioSegment in ffmpegExport.js), not previewed live,
    // since this app's scrubbing/playback plays the source <audio>/<video>
    // element directly rather than through a Web Audio DSP graph - the
    // "Denoise (applied on export)" label in the panel says so up front
    // rather than silently doing nothing during playback.
    denoise: { enabled: false, strength: 40 },
  });

  // Preset speed pills offered in the UI (matches common editors' own
  // presets) - validateEdl's own MIN_CLIP_SPEED/MAX_CLIP_SPEED allow a
  // wider [0.1, 8] range for a hand-edited project file, but the UI only
  // ever offers this bounded, sane set.
  PLAYBACK_SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 4];

  // Changing a clip's speed keeps the amount of SOURCE material it uses
  // constant (same inPoint, same source range) and instead rescales how
  // much TIMELINE duration that same material occupies - stretching it out
  // for a slower speed, compressing it for a faster one - exactly the same
  // relationship trim-left/trim-right maintain between a clip's duration
  // and its source range (see updateDragFromEvent's speed-aware bounds
  // math). Clamped to whatever room actually exists before the next clip
  // on the same track, since silently overlapping a neighbor would be a
  // much worse surprise than a speed that doesn't fully "take".
  setClipSpeed = (newSpeed) => {
    const id = this.state.selectedClipId;
    if (!id) return;
    const clip = this.state.clips.find(c => c.id === id);
    if (!clip) return;
    const media = this.state.media.find(m => m.id === clip.mediaId);
    if (!media || media.type === 'image') return; // speed has no meaning for a still image
    const oldSpeed = clip.speed || 1;
    const sourceUsed = clip.duration * oldSpeed;
    let newDuration = sourceUsed / newSpeed;
    const siblings = this.state.clips.filter(c => c.trackId === clip.trackId && c.id !== id);
    let nextStart = null;
    siblings.forEach(c => { if (c.start >= clip.start + clip.duration - 0.001 && (nextStart === null || c.start < nextStart)) nextStart = c.start; });
    const maxAvail = nextStart == null ? Infinity : Math.max(0.1, nextStart - clip.start);
    let clamped = false;
    if (newDuration > maxAvail) { newDuration = maxAvail; clamped = true; }
    if (newDuration < 0.1) newDuration = 0.1;
    this.pushHistory();
    this.setState({ clips: this.state.clips.map(c => c.id === id ? this.clampClipFades({ ...c, speed: newSpeed, duration: newDuration }) : c) });
    if (clamped) this.showToast('Not enough room on the track for that speed — shortened to fit');
  };

  // ---------- text/titles ----------
  // A handful of fonts that need nothing imported to use - Figtree/Caprasimo
  // are the two already vendored locally for the app's own UI (see
  // vendor/fonts/fonts.css), the rest are generic CSS family stacks backed
  // by whatever's actually installed on the machine running the app.
  // "Import font…" (see importFont) is what lifts this beyond a small
  // built-in set, exactly like any other list-plus-import picker elsewhere
  // in the app (themes, tracks, etc.).
  builtinFonts = {
    figtree: { label: 'Figtree (Sans)', css: "'Figtree',system-ui,sans-serif" },
    caprasimo: { label: 'Caprasimo (Display)', css: "'Caprasimo',system-ui,sans-serif" },
    sans: { label: 'Sans Serif', css: "Arial,Helvetica,system-ui,sans-serif" },
    serif: { label: 'Serif', css: "Georgia,'Times New Roman',serif" },
    mono: { label: 'Monospace', css: "'Courier New',monospace" },
  };

  // Resolves a text clip's chosen fontId to a real CSS font-family value -
  // a built-in key, a still-loaded custom font, or (if a custom font's file
  // has since gone missing, or the id is stale/unrecognized) a safe
  // fallback rather than silently drawing nothing.
  fontFamilyCss = (fontId) => {
    if (this.builtinFonts[fontId]) return this.builtinFonts[fontId].css;
    const custom = this.state.fonts.find(f => f.id === fontId);
    if (custom) return `'${custom.family}',system-ui,sans-serif`;
    return this.builtinFonts.figtree.css;
  };

  defaultTextProps = () => ({
    content: 'Text',
    fontId: 'figtree',
    fontSize: 7, // percent of frame HEIGHT - resolution-independent, see drawTextClipInto
    bold: false,
    italic: false,
    color: '#ffffff',
    align: 'center', // left | center | right
    anchor: 'bottom', // top | middle | bottom
    // Free-drag offset from the align/anchor preset position, in percent of
    // frame width/height respectively (resolution-independent, same
    // convention as fontSize) - lets the text be dragged anywhere on the
    // preview stage while the align/anchor buttons still work as one-click
    // presets. Clicking an align/anchor button resets the matching offset
    // to 0 (see updateSelectedClipText call sites in render()), so the
    // buttons always snap back to a clean preset position rather than
    // fighting with whatever offset a previous drag left behind.
    offsetX: 0,
    offsetY: 0,
    bg: false,
    bgColor: '#000000',
    bgOpacity: 55,
    // Flat opacity (0-100), used whenever the 'opacity' keyframe track
    // below is empty - same "flat value is the fallback" relationship
    // every keyframed property has with its own entry in `keyframes`.
    opacity: 100,
    // Per-property keyframe tracks - each a (possibly empty) array of
    // {t, v} points, t in seconds *since this clip's own start* (not
    // timeline time), v in the same units/range as the matching flat
    // property above. An empty array means that property behaves exactly
    // as it always has (see resolveTextProps), which is why every project
    // saved before keyframing existed keeps working unchanged, and why a
    // clip only "has keyframes" for whichever properties someone actually
    // turned the stopwatch on for (see toggleTextKeyframing). Position and
    // size still have a free-drag/resize UI on the preview stage (see
    // updateTextDragFromEvent/updateTextResizeFromEvent), which only ever
    // touches the flat offsetX/offsetY/fontSize values above - once a
    // property has keyframes, resolveTextProps prefers the interpolated
    // value, so the flat value becomes inert for that property until
    // keyframing is turned off again.
    keyframes: { offsetX: [], offsetY: [], fontSize: [], opacity: [] },
  });

  // Finds the topmost video track (tracks[0..] in array order, same
  // "topmost = last word on what's visible" convention as addVideoTrack) -
  // text is inherently visual, so unlike appendMediaAuto it never
  // considers audio tracks at all.
  firstVideoTrack = () => this.state.tracks.find(t => t.type === 'video');

  addTextClip = () => {
    const track = this.firstVideoTrack();
    if (!track) { this.showToast('Add a video track first'); return; }
    this.pushHistory();
    const duration = 4;
    const start = this.findFreeStart(track.id, this.currentTime, duration, null);
    const clip = {
      id: this.uid(), trackId: track.id, type: 'text', mediaId: null,
      start, duration, inPoint: 0, volume: 1, muted: false,
      text: this.defaultTextProps(),
      ...this.defaultClipExtras(),
    };
    this.setState({ clips: [...this.state.clips, clip], selectedClipId: clip.id, selectedClipIds: [clip.id], showAdjustMenu: true });
  };

  // ---------- captions import (.srt / .vtt) ----------
  // Parses SubRip (.srt) and WebVTT (.vtt) subtitle files into a flat list
  // of {start, end, text} cues (seconds) - addCaptionClips below turns
  // those into a run of ordinary text clips on a dedicated track, so
  // "captions" are never a distinct data model of their own, just an
  // import path that produces a lot of small text clips at once.
  //
  // Both formats share the same core shape - one or more blank-line-
  // separated blocks, each with a "start --> end" timestamp line followed
  // by one or more lines of text - which is why one parser handles both
  // rather than two. Where they differ: VTT files start with a "WEBVTT"
  // header block (and may have NOTE/STYLE/REGION blocks, all skipped
  // here); VTT timestamps use '.' where SRT uses ',' before milliseconds
  // (the regex below accepts either); VTT allows trailing cue settings
  // after the end timestamp on the same line (e.g. "align:start line:0",
  // dropped by only keeping the first whitespace-separated token there);
  // and VTT permits inline tags like <b>, <i>, <v Speaker> that this app's
  // plain-text-only renderer has no use for, so they're stripped rather
  // than shown as literal angle brackets.
  MAX_CAPTION_CUES = 2000; // generous - well beyond any real subtitle file, guards a pathological upload
  parseCaptionsFile = (raw) => {
    const text = String(raw || '').replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
    const parseTimestamp = (str) => {
      // (H+:)?MM:SS(.|,)fraction - the leading hour group is optional since
      // some VTT files use bare MM:SS.mmm.
      const m = String(str).trim().match(/(?:(\d+):)?(\d{1,2}):(\d{2})[.,](\d{1,3})/);
      if (!m) return null;
      const h = m[1] ? parseInt(m[1], 10) : 0;
      const min = parseInt(m[2], 10);
      const sec = parseInt(m[3], 10);
      const ms = parseInt(m[4].padEnd(3, '0').slice(0, 3), 10);
      const total = h * 3600 + min * 60 + sec + ms / 1000;
      return Number.isFinite(total) ? total : null;
    };
    const blocks = text.split(/\n{2,}/);
    const cues = [];
    let skipped = 0;
    for (const rawBlock of blocks) {
      const block = rawBlock.trim();
      if (!block) continue;
      if (/^WEBVTT/.test(block)) continue; // VTT file header block
      if (/^(NOTE|STYLE|REGION)\b/.test(block)) continue; // VTT metadata blocks
      const lines = block.split('\n');
      // The timestamp line is whichever one has "-->" - normally the first
      // line, but SRT conventionally has a bare cue-number line before it
      // (ignored, same as VTT's optional cue-identifier line).
      const arrowIdx = lines.findIndex(l => l.includes('-->'));
      if (arrowIdx === -1) { skipped++; continue; }
      const [rawStart, rawEndAndSettings] = lines[arrowIdx].split('-->');
      const rawEnd = (rawEndAndSettings || '').trim().split(/\s+/)[0];
      const start = parseTimestamp(rawStart);
      const end = parseTimestamp(rawEnd);
      if (start == null || end == null || end <= start) { skipped++; continue; }
      const content = lines.slice(arrowIdx + 1).join('\n')
        // Strip VTT inline tags (<b>, <i>, <c.classname>, <v Speaker>,
        // </b>, timestamp tags like <00:00:01.000>, etc). Anchored to
        // "<" followed immediately by "/" or an alphanumeric, and
        // excludes both "<" and ">" (not just ">") from the body so it
        // can never span two separate tags, and excludes newlines so a
        // stray "<" or ">" typed as ordinary text on one line (e.g. "N <
        // 5") can't eat everything up to an unrelated ">" later in the
        // cue - the previous /<[^>]+>/g let a bare "<" swallow text all
        // the way to the next ">", including across lines.
        .replace(/<\/?[A-Za-z0-9][^<>\n]*>/g, '')
        .trim();
      if (!content) { skipped++; continue; }
      // Same content-length cap sanitizeTextClip enforces for any other
      // text clip - a pathological single "cue" spanning a huge block of
      // text shouldn't be a way around that.
      cues.push({ start, end, text: content.slice(0, 2000) });
    }
    cues.sort((a, b) => a.start - b.start);
    // Cap applied after sorting (not as an early break during parsing) so
    // an oversized file keeps its earliest-timed cues rather than an
    // arbitrary file-order prefix, and so the user is told how many were
    // actually left out instead of the drop happening silently.
    let truncated = 0;
    if (cues.length > this.MAX_CAPTION_CUES) {
      truncated = cues.length - this.MAX_CAPTION_CUES;
      cues.length = this.MAX_CAPTION_CUES;
    }
    return { cues, skipped, truncated };
  };

  // Turns parsed cues into a run of ordinary text clips on a fresh,
  // dedicated video track - never an existing one, so a caption file can
  // never silently overlap or bury whatever's already on the timeline.
  // Cues are placed at the times the file itself specifies; the only
  // adjustment is nudging a cue's start forward if it would otherwise
  // start before the previous cue *in this same file* has ended (some
  // generators do emit slightly-overlapping cues) - same minimum-duration
  // floor (0.2s) trim-right already uses elsewhere for a degenerate clip.
  addCaptionClips = (cues, skipped, truncated) => {
    if (!cues.length) {
      this.showToast('No usable captions found in that file - check it\u2019s a valid .srt or .vtt file.');
      return;
    }
    this.pushHistory();
    let blockedNoRoom = false;
    this.setState((s) => {
      const videoCount = s.tracks.filter((t) => t.type === 'video').length;
      if (videoCount >= this.MAX_TRACKS_PER_TYPE) { blockedNoRoom = true; return { tracks: s.tracks, clips: s.clips }; }
      const existingNames = new Set(s.tracks.filter((t) => t.type === 'video').map((t) => t.name));
      let name = 'Captions', n = 2;
      while (existingNames.has(name)) { name = 'Captions ' + n; n++; }
      const track = { id: this.uid(), type: 'video', name, muted: false };
      let cursor = 0;
      const newClips = cues.map((cue) => {
        const start = Math.max(cue.start, cursor);
        const end = Math.max(start + 0.2, cue.end);
        cursor = end;
        return {
          id: this.uid(), trackId: track.id, type: 'text', mediaId: null,
          start, duration: end - start, inPoint: 0, volume: 1, muted: false,
          text: { ...this.defaultTextProps(), content: cue.text },
          ...this.defaultClipExtras(),
        };
      });
      // New tracks join at the top of the stack, same convention
      // addVideoTrack uses - captions compositing above whatever's already
      // on the timeline is what you want by default (they're meant to be
      // read, not hidden behind other overlays).
      return { tracks: [track, ...s.tracks], clips: [...s.clips, ...newClips], selectedClipId: null, selectedClipIds: [] };
    }, () => {
      if (blockedNoRoom) {
        this.undoStack.pop();
        this.showToast('Remove a video track to make room for captions (max ' + this.MAX_TRACKS_PER_TYPE + ')');
        return;
      }
      const n = cues.length;
      const notes = [];
      if (skipped) notes.push(`${skipped} line${skipped === 1 ? '' : 's'} skipped`);
      if (truncated) notes.push(`${truncated} more cue${truncated === 1 ? '' : 's'} beyond the ${this.MAX_CAPTION_CUES} limit were left out`);
      this.showToast(`Imported ${n} caption${n === 1 ? '' : 's'}` + (notes.length ? ` (${notes.join(', ')})` : ''));
    });
  };

  importCaptions = async () => {
    let filePath;
    try { filePath = await window.kutforgeAPI.openCaptionsDialog(); }
    catch (e) { this.showToast('Could not open the file picker.'); return; }
    if (!filePath) return;
    let raw;
    try { raw = await window.kutforgeAPI.readCaptionsFile(filePath); }
    catch (e) { this.showToast((e && e.message) || 'Could not read that captions file.'); return; }
    const { cues, skipped, truncated } = this.parseCaptionsFile(raw);
    this.addCaptionClips(cues, skipped, truncated);
  };

  // Shared updater for every text-panel control (content, font, size,
  // color, alignment, anchor, background box) - same "patch the relevant
  // sub-object immutably" shape as handleFilterChange, so a fast drag on
  // (say) the size slider doesn't push a history entry per tick either;
  // unlike the fades/transition sliders though, there's no coalescing
  // needed here since none of these fire at anywhere near that frequency.
  updateSelectedClipText = (patch) => {
    if (!this.state.selectedClipId) return;
    this.setState({
      clips: this.state.clips.map(c => (c.id === this.state.selectedClipId && c.type === 'text')
        ? { ...c, text: { ...this.defaultTextProps(), ...(c.text || {}), ...patch } }
        : c),
    });
  };

  // Reads the font file's bytes over IPC and registers it with
  // document.fonts from that in-memory buffer (a FontFace built from bytes
  // never needs to fetch a URL, so this works cleanly under the app's CSP -
  // see main.js's font:readFile). Best-effort: a font that fails to read or
  // parse just doesn't become available, rather than breaking whatever
  // called this (import, or loading a saved project).
  registerFontFamily = async (family, filePath) => {
    if (this._loadedFontFamilies.has(family)) return true;
    try {
      const bytes = await window.kutforgeAPI.readFontFile(filePath);
      const face = new FontFace(family, bytes);
      await face.load();
      document.fonts.add(face);
      this._loadedFontFamilies.add(family);
      return true;
    } catch (e) {
      return false;
    }
  };

  // Picks a family name that won't collide with a built-in font, one
  // already imported into this project, or one already registered with
  // document.fonts earlier *this session* (e.g. from a project that was
  // since closed via New Project - document.fonts registrations aren't
  // undone by that, so a later, unrelated font must never reuse the same
  // family name a still-registered FontFace is already using). Derived from
  // the file name (e.g. "MyFont.ttf" -> "MyFont", or "MyFont 2" if that's
  // taken) so the font list shows something recognizable rather than an
  // opaque id.
  uniqueFontFamily = (filePath) => {
    const base = this.basename(filePath).replace(/\.[a-z0-9]+$/i, '').replace(/[^\w\- ]/g, ' ').trim() || 'Custom Font';
    const taken = new Set([...this.state.fonts.map(f => f.family), ...this._loadedFontFamilies]);
    if (!taken.has(base)) return base;
    let n = 2;
    while (taken.has(`${base} ${n}`)) n++;
    return `${base} ${n}`;
  };

  importFont = async () => {
    let filePath;
    try {
      filePath = await window.kutforgeAPI.openFontDialog();
    } catch (e) { return; }
    if (!filePath) return;
    const family = this.uniqueFontFamily(filePath);
    const ok = await this.registerFontFamily(family, filePath);
    if (!ok) { this.showToast('Could not load that font file.'); return; }
    const id = this.uid();
    const font = { id, name: this.basename(filePath), family, path: filePath };
    this.setState({ fonts: [...this.state.fonts, font] });
    // Immediately usable on the clip that's currently being edited, if any
    // - matches the "click to add to timeline" immediacy of media import
    // elsewhere, rather than making the person hunt for it in the dropdown
    // right after importing it.
    if (this.state.selectedClipId) this.updateSelectedClipText({ fontId: id });
    this.showToast(`Imported "${font.name}"`);
  };

  // Mirrors removeMedia's shape: confirms first (not undoable, same as that
  // and newProject/removeTrack), then falls back every text clip using this
  // font to the default rather than leaving them pointing at a font that no
  // longer exists in the project.
  removeFont = (fontId) => {
    const font = this.state.fonts.find(f => f.id === fontId);
    if (!font) return;
    const usingClips = this.state.clips.filter(c => c.type === 'text' && c.text && c.text.fontId === fontId);
    const msg = usingClips.length
      ? `Remove "${font.name}"? ${usingClips.length} text clip${usingClips.length === 1 ? '' : 's'} using it will switch to the default font. This can’t be undone.`
      : `Remove "${font.name}" from this project? This can’t be undone.`;
    if (!confirm(msg)) return;
    this.setState(s => ({
      fonts: s.fonts.filter(f => f.id !== fontId),
      clips: s.clips.map(c => (c.type === 'text' && c.text && c.text.fontId === fontId)
        ? { ...c, text: { ...c.text, fontId: 'figtree' } } : c),
    }));
  };

  transitionTypes = [
    { key: 'none', label: 'None' },
    { key: 'fade', label: 'Crossfade' },
    { key: 'wipeleft', label: 'Wipe left' },
    { key: 'wiperight', label: 'Wipe right' },
    { key: 'slideleft', label: 'Slide left' },
    { key: 'slideright', label: 'Slide right' },
    { key: 'circleopen', label: 'Circle' },
  ];
  MAX_TRANSITION_DURATION = 3;

  // Keeps fadeIn + fadeOut from exceeding a clip's (possibly just-shortened)
  // duration - scales both down proportionally rather than just clipping
  // one, so a symmetric fade in/out stays symmetric.
  clampClipFades = (clip) => {
    const dur = Math.max(0.01, clip.duration);
    let fadeIn = Math.max(0, clip.fadeIn || 0);
    let fadeOut = Math.max(0, clip.fadeOut || 0);
    if (fadeIn + fadeOut > dur) {
      const scale = dur / (fadeIn + fadeOut);
      fadeIn *= scale; fadeOut *= scale;
    }
    return { ...clip, fadeIn, fadeOut };
  };

  appendMediaToTrack = (media, trackId) => {
    this.pushHistory();
    const trackClips = this.state.clips.filter(c => c.trackId === trackId);
    let end = 0; trackClips.forEach(c => { end = Math.max(end, c.start + c.duration); });
    const clip = { id: this.uid(), trackId, mediaId: media.id, start: end, duration: media.duration || 5, inPoint: 0, volume: 1, muted: false, ...this.defaultClipExtras() };
    this.setState(s => {
      const patch = { clips: [...s.clips, clip], selectedClipId: clip.id, selectedClipIds: [clip.id] };
      // Auto-detect the project's aspect ratio from the very first thing
      // ever placed on an otherwise-empty timeline, so starting from a
      // vertical phone video doesn't silently default to 16:9 - but only
      // ever once, and never overriding a choice the person already made
      // (see nearestAspectKey/ASPECT_RATIOS and the dropdown's onClick,
      // which sets aspectUserSet).
      if (s.clips.length === 0 && !s.aspectUserSet && media.width && media.height) {
        const detected = this.nearestAspectKey(media.width, media.height);
        if (detected && detected !== s.aspect) patch.aspect = detected;
      }
      return patch;
    });
  };

  handleMediaDragStart = (e, media) => { e.dataTransfer.setData('text/plain', media.id); this.dragMediaId = media.id; };

  handleDropOnTrack = (e, track) => {
    e.preventDefault();
    const mediaId = this.dragMediaId;
    this.dragMediaId = null;
    if (!mediaId) return;
    const media = this.state.media.find(m => m.id === mediaId);
    if (!media) return;
    const wantsAudioTrack = track.type === 'audio';
    if ((media.type === 'audio') !== wantsAudioTrack) {
      this.showToast(wantsAudioTrack ? 'Only audio clips go on the audio track' : 'Drop audio clips on the audio track');
      return;
    }
    const laneEl = this.trackLaneEls[track.id];
    if (!laneEl) return;
    const rect = laneEl.getBoundingClientRect();
    let start = Math.max(0, (e.clientX - rect.left) / this.state.zoom);
    const dur = media.duration || 5;
    const existing = this.state.clips.filter(c => c.trackId === track.id).sort((a, b) => a.start - b.start);
    for (const c of existing) {
      if (start < c.start + c.duration && start + dur > c.start) start = c.start + c.duration;
    }
    this.pushHistory();
    const clip = { id: this.uid(), trackId: track.id, mediaId: media.id, start, duration: dur, inPoint: 0, volume: 1, muted: false, ...this.defaultClipExtras() };
    this.setState(s => {
      const patch = { clips: [...s.clips, clip], selectedClipId: clip.id, selectedClipIds: [clip.id] };
      // Same one-time auto-detect as appendMediaToTrack, for whoever drags
      // straight onto a track instead of clicking a sidebar item.
      if (s.clips.length === 0 && !s.aspectUserSet && media.width && media.height) {
        const detected = this.nearestAspectKey(media.width, media.height);
        if (detected && detected !== s.aspect) patch.aspect = detected;
      }
      return patch;
    });
  };

  // ---------- history ----------
  pushHistory = () => {
    this.undoStack.push(JSON.stringify({ tracks: this.state.tracks, clips: this.state.clips }));
    if (this.undoStack.length > 60) this.undoStack.shift();
    this.redoStack = [];
    this.setState({ canUndo: true, canRedo: false });
  };

  undo = () => {
    if (!this.undoStack.length) return;
    const cur = JSON.stringify({ tracks: this.state.tracks, clips: this.state.clips });
    this.redoStack.push(cur);
    const prev = JSON.parse(this.undoStack.pop());
    this.setState({ tracks: prev.tracks, clips: prev.clips, selectedClipId: null, selectedClipIds: [], canUndo: this.undoStack.length > 0, canRedo: true });
  };

  redo = () => {
    if (!this.redoStack.length) return;
    const cur = JSON.stringify({ tracks: this.state.tracks, clips: this.state.clips });
    this.undoStack.push(cur);
    const next = JSON.parse(this.redoStack.pop());
    this.setState({ tracks: next.tracks, clips: next.clips, selectedClipId: null, selectedClipIds: [], canRedo: this.redoStack.length > 0, canUndo: true });
  };

  // ---------- clip editing ----------
  // During a clip 'move' drag, figures out which track lane (if any) the
  // pointer is currently over - restricted to `allowedType`, since a clip
  // is never allowed to land on a track of the other type (a video/image
  // clip only moves between video tracks, an audio clip only between audio
  // tracks - the same video/audio split every other part of the app
  // already enforces, e.g. handleDropOnTrack above). Returns null if the
  // pointer isn't over any lane of that type (off the end of the list,
  // over the ruler, between tracks, hovering a wrong-type track, etc.) -
  // callers fall back to whatever track was already in play, so a clip
  // never gets orphaned mid-drag by a moment of being off any valid lane.
  trackIdAtY = (clientY, allowedType) => {
    for (const t of this.state.tracks) {
      if (t.type !== allowedType) continue;
      const el = this.trackLaneEls[t.id];
      if (!el) continue;
      const rect = el.getBoundingClientRect();
      if (clientY >= rect.top && clientY < rect.bottom) return t.id;
    }
    return null;
  };

  // Free-space bounds on `trackId` around `desiredStart` - the gap that
  // contains it if it's inside one, or the nearest edges if `desiredStart`
  // actually overlaps an existing clip there. Takes the desired position
  // explicitly (recomputed fresh on every drag event) rather than reading
  // `clip`'s own start/duration, because - unlike handleClipMouseDown's
  // bounds below, which describe a fixed envelope the clip can slide
  // within on the track it already lives on, since its same-track
  // neighbors don't change mid-drag - there's no such fixed envelope on a
  // track the clip doesn't actually live on. The relevant gap there can
  // only be found relative to wherever it's currently being dragged
  // toward, which moves every event.
  computeTrackBounds = (clip, trackId, desiredStart) => {
    const siblings = this.state.clips.filter(c => c.trackId === trackId && c.id !== clip.id).sort((a, b) => a.start - b.start);
    let prevEnd = 0;
    let nextStart = null;
    for (const c of siblings) {
      if (c.start + c.duration <= desiredStart + 0.001) {
        prevEnd = c.start + c.duration;
      } else {
        nextStart = c.start;
        break;
      }
    }
    return { prevEnd, nextStart };
  };

  handleClipMouseDown = (e, clip, mode) => {
    e.stopPropagation();
    this.pushHistory();
    // ---- multi-select (move mode only - trim handles always target just
    // the one clip being dragged, regardless of what else is selected) ----
    // A shift/ctrl/cmd-click toggles this clip's membership in the
    // multi-selection. A plain click on a clip that's already part of a
    // >1-clip selection keeps the whole group selected, so the drag below
    // moves it as one (the same "click-and-drag one of several selected
    // items moves all of them" convention most editors use). A plain click
    // on anything else collapses back down to just this one clip.
    let selectedClipIds = (this.state.selectedClipIds && this.state.selectedClipIds.length)
      ? this.state.selectedClipIds : (this.state.selectedClipId ? [this.state.selectedClipId] : []);
    if (mode === 'move') {
      if (e.shiftKey || e.ctrlKey || e.metaKey) {
        const set = new Set(selectedClipIds);
        if (set.has(clip.id)) set.delete(clip.id); else set.add(clip.id);
        selectedClipIds = Array.from(set);
      } else if (!(selectedClipIds.length > 1 && selectedClipIds.includes(clip.id))) {
        selectedClipIds = [clip.id];
      }
    } else {
      selectedClipIds = [clip.id];
    }
    const siblings = this.state.clips.filter(c => c.trackId === clip.trackId && c.id !== clip.id);
    // For a multi-clip group move, every OTHER selected clip needs its own
    // collision bounds on its OWN track, excluding every other selected
    // clip as a boundary for it (they move together and can't newly
    // collide with each other - only unselected neighbors matter).
    // Simplification: unlike the anchor clip below, a group member's own
    // transition partner (if any) is NOT excluded from its bounds here -
    // at worst this makes a group member's own range slightly more
    // conservative than strictly necessary, it can never let an overlap
    // through. Track-switching is intentionally not supported for a group
    // move (every clip in the group stays on its own track); only a
    // single dragged clip (the common case, groupIds empty) can hop tracks.
    const groupIds = (mode === 'move' && selectedClipIds.length > 1 && selectedClipIds.includes(clip.id))
      ? selectedClipIds.filter(id => id !== clip.id) : [];
    const selectedSet = new Set([clip.id, ...groupIds]);
    // A clip mid-transition intentionally overlaps its transition partner -
    // that partner shouldn't act as a drag/trim collision boundary (it'd
    // silently ignore it anyway, since its end falls past this clip's
    // start, but being explicit here means the drag range falls through to
    // whatever's beyond the partner instead of an unconstrained gap). For a
    // group move, every other selected clip is excluded too - they move
    // together and the real cross-group bound is computed by groupBounds
    // below, so the anchor's own prevEnd/nextStart here must not be capped
    // by a sibling that's actually part of the same group.
    const incoming = this.activeTransitionFor(clip);
    const outgoingPartnerClip = this.state.clips.find(c => {
      const act = this.activeTransitionFor(c);
      return act && act.prev.id === clip.id;
    });
    const excludeIds = new Set([incoming ? incoming.prev.id : null, outgoingPartnerClip ? outgoingPartnerClip.id : null, ...groupIds].filter(Boolean));
    const collisionSiblings = siblings.filter(c => !excludeIds.has(c.id));
    let prevEnd = 0;
    collisionSiblings.forEach(c => { const end = c.start + c.duration; if (end <= clip.start + 0.001 && end > prevEnd) prevEnd = end; });
    let nextStart = null;
    collisionSiblings.forEach(c => { if (c.start >= clip.start + clip.duration - 0.001) { if (nextStart === null || c.start < nextStart) nextStart = c.start; } });
    const media = this.state.media.find(m => m.id === clip.mediaId);
    const groupBounds = groupIds.map(id => {
      const c = this.state.clips.find(cc => cc.id === id);
      if (!c) return null;
      let pEnd = 0, nStart = null;
      this.state.clips.forEach(other => {
        if (other.trackId !== c.trackId || selectedSet.has(other.id)) return;
        const end = other.start + other.duration;
        if (end <= c.start + 0.001 && end > pEnd) pEnd = end;
        if (other.start >= c.start + c.duration - 0.001 && (nStart === null || other.start < nStart)) nStart = other.start;
      });
      return { id, clip: { ...c }, prevEnd: pEnd, nextStart: nStart };
    }).filter(Boolean);
    this.dragCtx = { clip: { ...clip }, mode, startX: e.clientX, prevEnd, nextStart, media, snapCandidates: this.computeSnapCandidates(clip.id), groupBounds };
    this.setState({ selectedClipId: clip.id, selectedClipIds, snappedX: null });
  };

  // ---------- snapping ----------
  // Every other clip's start/end (across every track, not just the one
  // being dragged onto - lining up a cut on the video track with one on an
  // audio track is exactly the kind of alignment this is for) plus the
  // playhead and 0:00. Computed once at drag-start (clips don't change
  // shape mid-drag except the one being dragged, so this doesn't need to be
  // recomputed on every mousemove) and stored on dragCtx.
  computeSnapCandidates = (excludeClipId) => {
    const set = new Set([0, this.currentTime]);
    this.state.clips.forEach(c => {
      if (c.id === excludeClipId) return;
      set.add(c.start);
      set.add(c.start + c.duration);
    });
    return Array.from(set);
  };

  // Finds the snap candidate (if any) closest to `rawValue` within the
  // pixel threshold, clamped to [lower, upper] - used identically for a
  // move's start-edge, a move's end-edge, and a trim's single moving edge.
  // Returns null if nothing is close enough (caller keeps the unsnapped
  // value in that case).
  snapThresholdSeconds = () => Math.min(2, 8 / this.state.zoom);

  nearestSnapCandidate = (rawValue, candidates) => {
    const threshold = this.snapThresholdSeconds();
    let best = null, bestDelta = threshold;
    for (const cand of candidates) {
      const d = Math.abs(cand - rawValue);
      if (d <= bestDelta) { bestDelta = d; best = cand; }
    }
    return best;
  };

  updateDragFromEvent = (e) => {
    const { clip, mode, startX, prevEnd, nextStart, media, snapCandidates, groupBounds } = this.dragCtx;
    const dt = (e.clientX - startX) / this.state.zoom;
    const idx = this.state.clips.findIndex(c => c.id === clip.id);
    if (idx < 0) return;
    let updated = { ...clip };
    let snappedAt = null; // seconds - where the indicator line should be drawn, if anything snapped
    let groupDt = 0; // final applied delta for a group move - read after the if/else below to reposition the other selected clips
    const isGroupMove = mode === 'move' && groupBounds && groupBounds.length > 0;
    if (mode === 'move') {
      // A multi-clip group move intentionally never switches tracks (every
      // clip in the group stays on its own - see handleClipMouseDown) -
      // only a single dragged clip can hop to whatever track the pointer
      // is hovering.
      const originalTrack = this.state.tracks.find(t => t.id === clip.trackId);
      const hoveredTrackId = (!isGroupMove && originalTrack) ? this.trackIdAtY(e.clientY, originalTrack.type) : null;
      const targetTrackId = hoveredTrackId || clip.trackId;
      // On the original track, reuse the bounds computed at drag-start
      // (which already exclude its transition partner as a collision
      // boundary, see handleClipMouseDown) - anywhere else, compute fresh
      // bounds for that track. Recomputed from `clip` (the drag's
      // original snapshot) + `dt` on every single move event, same as the
      // rest of this branch already does - not built up incrementally -
      // so waffling back and forth across a track boundary mid-drag can't
      // accumulate any stale state.
      const bounds = targetTrackId === clip.trackId ? { prevEnd, nextStart } : this.computeTrackBounds(clip, targetTrackId, clip.start + dt);
      const lower = Math.max(0, bounds.prevEnd);
      const upper = bounds.nextStart == null ? Infinity : bounds.nextStart - clip.duration;
      let start = Math.max(lower, Math.min(clip.start + dt, upper));
      // Snapping considers both edges of the clip being moved (its start
      // and its end) against every candidate, and takes whichever of the
      // two produces the closer match - so a clip snaps its *tail* to
      // something just as readily as its head.
      const rawStart = start, rawEnd = start + clip.duration;
      const candStart = this.nearestSnapCandidate(rawStart, snapCandidates);
      const candEnd = this.nearestSnapCandidate(rawEnd, snapCandidates);
      const deltaStart = candStart == null ? Infinity : Math.abs(candStart - rawStart);
      const deltaEnd = candEnd == null ? Infinity : Math.abs(candEnd - rawEnd);
      if (candStart != null && deltaStart <= deltaEnd) {
        start = Math.max(lower, Math.min(candStart, upper));
        snappedAt = candStart;
      } else if (candEnd != null) {
        start = Math.max(lower, Math.min(candEnd - clip.duration, upper));
        snappedAt = candEnd;
      }
      // Group move: clamp the anchor's own delta further so every other
      // selected clip also stays within ITS OWN track's free space (they
      // move together, preserving relative offsets, so they can't newly
      // collide with each other - only unselected neighbors matter, see
      // groupBounds in handleClipMouseDown). If that clamp actually
      // narrows the delta, the snap indicator is cleared rather than shown
      // somewhere the group didn't actually land.
      groupDt = start - clip.start;
      if (isGroupMove) {
        let lo = -Infinity, hi = Infinity;
        for (const g of groupBounds) {
          const gLower = Math.max(0, g.prevEnd) - g.clip.start;
          const gUpper = (g.nextStart == null ? Infinity : g.nextStart - g.clip.duration) - g.clip.start;
          lo = Math.max(lo, gLower);
          hi = Math.min(hi, gUpper);
        }
        const clampedDt = Math.max(lo, Math.min(groupDt, hi));
        if (clampedDt !== groupDt) { groupDt = clampedDt; snappedAt = null; }
        start = clip.start + groupDt;
      }
      updated.start = start;
      updated.trackId = targetTrackId;
      // A transition is a same-track, sequential relationship with
      // whichever clip precedes it - actually landing on a different
      // track severs that (export independently re-validates adjacency
      // either way, so this isn't a correctness fix, just keeps the
      // clip's own data - and the side panel showing it - from claiming a
      // transition that no longer makes positional sense). Ending up back
      // on the original track by release time restores it, same as if
      // the clip had never left.
      updated.transitionIn = targetTrackId === clip.trackId ? clip.transitionIn : { type: 'none', duration: 0, fromClipId: null };
    } else if (mode === 'trim-left') {
      // `clip.start - clip.inPoint` is the earliest timeline position this
      // clip could reach without running past the *start of its source
      // file* - a real boundary for video/audio, where inPoint means "how
      // many seconds into the source this clip currently begins". Images
      // and text clips have no such source-start boundary (a still image
      // loops indefinitely, see pushClipSegment's `-loop 1`; a text clip
      // has no source file at all) - trim-right already treats them as
      // unbounded the same way (see the `media.type !== 'image'` check
      // below), but trim-left was applying the video/audio-only source
      // bound unconditionally, which - since a freshly-placed clip always
      // starts with inPoint 0 - pinned `lower` to the clip's own current
      // start and made the left handle unable to extend an image or text
      // clip leftward into open space at all, even with room to spare.
      // A speed != 1 clip covers `speed` source-seconds per timeline-second
      // (see setClipSpeed/pushClipSegment), so a timeline-second delta here
      // maps to inPoint changing by delta*speed, not delta*1 - and the
      // source-start boundary (how far left this can reach before inPoint
      // hits 0) scales the same way, in the opposite direction.
      const speed = (media && media.type !== 'image') ? (clip.speed || 1) : 1;
      const sourceBound = (media && media.type !== 'image') ? clip.start - (clip.inPoint / speed) : -Infinity;
      const lower = Math.max(prevEnd, 0, sourceBound);
      const upper = clip.start + clip.duration - 0.1;
      let newStart = Math.min(Math.max(clip.start + dt, lower), upper);
      const snapped = this.nearestSnapCandidate(newStart, snapCandidates);
      if (snapped != null) { const clamped = Math.min(Math.max(snapped, lower), upper); newStart = clamped; snappedAt = snapped; }
      updated.start = newStart;
      updated.duration = clip.duration - (newStart - clip.start);
      // Clamped to 0 defensively - for video/audio this is a no-op (the
      // sourceBound above already guarantees this can't go negative for
      // them), but for an image/text clip extended left past its original
      // position (now possible via sourceBound = -Infinity above), the raw
      // arithmetic here goes negative, and validateEdl's EDL check on the
      // export side rejects any clip with inPoint < 0 outright - it's a
      // meaningless value for those types anyway (see pushClipSegment's
      // image branch, which never reads inPoint), so 0 is exactly as
      // correct as whatever negative number the drag would otherwise leave.
      updated.inPoint = Math.max(0, clip.inPoint + (newStart - clip.start) * speed);
    } else if (mode === 'trim-right') {
      const speed = (media && media.type !== 'image') ? (clip.speed || 1) : 1;
      // Max additional TIMELINE duration reachable from the remaining
      // source: remaining source seconds / speed (see pushClipSegment's
      // same relationship) - at speed 1 this is identical to the original
      // "remaining source seconds" bound.
      const maxDur = media && media.type !== 'image' ? (media.duration - clip.inPoint) / speed : 1e9;
      const upper = Math.min(nextStart == null ? Infinity : nextStart, clip.start + (isFinite(maxDur) ? maxDur : 1e9));
      let newEnd = Math.max(clip.start + 0.2, Math.min(clip.start + clip.duration + dt, upper));
      const snapped = this.nearestSnapCandidate(newEnd, snapCandidates);
      if (snapped != null) { const clamped = Math.max(clip.start + 0.2, Math.min(snapped, upper)); newEnd = clamped; snappedAt = snapped; }
      updated.duration = newEnd - clip.start;
    }
    const clips = this.state.clips.slice();
    clips[idx] = this.clampClipFades(updated);
    if (isGroupMove) {
      // Every other selected clip rides along by the same final delta,
      // always computed fresh from ITS OWN drag-start snapshot (g.clip)
      // rather than incrementally from whatever it currently is - the
      // same not-cumulative approach the anchor clip above uses, so a
      // mouse that wanders back and forth mid-drag can't drift.
      for (const g of groupBounds) {
        const gIdx = clips.findIndex(c => c.id === g.id);
        if (gIdx >= 0) clips[gIdx] = this.clampClipFades({ ...g.clip, start: Math.max(0, g.clip.start + groupDt) });
      }
    }
    const snappedX = snappedAt == null ? null : snappedAt * this.state.zoom;
    this.setState({ clips, snappedX });
  };

  // ---------- free-drag text positioning (preview stage) ----------
  // The align/anchor buttons (see updateSelectedClipText call sites in
  // render()) place the text at a preset position; this lets the user then
  // drag it anywhere on the preview canvas on top of that preset, stored
  // as an offset (see offsetX/offsetY in defaultTextProps and their use in
  // drawTextClipInto) rather than an absolute position - so the preset
  // buttons and free dragging compose instead of fighting each other.
  //
  // Only the currently-selected clip can be dragged, and only while it's
  // actually the one showing on the preview at the current playhead time -
  // dragging a clip that isn't visible right now would move text nobody
  // can see move, with no visual feedback to explain why the preview
  // didn't change.
  activeTextClipAtPlayhead = () => {
    const clip = this.state.clips.find(c => c.id === this.state.selectedClipId);
    if (!clip || clip.type !== 'text') return null;
    const t = this.currentTime;
    if (t < clip.start - 0.0001 || t >= clip.start + clip.duration + 0.0001) return null;
    return clip;
  };

  handlePreviewMouseDown = (e) => {
    const clip = this.activeTextClipAtPlayhead();
    if (!clip || !this.previewCanvasEl) return;
    e.stopPropagation();
    e.preventDefault();
    this.pushHistory();
    const rect = this.previewCanvasEl.getBoundingClientRect();
    const tx = { ...this.defaultTextProps(), ...(clip.text || {}) };
    this.dragCtx = {
      mode: 'text-move',
      clipId: clip.id,
      startX: e.clientX,
      startY: e.clientY,
      startOffsetX: tx.offsetX || 0,
      startOffsetY: tx.offsetY || 0,
      // Use the canvas's actual on-screen (CSS-scaled) size, not its
      // internal drawing resolution (previewW/H) - offsets are stored as
      // percent of frame, so converting a screen-pixel drag delta through
      // the displayed size is what makes a given mouse movement feel like
      // the same distance regardless of preview zoom/window size.
      rectW: rect.width || 1,
      rectH: rect.height || 1,
    };
  };

  // Shared by the free-drag and resize-drag handlers below: writes one
  // text property either to the flat clip.text field (property has no
  // keyframes) or into the existing keyframe nearest the current playhead,
  // inserting a new one there if none is close enough (property is
  // keyframed) - same "flat value vs. keyframe at the playhead" split
  // setTextKeyframeValueAtPlayhead uses, just returning a plain object
  // instead of calling setState itself, since both drag handlers batch a
  // property write into one setState per mouse-move tick. This is what
  // lets dragging the text on the preview stage (or its resize handle)
  // double as the keyframe-authoring gesture once the stopwatch is on for
  // that property - move the playhead, drag, and a keyframe lands right
  // there, no separate "add keyframe" step needed.
  applyDraggedTextProp = (tx, prop, value, localT) => {
    const kf = tx.keyframes || {};
    const arr = kf[prop];
    if (!arr || !arr.length) return { ...tx, [prop]: value };
    const next = arr.slice();
    const EPS = 0.02;
    const idx = next.findIndex(k => Math.abs(k.t - localT) < EPS);
    if (idx >= 0) next[idx] = { t: next[idx].t, v: value };
    else if (next.length < this.MAX_KEYFRAMES_PER_PROP) { next.push({ t: localT, v: value }); this.sortKeyframesInPlace(next); }
    return { ...tx, keyframes: { ...kf, [prop]: next } };
  };

  updateTextDragFromEvent = (e) => {
    const ctx = this.dragCtx;
    const idx = this.state.clips.findIndex(c => c.id === ctx.clipId);
    if (idx < 0) return;
    const dxPct = ((e.clientX - ctx.startX) / ctx.rectW) * 100;
    const dyPct = ((e.clientY - ctx.startY) / ctx.rectH) * 100;
    // Clamped rather than left unbounded so the text can't be dragged
    // entirely off-frame with no way to find it again - 48% still lets it
    // reach almost to every edge of the frame.
    const clamp = (v) => Math.max(-48, Math.min(48, v));
    const offsetX = clamp(ctx.startOffsetX + dxPct);
    const offsetY = clamp(ctx.startOffsetY + dyPct);
    const clips = this.state.clips.slice();
    const clip = clips[idx];
    let tx = { ...this.defaultTextProps(), ...(clip.text || {}) };
    const localT = this.currentLocalTimeFor(clip);
    tx = this.applyDraggedTextProp(tx, 'offsetX', offsetX, localT);
    tx = this.applyDraggedTextProp(tx, 'offsetY', offsetY, localT);
    clips[idx] = { ...clip, text: tx };
    this.setState({ clips });
  };

  // The resize handle sits at the move box's bottom-right corner (see
  // previewTextBox in render()); dragging it scales fontSize by how much
  // farther (or closer) the pointer is from the box's *opposite* corner -
  // its top-left - compared to where it started. That corner is measured
  // once, at mousedown, from previewTextUiBox (the exact same geometry the
  // box itself is drawn from) and then deliberately held fixed for the
  // whole gesture: recomputing it mid-drag would create feedback (a new
  // fontSize moves blockTop/boxLeft for 'middle'/center-ish anchors, which
  // would move the corner, which would change the ratio, which would
  // change fontSize again) instead of a single clean scale factor.
  handlePreviewResizeMouseDown = (e) => {
    const clip = this.activeTextClipAtPlayhead();
    if (!clip || !this.previewCanvasEl) return;
    e.stopPropagation();
    e.preventDefault();
    this.pushHistory();
    const w = this.previewCanvasEl.width, h = this.previewCanvasEl.height;
    const uiBox = this.previewTextUiBox(clip, w, h, this.currentLocalTimeFor(clip));
    if (!uiBox) return;
    const rect = this.previewCanvasEl.getBoundingClientRect();
    const scaleX = rect.width / w, scaleY = rect.height / h;
    const originX = rect.left + uiBox.left * scaleX;
    const originY = rect.top + uiBox.top * scaleY;
    const tx = { ...this.defaultTextProps(), ...(clip.text || {}) };
    // Resolved (keyframe-interpolated, if any) fontSize at the current
    // playhead - not the flat tx.fontSize - so a resize-drag on an
    // already-keyframed clip continues smoothly from whatever's actually
    // showing right now instead of jumping to the flat fallback value.
    const startFontSize = this.resolveTextProps(tx, this.currentLocalTimeFor(clip)).fontSize;
    this.dragCtx = {
      mode: 'text-resize',
      clipId: clip.id,
      originX, originY,
      startFontSize: startFontSize || 7,
      // Floored so a handle grabbed almost exactly on the origin (a very
      // short/small text block) can't divide-by-near-zero into a huge
      // initial jump the instant the pointer moves at all.
      startDist: Math.max(20, Math.hypot(e.clientX - originX, e.clientY - originY)),
    };
  };

  updateTextResizeFromEvent = (e) => {
    const ctx = this.dragCtx;
    const idx = this.state.clips.findIndex(c => c.id === ctx.clipId);
    if (idx < 0) return;
    const dist = Math.hypot(e.clientX - ctx.originX, e.clientY - ctx.originY);
    const scale = dist / ctx.startDist;
    // Same [1, 40] range sanitizeTextClip clamps a loaded project's
    // fontSize to (see its comment on why 40 is the outer bound) - this is
    // the live-drag path that clamp exists to backstop, so keeping the two
    // in sync matters more here than almost anywhere else that number
    // appears.
    const fontSize = Math.max(1, Math.min(40, ctx.startFontSize * scale));
    const clips = this.state.clips.slice();
    const clip = clips[idx];
    const tx = this.applyDraggedTextProp({ ...this.defaultTextProps(), ...(clip.text || {}) }, 'fontSize', fontSize, this.currentLocalTimeFor(clip));
    clips[idx] = { ...clip, text: tx };
    this.setState({ clips });
  };

  handleWindowMouseMove = (e) => {
    if (this.dragCtx && this.dragCtx.mode === 'text-move') { this.updateTextDragFromEvent(e); return; }
    if (this.dragCtx && this.dragCtx.mode === 'text-resize') { this.updateTextResizeFromEvent(e); return; }
    if (this.dragCtx) this.updateDragFromEvent(e);
    if (this.scrubbing) this.updateScrubFromEvent(e);
  };
  handleWindowMouseUp = () => {
    this.dragCtx = null;
    this.scrubbing = false;
    if (this.state.snappedX != null) this.setState({ snappedX: null });
  };

  toggleClipMute = (clip) => {
    this.pushHistory();
    this.setState({ clips: this.state.clips.map(c => c.id === clip.id ? { ...c, muted: !c.muted } : c) });
  };

  handleVolumeChange = (e) => {
    if (!this.state.selectedClipId) return;
    const v = parseFloat(e.target.value) / 100;
    this.setState({ clips: this.state.clips.map(c => c.id === this.state.selectedClipId ? { ...c, volume: v } : c) });
  };

  toggleAdjustMenu = (e) => { e.stopPropagation(); this.setState(s => ({ showAdjustMenu: !s.showAdjustMenu })); };

  handleFilterChange = (key, value) => {
    if (!this.state.selectedClipId) return;
    const defaultFilters = { brightness: 100, contrast: 100, saturation: 100, blur: 0, grayscale: 0, sepia: 0, vignette: 0 };
    this.setState({
      clips: this.state.clips.map(c => c.id === this.state.selectedClipId
        ? { ...c, filters: { ...defaultFilters, ...(c.filters || {}), [key]: value } }
        : c),
    });
  };

  resetFilters = () => {
    if (!this.state.selectedClipId) return;
    this.pushHistory();
    this.setState({ clips: this.state.clips.map(c => c.id === this.state.selectedClipId ? { ...c, filters: { brightness: 100, contrast: 100, saturation: 100, blur: 0, grayscale: 0, sepia: 0, vignette: 0 } } : c) });
  };

  DEFAULT_CHROMA_KEY = { enabled: false, color: '#00b140', similarity: 40, blend: 8 };
  handleChromaKeyChange = (patch) => {
    if (!this.state.selectedClipId) return;
    this.setState({
      clips: this.state.clips.map(c => c.id === this.state.selectedClipId
        ? { ...c, chromaKey: { ...this.DEFAULT_CHROMA_KEY, ...(c.chromaKey || {}), ...patch } }
        : c),
    });
  };
  toggleChromaKey = () => {
    if (!this.state.selectedClipId) return;
    this.pushHistory();
    const clip = this.state.clips.find(c => c.id === this.state.selectedClipId);
    const current = { ...this.DEFAULT_CHROMA_KEY, ...((clip && clip.chromaKey) || {}) };
    this.handleChromaKeyChange({ enabled: !current.enabled });
  };

  DEFAULT_DENOISE = { enabled: false, strength: 40 };
  handleDenoiseChange = (patch) => {
    if (!this.state.selectedClipId) return;
    this.setState({
      clips: this.state.clips.map(c => c.id === this.state.selectedClipId
        ? { ...c, denoise: { ...this.DEFAULT_DENOISE, ...(c.denoise || {}), ...patch } }
        : c),
    });
  };
  toggleDenoise = () => {
    if (!this.state.selectedClipId) return;
    this.pushHistory();
    const clip = this.state.clips.find(c => c.id === this.state.selectedClipId);
    const current = { ...this.DEFAULT_DENOISE, ...((clip && clip.denoise) || {}) };
    this.handleDenoiseChange({ enabled: !current.enabled });
  };

  // Continuous sliders (fade seconds, like brightness/contrast/saturation
  // above) don't push a history entry per tick - only on more discrete
  // actions - so dragging one doesn't fill the undo stack with every
  // intermediate value.
  //
  // A fast drag can fire many more native 'input' events than there's time
  // to fully re-render for (renderVals() rebuilds the whole timeline/track
  // view model on every commit) - if that work falls behind the pointer,
  // the browser's own native slider-drag tracking can get confused mid-drag.
  // scheduleFadeCommit() coalesces however many ticks arrive in a frame
  // into a single state update per animation frame, so the app never has
  // more pending re-renders queued up than it can actually paint.
  _pendingFade = null; // { clipId, fadeIn?, fadeOut? }
  _fadeRafId = null;

  handleFadeInChange = (e) => {
    if (!this.state.selectedClipId) return;
    const value = Math.max(0, parseFloat(e.target.value));
    this.scheduleFadeCommit(this.state.selectedClipId, 'fadeIn', value);
  };

  handleFadeOutChange = (e) => {
    if (!this.state.selectedClipId) return;
    const value = Math.max(0, parseFloat(e.target.value));
    this.scheduleFadeCommit(this.state.selectedClipId, 'fadeOut', value);
  };

  scheduleFadeCommit = (clipId, field, value) => {
    if (!this._pendingFade || this._pendingFade.clipId !== clipId) this._pendingFade = { clipId };
    this._pendingFade[field] = value;
    if (this._fadeRafId != null) return;
    this._fadeRafId = requestAnimationFrame(this.commitPendingFade);
  };

  commitPendingFade = () => {
    this._fadeRafId = null;
    const pending = this._pendingFade;
    this._pendingFade = null;
    if (!pending) return;
    this.setState({
      clips: this.state.clips.map(c => {
        if (c.id !== pending.clipId) return c;
        const next = { ...c };
        if (pending.fadeIn != null) next.fadeIn = pending.fadeIn;
        if (pending.fadeOut != null) next.fadeOut = pending.fadeOut;
        return this.clampClipFades(next);
      }),
    });
  };

  // ---------- transitions ----------
  // A transition always applies between the selected clip and whichever
  // clip immediately precedes it (by start time) on the same track. Setting
  // one repositions the selected clip to start exactly `duration` seconds
  // before the previous clip ends (creating the overlap the crossfade/wipe
  // blends across) and ripples every later clip on that track by the same
  // amount, the same way ripple-delete already shifts clips - so gaps
  // between later clips are preserved, just shifted.

  // ---------- per-frame lookup caches ----------
  // drawFrame/syncMediaElements run on every animation frame during
  // playback and scrubbing (up to 60x/sec), and renderVals() rebuilds the
  // timeline view-model on every render (including every single mousemove
  // while dragging a clip). All of them previously re-derived the same
  // things from scratch every single call: which clips belong to which
  // track (filter + sort), which clip's transitionIn is actually live right
  // now (its own filter + sort, done once *per clip*), and which media/
  // track object a clip's id points to (a linear .find() per clip). For a
  // timeline with N clips that's O(N) or worse work repeated at up to 60fps
  // even though, during steady playback, none of clips/media/tracks are
  // actually changing frame to frame - only the playhead is.
  //
  // These caches key off the *array reference* of state.clips/state.media
  // (every real edit replaces that array - see the rest of this file, every
  // clip/media mutation goes through setState with a new array, never an
  // in-place push/splice/sort), so a cache is valid exactly as long as nothing
  // real changed, and gets rebuilt automatically the instant something does.
  // During playback, where the array references stay stable frame to frame,
  // this turns the O(N) rebuild into a one-time cost and every subsequent
  // frame's lookups into O(1) map reads.
  _clipsByTrackCache = null; // { clipsRef, map: Map<trackId, clip[] sorted by start> }
  getSortedClipsByTrack = () => {
    if (this._clipsByTrackCache && this._clipsByTrackCache.clipsRef === this.state.clips) {
      return this._clipsByTrackCache.map;
    }
    const map = new Map();
    this.state.clips.forEach(c => {
      let list = map.get(c.trackId);
      if (!list) { list = []; map.set(c.trackId, list); }
      list.push(c);
    });
    map.forEach(list => list.sort((a, b) => a.start - b.start));
    this._clipsByTrackCache = { clipsRef: this.state.clips, map };
    return map;
  };

  _mediaByIdCache = null; // { mediaRef, map }
  getMediaById = () => {
    if (this._mediaByIdCache && this._mediaByIdCache.mediaRef === this.state.media) {
      return this._mediaByIdCache.map;
    }
    const map = {};
    this.state.media.forEach(m => { map[m.id] = m; });
    this._mediaByIdCache = { mediaRef: this.state.media, map };
    return map;
  };

  _trackByIdCache = null; // { tracksRef, map }
  getTrackById = () => {
    if (this._trackByIdCache && this._trackByIdCache.tracksRef === this.state.tracks) {
      return this._trackByIdCache.map;
    }
    const map = {};
    this.state.tracks.forEach(t => { map[t.id] = t; });
    this._trackByIdCache = { tracksRef: this.state.tracks, map };
    return map;
  };

  // Same one-pass idea as ffmpegExport.js's computeValidTransitions (which
  // this now matches exactly, closing a subtle inconsistency where the live
  // preview and the actual export used two slightly different ways of
  // deciding "is this transition live"): walk each track once, sorted by
  // start, and record every clip whose transitionIn is actually live. This
  // replaces activeTransitionFor's old per-call filter+sort of the whole
  // track (previously called once per clip from several hot paths below -
  // O(N) calls each doing O(N log N) work) with a single O(N log N) pass,
  // cached the same way as the lookups above.
  _transitionCache = null; // { clipsRef, byClipId: Map<clipId, {type,duration,prev}> }
  computeTransitionsByClipId = () => {
    if (this._transitionCache && this._transitionCache.clipsRef === this.state.clips) {
      return this._transitionCache.byClipId;
    }
    const byClipId = new Map();
    this.getSortedClipsByTrack().forEach(list => {
      for (let i = 1; i < list.length; i++) {
        const clip = list[i], prev = list[i - 1];
        const tr = clip.transitionIn;
        if (!tr || tr.type === 'none' || !(tr.duration > 0)) continue;
        if (tr.fromClipId !== prev.id) continue;
        // Text clips (mostly-transparent overlays) don't support
        // crossfade-style transitions with a neighbor - see
        // setClipTransitionType/renderFadePanel, which never let the UI set
        // one on a text clip in the first place; this is the matching
        // guard on the read side, for a transitionIn that predates a clip
        // becoming text (or a hand-edited project file).
        if (clip.type === 'text' || prev.type === 'text') continue;
        const expectedStart = prev.start + prev.duration - tr.duration;
        if (Math.abs(expectedStart - clip.start) > 0.02) continue;
        const duration = Math.min(tr.duration, prev.duration, clip.duration);
        if (duration <= 0) continue;
        byClipId.set(clip.id, { type: tr.type, duration, prev });
      }
    });
    this._transitionCache = { clipsRef: this.state.clips, byClipId };
    return byClipId;
  };

  findPrevClipOnTrack = (clip) => {
    if (!clip) return null;
    const list = this.getSortedClipsByTrack().get(clip.trackId) || [];
    let prev = null;
    for (const c of list) { if (c.start < clip.start - 0.0005) prev = c; else break; }
    return prev;
  };

  // The single source of truth for "is this clip's transitionIn actually
  // live right now" - requires the stored fromClipId to still be the clip
  // immediately before it AND the positions to still line up. If a clip
  // got dragged, trimmed, or its partner deleted after a transition was
  // set, this just quietly reports no active transition rather than
  // crashing or showing stale state - export falls back the same way.
  activeTransitionFor = (clip) => {
    if (!clip) return null;
    return this.computeTransitionsByClipId().get(clip.id) || null;
  };

  rippleApplyTransition = (clip, prev, type, wantDuration) => {
    const maxD = Math.max(0, Math.min(prev.duration, clip.duration, this.MAX_TRANSITION_DURATION));
    const d = Math.max(0, Math.min(wantDuration, maxD));
    const finalType = d > 0 ? type : 'none';
    const newStart = prev.start + prev.duration - d;
    const delta = newStart - clip.start;
    const oldStart = clip.start;
    const clips = this.state.clips.map(c => {
      if (c.id === clip.id) {
        return { ...c, start: newStart, transitionIn: { type: finalType, duration: d, fromClipId: finalType === 'none' ? null : prev.id } };
      }
      if (c.trackId === clip.trackId && c.start >= oldStart - 0.0005) {
        return { ...c, start: c.start + delta };
      }
      return c;
    });
    this.setState({ clips });
  };

  setClipTransitionType = (type) => {
    if (!this.state.selectedClipId) return;
    const clip = this.state.clips.find(c => c.id === this.state.selectedClipId);
    if (!clip) return;
    const prev = this.findPrevClipOnTrack(clip);
    if (!prev) { this.showToast('Select a clip that has another clip right before it on the same track'); return; }
    this.pushHistory();
    const current = this.activeTransitionFor(clip);
    const wantDuration = type === 'none' ? 0 : (current ? current.duration : 0.5);
    this.rippleApplyTransition(clip, prev, type, wantDuration);
  };

  // Continuous slider - like the fade sliders, no history push per tick.
  changeTransitionDuration = (e) => {
    if (!this.state.selectedClipId) return;
    const clip = this.state.clips.find(c => c.id === this.state.selectedClipId);
    if (!clip) return;
    const prev = this.findPrevClipOnTrack(clip);
    if (!prev) return;
    const current = this.activeTransitionFor(clip);
    const type = (clip.transitionIn && clip.transitionIn.type !== 'none') ? clip.transitionIn.type : (current ? current.type : 'fade');
    this.rippleApplyTransition(clip, prev, type, Math.max(0, parseFloat(e.target.value)));
  };

  doSplit = () => this.splitAtPlayhead();

  splitAtPlayhead = () => {
    this.pushHistory();
    const t = this.currentTime;
    let did = false;
    const newClips = [];
    let repoint = null; // { fromId: original clip id, toId: new right-piece id }
    this.state.clips.forEach(c => {
      const inRange = t > c.start + 0.03 && t < c.start + c.duration - 0.03;
      const targeted = !this.state.selectedClipId || c.id === this.state.selectedClipId;
      if (inRange && targeted) {
        const leftDur = t - c.start;
        const rightDur = c.duration - leftDur;
        const rightId = this.uid();
        newClips.push(this.clampClipFades({ ...c, duration: leftDur, fadeOut: 0 }));
        newClips.push(this.clampClipFades({ ...c, id: rightId, start: t, duration: rightDur, inPoint: c.inPoint + leftDur, fadeIn: 0, transitionIn: { type: 'none', duration: 0, fromClipId: null } }));
        // The right-hand piece is the one that keeps the original clip's
        // end boundary, so anything transitioning in from the *original*
        // clip's tail now needs to reference the right piece, not the left
        // (which kept the original id but no longer reaches that far).
        repoint = { fromId: c.id, toId: rightId };
        did = true;
      } else newClips.push(c);
    });
    const finalClips = repoint
      ? newClips.map(c => (c.transitionIn && c.transitionIn.fromClipId === repoint.fromId) ? { ...c, transitionIn: { ...c.transitionIn, fromClipId: repoint.toId } } : c)
      : newClips;
    if (did) this.setState({ clips: finalClips });
    else this.undoStack.pop();
  };

  doDeleteNormal = () => this.deleteSelected(false);
  doDeleteRipple = () => this.deleteSelected(true);

  // Deletes every clip in the current multi-selection (falling back to just
  // selectedClipId when there's no >1-clip selection, so this is an exact
  // superset of the old single-clip behavior). Applied as a sequence of
  // ordinary single-clip deletes against one local `clips` variable (not
  // one setState per clip) - deleting in ascending start-time order makes a
  // ripple delete's cascading shifts compose correctly regardless of which
  // order the ids happen to be stored in, since each step always re-reads
  // the *current* (already-shifted) position of whichever clip it's
  // deleting next rather than its original one.
  deleteSelected = (ripple) => {
    const idSet = new Set((this.state.selectedClipIds && this.state.selectedClipIds.length > 1)
      ? this.state.selectedClipIds
      : (this.state.selectedClipId ? [this.state.selectedClipId] : []));
    if (!idSet.size) return;
    this.pushHistory();
    let clips = this.state.clips;
    const orderedIds = Array.from(idSet).sort((a, b) => {
      const ca = clips.find(c => c.id === a), cb = clips.find(c => c.id === b);
      return (ca ? ca.start : 0) - (cb ? cb.start : 0);
    });
    for (const id of orderedIds) {
      const clip = clips.find(c => c.id === id);
      if (!clip) continue;
      clips = clips.filter(c => c.id !== id);
      // Anything transitioning in from the clip we're deleting loses its
      // source - clear the stale reference rather than leaving it dangling
      // (activeTransitionFor already treats it as inactive either way, but a
      // dangling fromClipId is bad hygiene and could confuse future logic).
      clips = clips.map(c => (c.transitionIn && c.transitionIn.fromClipId === id)
        ? { ...c, transitionIn: { type: 'none', duration: 0, fromClipId: null } } : c);
      // Clamped to 0: a clip that was transitioning in from the deleted clip
      // sat *inside* its span (the overlap), so a naive "subtract the full
      // deleted duration" can push it negative - clamping is the safe,
      // general fix regardless of why a clip's start was less than the
      // deleted clip's full extent.
      if (ripple) clips = clips.map(c => (c.trackId === clip.trackId && c.start > clip.start) ? { ...c, start: Math.max(0, c.start - clip.duration) } : c);
      delete this.mediaElsByClip[id];
      delete this.chromaKeyCanvases[id];
    }
    this.setState({ clips, selectedClipId: null, selectedClipIds: [] });
  };

  // Nudges every selected clip by the same small time delta (Alt+Left/Right
  // - see handleKeyDown), preserving their relative offsets exactly like a
  // group drag does. All-or-nothing: if nudging any one of them would run
  // it off the start of the timeline or into an unselected neighbor on its
  // own track, the whole nudge is skipped rather than applying part of it
  // (nudged clips can't collide with each other, since their relative
  // offsets never change).
  nudgeSelected = (deltaSeconds) => {
    const ids = (this.state.selectedClipIds && this.state.selectedClipIds.length > 1)
      ? this.state.selectedClipIds
      : (this.state.selectedClipId ? [this.state.selectedClipId] : []);
    if (!ids.length) return;
    const idSet = new Set(ids);
    const clips = this.state.clips;
    for (const id of ids) {
      const clip = clips.find(c => c.id === id);
      if (!clip) continue;
      const newStart = clip.start + deltaSeconds;
      if (newStart < -0.0001) return;
      const collides = clips.some(c => c.trackId === clip.trackId && !idSet.has(c.id)
        && newStart < c.start + c.duration - 0.0001 && newStart + clip.duration > c.start + 0.0001);
      if (collides) return;
    }
    this.pushHistory();
    this.setState({ clips: clips.map(c => idSet.has(c.id) ? { ...c, start: Math.max(0, c.start + deltaSeconds) } : c) });
  };

  openClipMenu = (e, clip) => {
    e.preventDefault(); e.stopPropagation();
    const estWidth = 190, estHeight = 250, margin = 8;
    const x = Math.max(margin, Math.min(e.clientX, window.innerWidth - estWidth - margin));
    const y = Math.max(margin, Math.min(e.clientY, window.innerHeight - estHeight - margin));
    this.setState({ selectedClipId: clip.id, selectedClipIds: [clip.id], contextMenu: { x, y, clipId: clip.id } });
  };

  splitClipAt = (clipId) => {
    const t = this.currentTime;
    this.pushHistory();
    let did = false;
    const newClips = [];
    let repoint = null;
    this.state.clips.forEach(c => {
      if (c.id === clipId && t > c.start + 0.03 && t < c.start + c.duration - 0.03) {
        const leftDur = t - c.start;
        const rightDur = c.duration - leftDur;
        const rightId = this.uid();
        // leftDur is a TIMELINE duration - the right half's inPoint (a
        // source-seconds offset) needs to advance by leftDur*speed, not
        // leftDur directly, or a sped-up/slowed-down clip would visibly
        // jump at the split point (see the same relationship in
        // updateDragFromEvent's trim-left and setClipSpeed).
        const speed = c.speed || 1;
        newClips.push(this.clampClipFades({ ...c, duration: leftDur, fadeOut: 0 }));
        newClips.push(this.clampClipFades({ ...c, id: rightId, start: t, duration: rightDur, inPoint: c.inPoint + leftDur * speed, fadeIn: 0, transitionIn: { type: 'none', duration: 0, fromClipId: null } }));
        repoint = { fromId: c.id, toId: rightId };
        did = true;
      } else newClips.push(c);
    });
    const finalClips = repoint
      ? newClips.map(c => (c.transitionIn && c.transitionIn.fromClipId === repoint.fromId) ? { ...c, transitionIn: { ...c.transitionIn, fromClipId: repoint.toId } } : c)
      : newClips;
    if (did) this.setState({ clips: finalClips, contextMenu: null });
    else { this.undoStack.pop(); this.setState({ contextMenu: null }); this.showToast('Move the playhead inside the clip to split'); }
  };

  findFreeStart = (trackId, start, duration, excludeId) => {
    const existing = this.state.clips.filter(c => c.trackId === trackId && c.id !== excludeId).sort((a, b) => a.start - b.start);
    let s = start;
    for (const c of existing) { if (s < c.start + c.duration && s + duration > c.start) s = c.start + c.duration; }
    return s;
  };

  detachAudio = (clipId) => {
    const clip = this.state.clips.find(c => c.id === clipId);
    if (!clip) return;
    const media = this.state.media.find(m => m.id === clip.mediaId);
    const audioTrack = this.state.tracks.find(t => t.type === 'audio');
    if (!clip || !media || media.type !== 'video' || !audioTrack) return;
    this.pushHistory();
    const start = this.findFreeStart(audioTrack.id, clip.start, clip.duration, null);
    // Detached audio must keep playing back at the same rate the source
    // clip was already consuming (so it stays in sync with anything left
    // on the video track) - defaultClipExtras() alone would hardcode
    // speed: 1 and silently desync a detach from a speed!=1 clip.
    const newClip = { id: this.uid(), trackId: audioTrack.id, mediaId: clip.mediaId, start, duration: clip.duration, inPoint: clip.inPoint, volume: clip.volume == null ? 1 : clip.volume, muted: false, ...this.defaultClipExtras(), speed: (clip.speed && Number.isFinite(clip.speed)) ? clip.speed : 1 };
    const clips = this.state.clips.map(c => c.id === clipId ? { ...c, muted: true } : c).concat([newClip]);
    this.setState({ clips, contextMenu: null, selectedClipId: newClip.id, selectedClipIds: [newClip.id] });
    this.showToast('Audio detached to ' + audioTrack.name + ' \u2014 original video muted');
  };

  duplicateClip = (clipId) => {
    const clip = this.state.clips.find(c => c.id === clipId);
    if (!clip) return;
    this.pushHistory();
    const start = this.findFreeStart(clip.trackId, clip.start + clip.duration, clip.duration, clip.id);
    const newClip = { ...clip, id: this.uid(), start, transitionIn: { type: 'none', duration: 0, fromClipId: null } };
    this.setState({ clips: [...this.state.clips, newClip], contextMenu: null, selectedClipId: newClip.id, selectedClipIds: [newClip.id] });
  };

  toggleMuteById = (clipId) => {
    this.pushHistory();
    this.setState({ clips: this.state.clips.map(c => c.id === clipId ? { ...c, muted: !c.muted } : c), contextMenu: null });
  };

  deleteClipById = (clipId, ripple) => {
    const clip = this.state.clips.find(c => c.id === clipId);
    if (!clip) return;
    this.pushHistory();
    let clips = this.state.clips.filter(c => c.id !== clipId);
    clips = clips.map(c => (c.transitionIn && c.transitionIn.fromClipId === clipId)
      ? { ...c, transitionIn: { type: 'none', duration: 0, fromClipId: null } } : c);
    if (ripple) clips = clips.map(c => (c.trackId === clip.trackId && c.start > clip.start) ? { ...c, start: Math.max(0, c.start - clip.duration) } : c);
    delete this.mediaElsByClip[clipId];
    delete this.chromaKeyCanvases[clipId];
    this.setState({ clips, selectedClipId: null, selectedClipIds: [], contextMenu: null });
  };

  closeGaps = (trackId) => {
    this.pushHistory();
    const trackClips = this.state.clips.filter(c => c.trackId === trackId).sort((a, b) => a.start - b.start);
    let cursor = 0;
    const updates = {};
    trackClips.forEach(c => { updates[c.id] = cursor; cursor += c.duration; });
    this.setState({ clips: this.state.clips.map(c => (c.id in updates) ? { ...c, start: updates[c.id] } : c) });
  };

  // Removes a single gap (as opposed to closeGaps above, which removes
  // every gap on the track at once) - every clip on the track that starts
  // at or after `gapEnd` ripples left by exactly the gap's own duration,
  // same shift closeGaps/ripple-delete already use, just scoped to one gap
  // instead of the whole track. Clips before the gap aren't touched, so any
  // *other* gaps earlier on the track are left exactly as they were.
  removeGap = (trackId, gapEnd, gapDuration) => {
    this.pushHistory();
    this.setState({
      clips: this.state.clips.map(c => (c.trackId === trackId && c.start >= gapEnd - 0.0005)
        ? { ...c, start: Math.max(0, c.start - gapDuration) } : c),
    });
  };

  // ---------- aspect ratio ----------
  // The project's frame shape, as a small preset list rather than a free-form
  // width:height field - every entry here has a matching one in
  // ffmpegExport.js's own ASPECT_RATIOS (duplicated the same way the
  // resolution/bitrate tables already are between the renderer and main
  // process - see getExportDims/getBitrate below), since the export side is
  // the actual security/validation boundary and can't rely on the renderer
  // having sent something it already trusts. `key` is what's stored in
  // state.aspect and the saved project file; `w`/`h` are the ratio (not
  // pixel dimensions - see getExportDims for how those get derived from a
  // resolution tier + this ratio).
  ASPECT_RATIOS = [
    { key: '16:9', label: '16:9  Widescreen', w: 16, h: 9 },
    { key: '9:16', label: '9:16  Vertical', w: 9, h: 16 },
    { key: '1:1', label: '1:1  Square', w: 1, h: 1 },
    { key: '4:5', label: '4:5  Portrait', w: 4, h: 5 },
    { key: '4:3', label: '4:3  Classic', w: 4, h: 3 },
    { key: '3:4', label: '3:4  Portrait classic', w: 3, h: 4 },
    { key: '21:9', label: '21:9  Cinematic', w: 21, h: 9 },
  ];

  // Nearest preset aspect ratio to a media file's own pixel dimensions -
  // used to auto-pick the project's aspect the first time something is
  // actually placed on the timeline (see appendMediaToTrack), so a fresh
  // project starting from a vertical phone video doesn't default to 16:9
  // and require a manual fix every time. Only ever runs once per project:
  // guarded by state.aspectUserSet and "no clips yet" at the call site, so
  // it never overrides a choice the person already made (manually or via
  // an earlier auto-detect).
  nearestAspectKey = (width, height) => {
    if (!width || !height) return null;
    const actual = width / height;
    let best = null, bestDelta = Infinity;
    for (const a of this.ASPECT_RATIOS) {
      const delta = Math.abs((a.w / a.h) - actual);
      if (delta < bestDelta) { bestDelta = delta; best = a.key; }
    }
    return best;
  };

  // ---------- tracks ----------
  MAX_TRACKS_PER_TYPE = 10;

  // Every video track shared one identical background and every audio
  // track shared another - fine for the old fixed 2+1 tracks, but with up
  // to 10 of each it became impossible to tell tracks apart. Each track
  // now gets its own subtle color tint, picked deterministically from its
  // id (so a track keeps "its" color even as siblings are added/removed)
  // and blended into the current theme's base lane color rather than a
  // hardcoded palette, so it stays legible and on-theme in dark mode too.
  TRACK_TINT_HUES = [355, 25, 145, 195, 265, 325, 55, 205];

  hashTrackId = (id) => {
    let h = 0;
    for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) | 0;
    return Math.abs(h);
  };

  hexToRgb = (hex) => {
    const m = /^#?([a-f\d]{2})([a-f\d]{2})([a-f\d]{2})$/i.exec(hex);
    return m ? { r: parseInt(m[1], 16), g: parseInt(m[2], 16), b: parseInt(m[3], 16) } : { r: 0, g: 0, b: 0 };
  };

  hslToRgb = (h, s, l) => {
    s /= 100; l /= 100;
    const k = (n) => (n + h / 30) % 12;
    const a = s * Math.min(l, 1 - l);
    const f = (n) => l - a * Math.max(-1, Math.min(k(n) - 3, Math.min(9 - k(n), 1)));
    return { r: Math.round(f(0) * 255), g: Math.round(f(8) * 255), b: Math.round(f(4) * 255) };
  };

  rgbToHsl = (rgb) => {
    const r = rgb.r / 255, g = rgb.g / 255, b = rgb.b / 255;
    const max = Math.max(r, g, b), min = Math.min(r, g, b), l = (max + min) / 2;
    if (max === min) return { h: 0, s: 0, l: l * 100 };
    const d = max - min;
    const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
    let h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
    return { h, s: s * 100, l: l * 100 };
  };

  // Mixes a vivid hue tint into a base theme color at low opacity, so the
  // result stays close to the theme's own brightness (works for light and
  // dark themes alike) while still reading as a distinct, colored lane.
  trackTint = (baseHex, track, amount) => {
    const idx = this.hashTrackId(track.id) % this.TRACK_TINT_HUES.length;
    const tint = this.hslToRgb(this.TRACK_TINT_HUES[idx], 65, 55);
    const base = this.hexToRgb(baseHex);
    const mix = (a, b) => Math.round(a * (1 - amount) + b * amount);
    return `rgb(${mix(base.r, tint.r)},${mix(base.g, tint.g)},${mix(base.b, tint.b)})`;
  };

  // Pure - takes a tracks array explicitly rather than reading this.state,
  // so it gives the right answer even when called from inside a functional
  // setState updater against a not-yet-committed pending state.
  nextTrackNumberFrom = (tracks, type) => {
    const used = new Set(tracks.filter(t => t.type === type).map(t => {
      const m = /(\d+)\s*$/.exec(t.name || ''); return m ? parseInt(m[1], 10) : null;
    }).filter(n => n != null));
    let n = 1;
    while (used.has(n)) n++;
    return n;
  };

  // Both the cap check and the mutation happen inside the functional
  // setState updater, against `s` (Preact's own pending state), not
  // `this.state` - `this.state` doesn't reflect a setState call until the
  // next render actually commits, so reading it right after calling
  // setState (or across several setState calls fired back to back) can see
  // stale data. Doing both steps against `s` keeps this correct no matter
  // how it's called.
  addVideoTrack = () => {
    this.pushHistory();
    let blocked = false;
    this.setState(s => {
      const count = s.tracks.filter(t => t.type === 'video').length;
      if (count >= this.MAX_TRACKS_PER_TYPE) { blocked = true; return { tracks: s.tracks }; }
      const track = { id: this.uid(), type: 'video', name: 'Video ' + this.nextTrackNumberFrom(s.tracks, 'video'), muted: false };
      // New video tracks join at the top of the stack (index 0 = topmost in
      // compositing), matching how most editors add a new track "above"
      // what's already there.
      return { tracks: [track, ...s.tracks] };
    }, () => { if (blocked) { this.undoStack.pop(); this.showToast('Maximum of ' + this.MAX_TRACKS_PER_TYPE + ' video tracks'); } });
  };

  addAudioTrack = () => {
    this.pushHistory();
    let blocked = false;
    this.setState(s => {
      const count = s.tracks.filter(t => t.type === 'audio').length;
      if (count >= this.MAX_TRACKS_PER_TYPE) { blocked = true; return { tracks: s.tracks }; }
      const track = { id: this.uid(), type: 'audio', name: 'Audio ' + this.nextTrackNumberFrom(s.tracks, 'audio'), muted: false };
      return { tracks: [...s.tracks, track] };
    }, () => { if (blocked) { this.undoStack.pop(); this.showToast('Maximum of ' + this.MAX_TRACKS_PER_TYPE + ' audio tracks'); } });
  };

  removeTrack = (trackId) => {
    const track = this.state.tracks.find(t => t.id === trackId);
    if (!track) return;
    const sameType = this.state.tracks.filter(t => t.type === track.type);
    if (sameType.length <= 1) { this.showToast('Keep at least one ' + track.type + ' track'); return; }
    const clipsOnTrack = this.state.clips.filter(c => c.trackId === trackId);
    if (clipsOnTrack.length > 0 && !confirm(`Remove "${track.name}"? This deletes ${clipsOnTrack.length} clip(s) on it.`)) return;
    this.pushHistory();
    this.setState(s => {
      const removedClipIds = new Set(s.clips.filter(c => c.trackId === trackId).map(c => c.id));
      return {
        tracks: s.tracks.filter(t => t.id !== trackId),
        clips: s.clips.filter(c => c.trackId !== trackId),
        selectedClipId: removedClipIds.has(s.selectedClipId) ? null : s.selectedClipId,
        selectedClipIds: (s.selectedClipIds || []).filter(id => !removedClipIds.has(id)),
      };
    });
  };

  // ---------- transport ----------
  seek = (t) => {
    this.currentTime = Math.max(0, Math.min(t, Math.max(this.totalDuration(), 0)));
    this.setState({ playhead: this.currentTime });
    if (!this._loopActive) this.drawOnce();
  };

  stepFrame = (n) => { const frame = 1 / 30; this.seek(this.currentTime + n * frame); };
  stepPrev = () => this.stepFrame(-1);
  stepNext = () => this.stepFrame(1);

  jump = (seconds) => { this.seek(this.currentTime + seconds); };
  skipBack1 = () => this.jump(-1);
  skipFwd1 = () => this.jump(1);
  skipBack5 = () => this.jump(-5);
  skipFwd5 = () => this.jump(5);

  play = () => {
    if (this.totalDuration() <= 0) return;
    if (this.currentTime >= this.totalDuration()) this.currentTime = 0;
    this.setState({ isPlaying: true });
    this.startLoop();
  };
  pause = () => {
    this.setState({ isPlaying: false });
    Object.values(this.mediaElsByClip).forEach(el => { if (el && !el.paused) el.pause(); });
  };
  togglePlay = () => { this.state.isPlaying ? this.pause() : this.play(); };

  handleRulerMouseDown = (e) => { this.scrubbing = true; this.startLoop(); this.updateScrubFromEvent(e); };
  updateScrubFromEvent = (e) => {
    if (!this.timelineContentEl) return;
    const rect = this.timelineContentEl.getBoundingClientRect();
    this.seek((e.clientX - rect.left) / this.state.zoom);
  };

  // The floor for zooming out - tied to whatever "fit" would compute for
  // the current project, with a bit of extra room beyond it, rather than a
  // fixed number. A fixed floor is wrong in both directions: too high and
  // a long project can never be zoomed out far enough to fit (the button
  // hits bottom before "fit" does); too low and a short project can be
  // zoomed out to a near-invisible sliver.
  minZoom = () => {
    const total = this.totalDuration();
    const availPx = (this.timelineScrollEl ? this.timelineScrollEl.clientWidth : 900) - 24;
    const fitZoom = total > 0 ? Math.max(0.02, availPx / total) : 6;
    return Math.max(0.02, fitZoom * 0.7);
  };

  zoomIn = () => this.setState(s => ({ zoom: Math.min(300, s.zoom * 1.25) }));
  zoomOut = () => this.setState(s => ({ zoom: Math.max(this.minZoom(), s.zoom / 1.25) }), this.snapScrollIfAtFloor);
  // Zooming out shrinks the content, but a scroll position from before the
  // zoom (e.g. scrolled right to look at a later part of the video) doesn't
  // get reset - the browser keeps it "valid" by clamping to the new max,
  // but that clamp can still land on a nonzero offset, leaving the view
  // showing a cut-off, shifted timeline instead of the full thing starting
  // at 0:00. Once zoom has actually hit the floor - there's nowhere further
  // out to go - there's no reason to still be scrolled, so snap to the
  // start. (Checking "has the whole thing fit" instead would never fire:
  // timelineWidth has a 900px floor of its own, so it's rarely exactly
  // as narrow as the viewport even at minimum zoom.)
  snapScrollIfAtFloor = () => {
    const el = this.timelineScrollEl;
    if (el && Math.abs(this.state.zoom - this.minZoom()) < 0.001) el.scrollLeft = 0;
  };
  zoomToFit = () => {
    const total = this.totalDuration();
    const availPx = (this.timelineScrollEl ? this.timelineScrollEl.clientWidth : 900) - 24;
    const fitZoom = total > 0 ? Math.max(0.02, availPx / total) : 6;
    this.setState({ zoom: Math.min(300, fitZoom) });
    if (this.timelineScrollEl) this.timelineScrollEl.scrollLeft = 0;
  };

  // ---------- keyboard ----------
  handleKeyDown = (e) => {
    if (!this.state.disclaimerAgreed) return;
    const tag = (e.target && e.target.tagName || '').toLowerCase();
    if (tag === 'input' || tag === 'textarea') return;
    if (e.key === ' ') { e.preventDefault(); this.togglePlay(); }
    else if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); this.deleteSelected(e.shiftKey); }
    else if (e.key === 's' || e.key === 'S') { this.splitAtPlayhead(); }
    else if (e.key === 'ArrowLeft' && e.altKey) { e.preventDefault(); this.nudgeSelected(e.shiftKey ? -1 : -(1 / 30)); }
    else if (e.key === 'ArrowRight' && e.altKey) { e.preventDefault(); this.nudgeSelected(e.shiftKey ? 1 : (1 / 30)); }
    else if (e.key === 'ArrowLeft') { e.preventDefault(); if (e.ctrlKey || e.metaKey) this.jump(-5); else if (e.shiftKey) this.jump(-1); else this.stepFrame(-1); }
    else if (e.key === 'ArrowRight') { e.preventDefault(); if (e.ctrlKey || e.metaKey) this.jump(5); else if (e.shiftKey) this.jump(1); else this.stepFrame(1); }
    else if (e.key === 'Home') { this.seek(0); }
    else if (e.key === 'End') { this.seek(this.totalDuration()); }
    else if (e.key === '+' || e.key === '=') { this.zoomIn(); }
    else if (e.key === '-' || e.key === '_') { this.zoomOut(); }
    else if (e.key === '?') { this.setState(s => ({ showHelp: !s.showHelp })); }
    else if (e.key === 'Escape') { this.setState({ showHelp: false, showExport: false, contextMenu: null }); }
    else if ((e.ctrlKey || e.metaKey) && (e.key === 'z' || e.key === 'Z')) { e.preventDefault(); e.shiftKey ? this.redo() : this.undo(); }
    else if ((e.ctrlKey || e.metaKey) && (e.key === 'y' || e.key === 'Y')) { e.preventDefault(); this.redo(); }
  };

  // ---------- rendering / compositing ----------
  // Keeps state.previewRect in sync with the canvas's actual on-screen box
  // (see the field's own comment in the initial state above) via
  // ResizeObserver, which fires on the canvas's own attribute-driven size
  // changes (aspect-ratio toggle) as well as anything CSS-layout-driven
  // (window resize, a side panel opening/closing) - one mechanism covers
  // every case that can move the box, rather than trying to enumerate
  // "everything that might resize the preview" by hand and inevitably
  // missing one.
  measurePreviewRect = () => {
    const el = this.previewCanvasEl;
    if (!el) return;
    const { offsetLeft, offsetTop, offsetWidth, offsetHeight } = el;
    this.setState((prev) => {
      const r = prev.previewRect;
      if (r.left === offsetLeft && r.top === offsetTop && r.width === offsetWidth && r.height === offsetHeight) return null;
      return { previewRect: { left: offsetLeft, top: offsetTop, width: offsetWidth, height: offsetHeight } };
    });
  };
  setPreviewCanvas = (el) => {
    if (this._previewResizeObserver) { this._previewResizeObserver.disconnect(); this._previewResizeObserver = null; }
    this.previewCanvasEl = el;
    if (!el) return;
    this.measurePreviewRect();
    if (typeof ResizeObserver !== 'undefined') {
      this._previewResizeObserver = new ResizeObserver(this.measurePreviewRect);
      this._previewResizeObserver.observe(el);
    }
  };
  setTimelineScroll = (el) => {
    if (this.timelineScrollEl && this._wheelHandler) this.timelineScrollEl.removeEventListener('wheel', this._wheelHandler);
    this.timelineScrollEl = el;
    if (el) {
      this._wheelHandler = (e) => this.handleTimelineWheel(e);
      el.addEventListener('wheel', this._wheelHandler, { passive: false });
    }
  };
  setTimelineContent = (el) => { this.timelineContentEl = el; };
  setRulerEl = (el) => { this.rulerEl = el; };
  // The ruler needs to stay visually pinned to the top as the tracks area
  // scrolls vertically, but CSS position:sticky can't reference that outer
  // scrolling ancestor here - timelineScrollEl sits between them and needs
  // its own non-visible overflow-x for horizontal zoom-scrolling, which
  // stops sticky's ancestor search before it ever reaches the real
  // scrolling container. Tracking scrollTop directly and applying it as a
  // transform (like the fade-slider commit, updating the DOM directly
  // rather than through a Preact re-render per scroll tick) sidesteps that
  // entirely.
  setTracksArea = (el) => {
    if (this.tracksAreaEl && this._tracksAreaScrollHandler) this.tracksAreaEl.removeEventListener('scroll', this._tracksAreaScrollHandler);
    this.tracksAreaEl = el;
    if (el) {
      this._tracksAreaScrollHandler = () => { if (this.rulerEl) this.rulerEl.style.transform = `translateY(${el.scrollTop}px)`; };
      el.addEventListener('scroll', this._tracksAreaScrollHandler, { passive: true });
    }
  };

  handleTimelineWheel = (e) => {
    // Plain wheel now scrolls vertically through tracks (there can be up to
    // 20 of them) using the browser's native scroll - zoom needs a
    // modifier so the two don't fight over the same gesture.
    if (!(e.ctrlKey || e.metaKey)) return;
    if (Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return;
    e.preventDefault();
    const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
    // Same fit-based floor as the zoomOut button - one consistent cap for
    // every way of zooming.
    this.setState(
      s => ({ zoom: Math.min(300, Math.max(this.minZoom(), s.zoom * factor)) }),
      factor < 1 ? this.snapScrollIfAtFloor : undefined,
    );
  };

  BG_COLOR = '#2e2b25'; // must match ffmpegExport.js's BG_COLOR - keeps preview and export fades identical

  // 0 = clip fully visible, 1 = fully covered by the background color.
  // Matches ffmpeg's `fade` filter (fades to a solid color, not a
  // cross-blend with whatever's underneath) so preview and export agree.
  computeFadeAlpha = (clip, t) => {
    const fadeIn = clip.fadeIn || 0, fadeOut = clip.fadeOut || 0;
    let alpha = 0;
    const intoClip = t - clip.start;
    const toEnd = (clip.start + clip.duration) - t;
    if (fadeIn > 0 && intoClip < fadeIn) alpha = Math.max(alpha, 1 - intoClip / fadeIn);
    if (fadeOut > 0 && toEnd < fadeOut) alpha = Math.max(alpha, 1 - toEnd / fadeOut);
    return Math.max(0, Math.min(1, alpha));
  };

  // CSS filter() string for a clip's color adjustments. Canvas2D supports
  // the same filter functions as CSS, chained in one string, which is what
  // keeps this cheap - blur/grayscale/sepia stack for free alongside the
  // existing brightness/contrast/saturate. Vignette has no CSS filter
  // equivalent so it's drawn separately, after the image, in drawClipInto.
  cssFilterFor = (f) => {
    if (!f) return 'none';
    const parts = [
      `brightness(${f.brightness}%)`, `contrast(${f.contrast}%)`, `saturate(${f.saturation}%)`,
    ];
    if (f.grayscale > 0) parts.push(`grayscale(${Math.min(100, f.grayscale)}%)`);
    if (f.sepia > 0) parts.push(`sepia(${Math.min(100, f.sepia)}%)`);
    if (f.blur > 0) parts.push(`blur(${Math.min(20, f.blur)}px)`);
    return parts.join(' ');
  };

  // ---------- chroma key (green-screen removal) ----------
  // Approximates ffmpeg's `colorkey` filter (see pushClipSegment in
  // ffmpegExport.js, the real export-time filter and the ground truth -
  // same "close but not pixel-identical" relationship the color
  // filters/transition swatches already have between preview and export).
  // Mutates the ImageData's alpha channel in place: a pixel within
  // `similarity` of the key color goes fully transparent, one within the
  // next `blend` band ramps linearly, everything else is untouched.
  applyChromaKeyAlpha = (data, ck) => {
    const hex = /^#[0-9a-fA-F]{6}$/.test(ck.color) ? ck.color : '#00b140';
    const kr = parseInt(hex.slice(1, 3), 16), kg = parseInt(hex.slice(3, 5), 16), kb = parseInt(hex.slice(5, 7), 16);
    const similarity = Math.max(0.01, Math.min(1, (ck.similarity || 0) / 100));
    const blend = Math.max(0, Math.min(1, (ck.blend || 0) / 100));
    const maxDist = 441.673; // sqrt(255^2 * 3) - largest possible RGB distance
    for (let i = 0; i < data.length; i += 4) {
      const dr = data[i] - kr, dg = data[i + 1] - kg, db = data[i + 2] - kb;
      const dist = Math.sqrt(dr * dr + dg * dg + db * db) / maxDist;
      if (dist <= similarity) data[i + 3] = 0;
      else if (blend > 0 && dist <= similarity + blend) data[i + 3] = Math.round(data[i + 3] * (dist - similarity) / blend);
    }
  };

  // Redraws `src` into a reused-per-clip offscreen canvas and keys it,
  // returning that canvas for drawClipInto to draw instead of the raw
  // source. Returns null (caller falls back to the raw source) if the
  // pixel read ever fails, so a keying bug can never blank the preview.
  chromaKeyedCanvas = (clipId, src, dw, dh, ck) => {
    const w = Math.max(1, Math.round(dw)), h = Math.max(1, Math.round(dh));
    let cvs = this.chromaKeyCanvases[clipId];
    if (!cvs) { cvs = document.createElement('canvas'); this.chromaKeyCanvases[clipId] = cvs; }
    if (cvs.width !== w || cvs.height !== h) { cvs.width = w; cvs.height = h; }
    const cctx = cvs.getContext('2d');
    cctx.clearRect(0, 0, w, h);
    cctx.drawImage(src, 0, 0, w, h);
    try {
      const imgData = cctx.getImageData(0, 0, w, h);
      this.applyChromaKeyAlpha(imgData.data, ck);
      cctx.putImageData(imgData, 0, 0);
    } catch (e) { return null; }
    return cvs;
  };

  // For every clip with a *live* incoming transition (see
  // activeTransitionFor), record how long its predecessor's tail is being
  // consumed by that transition. Used to (a) keep the outgoing clip's
  // <video> element seeking correctly through the overlap in
  // syncMediaElements, and (b) find transition windows in drawFrame.
  computeOutgoingTransitionMap = () => {
    const map = {};
    this.state.clips.forEach(c => {
      const active = this.activeTransitionFor(c);
      if (active) map[active.prev.id] = Math.max(map[active.prev.id] || 0, active.duration);
    });
    return map;
  };

  // Draws one clip's frame (filters, vignette, fade-to-bg) into the given
  // rect, optionally at a reduced opacity - the shared piece used both for
  // a normal single-clip draw and for each half of a transition blend.
  drawClipInto = (ctx, clip, media, t, dx, dy, dw, dh, opacity) => {
    let src = null;
    if (media.type === 'video') src = this.mediaElsByClip[clip.id];
    else if (media.type === 'image') src = this.imageEls[media.id];
    if (!src) return;
    const f = clip.filters;
    ctx.save();
    ctx.globalAlpha = opacity == null ? 1 : opacity;
    ctx.filter = this.cssFilterFor(f);
    // Chroma key runs BEFORE color filters (both here and in
    // ffmpegExport.js's pushClipSegment) - keying against the raw,
    // un-color-corrected pixels means cranking brightness/contrast on the
    // result can't shift the footage away from matching the chosen key
    // color, same order a real compositing pipeline uses.
    const ck = clip.chromaKey;
    const keyedSrc = (ck && ck.enabled) ? this.chromaKeyedCanvas(clip.id, src, dw, dh, ck) : null;
    ctx.drawImage(keyedSrc || src, dx, dy, dw, dh);
    ctx.filter = 'none';
    if (f && f.vignette > 0) {
      const cx = dx + dw / 2, cy = dy + dh / 2, r = Math.max(dw, dh) * 0.72;
      const grad = ctx.createRadialGradient(cx, cy, r * 0.25, cx, cy, r);
      grad.addColorStop(0, 'rgba(0,0,0,0)');
      grad.addColorStop(1, `rgba(0,0,0,${(Math.min(100, f.vignette) / 100 * 0.85).toFixed(3)})`);
      ctx.fillStyle = grad;
      ctx.fillRect(dx, dy, dw, dh);
    }
    const fadeAlpha = this.computeFadeAlpha(clip, t);
    if (fadeAlpha > 0) {
      ctx.globalAlpha = (opacity == null ? 1 : opacity) * fadeAlpha;
      ctx.fillStyle = this.BG_COLOR;
      ctx.fillRect(dx, dy, dw, dh);
    }
    ctx.restore();
  };

  // Splits text into lines for drawing: explicit newlines are always
  // respected, and each resulting paragraph is then greedily word-wrapped
  // against maxWidth using the canvas's own text metrics - so wrapping
  // matches whatever font/size/weight is currently set on `ctx` exactly,
  // in both the live preview and the export-time rasterization (same `ctx`
  // either way, see drawTextClipInto). Capped at a generous line count so
  // a pathologically long paste can't make a single clip take forever to
  // lay out.
  MAX_TEXT_LINES = 40;
  wrapTextLines = (ctx, text, maxWidth) => {
    const lines = [];
    const paragraphs = String(text).split('\n');
    for (const para of paragraphs) {
      if (lines.length >= this.MAX_TEXT_LINES) break;
      const words = para.split(/\s+/).filter(Boolean);
      if (words.length === 0) { lines.push(''); continue; }
      let current = words[0];
      for (let i = 1; i < words.length; i++) {
        const candidate = current + ' ' + words[i];
        if (ctx.measureText(candidate).width <= maxWidth) {
          current = candidate;
        } else {
          lines.push(current);
          current = words[i];
          if (lines.length >= this.MAX_TEXT_LINES) break;
        }
      }
      if (lines.length < this.MAX_TEXT_LINES) lines.push(current);
    }
    return lines.length ? lines : [''];
  };

  // Shared geometry for a text clip - font, line-wrapped content, and the
  // block's position (align/anchor preset plus the user's free-drag
  // offset) - factored out of drawTextClipInto so the exact same math also
  // drives the preview stage's move/resize overlay (previewTextUiBox
  // below, used by render() to place the draggable box + resize handle).
  // That overlay has to agree pixel-for-pixel with what actually gets
  // drawn/exported, or the handles visibly drift away from the text
  // they're supposedly gripping - going through one function instead of
  // two copies of this arithmetic is what guarantees that.
  //
  // Mutates `ctx`'s font/textAlign/textBaseline as a side effect (needed
  // for ctx.measureText below, and left set correctly for the fillText
  // calls that follow in drawTextClipInto) - callers that only want the
  // numbers (previewTextUiBox, via a disposable offscreen ctx from
  // getMeasureCtx) can just ignore that. Returns null for empty content,
  // same "nothing to draw" signal drawTextClipInto's own early-return used
  // to check directly.
  // `localT` (seconds since clip.start) resolves any keyframed
  // offsetX/offsetY/fontSize to their interpolated value at that instant
  // (see resolveTextProps) - defaults to 0 when omitted, which for a clip
  // with no keyframes is irrelevant (resolveTextProps falls back to the
  // flat values regardless of localT) and for a keyframed clip just means
  // "as if measured at the very start", same as before this parameter
  // existed. `override` (used only by the export-time "neutral" raster,
  // see renderTextClipToDataUrl) bypasses keyframe interpolation entirely
  // and uses the given {offsetX, offsetY, fontSize} instead.
  measureTextLayout = (ctx, clip, w, h, localT, override) => {
    const tx0 = clip.text || {};
    const content = (tx0.content || '').toString();
    if (!content.trim()) return null;
    const resolved = override || this.resolveTextProps(tx0, localT == null ? 0 : localT);
    const tx = { ...tx0, offsetX: resolved.offsetX, offsetY: resolved.offsetY, fontSize: resolved.fontSize };

    const fontPx = Math.max(4, Math.round((tx.fontSize || 7) / 100 * h));
    const weight = tx.bold ? '700' : '400';
    const style = tx.italic ? 'italic' : 'normal';
    const family = this.fontFamilyCss(tx.fontId);
    const align = tx.align === 'left' || tx.align === 'right' ? tx.align : 'center';
    const anchor = tx.anchor === 'top' || tx.anchor === 'middle' ? tx.anchor : 'bottom';

    ctx.font = `${style} ${weight} ${fontPx}px ${family}`;
    ctx.textAlign = align;
    ctx.textBaseline = 'top';

    const maxWidth = w * 0.86;
    const lineHeight = Math.round(fontPx * 1.28);
    const lines = this.wrapTextLines(ctx, content, maxWidth);
    const blockHeight = lines.length * lineHeight;
    let blockTop;
    if (anchor === 'top') blockTop = h * 0.06;
    else if (anchor === 'middle') blockTop = (h - blockHeight) / 2;
    else blockTop = h * 0.94 - blockHeight;

    let x = align === 'left' ? w * 0.07 : align === 'right' ? w * 0.93 : w / 2;

    // User drag offset on top of the align/anchor preset position - see
    // offsetX/offsetY in defaultTextProps. Expressed as percent of frame
    // width/height so it draws identically-proportioned in the live
    // preview canvas and the (possibly differently-sized) export-time
    // rasterization, same reasoning as fontSize/blockTop above.
    x += ((tx.offsetX || 0) / 100) * w;
    blockTop += ((tx.offsetY || 0) / 100) * h;

    let maxLineW = 0;
    lines.forEach(line => { maxLineW = Math.max(maxLineW, ctx.measureText(line).width); });
    // Tight left edge of the text block itself (no padding) - align:left
    // starts exactly at x, right/center are measured back from x since x
    // is the anchor point ctx.textAlign positions the text against.
    const boxLeft = align === 'left' ? x : align === 'right' ? x - maxLineW : x - maxLineW / 2;

    return { tx, lines, fontPx, lineHeight, align, anchor, x, blockTop, blockHeight, maxLineW, boxLeft };
  };

  // Cached scratch 2D context used only for measuring text (previewTextUiBox)
  // outside of an actual draw - never rendered to screen or exported, so a
  // single reused offscreen canvas is fine (same "disposable canvas just
  // for its context" pattern renderTextClipToDataUrl already uses, except
  // that one's canvas *is* the export artifact and can't be reused).
  getMeasureCtx = () => {
    if (!this._measureCtx) this._measureCtx = document.createElement('canvas').getContext('2d');
    return this._measureCtx;
  };

  // ---------- text clip keyframing (position/scale/opacity across time) ----------
  // Standard "stopwatch" convention borrowed from popular NLEs: a property
  // with no keyframes just uses its flat value (offsetX/offsetY/fontSize/
  // opacity on clip.text - fully backward compatible with every project
  // saved before this feature existed, since they all load with empty
  // keyframe arrays). Turning keyframing on for a property (see
  // toggleTextKeyframing) adds one keyframe at the current playhead
  // position using that property's current value, so enabling it never
  // itself changes how the clip looks. From then on, changing the value
  // while the playhead sits inside this clip inserts or updates a keyframe
  // at that exact local time (setTextKeyframeValueAtPlayhead) instead of
  // touching the flat value, and drawTextClipInto/measureTextLayout
  // resolve the property by interpolating between keyframes
  // (resolveTextProps/interpolateKeyframes) rather than reading the flat
  // value directly.
  TEXT_KEYFRAME_PROPS = ['offsetX', 'offsetY', 'fontSize', 'opacity'];
  MAX_KEYFRAMES_PER_PROP = 40;

  sortKeyframesInPlace = (arr) => arr.sort((a, b) => a.t - b.t);

  // Piecewise-linear interpolation between the bracketing pair of
  // keyframes around `localT`; clamps to the first/last keyframe's value
  // outside their range (never extrapolates) - the same convention
  // ffmpeg's own time-varying filter expressions use at export (see
  // ffmpegExport.js's pushClipSegment), so the live preview and the real
  // export agree on what happens before the first / after the last
  // keyframe. Returns null for an empty array so callers (resolveTextProps)
  // can tell "no keyframes" apart from "interpolated to this value" and
  // fall back to the flat property.
  interpolateKeyframes = (kfArray, localT) => {
    if (!kfArray || !kfArray.length) return null;
    if (localT <= kfArray[0].t) return kfArray[0].v;
    const last = kfArray[kfArray.length - 1];
    if (localT >= last.t) return last.v;
    for (let i = 0; i < kfArray.length - 1; i++) {
      const a = kfArray[i], b = kfArray[i + 1];
      if (localT >= a.t && localT <= b.t) {
        const span = b.t - a.t;
        return span <= 0 ? a.v : a.v + (b.v - a.v) * (localT - a.t) / span;
      }
    }
    return last.v;
  };

  // Effective offsetX/offsetY/fontSize/opacity for a text clip at a given
  // local time (seconds since the clip's own start) - keyframed
  // properties are interpolated, everything else falls back to its flat
  // clip.text value exactly as it always has. `tx` is expected to already
  // be merged with defaultTextProps() (every call site does this).
  resolveTextProps = (tx, localT) => {
    const kf = tx.keyframes || {};
    const pick = (prop, fallback) => {
      const arr = kf[prop];
      const v = (arr && arr.length) ? this.interpolateKeyframes(arr, localT) : null;
      return v == null ? fallback : v;
    };
    return {
      offsetX: pick('offsetX', tx.offsetX || 0),
      offsetY: pick('offsetY', tx.offsetY || 0),
      fontSize: pick('fontSize', tx.fontSize || 7),
      opacity: pick('opacity', tx.opacity == null ? 100 : tx.opacity),
    };
  };

  // Local time (seconds since this clip's own start) the playhead is
  // currently over, clamped to the clip's own duration - shared by every
  // keyframe read/write below so "current time" always means the same
  // thing to every one of them.
  currentLocalTimeFor = (clip) => Math.max(0, Math.min(clip.duration, this.currentTime - clip.start));

  // Turns keyframing on/off for one text property of the selected clip.
  // Turning on seeds a single keyframe at the current playhead position
  // with whatever value is in effect right now (the flat value, since
  // there were no keyframes yet), so enabling keyframing never itself
  // changes how the clip looks - move the playhead and change the value
  // to actually start animating it. Turning off collapses back to a flat
  // value: the interpolated value at the current playhead becomes the new
  // flat value and the keyframe array is cleared, so disabling never
  // visibly jumps the clip either.
  toggleTextKeyframing = (prop) => {
    const id = this.state.selectedClipId;
    const clip = this.state.clips.find(c => c.id === id);
    if (!clip || clip.type !== 'text') return;
    const tx = { ...this.defaultTextProps(), ...(clip.text || {}) };
    const kf = { offsetX: [], offsetY: [], fontSize: [], opacity: [], ...(tx.keyframes || {}) };
    const localT = this.currentLocalTimeFor(clip);
    this.pushHistory();
    if ((kf[prop] || []).length) {
      const current = this.interpolateKeyframes(kf[prop], localT);
      this.updateSelectedClipText({ [prop]: current, keyframes: { ...kf, [prop]: [] } });
    } else {
      const fallback = prop === 'opacity' ? 100 : prop === 'fontSize' ? 7 : 0;
      const current = tx[prop] == null ? fallback : tx[prop];
      this.updateSelectedClipText({ keyframes: { ...kf, [prop]: [{ t: localT, v: current }] } });
    }
  };

  // Inserts a new keyframe at the current playhead position for a
  // property that's already keyframed (a no-op otherwise - callers only
  // use this once toggleTextKeyframing has turned the property on), or
  // updates the value of an existing keyframe already sitting at
  // (approximately) this exact local time. This is the one function both
  // the Animate panel's live number/range inputs and the delete/seek
  // controls funnel through, so "drag the slider while the playhead is
  // somewhere inside this clip" is the entire authoring gesture - no
  // separate drag-a-diamond-marker interaction is needed to place a point.
  setTextKeyframeValueAtPlayhead = (prop, value) => {
    const id = this.state.selectedClipId;
    const clip = this.state.clips.find(c => c.id === id);
    if (!clip || clip.type !== 'text') return;
    const tx = { ...this.defaultTextProps(), ...(clip.text || {}) };
    const kf = { offsetX: [], offsetY: [], fontSize: [], opacity: [], ...(tx.keyframes || {}) };
    const arr = (kf[prop] || []).slice();
    if (!arr.length) return; // not keyframed - caller should be using the flat setter instead
    const localT = this.currentLocalTimeFor(clip);
    const EPS = 0.02;
    const existingIdx = arr.findIndex(k => Math.abs(k.t - localT) < EPS);
    if (existingIdx >= 0) arr[existingIdx] = { t: arr[existingIdx].t, v: value };
    else if (arr.length < this.MAX_KEYFRAMES_PER_PROP) arr.push({ t: localT, v: value });
    else return; // cap reached - silently ignore rather than error
    this.sortKeyframesInPlace(arr);
    this.updateSelectedClipText({ keyframes: { ...kf, [prop]: arr } });
  };

  // Removes whichever keyframe sits closest to the current playhead for
  // one property. If that empties the array, the property is effectively
  // un-keyframed again (resolveTextProps already treats an empty array as
  // "use the flat value"), matching what turning the stopwatch off does,
  // just one point at a time instead of all at once.
  deleteTextKeyframeAtPlayhead = (prop) => {
    const id = this.state.selectedClipId;
    const clip = this.state.clips.find(c => c.id === id);
    if (!clip || clip.type !== 'text') return;
    const tx = { ...this.defaultTextProps(), ...(clip.text || {}) };
    const kf = { offsetX: [], offsetY: [], fontSize: [], opacity: [], ...(tx.keyframes || {}) };
    const arr = (kf[prop] || []).slice();
    if (!arr.length) return;
    const localT = this.currentLocalTimeFor(clip);
    let nearestIdx = 0, nearestDist = Infinity;
    arr.forEach((k, i) => { const d = Math.abs(k.t - localT); if (d < nearestDist) { nearestDist = d; nearestIdx = i; } });
    arr.splice(nearestIdx, 1);
    this.pushHistory();
    this.updateSelectedClipText({ keyframes: { ...kf, [prop]: arr } });
  };

  // Moves the playhead to one specific keyframe's local time (clicking a
  // marker on the Animate panel's mini timeline) - just a thin wrapper
  // over seek() that converts the clip-local time back to timeline time.
  seekToTextKeyframe = (clip, localT) => { this.seek(clip.start + localT); };

  // Range/label metadata for the Text panel's Animate section - one entry
  // per TEXT_KEYFRAME_PROPS key, driving both the live number control's
  // bounds and its display label.
  TEXT_ANIM_PROP_META = {
    offsetX: { label: 'Position X', min: -48, max: 48, step: 0.5 },
    offsetY: { label: 'Position Y', min: -48, max: 48, step: 0.5 },
    fontSize: { label: 'Size', min: 1, max: 40, step: 0.5 },
    opacity: { label: 'Opacity', min: 0, max: 100, step: 1 },
  };

  // View-model rows for the Text panel's Animate section - one per
  // keyframable property. Each row exposes whether keyframing is on for
  // that property, its resolved value at the current playhead (used both
  // as the live control's displayed value and, while keyframed, as what
  // moving that control writes a keyframe with - see
  // setTextKeyframeValueAtPlayhead), and marker positions (percent along
  // the clip's own duration) for the property's mini timeline strip.
  textAnimateRowsFor = (clip, tx) => {
    const localT = this.currentLocalTimeFor(clip);
    const resolved = this.resolveTextProps(tx, localT);
    const duration = Math.max(0.001, clip.duration);
    return this.TEXT_KEYFRAME_PROPS.map((prop) => {
      const meta = this.TEXT_ANIM_PROP_META[prop];
      const arr = (tx.keyframes && tx.keyframes[prop]) || [];
      const enabled = arr.length > 0;
      return {
        key: prop,
        label: meta.label,
        min: meta.min, max: meta.max, step: meta.step,
        enabled,
        value: resolved[prop],
        valueLabel: Math.round(resolved[prop] * 10) / 10,
        onToggle: () => this.toggleTextKeyframing(prop),
        onValueChange: (e) => {
          const v = parseFloat(e.target.value);
          if (Number.isNaN(v)) return;
          if (enabled) this.setTextKeyframeValueAtPlayhead(prop, v);
          else this.updateSelectedClipText({ [prop]: v });
        },
        onDeleteNearest: enabled ? () => this.deleteTextKeyframeAtPlayhead(prop) : null,
        markers: arr.map((k, i) => ({
          key: prop + '_' + i,
          t: k.t,
          leftPct: Math.max(0, Math.min(100, (k.t / duration) * 100)),
          onClick: () => this.seekToTextKeyframe(clip, k.t),
        })),
        playheadPct: Math.max(0, Math.min(100, (localT / duration) * 100)),
      };
    });
  };

  // Draws one text clip into the full frame (not the letterboxed media rect
  // drawClipInto's video/image branch uses - text is positioned relative to
  // the whole exported frame, independent of any track's own content).
  // Used identically for the live preview canvas (whatever size that
  // happens to be) and for the export-time offscreen rasterization at the
  // real output resolution (see renderTextClipToDataUrl) - font size and
  // position are both expressed as percentages of the frame, never fixed
  // pixels, specifically so the two end up looking the same proportionally
  // regardless of which resolution actually drew them.
  //
  // Fade is handled differently from drawClipInto's video/image branch: a
  // text clip is a mostly-transparent overlay, not a full-frame picture, so
  // fading it means fading its own opacity toward invisible, not painting a
  // background-color rectangle over it (see pushClipSegment's matching
  // alpha-fade for the export side). `skipFade` is used only by the
  // export-time rasterization, which renders one static image per clip and
  // lets ffmpeg's own fade filter animate it frame-by-frame instead -
  // baking a single fade-affected opacity into that static image would
  // freeze the fade at whatever instant it happened to be rendered.
  // `opts.override` (used only by the export-time "neutral" raster, see
  // renderTextClipToDataUrl) bypasses both keyframe interpolation and the
  // opacity keyframe track entirely, rendering at opacity 100 with
  // whatever offsetX/offsetY/fontSize the caller passed - the real
  // position/scale/opacity animation is then applied by ffmpeg itself at
  // export (see ffmpegExport.js's pushClipSegment), not baked into pixels.
  // `opts.localT` lets a caller (e.g. an export-time still render) pin the
  // local time used to resolve keyframes independently of `t`; otherwise
  // it's derived from `t - clip.start` same as computeFadeAlpha uses.
  drawTextClipInto = (ctx, clip, t, w, h, opacityMul, opts) => {
    const tx0 = clip.text || {};
    const content = (tx0.content || '').toString();
    if (!content.trim()) return;
    const skipFade = !!(opts && opts.skipFade);
    const override = opts && opts.override;
    const localT = (opts && opts.localT != null) ? opts.localT : (t == null ? 0 : t - clip.start);
    const fadeAlpha = skipFade ? 0 : this.computeFadeAlpha(clip, t);
    const kfOpacity = override ? 100 : this.resolveTextProps(tx0, localT).opacity;
    const alpha = Math.max(0, Math.min(1, (opacityMul == null ? 1 : opacityMul) * (kfOpacity / 100) * (1 - fadeAlpha)));
    if (alpha <= 0.002) return;

    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.filter = this.cssFilterFor(clip.filters);

    // content is already known non-empty (checked above), so this can't
    // come back null - the null case only matters to callers (like
    // previewTextUiBox) that haven't already checked.
    const layout = this.measureTextLayout(ctx, clip, w, h, localT, override);
    const { tx, lines, fontPx, lineHeight, x, blockTop, blockHeight, maxLineW, boxLeft } = layout;

    if (tx.bg) {
      const padX = fontPx * 0.5, padY = fontPx * 0.32;
      const boxRgb = this.hexToRgb(tx.bgColor || '#000000');
      ctx.fillStyle = `rgba(${boxRgb.r},${boxRgb.g},${boxRgb.b},${Math.max(0, Math.min(100, tx.bgOpacity == null ? 55 : tx.bgOpacity)) / 100})`;
      ctx.fillRect(boxLeft - padX, blockTop - padY, maxLineW + padX * 2, blockHeight + padY * 2);
    }

    ctx.fillStyle = tx.color || '#ffffff';
    lines.forEach((line, i) => { ctx.fillText(line, x, blockTop + i * lineHeight); });

    ctx.filter = 'none';
    ctx.restore();
  };

  // UI-only affordance box around a text clip's rendered content, in
  // canvas-resolution pixel units (0..w, 0..h) - this is what drives the
  // move/resize overlay drawn over the preview stage (see previewTextBox
  // in render()). Deliberately separate from the tx.bg background box
  // drawTextClipInto draws above (that one's part of the actual
  // exported picture and only exists when "Background box" is turned on)
  // - this is just a comfortable click/drag target that shows up whenever
  // the clip is selected and visible, whether or not it has a background
  // box of its own, so short text (or text with no background) still has
  // something reasonable-sized to grab.
  previewTextUiBox = (clip, w, h, localT) => {
    const layout = this.measureTextLayout(this.getMeasureCtx(), clip, w, h, localT);
    if (!layout) return null;
    const padX = Math.max(14, layout.fontPx * 0.35);
    const padY = Math.max(14, layout.fontPx * 0.3);
    return {
      left: layout.boxLeft - padX,
      top: layout.blockTop - padY,
      width: layout.maxLineW + padX * 2,
      height: layout.blockHeight + padY * 2,
    };
  };

  // The reveal-region geometry shared by every directional transition type
  // (wipe/slide families share the same rectangle math; circleopen/
  // circleclose are their own) - factored out of drawTransitionInto so the
  // real timeline preview and the small looping swatches in the Transition
  // picker (see drawTransitionPreviewSwatch below) can never silently
  // drift apart from each other; both call this same function for the same
  // `type`/`progress`, just onto a different canvas at a different size.
  // Caller is expected to have already called ctx.save()/ctx.beginPath()
  // as needed and to ctx.clip('evenodd') + ctx.restore() afterward.
  transitionRevealPath = (ctx, type, dx, dy, dw, dh, progress) => {
    ctx.beginPath();
    if (type === 'wipeleft' || type === 'wiperight' || type === 'slideleft' || type === 'slideright') {
      const revealW = dw * progress;
      const rectX = type === 'wipeleft' || type === 'slideleft' ? dx + dw - revealW : dx;
      ctx.rect(rectX, dy, revealW, dh);
    } else if (type === 'wipeup' || type === 'wipedown' || type === 'slideup' || type === 'slidedown') {
      const revealH = dh * progress;
      const rectY = type === 'wipeup' || type === 'slideup' ? dy + dh - revealH : dy;
      ctx.rect(dx, rectY, dw, revealH);
    } else if (type === 'circleopen') {
      const cx = dx + dw / 2, cy = dy + dh / 2;
      const r = Math.hypot(dw, dh) / 2 * progress;
      ctx.arc(cx, cy, Math.max(0.001, r), 0, Math.PI * 2);
    } else if (type === 'circleclose') {
      const cx = dx + dw / 2, cy = dy + dh / 2;
      const r = Math.hypot(dw, dh) / 2 * (1 - progress);
      ctx.rect(dx, dy, dw, dh);
      ctx.arc(cx, cy, Math.max(0.001, r), 0, Math.PI * 2);
    } else {
      // Unknown/future type - fall back to a plain crossfade.
      ctx.rect(dx, dy, dw, dh);
    }
  };

  // Approximates the ffmpeg xfade transition types for the live preview.
  // "fade" is an exact match (plain alpha cross-dissolve, same as export).
  // The directional wipe/slide/circle types are a reasonable best-effort
  // stand-in, not a pixel-accurate replica of ffmpeg's geometry - the
  // exported video (real ffmpeg xfade) is the authoritative result.
  drawTransitionInto = (ctx, type, fromClip, fromMedia, toClip, toMedia, t, dx, dy, dw, dh, progress) => {
    this.drawClipInto(ctx, fromClip, fromMedia, t, dx, dy, dw, dh, 1);
    if (type === 'fade' || type === 'dissolve') {
      this.drawClipInto(ctx, toClip, toMedia, t, dx, dy, dw, dh, progress);
      return;
    }
    ctx.save();
    this.transitionRevealPath(ctx, type, dx, dy, dw, dh, progress);
    ctx.clip('evenodd');
    this.drawClipInto(ctx, toClip, toMedia, t, dx, dy, dw, dh, 1);
    ctx.restore();
  };

  // ---------- transition-picker preview swatches ----------
  // A small looping animated preview per option in the Transition picker
  // (renderFadePanel), so a person can see what "Wipe left" or "Circle"
  // actually looks like before applying it to their clip - the same idea
  // Clipchamp's transition gallery uses. Deliberately doesn't render the
  // user's own footage: the "from" clip might not even be decoded/ready
  // (it's whatever clip precedes the selected one, not necessarily visible
  // right now), and a generic two-tone demo reads just as clearly for what
  // this needs to communicate (the transition's shape/direction), the same
  // way Clipchamp's own picker uses flat placeholder swatches rather than
  // the actual project media. Uses the theme's own accent/panel2 colors
  // (see `themes` below) so it never clashes with whichever of the 6
  // themes is active. Same reveal geometry as the real preview
  // (transitionRevealPath above), so what's demonstrated here is honestly
  // the same shape the live preview and export will actually produce.
  drawTransitionPreviewSwatch = (ctx, type, w, h, progress, colorFrom, colorTo) => {
    ctx.clearRect(0, 0, w, h);
    ctx.fillStyle = colorFrom;
    ctx.fillRect(0, 0, w, h);
    if (type === 'none') {
      // Nothing to demonstrate here - "None" means no transition happens
      // at all, so (unlike every other option) this swatch is deliberately
      // a single flat color rather than a from/to split; showing colorTo
      // anywhere would misleadingly imply some kind of blend/cut effect.
      return;
    }
    if (type === 'fade' || type === 'dissolve') {
      ctx.globalAlpha = progress;
      ctx.fillStyle = colorTo;
      ctx.fillRect(0, 0, w, h);
      ctx.globalAlpha = 1;
      return;
    }
    ctx.save();
    this.transitionRevealPath(ctx, type, 0, 0, w, h, progress);
    ctx.clip('evenodd');
    ctx.fillStyle = colorTo;
    ctx.fillRect(0, 0, w, h);
    ctx.restore();
  };

  // Eased 0..1 - a linear reveal reads as mechanical/twitchy at this small
  // a size; this matches the gentle ease the app's other UI motion already
  // favors (CSS transitions elsewhere use ease/ease-out, not linear).
  easeInOutCubic = (x) => (x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2);

  transitionPreviewProgressAt = (elapsedMs) => {
    const cycle = 1800, revealMs = 900, holdMs = 500; // remaining ~400ms is a held pause at the start state
    const t = elapsedMs % cycle;
    if (t < revealMs) return this.easeInOutCubic(t / revealMs);
    if (t < revealMs + holdMs) return 1;
    return 0;
  };

  transitionPreviewTheme = () => this.resolveTheme(this.state.theme);

  // The picker's default, non-hovered look: a single still frame rather
  // than a loop always running in the background. progress=0.5 (a half
  // reveal) was picked specifically because, unlike 0 or 1, it's the one
  // point in the cycle that still shows both colors AND the transition's
  // characteristic shape (the wipe/slide edge position, the circle radius)
  // for every directional type at once - 0 or 1 would just be a flat color.
  drawTransitionPreviewStatic = (key) => {
    const canvas = this.transitionPreviewCanvasEls[key];
    if (!canvas) return;
    const theme = this.transitionPreviewTheme();
    this.drawTransitionPreviewSwatch(canvas.getContext('2d'), key, canvas.width, canvas.height, 0.5, theme.panel2, theme.accent);
  };

  // Every mounted swatch starts on its static poster frame - a fresh
  // mount (previewRef below) or a theme switch (componentDidUpdate) is
  // the only two things that need this; hover animates one canvas at a
  // time via startTransitionPreviewLoop instead.
  redrawAllTransitionPreviewStatics = () => {
    Object.keys(this.transitionPreviewCanvasEls).forEach(this.drawTransitionPreviewStatic);
  };

  // Only the currently-hovered swatch actually animates - see
  // handleTransitionSwatchEnter/Leave below. A single small rAF loop is
  // enough since only one button can be hovered at a time.
  tickTransitionPreview = (ts) => {
    const key = this._hoveredTransitionKey;
    if (!key) { this._transitionPreviewActive = false; return; }
    if (this._transitionPreviewStart == null) this._transitionPreviewStart = ts;
    const progress = this.transitionPreviewProgressAt(ts - this._transitionPreviewStart);
    const canvas = this.transitionPreviewCanvasEls[key];
    if (canvas) {
      const theme = this.transitionPreviewTheme();
      this.drawTransitionPreviewSwatch(canvas.getContext('2d'), key, canvas.width, canvas.height, progress, theme.panel2, theme.accent);
    }
    this._transitionPreviewRafId = requestAnimationFrame(this.tickTransitionPreview);
  };

  startTransitionPreviewLoop = () => {
    if (this._transitionPreviewActive) return;
    this._transitionPreviewActive = true;
    this._transitionPreviewStart = null;
    this._transitionPreviewRafId = requestAnimationFrame(this.tickTransitionPreview);
  };

  stopTransitionPreviewLoop = () => {
    this._transitionPreviewActive = false;
    if (this._transitionPreviewRafId != null) cancelAnimationFrame(this._transitionPreviewRafId);
    this._transitionPreviewRafId = null;
  };

  // Hovering a transition option is the ONLY thing that animates its
  // swatch - browsing the picker without moving the mouse over any option
  // keeps every canvas on its still poster frame (see
  // drawTransitionPreviewStatic), so there's no perpetual animation
  // running just because the panel happens to be open.
  handleTransitionSwatchEnter = (key) => () => {
    this._hoveredTransitionKey = key;
    this.startTransitionPreviewLoop();
  };

  handleTransitionSwatchLeave = (key) => () => {
    if (this._hoveredTransitionKey !== key) return; // a stray leave from an already-superseded hover - ignore
    this._hoveredTransitionKey = null;
    this.stopTransitionPreviewLoop();
    this.drawTransitionPreviewStatic(key);
  };

  // Finds the clip active at time t within one track's clips (already
  // sorted by start, per getSortedClipsByTrack). Runs on every single
  // animation frame during playback/scrubbing (see drawFrame below), so
  // this needs to stay fast even for a track packed with hundreds of short
  // clips - a heavily-captioned project's dedicated captions track is
  // exactly that shape (one text clip per subtitle cue, potentially
  // hundreds), and a plain linear scan there turned a per-frame cost of a
  // fraction of a millisecond into tens of milliseconds - a visible stutter
  // every frame while scrubbing/playing over it.
  //
  // Binary search finds the rightmost clip whose start is <= t in
  // O(log N); clips only ever overlap with their immediate neighbor (a
  // transition's controlled overlap - collision checks elsewhere prevent
  // arbitrary overlapping placement), so that clip is already the correct
  // answer whenever it actually contains t. WINDOW gives a few extra slots
  // of backward margin purely as a safety net (matches the old scan's
  // "prefer the later of any overlapping matches" behavior exactly, for
  // any overlap width up to WINDOW clips) rather than assuming that
  // invariant holds with zero margin for error.
  findActiveClipIndex = (trackClips, t) => {
    let lo = 0, hi = trackClips.length - 1, anchor = -1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (trackClips[mid].start <= t + 0.0001) { anchor = mid; lo = mid + 1; }
      else hi = mid - 1;
    }
    if (anchor < 0) return -1; // nothing on this track has started yet
    const WINDOW = 4;
    for (let i = anchor; i >= Math.max(0, anchor - WINDOW); i--) {
      const c = trackClips[i];
      if (t >= c.start - 0.0001 && t < c.start + c.duration + 0.0001) return i;
    }
    return -1;
  };

  drawFrame = (ctx, w, h, t) => {
    ctx.fillStyle = this.BG_COLOR;
    ctx.fillRect(0, 0, w, h);
    const mediaById = this.getMediaById();
    const clipsByTrack = this.getSortedClipsByTrack();
    const order = this.state.tracks.slice().reverse();
    order.forEach(track => {
      if (track.type === 'audio') return;
      const trackClips = clipsByTrack.get(track.id) || [];
      // During a transition overlap, two clips' ranges both contain t - the
      // later one (which carries the transitionIn back to the earlier one)
      // has to win here, not just whichever sorts first, or the preview
      // would silently show the outgoing clip with no blend at all.
      const idx = this.findActiveClipIndex(trackClips, t);
      if (idx < 0) return;
      const clip = trackClips[idx];
      if (clip.type === 'text') { this.drawTextClipInto(ctx, clip, t, w, h, 1); return; }
      const media = mediaById[clip.mediaId];
      if (!media) return;
      const mw = media.width || w, mh = media.height || h;
      const scale = Math.min(w / mw, h / mh);
      const dw = mw * scale, dh = mh * scale;
      const dx = (w - dw) / 2, dy = (h - dh) / 2;

      const active = this.activeTransitionFor(clip);
      try {
        if (active && t < clip.start + active.duration) {
          const prevMedia = mediaById[active.prev.mediaId];
          if (prevMedia) {
            const progress = Math.max(0, Math.min(1, (t - clip.start) / active.duration));
            this.drawTransitionInto(ctx, active.type, active.prev, prevMedia, clip, media, t, dx, dy, dw, dh, progress);
            return;
          }
        }
        this.drawClipInto(ctx, clip, media, t, dx, dy, dw, dh, 1);
      } catch (e) {
        // A single bad frame shouldn't crash playback, but silently eating
        // every draw error made a real bug (transition compositing picking
        // the wrong clip) invisible during testing - so this logs once per
        // distinct message instead of just swallowing it.
        const msg = 'drawFrame: ' + (e && e.message);
        if (this._lastDrawError !== msg) { this._lastDrawError = msg; console.error(msg, e); }
      }
    });
  };

  syncMediaElements = (playing) => {
    const outgoing = this.computeOutgoingTransitionMap();
    const mediaById = this.getMediaById();
    const trackById = this.getTrackById();
    this.state.clips.forEach(c => {
      const media = mediaById[c.mediaId];
      if (!media || media.type === 'image') return;
      const el = this.mediaElsByClip[c.id];
      if (!el) return;
      // A clip mid-transition-out stays "active" a little past its own
      // nominal end, through the overlap window, so its element keeps
      // seeking to the right frame while it's still visible blended in.
      const extendedEnd = c.start + c.duration + (outgoing[c.id] || 0);
      const active = this.currentTime >= c.start && this.currentTime < extendedEnd;
      if (active) {
        // muted/volume only need to be current on the element that's
        // actually about to make sound - writing them here, right as a
        // clip becomes active, instead of unconditionally on every clip
        // every frame, is unobservably identical (a paused, inactive
        // element makes no sound regardless of these values) and skips a
        // DOM property write per clip per frame for everything that isn't
        // near the playhead.
        const track = trackById[c.trackId];
        el.muted = !!(c.muted || (track && track.muted));
        el.volume = c.volume == null ? 1 : c.volume;
        // A clip playing at `speed`x covers `speed` source-seconds per
        // timeline-second (see pushClipSegment/setClipSpeed) - the target
        // source time has to scale the same way, and the element's own
        // playbackRate has to actually be set to speed for its native
        // real-time playback (the `playing` branch below) to advance at
        // the right rate between these periodic drift corrections.
        const speed = c.speed || 1;
        const target = c.inPoint + (this.currentTime - c.start) * speed;
        if (el.playbackRate !== speed) { try { el.playbackRate = speed; } catch (e) {} }
        if (playing) {
          if (Math.abs(el.currentTime - target) > 0.25) { try { el.currentTime = target; } catch (e) {} }
          if (el.paused) el.play().catch(() => {});
        } else {
          if (Math.abs(el.currentTime - target) > 0.03) { try { el.currentTime = target; } catch (e) {} }
          if (!el.paused) el.pause();
        }
      } else if (!el.paused) el.pause();
    });
  };

  drawOnce = () => {
    this.syncMediaElements(false);
    if (this.previewCanvasEl) {
      this.drawFrame(this.previewCanvasEl.getContext('2d'), this.previewCanvasEl.width, this.previewCanvasEl.height, this.currentTime);
    }
  };

  startLoop = () => {
    if (this._loopActive) return;
    this._loopActive = true;
    this._lastTs = null;
    this.scheduleTick();
  };

  // requestAnimationFrame is fully paused by browsers on backgrounded/hidden
  // windows, which is harmless here since export no longer runs through this
  // loop at all (ffmpeg does it out-of-process) - this only drives playback
  // and scrubbing now.
  scheduleTick = () => {
    this.rafId = requestAnimationFrame(this.tick);
  };

  // Runs only while playing or scrubbing; stops itself otherwise so the
  // page settles (no perpetual DOM mutation) when idle.
  tick = (ts) => {
    if (!this._lastTs) this._lastTs = ts;
    const dt = (ts - this._lastTs) / 1000;
    this._lastTs = ts;
    const playing = this.state.isPlaying;
    if (playing) this.currentTime = Math.min(this.currentTime + dt, this.totalDuration());

    this.syncMediaElements(playing);

    if (this.previewCanvasEl) {
      this.drawFrame(this.previewCanvasEl.getContext('2d'), this.previewCanvasEl.width, this.previewCanvasEl.height, this.currentTime);
    }

    this._uiSyncCounter++;
    if (this._uiSyncCounter % 3 === 0) {
      this.setState({ playhead: this.currentTime });
    }
    if (this.state.isPlaying && this.currentTime >= this.totalDuration()) this.pause();

    if (this.state.isPlaying || this.scrubbing) {
      this.scheduleTick();
    } else {
      this._loopActive = false;
      this._lastTs = null;
    }
  };

  // ---------- export ----------
  // The renderer's job is just to describe the timeline (an "EDL" - edit
  // decision list) and hand it to the main process, which runs it through
  // ffmpeg. See src/main/ffmpegExport.js for the actual encode; this side
  // just packages state and reflects progress back into the dialog.
  // Resolution names a "reference" edge length (the number in the name,
  // e.g. 1080 for '1080p') that's always the SHORTER edge of the frame,
  // regardless of orientation - the other edge scales from it by whatever
  // aspect ratio is picked, rounded to an even pixel count (yuv420p, the
  // export's chroma-subsampled pixel format, requires even dimensions).
  // This generalizes what used to be a hardcoded 16:9/9:16 swap - both of
  // those still resolve to exactly the same pixel dims they always did
  // (verified: 1080p+16:9 -> 1920x1080, 1080p+9:16 -> 1080x1920), so this
  // is a superset of the old behavior, not a change to it. Must match
  // ffmpegExport.js's own getExportDims exactly, or the live preview's
  // canvas size and the actual export's pixel dims would disagree.
  getExportDims = (res, aspect) => {
    const table = { '720p': [1280, 720], '1080p': [1920, 1080], '1440p': [2560, 1440], '4K': [3840, 2160] };
    const [, shortRef] = table[res] || table['1080p'];
    const ratio = this.ASPECT_RATIOS.find(a => a.key === aspect) || this.ASPECT_RATIOS[0];
    const longRatio = Math.max(ratio.w, ratio.h), shortRatio = Math.min(ratio.w, ratio.h);
    const shortEdge = Math.round(shortRef / 2) * 2;
    const longEdge = Math.round((shortRef * longRatio / shortRatio) / 2) * 2;
    return ratio.w >= ratio.h ? { w: longEdge, h: shortEdge } : { w: shortEdge, h: longEdge };
  };
  getBitrate = (res) => ({ '720p': 5000000, '1080p': 8000000, '1440p': 16000000, '4K': 35000000 }[res] || 8000000);

  openExport = () => this.setState((s) => ({
    showExport: true, exportDone: false, exportError: null, exportRunning: false,
    // Seed the file-name field from the project name only the first time -
    // never clobber something the person already typed in here themselves.
    exportFileName: s.exportFileName || s.projectName,
  }));
  handleExportFileNameChange = (e) => this.setState({ exportFileName: e.target.value });
  // Same "never leaves it blank" behavior as the project-name field above -
  // if they clear it and click away, fall back to the project name (or
  // "My Video" if that's somehow blank too) instead of leaving it empty.
  handleExportFileNameBlur = () => {
    if (!this.state.exportFileName.trim()) this.setState({ exportFileName: this.state.projectName.trim() || 'My Video' });
  };
  closeExportDialog = () => { if (!this.state.exportRunning) this.setState({ showExport: false }); };
  closeExportIfNotRunning = () => { if (!this.state.exportRunning) this.setState({ showExport: false }); };
  stopPropagation = (e) => e.stopPropagation();

  projectHasAudibleContent = () => this.state.clips.some(c => {
    const media = this.state.media.find(m => m.id === c.mediaId);
    if (!media || media.type === 'image') return false;
    const track = this.state.tracks.find(t => t.id === c.trackId);
    return !(c.muted || (track && track.muted));
  });

  // True if a text clip has at least one keyframe on any of its four
  // animatable properties - the trigger buildEdl uses to decide whether
  // this clip needs a "neutral" raster + a textAnim payload for
  // ffmpegExport.js to animate at export, or can just render normally
  // exactly as every text clip did before this feature existed.
  textClipHasKeyframes = (tx) => {
    const kf = tx && tx.keyframes;
    if (!kf) return false;
    return this.TEXT_KEYFRAME_PROPS.some(p => kf[p] && kf[p].length > 0);
  };

  // The raster fontSize used for a keyframed text clip's "neutral" PNG -
  // large enough to cover the biggest the text ever gets across its own
  // fontSize keyframes (or just the flat fontSize when that property isn't
  // itself keyframed), so ffmpeg's export-time `scale` step (see
  // pushClipSegment's textAnim handling) only ever needs to shrink this
  // raster back down, never upscale it and lose sharpness.
  textRenderFontSizeFor = (tx) => {
    const kf = (tx.keyframes && tx.keyframes.fontSize) || [];
    let max = tx.fontSize || 7;
    kf.forEach(k => { if (Number.isFinite(k.v)) max = Math.max(max, k.v); });
    return Math.max(1, Math.min(40, max));
  };

  // Rasterizes one text clip to a transparent PNG at the real export
  // resolution (not the preview canvas's own, usually much smaller,
  // dimensions) - reuses drawTextClipInto exactly as the live preview does,
  // so what gets exported matches what was shown, just rendered once more
  // at full size. skipFade: true because export bakes fade in via ffmpeg's
  // own alpha-fade on this static image instead (see pushClipSegment) -
  // baking a faded-at-one-instant opacity into the image itself would
  // freeze the fade rather than animate it. `override`, when given (a
  // keyframed clip - see buildEdl), renders a "neutral" raster (offsetX=0,
  // offsetY=0, the biggest fontSize the animation ever reaches) with the
  // real position/scale/opacity animation left for ffmpeg to apply at
  // export time instead of being baked into this static image.
  renderTextClipToDataUrl = (clip, w, h, override) => {
    const canvas = document.createElement('canvas');
    canvas.width = w; canvas.height = h;
    const ctx = canvas.getContext('2d');
    this.drawTextClipInto(ctx, clip, null, w, h, 1, { skipFade: true, override });
    return canvas.toDataURL('image/png');
  };

  // Text clips have no file on disk, so buildEdl has to actually render
  // them (see renderTextClipToDataUrl) and hand the results to the main
  // process to write out as real temp files (see prepareTextAssets in
  // preload.js / text:prepareAssets in main.js) before it can describe them
  // as ordinary "image" media in the EDL - that's the one part of building
  // an export request that can't be synchronous.
  buildEdl = async () => {
    const s = this.state;
    const mediaById = this.getMediaById();
    const defaultFilters = { brightness: 100, contrast: 100, saturation: 100, blur: 0, grayscale: 0, sepia: 0, vignette: 0 };
    const dims = this.getExportDims(s.exportResolution, s.aspect);
    // Capped to match text:prepareAssets' own MAX_TEXT_IMAGES ceiling in
    // main.js - rendering every text clip to a canvas and bundling them all
    // into one IPC payload happens *before* that server-side check ever
    // runs, so without this, a project with an absurd number of text clips
    // (most plausibly a hand-edited or otherwise untrusted project file
    // opened via File > Open) could freeze the UI thread rasterizing
    // thousands of canvases and build a multi-gigabyte single IPC message
    // before main.js ever got a chance to reject it. 500 is already far
    // beyond what any real project would use.
    const MAX_TEXT_CLIPS = 500;
    const allTextClips = s.clips.filter(c => c.type === 'text');
    const textClips = allTextClips.slice(0, MAX_TEXT_CLIPS);
    if (allTextClips.length > MAX_TEXT_CLIPS) this.showToast(`Only the first ${MAX_TEXT_CLIPS} text clips can be exported at once.`);
    let textAssetPaths = {};
    // Per-clip export-time position/scale/opacity animation payload for
    // any text clip that actually has keyframes (see textClipHasKeyframes)
    // - keyed by clip id, only ever populated for clips that need it, so a
    // project with no keyframed text clips builds an EDL byte-for-byte
    // identical in shape to one built before this feature existed. For a
    // keyframed clip, the raster rendered below is a "neutral" one
    // (offsetX=0, offsetY=0, the biggest fontSize the animation reaches -
    // see textRenderFontSizeFor) with the real animation left for
    // ffmpegExport.js's pushClipSegment to apply via time-varying ffmpeg
    // filters instead of being baked into a static image.
    const textAnimByClipId = {};
    if (textClips.length) {
      const measureCtx = this.getMeasureCtx();
      const images = textClips.map((c) => {
        const tx = { ...this.defaultTextProps(), ...(c.text || {}) };
        if (!this.textClipHasKeyframes(tx)) {
          return { id: 'text_' + c.id, dataUrl: this.renderTextClipToDataUrl(c, dims.w, dims.h) };
        }
        const renderFontSize = this.textRenderFontSizeFor(tx);
        const override = { offsetX: 0, offsetY: 0, fontSize: renderFontSize };
        // The point ffmpeg's export-time scale/overlay compensate around so
        // that scaling the text (a fontSize keyframe) appears anchored on
        // the text block's own center rather than drifting toward the
        // frame's top-left corner - see pushClipSegment's textAnim
        // handling for the exact formula this feeds into.
        const layout = this.measureTextLayout(measureCtx, c, dims.w, dims.h, null, override);
        const anchorPxX = layout ? layout.boxLeft + layout.maxLineW / 2 : dims.w / 2;
        const anchorPxY = layout ? layout.blockTop + layout.blockHeight / 2 : dims.h / 2;
        const kf = tx.keyframes || {};
        textAnimByClipId[c.id] = {
          renderFontSize,
          anchorPxX, anchorPxY,
          offsetXKf: kf.offsetX || [], offsetYKf: kf.offsetY || [], fontSizeKf: kf.fontSize || [], opacityKf: kf.opacity || [],
          flatOffsetX: tx.offsetX || 0, flatOffsetY: tx.offsetY || 0, flatOpacity: tx.opacity == null ? 100 : tx.opacity,
        };
        return { id: 'text_' + c.id, dataUrl: this.renderTextClipToDataUrl(c, dims.w, dims.h, override) };
      });
      textAssetPaths = await window.kutforgeAPI.prepareTextAssets(images);
    }
    // Only media actually placed on the timeline needs to exist for export
    // to succeed - runExport already only ever looks up media by walking
    // edl.clips (see ffmpegExport.js), never the full edl.media list, so an
    // unused sidebar import doesn't need to be in here at all. That matters
    // because there's currently no way to remove an import from the sidebar
    // once added (see kutforge-update-34-review.md) - without this filter,
    // any file that ever got imported and later moved, renamed, or deleted
    // would permanently fail validateEdl's existence check and block
    // exporting the project, even though nothing on the timeline still
    // referenced it.
    const usedMediaIds = new Set(s.clips.filter(c => c.mediaId).map(c => c.mediaId));
    const textMediaEntries = textClips
      .map(c => ({ clip: c, path: textAssetPaths['text_' + c.id] }))
      .filter(({ path }) => !!path)
      .map(({ clip, path }) => ({ id: 'text_' + clip.id, type: 'image', path, duration: clip.duration, width: dims.w, height: dims.h, isText: true }));
    const textMediaIdByClip = {};
    textMediaEntries.forEach(m => { textMediaIdByClip[m.id.replace(/^text_/, '')] = m.id; });
    return {
      aspect: s.aspect,
      resolution: s.exportResolution,
      format: s.exportFormat,
      speed: s.exportSpeed,
      resourceCapped: s.resourceCapEnabled,
      fps: s.exportFps,
      duration: this.totalDuration(),
      tracks: s.tracks.map(t => ({ id: t.id, type: t.type, muted: !!t.muted })),
      clips: s.clips
        // A text clip whose rasterized PNG failed to prepare (extremely
        // unlikely - see prepareTextAssets - but not impossible, e.g. a
        // disk-full temp directory) is dropped rather than sent to ffmpeg
        // with a mediaId that resolves to nothing, which validateEdl would
        // otherwise reject and fail the *entire* export over one clip.
        .filter(c => c.type !== 'text' || textMediaIdByClip[c.id])
        .map(c => ({
          id: c.id, trackId: c.trackId,
          mediaId: c.type === 'text' ? textMediaIdByClip[c.id] : c.mediaId,
          start: c.start, duration: c.duration,
          inPoint: c.type === 'text' ? 0 : (c.inPoint || 0),
          volume: c.volume == null ? 1 : c.volume, muted: c.type === 'text' ? true : !!c.muted,
          filters: { ...defaultFilters, ...(c.filters || {}) },
          fadeIn: c.fadeIn || 0, fadeOut: c.fadeOut || 0,
          // Speed has no meaning for a text clip (rasterized to a static
          // PNG - see textMediaEntries above) or an image clip (already
          // an infinite-loop synthetic source) - forced to 1 for both so
          // a stray value on one can't reach ffmpegExport's setpts/atempo.
          speed: (c.type === 'text' || (mediaById[c.mediaId] && mediaById[c.mediaId].type === 'image')) ? 1 : (c.speed || 1),
          transitionIn: c.type !== 'text' && c.transitionIn && c.transitionIn.type !== 'none'
            ? { type: c.transitionIn.type, duration: c.transitionIn.duration || 0, fromClipId: c.transitionIn.fromClipId || null }
            : { type: 'none', duration: 0, fromClipId: null },
          // Chroma key/denoise are meaningless on a rasterized text overlay
          // (no real footage to key against; text clips carry no audio at
          // all - see muted: true above), so both are forced off for text
          // regardless of what a stray value on the source clip might say.
          chromaKey: c.type === 'text' || !c.chromaKey ? { enabled: false, color: '#00b140', similarity: 40, blend: 8 } : c.chromaKey,
          denoise: c.type === 'text' || !c.denoise ? { enabled: false, strength: 40 } : c.denoise,
          // Only present for a text clip that actually has keyframes (see
          // textAnimByClipId above) - ffmpegExport.js's pushClipSegment
          // checks for this specifically (and media.isText) before doing
          // any of the extra scale/overlay/geq work, so every other clip's
          // filter chain is completely unaffected by this feature existing.
          textAnim: c.type === 'text' ? (textAnimByClipId[c.id] || null) : null,
        })),
      media: [
        ...s.media.filter(m => usedMediaIds.has(m.id)).map(m => ({ id: m.id, type: m.type, path: m.path, duration: m.duration, width: m.width, height: m.height })),
        ...textMediaEntries,
      ],
    };
  };

  handleExportProgress = (progress) => {
    if (!this._exporting) return;
    this.setState({ exportProgress: Math.round(progress.percent), exportPhase: progress.phase || '' });
  };

  startExport = async () => {
    // The "Start export" button is only hidden once exportRunning flips to
    // true, which happens *after* the save dialog below resolves - so
    // without this guard, a fast double-click (or double-tap on a laptop
    // trackpad) could fire this twice and open two concurrent native save
    // dialogs, or an outPath from one click overwriting approvedExportPath
    // for the other. This flag closes that window; it's cleared as soon as
    // the first call either bails out or actually kicks off an export.
    if (this._exporting) return;

    const total = this.totalDuration();
    if (total <= 0) { this.showToast('Nothing to export yet'); return; }
    if (total > 25200) { this.showToast('Trim below 7 hours to export'); return; }

    this._exporting = true;
    let outPath;
    try {
      outPath = await window.kutforgeAPI.chooseExportPath(this.state.exportFileName || this.state.projectName, this.state.exportFormat);
    } catch (e) {
      this._exporting = false;
      return;
    }
    if (!outPath) { this._exporting = false; return; } // person cancelled the save dialog

    this._exportOutPath = outPath;
    this.setState({ exportRunning: true, exportProgress: 0, exportPhase: 'Starting\u2026', exportDone: false, exportError: null });

    try {
      const edl = await this.buildEdl();
      await window.kutforgeAPI.startExport(edl, outPath);
      this._exporting = false;
      this.setState({
        exportRunning: false, exportDone: true, exportProgress: 100,
        exportSavedNote: 'Saved to ' + outPath,
      });
    } catch (e) {
      this._exporting = false;
      const cancelled = e && /__cancelled__/.test(e.message || '');
      if (cancelled) {
        this.setState({ exportRunning: false, showExport: false });
      } else {
        this.setState({ exportRunning: false, exportError: (e && e.message) || 'Export failed.' });
      }
    }
  };

  cancelExport = () => { window.kutforgeAPI.cancelExport(); };

  revealExportedFile = () => { if (this._exportOutPath) window.kutforgeAPI.showItemInFolder(this._exportOutPath); };


  // ---------- misc ----------
  showToast = (msg) => {
    clearTimeout(this._toastTimer);
    this.setState({ toast: { msg } });
    this._toastTimer = setTimeout(() => this.setState({ toast: null }), 2800);
  };
  toggleHelp = () => this.setState(s => ({ showHelp: !s.showHelp }));
  closeHelp = () => this.setState({ showHelp: false });

  // ---------- theme color math (built-ins + custom themes) ----------
  // hue (0-360) -> #rrggbb. Standard HSL->RGB conversion, s/l as 0-100.
  hslToHex = (h, s, l) => {
    h = ((h % 360) + 360) % 360; s = Math.max(0, Math.min(100, s)) / 100; l = Math.max(0, Math.min(100, l)) / 100;
    const c = (1 - Math.abs(2 * l - 1)) * s;
    const x = c * (1 - Math.abs((h / 60) % 2 - 1));
    const m = l - c / 2;
    let r, g, b;
    if (h < 60) { r = c; g = x; b = 0; }
    else if (h < 120) { r = x; g = c; b = 0; }
    else if (h < 180) { r = 0; g = c; b = x; }
    else if (h < 240) { r = 0; g = x; b = c; }
    else if (h < 300) { r = x; g = 0; b = c; }
    else { r = c; g = 0; b = x; }
    const toHex = (v) => Math.round((v + m) * 255).toString(16).padStart(2, '0');
    return '#' + toHex(r) + toHex(g) + toHex(b);
  };

  // WCAG relative luminance / contrast ratio, used only to auto-pick a
  // readable text color for whatever accent hue a custom theme lands on.
  relativeLuminance = (hex) => {
    const n = hex.replace('#', '');
    const chan = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
    const r = chan(parseInt(n.slice(0, 2), 16)), g = chan(parseInt(n.slice(2, 4), 16)), b = chan(parseInt(n.slice(4, 6), 16));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  contrastRatio = (hexA, hexB) => {
    const a = this.relativeLuminance(hexA) + 0.05, b = this.relativeLuminance(hexB) + 0.05;
    return a > b ? a / b : b / a;
  };
  pickAccentText = (accentHex) => (
    this.contrastRatio(accentHex, '#201e1d') >= this.contrastRatio(accentHex, '#f5ead8') ? '#201e1d' : '#f5ead8'
  );

  // Curated accent hues for the "create a custom theme" swatch row - a
  // free hex/RGB picker was deliberately left out (see deriveCustomTheme):
  // any hue works because saturation/lightness are always locked to the
  // same formula the 6 built-in themes already follow, but offering a
  // sensible starting set of one-click swatches (rather than only a bare
  // slider) makes that "any hue is safe" property discoverable.
  CUSTOM_THEME_HUES = [
    { hue: 0, label: 'Red' }, { hue: 24, label: 'Orange' }, { hue: 45, label: 'Amber' },
    { hue: 80, label: 'Lime' }, { hue: 140, label: 'Green' }, { hue: 170, label: 'Teal' },
    { hue: 195, label: 'Cyan' }, { hue: 216, label: 'Blue' }, { hue: 245, label: 'Indigo' },
    { hue: 268, label: 'Violet' }, { hue: 310, label: 'Magenta' }, { hue: 340, label: 'Pink' },
  ];

  // Generates a full theme object (same shape as the hand-tuned entries
  // in `themes` below) from just a hue + light/dark base. This is what
  // keeps a user-created theme "constrained" rather than a free color
  // picker: saturation/lightness for every derived color are FIXED
  // constants reverse-engineered from how the 6 built-in themes relate
  // their own bg/panel/panel2/accent/brand values (panels sit at high
  // lightness + moderate saturation for the light base, low lightness +
  // low saturation for the dark base; brand is the same hue as accent,
  // pushed further in saturation and toward the base's own extreme) -
  // only the hue is ever user-chosen, so every possible result stays in
  // the same visual family as the originals instead of risking a
  // muddy/illegible combination.
  deriveCustomTheme = (hue, base, label) => {
    const isDark = base === 'dark';
    const bg = this.hslToHex(hue, isDark ? 14 : 40, isDark ? 13 : 92);
    const panel = this.hslToHex(hue, isDark ? 16 : 35, isDark ? 16 : 96);
    const panel2 = this.hslToHex(hue, isDark ? 18 : 38, isDark ? 9 : 87);
    const accent = this.hslToHex(hue, 46, 48);
    const brand = isDark ? this.hslToHex(hue, 60, 63) : this.hslToHex(hue, 60, 33);
    const text = isDark ? '#f5ead8' : '#201e1d';
    const ink = isDark ? '245,234,216' : '32,30,29';
    return { label: label || 'Custom theme', bg, panel, panel2, text, ink, accent, accentText: this.pickAccentText(accent), brand, isCustom: true };
  };

  // Looks up a theme by key across both the 6 built-ins and any user-
  // created custom themes (state.customThemes stores {id,name,hue,base},
  // not a pre-computed theme object, so a custom one is derived fresh on
  // every call - cheap, and keeps a single source of truth for the
  // derivation formula rather than caching a copy that could drift).
  resolveTheme = (key) => {
    if (this.themes[key]) return this.themes[key];
    const ct = (this.state.customThemes || []).find(c => c.id === key);
    if (ct) return this.deriveCustomTheme(ct.hue, ct.base, ct.name);
    return this.themes.cream;
  };

  themes = {
    cream: { label: 'Default (Cream)', bg: '#f5ead8', panel: '#f9f4ed', panel2: '#ebddc5', text: '#201e1d', ink: '32,30,29', accent: '#c67139', accentText: '#f5ead8', brand: '#8c491a' },
    dark: { label: 'Dark', bg: '#201e1d', panel: '#2b2724', panel2: '#171513', text: '#f5ead8', ink: '245,234,216', accent: '#c67139', accentText: '#201e1d', brand: '#e2985f' },
    sage: { label: 'Sage', bg: '#eef1e6', panel: '#f6f8f0', panel2: '#dfe6cd', text: '#201e1d', ink: '32,30,29', accent: '#7a8a5e', accentText: '#f5ead8', brand: '#5f6f45' },
    blue: { label: 'Blue', bg: '#e9eef5', panel: '#f3f6fa', panel2: '#d7e2ee', text: '#201e1d', ink: '32,30,29', accent: '#4a6fa5', accentText: '#f5ead8', brand: '#33547a' },
    red: { label: 'Red', bg: '#f5e9e6', panel: '#faf1ef', panel2: '#ecd5d0', text: '#201e1d', ink: '32,30,29', accent: '#b5473a', accentText: '#f5ead8', brand: '#7a2e24' },
    purple: { label: 'Purple', bg: '#eee8f2', panel: '#f6f2f8', panel2: '#ddd0e6', text: '#201e1d', ink: '32,30,29', accent: '#7a5a9e', accentText: '#f5ead8', brand: '#513a6b' },
  };

  setTheme = (name) => this.setState({ theme: name, showThemeMenu: false });
  toggleThemeMenu = (e) => { e.stopPropagation(); this.setState(s => ({ showThemeMenu: !s.showThemeMenu, themeEditorDraft: null })); };

  // ---------- custom theme editor (see deriveCustomTheme above) ----------
  openCreateCustomTheme = (e) => {
    if (e) e.stopPropagation();
    this.setState({ themeEditorDraft: { editingId: null, name: 'My theme', hue: this.CUSTOM_THEME_HUES[0].hue, base: 'light' } });
  };
  openEditCustomTheme = (id) => (e) => {
    if (e) e.stopPropagation();
    const ct = this.state.customThemes.find(c => c.id === id);
    if (!ct) return;
    this.setState({ themeEditorDraft: { editingId: id, name: ct.name, hue: ct.hue, base: ct.base } });
  };
  closeThemeEditor = (e) => { if (e) e.stopPropagation(); this.setState({ themeEditorDraft: null }); };
  setThemeEditorHue = (hue) => (e) => { if (e) e.stopPropagation(); this.setState(s => ({ themeEditorDraft: { ...s.themeEditorDraft, hue } })); };
  onThemeEditorHueSlider = (e) => { e.stopPropagation(); const hue = Number(e.target.value); this.setState(s => ({ themeEditorDraft: { ...s.themeEditorDraft, hue } })); };
  setThemeEditorBase = (base) => (e) => { if (e) e.stopPropagation(); this.setState(s => ({ themeEditorDraft: { ...s.themeEditorDraft, base } })); };
  onThemeEditorNameInput = (e) => { const name = e.target.value; this.setState(s => ({ themeEditorDraft: { ...s.themeEditorDraft, name } })); };

  saveCustomTheme = (e) => {
    if (e) e.stopPropagation();
    const draft = this.state.themeEditorDraft;
    if (!draft) return;
    const name = (draft.name || '').trim().slice(0, 60) || 'Custom theme';
    const hue = ((Number(draft.hue) || 0) % 360 + 360) % 360;
    const base = draft.base === 'dark' ? 'dark' : 'light';
    const editingExisting = draft.editingId && this.state.customThemes.some(c => c.id === draft.editingId);
    if (!editingExisting && this.state.customThemes.length >= this.MAX_CUSTOM_THEMES) {
      this.showToast('You can have up to ' + this.MAX_CUSTOM_THEMES + ' custom themes - delete one first.');
      return;
    }
    const id = editingExisting ? draft.editingId : this.uid();
    const customThemes = editingExisting
      ? this.state.customThemes.map(c => (c.id === id ? { id, name, hue, base } : c))
      : [...this.state.customThemes, { id, name, hue, base }];
    this.setState({ customThemes, theme: id, themeEditorDraft: null });
    window.kutforgeAPI.saveSettings({ customThemes }).catch(() => {});
    this.showToast('"' + name + '" saved and applied');
  };

  deleteCustomTheme = (id) => (e) => {
    if (e) e.stopPropagation();
    const customThemes = this.state.customThemes.filter(c => c.id !== id);
    const patch = { customThemes };
    if (this.state.theme === id) patch.theme = 'cream';
    if (this.state.themeEditorDraft && this.state.themeEditorDraft.editingId === id) patch.themeEditorDraft = null;
    this.setState(patch);
    window.kutforgeAPI.saveSettings({ customThemes }).catch(() => {});
    if (this.state.defaultTheme === id) {
      this.setState({ defaultTheme: 'cream' });
      window.kutforgeAPI.saveSettings({ defaultTheme: 'cream' }).catch(() => {});
    }
  };

  setAspect = (key) => this.setState({ aspect: key, aspectUserSet: true, showAspectMenu: false });
  toggleAspectMenu = (e) => { e.stopPropagation(); this.setState(s => ({ showAspectMenu: !s.showAspectMenu })); };

  renderVals() {
    const s = this.state;
    const t = this.resolveTheme(s.theme);
    const accent = t.accent, accentDark = t.brand, bg = t.accentText;
    const themeVarsStyle = '--bg:' + t.bg + ';--panel:' + t.panel + ';--panel2:' + t.panel2 + ';--text:' + t.text + ';--ink-rgb:' + t.ink + ';--accent:' + t.accent + ';--brand:' + t.brand + ';';
    const themeKeys = [...Object.keys(this.themes), ...s.customThemes.map(c => c.id)];
    const themeOptions = themeKeys.map(key => {
      const th = this.resolveTheme(key);
      const active = s.theme === key;
      const isDefault = s.defaultTheme === key;
      return {
        key, label: th.label, swatchBg: th.bg, swatchAccent: th.accent, active,
        rowBg: active ? 'rgba(' + t.ink + ',0.08)' : 'transparent',
        onClick: () => this.setTheme(key),
        isDefault,
        defaultTitle: isDefault ? 'This is the default theme for new projects' : 'Set as default theme for new projects',
        onSetDefaultClick: (e) => { e.stopPropagation(); this.setDefaultTheme(key); },
        isCustom: !!th.isCustom,
        onEditClick: th.isCustom ? this.openEditCustomTheme(key) : null,
        onDeleteClick: th.isCustom ? this.deleteCustomTheme(key) : null,
      };
    });
    // "Create/edit custom theme" inline panel view model - only built when
    // that panel is actually open, since deriveCustomTheme + the hue-swatch
    // list are cheap but pointless to compute every render otherwise.
    const themeEditor = s.themeEditorDraft ? (() => {
      const draft = s.themeEditorDraft;
      const preview = this.deriveCustomTheme(draft.hue, draft.base, draft.name);
      return {
        name: draft.name,
        hue: draft.hue,
        base: draft.base,
        isEditing: !!draft.editingId,
        previewBg: preview.bg, previewPanel: preview.panel2, previewAccent: preview.accent,
        hueSwatches: this.CUSTOM_THEME_HUES.map(h => ({
          hue: h.hue, label: h.label, active: Math.round(draft.hue) === h.hue,
          swatchColor: this.hslToHex(h.hue, 46, 48),
          onClick: this.setThemeEditorHue(h.hue),
        })),
        onHueSlider: this.onThemeEditorHueSlider,
        onNameInput: this.onThemeEditorNameInput,
        onLightClick: this.setThemeEditorBase('light'),
        onDarkClick: this.setThemeEditorBase('dark'),
        lightActive: draft.base !== 'dark',
        darkActive: draft.base === 'dark',
        onSave: this.saveCustomTheme,
        onCancel: this.closeThemeEditor,
      };
    })() : null;
    const total = this.totalDuration();

    const media = s.media.map(m => ({
      ...m,
      onDragStart: (e) => this.handleMediaDragStart(e, m),
      onClick: () => this.appendMediaAuto(m),
      // mousedown (not click) + stopPropagation/preventDefault, same
      // pattern as a clip's mute-icon-on-a-draggable-clip in the timeline
      // (see onToggleMuteMouseDown below) - stops the card's own
      // onClick (add to timeline) and native drag-start from ever firing
      // when the person is actually clicking this button, not the card.
      onRemoveMouseDown: (e) => { e.stopPropagation(); e.preventDefault(); this.removeMedia(m); },
      durationLabel: this.fmtTime(m.duration),
      hasThumb: !!m.thumb,
      noThumb: !m.thumb,
      isAudio: m.type === 'audio',
      isVideo: m.type === 'video',
      placeholderBg: m.type === 'audio' ? '#e1eecc' : '#dcd3c4',
      placeholderFg: m.type === 'audio' ? '#56633f' : '#645c50',
    }));

    const aspectOptions = this.ASPECT_RATIOS.map(a => ({
      key: a.key, label: a.label, active: s.aspect === a.key,
      onClick: () => this.setAspect(a.key),
    }));
    const currentAspect = this.ASPECT_RATIOS.find(a => a.key === s.aspect) || this.ASPECT_RATIOS[0];

    // Preview canvas size - long edge fixed at 960 (CSS then caps it to
    // max-width/max-height:92% of the stage regardless), short edge scaled
    // from the aspect ratio. Generalizes the old hardcoded 960x540/540x960
    // pair exactly (verified: 16:9 -> 960x540, 9:16 -> 540x960, same as
    // before this was a dropdown).
    const previewLongRef = 960;
    const parLong = Math.max(currentAspect.w, currentAspect.h), parShort = Math.min(currentAspect.w, currentAspect.h);
    const previewShortEdge = Math.round(previewLongRef * parShort / parLong);
    const previewW = currentAspect.w >= currentAspect.h ? previewLongRef : previewShortEdge;
    const previewH = currentAspect.w >= currentAspect.h ? previewShortEdge : previewLongRef;

    const selectedClipData = s.clips.find(c => c.id === s.selectedClipId) || null;
    let selectedClip = null;
    if (selectedClipData) {
      const isTextClip = selectedClipData.type === 'text';
      const m = isTextClip ? null : s.media.find(mm => mm.id === selectedClipData.mediaId);
      const vol = selectedClipData.volume == null ? 1 : selectedClipData.volume;
      const defaultFilters = { brightness: 100, contrast: 100, saturation: 100, blur: 0, grayscale: 0, sepia: 0, vignette: 0 };
      const filt = { ...defaultFilters, ...(selectedClipData.filters || {}) };
      const fadeIn = selectedClipData.fadeIn || 0, fadeOut = selectedClipData.fadeOut || 0;
      const fadeMax = Math.max(0.1, Math.min(5, selectedClipData.duration / 2));
      const ck = { enabled: false, color: '#00b140', similarity: 40, blend: 8, ...(selectedClipData.chromaKey || {}) };
      const dn = { enabled: false, strength: 40, ...(selectedClipData.denoise || {}) };

      // Transitions are never available for a text clip, or when it's the
      // one right after a text clip (see computeTransitionsByClipId) -
      // shown as "unavailable" with an explanatory hint rather than just
      // hiding the whole Transition section, same as the "no clip right
      // before this one" case already does.
      const prevClip = isTextClip ? null : this.findPrevClipOnTrack(selectedClipData);
      const transitionBlockedByText = isTextClip || (prevClip && prevClip.type === 'text');
      const activeTransition = this.activeTransitionFor(selectedClipData);
      const curTransitionType = activeTransition ? activeTransition.type : 'none';
      const transitionMax = prevClip ? Math.max(0.1, Math.min(this.MAX_TRANSITION_DURATION, prevClip.duration, selectedClipData.duration)) : 0;
      const transitionOptions = this.transitionTypes.map(opt => ({
        key: opt.key, label: opt.label, active: opt.key === curTransitionType,
        disabled: !prevClip,
        onClick: () => this.setClipTransitionType(opt.key),
        // Registers/unregisters this option's small preview canvas with
        // transitionPreviewCanvasEls (see drawTransitionPreviewStatic) -
        // same ref-callback shape setWaveformCanvasRef already uses. Paints
        // the still poster frame immediately on mount so the swatch never
        // shows up blank for a frame before anything else would draw it.
        previewRef: (el) => {
          if (el) { this.transitionPreviewCanvasEls[opt.key] = el; this.drawTransitionPreviewStatic(opt.key); }
          else delete this.transitionPreviewCanvasEls[opt.key];
        },
        // Only the hovered swatch animates - see handleTransitionSwatchEnter/Leave.
        onMouseEnter: this.handleTransitionSwatchEnter(opt.key),
        onMouseLeave: this.handleTransitionSwatchLeave(opt.key),
      }));

      const tx = { ...this.defaultTextProps(), ...(selectedClipData.text || {}) };
      const fontOptions = [
        ...Object.keys(this.builtinFonts).map(key => ({ key, label: this.builtinFonts[key].label })),
        ...s.fonts.map(f => ({ key: f.id, label: f.name })),
      ];

      selectedClip = {
        isText: isTextClip,
        name: isTextClip ? ((tx.content || 'Text').split('\n')[0] || 'Text') : (m ? m.name : 'Missing media'),
        muted: !!selectedClipData.muted,
        unmuted: !selectedClipData.muted,
        volumePercent: Math.round(vol * 100),
        volumeLabel: Math.round(vol * 100) + '%',
        onVolumeChange: this.handleVolumeChange,
        onToggleMuteMouseDown: (e) => { e.stopPropagation(); e.preventDefault(); this.toggleClipMute(selectedClipData); },
        // Speed has no meaning for a text clip (no source timeline) or a
        // still image (already an infinite-loop synthetic source) - see
        // setClipSpeed/pushClipSegment.
        isSpeedable: !isTextClip && !!(m && m.type !== 'image'),
        // Chroma key needs real footage (video or a still image) to key
        // against - meaningless for a rasterized text overlay.
        isChromaKeyable: !isTextClip && !!m,
        chromaKeyEnabled: ck.enabled, chromaKeyColor: ck.color, chromaKeySimilarity: ck.similarity, chromaKeyBlend: ck.blend,
        onToggleChromaKey: this.toggleChromaKey,
        onChromaKeyColorChange: (e) => this.handleChromaKeyChange({ color: e.target.value }),
        onChromaKeySimilarityChange: (e) => this.handleChromaKeyChange({ similarity: parseFloat(e.target.value) }),
        onChromaKeyBlendChange: (e) => this.handleChromaKeyChange({ blend: parseFloat(e.target.value) }),
        // Denoise needs a clip that actually carries audio - a still image
        // or a video with no audio track has nothing to clean up.
        isDenoisable: !isTextClip && !!(m && m.hasAudio),
        denoiseEnabled: dn.enabled, denoiseStrength: dn.strength,
        onToggleDenoise: this.toggleDenoise,
        onDenoiseStrengthChange: (e) => this.handleDenoiseChange({ strength: parseFloat(e.target.value) }),
        speedValue: selectedClipData.speed || 1,
        speedLabel: (selectedClipData.speed || 1) + 'x',
        speedOptions: this.PLAYBACK_SPEEDS.map(v => ({
          key: v, label: v + 'x', active: Math.abs((selectedClipData.speed || 1) - v) < 0.001,
          onClick: () => this.setClipSpeed(v),
        })),
        // Text clips get the Adjustments button too (Fade + a Text panel in
        // place of Filters, see showSidePanels/renderFiltersOrTextPanel
        // below) even though `m` is null for them - they're exactly as
        // "visual" as a video/image clip.
        isVisual: isTextClip || (m && (m.type === 'video' || m.type === 'image')),
        showAdjustMenu: s.showAdjustMenu,
        toggleAdjustMenu: this.toggleAdjustMenu,

        // ---- text panel ----
        text: tx,
        fontOptions,
        onContentChange: (e) => this.updateSelectedClipText({ content: e.target.value }),
        onFontChange: (e) => this.updateSelectedClipText({ fontId: e.target.value }),
        onFontSizeChange: (e) => this.updateSelectedClipText({ fontSize: parseFloat(e.target.value) }),
        onColorChange: (e) => this.updateSelectedClipText({ color: e.target.value }),
        onToggleBold: () => this.updateSelectedClipText({ bold: !tx.bold }),
        onToggleItalic: () => this.updateSelectedClipText({ italic: !tx.italic }),
        // Clicking an align/anchor preset also zeroes the matching drag
        // offset, so these buttons always snap the text back to a clean
        // preset position - "middle" means middle again, even after the
        // text has been freely dragged elsewhere (see offsetX/offsetY).
        alignOptions: ['left', 'center', 'right'].map(v => ({ key: v, active: tx.align === v, onClick: () => this.updateSelectedClipText({ align: v, offsetX: 0 }) })),
        anchorOptions: [
          { key: 'top', label: 'Top', active: tx.anchor === 'top', onClick: () => this.updateSelectedClipText({ anchor: 'top', offsetY: 0 }) },
          { key: 'middle', label: 'Middle', active: tx.anchor === 'middle', onClick: () => this.updateSelectedClipText({ anchor: 'middle', offsetY: 0 }) },
          { key: 'bottom', label: 'Bottom', active: tx.anchor === 'bottom', onClick: () => this.updateSelectedClipText({ anchor: 'bottom', offsetY: 0 }) },
        ],
        onToggleBg: () => this.updateSelectedClipText({ bg: !tx.bg }),
        onBgColorChange: (e) => this.updateSelectedClipText({ bgColor: e.target.value }),
        onBgOpacityChange: (e) => this.updateSelectedClipText({ bgOpacity: parseFloat(e.target.value) }),
        importFont: this.importFont,
        customFonts: s.fonts.map(f => ({ ...f, onRemove: (e) => { e.stopPropagation(); e.preventDefault(); this.removeFont(f.id); } })),
        // Keyframable position/scale/opacity - see textAnimateRowsFor.
        animateRows: isTextClip ? this.textAnimateRowsFor(selectedClipData, tx) : [],

        brightness: filt.brightness, contrast: filt.contrast, saturation: filt.saturation,
        blur: filt.blur, grayscale: filt.grayscale, sepia: filt.sepia, vignette: filt.vignette,
        filtersActive: filt.brightness !== 100 || filt.contrast !== 100 || filt.saturation !== 100
          || filt.blur > 0 || filt.grayscale > 0 || filt.sepia > 0 || filt.vignette > 0,
        onBrightnessChange: (e) => this.handleFilterChange('brightness', parseFloat(e.target.value)),
        onContrastChange: (e) => this.handleFilterChange('contrast', parseFloat(e.target.value)),
        onSaturationChange: (e) => this.handleFilterChange('saturation', parseFloat(e.target.value)),
        onBlurChange: (e) => this.handleFilterChange('blur', parseFloat(e.target.value)),
        onGrayscaleChange: (e) => this.handleFilterChange('grayscale', parseFloat(e.target.value)),
        onSepiaChange: (e) => this.handleFilterChange('sepia', parseFloat(e.target.value)),
        onVignetteChange: (e) => this.handleFilterChange('vignette', parseFloat(e.target.value)),
        resetFilters: this.resetFilters,

        fadeInActive: fadeIn > 0, fadeOutActive: fadeOut > 0,
        fadeIn, fadeOut, fadeMax,
        fadeInLabel: fadeIn > 0 ? `${fadeIn.toFixed(2)}s` : 'Off',
        fadeOutLabel: fadeOut > 0 ? `${fadeOut.toFixed(2)}s` : 'Off',
        onFadeInChange: this.handleFadeInChange,
        onFadeOutChange: this.handleFadeOutChange,

        transitionAvailable: !!prevClip && !transitionBlockedByText,
        transitionUnavailableHint: isTextClip || (prevClip && prevClip.type === 'text')
          ? 'Transitions aren’t available for text clips yet.'
          : 'Select a clip with another clip right before it on the same track.',
        transitionOptions,
        transitionActive: curTransitionType !== 'none',
        transitionDuration: activeTransition ? activeTransition.duration : 0,
        transitionDurationLabel: activeTransition ? activeTransition.duration.toFixed(2) + 's' : '',
        transitionMax,
        onTransitionDurationChange: this.changeTransitionDuration,
      };
    }

    // Docked side panels (Filters on the left of the preview, Fade +
    // Transition on the right) only make sense once there's a visual clip
    // selected to adjust - same gating the old popover used.
    const showSidePanels = !!(s.showAdjustMenu && selectedClip && selectedClip.isVisual);

    const HANDLE_W = 9;
    // All clips - video or audio - use the same theme-derived color, built
    // directly in HSL from the theme's own brand hue rather than mixed as
    // RGB into the lane (RGB-mixing dilutes the tint unpredictably
    // depending on the lane's own saturation, and a separate rotated hue
    // for audio ended up looking arbitrary rather than "part of the theme").
    const brandHsl = this.rgbToHsl(this.hexToRgb(t.brand));
    const CLIP_SAT = 32;
    const clipHue = brandHsl.h;
    const clipsByTrack = this.getSortedClipsByTrack();
    const mediaById = this.getMediaById();
    // Rebuilt fresh every render (see drawWaveformCanvas) so a deleted clip,
    // or one whose media no longer has audio, doesn't leave a stale entry
    // behind - only clips visited in the loop below re-populate it.
    this.clipWaveformParams = {};
    const textRgb = this.hexToRgb(t.text);
    const waveformColor = `rgba(${textRgb.r},${textRgb.g},${textRgb.b},0.4)`;
    const tracksVM = s.tracks.map(track => {
      const clipsRaw = clipsByTrack.get(track.id) || [];
      const laneL = this.rgbToHsl(this.hexToRgb(t.panel)).l;
      // Push lightness toward the midtones from wherever the lane already
      // sits - away from white on a light theme, away from black on a dark
      // one - so the clip reads as distinct from its lane either way.
      const lFor = (delta) => laneL > 50 ? Math.max(20, laneL - delta) : Math.min(80, laneL + delta);
      const clipBorderRgb = this.hslToRgb(clipHue, CLIP_SAT + 15, lFor(38));
      const clipBorder = `rgb(${clipBorderRgb.r},${clipBorderRgb.g},${clipBorderRgb.b})`;
      const clips = clipsRaw.map(c => {
        const isTextClip = c.type === 'text';
        const m = isTextClip ? null : mediaById[c.mediaId];
        const left = c.start * s.zoom;
        const width = Math.max(6, c.duration * s.zoom);
        const selected = c.id === s.selectedClipId;
        // A clip that's part of a >1-clip multi-selection but isn't the
        // "primary" one (see handleClipMouseDown) gets a lighter secondary
        // ring - visibly part of the group without competing with the
        // primary clip's stronger highlight.
        const multiSelected = !selected && (s.selectedClipIds || []).includes(c.id) && s.selectedClipIds.length > 1;
        const bg2Rgb = this.hslToRgb(clipHue, CLIP_SAT, lFor(selected ? 16 : 8));
        const bg2 = `rgb(${bg2Rgb.r},${bg2Rgb.g},${bg2Rgb.b})`;
        const hasTransition = !!this.activeTransitionFor(c);
        const hasWaveform = !!(m && m.hasAudio);
        if (hasWaveform) {
          this.clipWaveformParams[c.id] = { mediaId: c.mediaId, inPoint: c.inPoint || 0, duration: c.duration, zoom: s.zoom, color: waveformColor };
        }
        return {
          id: c.id, left, width,
          rightHandleLeft: left + width - HANDLE_W,
          muteIconLeft: Math.max(left + width - 24, left + 4),
          bg: bg2,
          borderColor: selected || multiSelected ? accent : clipBorder,
          textColor: t.text,
          ringShadow: selected ? '0 0 0 2px rgba(198,113,57,0.35)' : (multiSelected ? '0 0 0 1.5px rgba(198,113,57,0.55)' : 'none'),
          name: isTextClip ? ((c.text && c.text.content ? c.text.content.split('\n')[0] : '') || 'Text') : (m ? m.name : 'Missing media'),
          muted: !!c.muted,
          isText: isTextClip,
          hasTransition,
          hasWaveform,
          setWaveformCanvasRef: (el) => { if (el) this.waveformCanvasEls[c.id] = el; else delete this.waveformCanvasEls[c.id]; },
          onMouseDownMove: (e) => this.handleClipMouseDown(e, c, 'move'),
          onMouseDownLeft: (e) => this.handleClipMouseDown(e, c, 'trim-left'),
          onMouseDownRight: (e) => this.handleClipMouseDown(e, c, 'trim-right'),
          onToggleMuteMouseDown: (e) => { e.stopPropagation(); e.preventDefault(); this.toggleClipMute(c); },
          onContextMenu: (e) => this.openClipMenu(e, c),
        };
      });

      // Interior gaps only (the empty space *between* two clips, or before
      // the first one) - not the open-ended stretch after the last clip,
      // which isn't really "a gap" in the same sense (there's nothing after
      // it to ripple leftward). A tiny sub-frame gap from floating-point
      // rounding isn't worth highlighting or offering to close.
      let gapCursor = 0;
      const gapsRaw = [];
      clipsRaw.forEach(c => {
        if (c.start > gapCursor + 0.02) gapsRaw.push({ start: gapCursor, end: c.start });
        gapCursor = Math.max(gapCursor, c.start + c.duration);
      });
      const gaps = gapsRaw.map((g, gi) => {
        const left = g.start * s.zoom;
        const width = Math.max(1, (g.end - g.start) * s.zoom);
        return {
          key: track.id + '_gap_' + gi, left, width,
          showButton: width >= 22,
          onRemove: (e) => { e.stopPropagation(); this.removeGap(track.id, g.end, g.end - g.start); },
        };
      });

      return {
        ...track,
        clips, gaps,
        hasClips: clips.length > 0,
        laneBg: t.panel,
        headerBg: s.trackColorTint ? this.trackTint(t.panel2, track, 0.14) : t.panel2,
        muteIconColor: track.muted ? accentDark : 'rgba(' + t.ink + ',0.55)',
        unmuted: !track.muted,
        setRef: (el) => { this.trackLaneEls[track.id] = el; },
        onDrop: (e) => this.handleDropOnTrack(e, track),
        onDragOver: (e) => e.preventDefault(),
        onLaneMouseDown: () => this.setState({ selectedClipId: null, selectedClipIds: [] }),
        onCloseGaps: () => this.closeGaps(track.id),
        onToggleTrackMute: () => { this.pushHistory(); this.setState({ tracks: this.state.tracks.map(t => t.id === track.id ? { ...t, muted: !t.muted } : t) }); },
        onRemoveTrack: (e) => { e.stopPropagation(); this.removeTrack(track.id); },
      };
    });

    const videoTrackCount = s.tracks.filter(t => t.type === 'video').length;
    const audioTrackCount = s.tracks.filter(t => t.type === 'audio').length;
    const canAddVideoTrack = videoTrackCount < this.MAX_TRACKS_PER_TYPE;
    const canAddAudioTrack = audioTrackCount < this.MAX_TRACKS_PER_TYPE;

    // Never narrower than the actual visible width - the new zoom floor
    // deliberately allows going a bit past exact "fit" (so users aren't
    // stuck right at the edge), and when it does, content alone can end up
    // narrower than the viewport, leaving a strip of the outer container's
    // background exposed past the last lane/tick instead of the lane color
    // continuing to fill the view.
    const clientWidth = this.timelineScrollEl ? this.timelineScrollEl.clientWidth : 900;
    const timelineWidth = Math.max(900, clientWidth, total * s.zoom + 300);
    const steps = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];
    let step = steps[steps.length - 1];
    for (const st of steps) { if (st * s.zoom >= 80) { step = st; break; } }
    const tickMax = Math.max(total, 20) + step;
    const ticks = [];
    for (let t = 0; t <= tickMax; t += step) ticks.push({ t, x: t * s.zoom, label: this.fmtTime(t) });

    const mediaClipsForEls = s.clips.map(c => {
      const m = mediaById[c.mediaId];
      if (!m || (m.type !== 'video' && m.type !== 'audio')) return null;
      return {
        id: c.id, url: m.url, isVideo: m.type === 'video', isAudio: m.type === 'audio',
        previewMuted: false,
        setRef: (el) => { if (el) this.mediaElsByClip[c.id] = el; else delete this.mediaElsByClip[c.id]; },
      };
    }).filter(Boolean);

    const resolutionOptions = ['720p', '1080p', '1440p', '4K'].map(r => ({
      key: r, label: r, bg: s.exportResolution === r ? accent : 'transparent', color: s.exportResolution === r ? bg : t.text,
      onClick: () => this.setState({ exportResolution: r }),
    }));
    const formatOptions = [{ key: 'mp4', label: 'MP4' }, { key: 'webm', label: 'WebM' }].map(o => ({
      ...o, bg: s.exportFormat === o.key ? accent : 'transparent', color: s.exportFormat === o.key ? bg : t.text,
      onClick: () => this.setState({ exportFormat: o.key }),
    }));
    const fpsOptions = [30, 60, 120].map(f => ({
      key: f, label: f + ' fps', bg: s.exportFps === f ? accent : 'transparent', color: s.exportFps === f ? bg : t.text,
      onClick: () => this.setState({ exportFps: f }),
    }));
    const speedOptions = [
      { key: 'fast', label: 'Fast' },
      { key: 'balanced', label: 'Balanced' },
      { key: 'quality', label: 'Best quality' },
    ].map(o => ({
      ...o, bg: s.exportSpeed === o.key ? accent : 'transparent', color: s.exportSpeed === o.key ? bg : t.text,
      onClick: () => this.setState({ exportSpeed: o.key }),
    }));

    const dims = this.getExportDims(s.exportResolution, s.aspect);
    const bitrate = this.getBitrate(s.exportResolution);
    const hasAudio = this.projectHasAudibleContent();
    // Matches ffmpegExport.js's '-b:a 128k' (AAC for mp4, Opus for webm) --
    // the size estimate should reflect the same audio track the real
    // export actually encodes, not just the video bitrate.
    const AUDIO_BITRATE = 128000;
    const sizeLabel = this.fmtBytes(((bitrate + (hasAudio ? AUDIO_BITRATE : 0)) / 8) * total);
    const overLimit = total > 25200;
    const silentExport = total > 0 && !hasAudio;

    let contextMenuItems = [];
    if (s.contextMenu) {
      const clip = s.clips.find(c => c.id === s.contextMenu.clipId);
      if (clip) {
        const clipMedia = s.media.find(m => m.id === clip.mediaId);
        const clipTrack = s.tracks.find(tr => tr.id === clip.trackId);
        const playheadInside = this.currentTime > clip.start + 0.03 && this.currentTime < clip.start + clip.duration - 0.03;
        const normal = t.text, danger = t.brand;
        contextMenuItems.push({ key: 'split', label: 'Split at playhead', disabled: !playheadInside, color: normal, onClick: () => this.splitClipAt(clip.id) });
        if (clipMedia && clipMedia.type === 'video' && clipTrack && clipTrack.type === 'video') {
          contextMenuItems.push({ key: 'detach', label: 'Detach audio', disabled: false, color: normal, onClick: () => this.detachAudio(clip.id) });
        }
        contextMenuItems.push({ key: 'dup', label: 'Duplicate', disabled: false, color: normal, onClick: () => this.duplicateClip(clip.id) });
        if (clip.type !== 'text') {
          contextMenuItems.push({ key: 'mute', label: clip.muted ? 'Unmute' : 'Mute', disabled: false, color: normal, onClick: () => this.toggleMuteById(clip.id) });
        }
        contextMenuItems.push({ key: 'del', label: 'Delete', disabled: false, color: danger, onClick: () => this.deleteClipById(clip.id, false) });
        contextMenuItems.push({ key: 'rdel', label: 'Ripple delete', disabled: false, color: danger, onClick: () => this.deleteClipById(clip.id, true) });
      }
    }

    const shortcuts = [
      { label: 'Right-click a clip', key: 'Split / Detach audio / Duplicate / \u2026' },
      { label: 'Play / Pause', key: 'Space' },
      { label: 'Split at playhead', key: 'S' },
      { label: 'Delete selected clip', key: 'Delete' },
      { label: 'Ripple delete (closes gap)', key: 'Shift+Delete' },
      { label: 'Step one frame', key: '← / →' },
      { label: 'Jump 1 second', key: 'Shift+← / →' },
      { label: 'Jump 5 seconds', key: 'Ctrl+← / →' },
      { label: 'Go to start / end', key: 'Home / End' },
      { label: 'Zoom timeline', key: '+ / - or Ctrl+scroll' },
      { label: 'Scroll through tracks', key: 'Mouse wheel' },
      { label: 'Undo / Redo', key: 'Ctrl+Z / Ctrl+Shift+Z' },
      { label: 'Import media', key: 'Ctrl+I' },
      { label: 'Export', key: 'Ctrl+E' },
      { label: 'New / Open project', key: 'Ctrl+N / Ctrl+O' },
      { label: 'Save project as', key: 'Ctrl+Shift+S' },
      { label: 'Filters, fades, transitions (select a clip first)', key: 'Adjustments button' },
      { label: 'Add/remove video or audio track (max 10 each)', key: '+ / \u00d7 in track list' },
      { label: 'Toggle this panel', key: '?' },
    ];

    // Move/resize overlay for a selected text clip that's actually visible
    // at the current playhead position - see activeTextClipAtPlayhead,
    // previewTextUiBox, and state.previewRect's own comments for why each
    // piece is there. Left null (nothing rendered) whenever any of the
    // three preconditions isn't met: no draggable text clip right now, the
    // clip's content is empty (previewTextUiBox itself returns null), or
    // the canvas hasn't reported its on-screen size yet.
    let previewTextBox = null;
    const draggableTextClip = this.activeTextClipAtPlayhead();
    if (draggableTextClip && s.previewRect.width > 0 && s.previewRect.height > 0) {
      const uiBox = this.previewTextUiBox(draggableTextClip, previewW, previewH, this.currentLocalTimeFor(draggableTextClip));
      if (uiBox) {
        const scaleX = s.previewRect.width / previewW;
        const scaleY = s.previewRect.height / previewH;
        previewTextBox = {
          left: s.previewRect.left + uiBox.left * scaleX,
          top: s.previewRect.top + uiBox.top * scaleY,
          width: uiBox.width * scaleX,
          height: uiBox.height * scaleY,
          onMoveMouseDown: this.handlePreviewMouseDown,
          onResizeMouseDown: this.handlePreviewResizeMouseDown,
        };
      }
    }

    const saveStatusVm = this.saveStatusVm();

    return {
      projectName: s.projectName, handleNameChange: this.handleNameChange, handleNameBlur: this.handleNameBlur,
      saveStatusLabel: saveStatusVm.label, saveStatusTitle: saveStatusVm.title, saveStatusColor: saveStatusVm.color,
      undo: this.undo, redo: this.redo, undoDisabled: !s.canUndo, redoDisabled: !s.canRedo,
      aspectOptions, currentAspectLabel: currentAspect.label, showAspectMenu: s.showAspectMenu, toggleAspectMenu: this.toggleAspectMenu,
      themeVarsStyle, showThemeMenu: s.showThemeMenu, toggleThemeMenu: this.toggleThemeMenu, themeOptions,
      themeEditor, onOpenCreateThemeClick: this.openCreateCustomTheme,
      trackColorTint: s.trackColorTint, toggleTrackColorTint: this.toggleTrackColorTint,
      toggleHelp: this.toggleHelp,
      triggerFileInput: this.triggerFileInput,
      addTextClip: this.addTextClip,
      importCaptions: this.importCaptions,
      openExport: this.openExport,
      media, noMedia: media.length === 0,
      handleSidebarDrop: this.handleSidebarDrop, handleSidebarDragOver: this.handleSidebarDragOver,
      previewW, previewH, setPreviewCanvas: this.setPreviewCanvas,
      previewTextBox,
      showEmptyStageHint: total === 0,
      isPlaying: s.isPlaying, isPaused: !s.isPlaying,
      togglePlay: this.togglePlay, stepPrev: this.stepPrev, stepNext: this.stepNext,
      skipBack1: this.skipBack1, skipFwd1: this.skipFwd1, skipBack5: this.skipBack5, skipFwd5: this.skipFwd5,
      timeDisplay: this.fmtTime(this.currentTime) + ' / ' + this.fmtTime(total),
      doSplit: this.doSplit, doDeleteNormal: this.doDeleteNormal, doDeleteRipple: this.doDeleteRipple,
      noSelection: !s.selectedClipId && !(s.selectedClipIds && s.selectedClipIds.length),
      hasSelection: !!s.selectedClipId, selectedClip, showSidePanels,
      multiSelectCount: (s.selectedClipIds && s.selectedClipIds.length > 1) ? s.selectedClipIds.length : 0,
      videoTrackCount, audioTrackCount, canAddVideoTrack, canAddAudioTrack,
      addVideoTrack: this.addVideoTrack, addAudioTrack: this.addAudioTrack,
      videoTrackCountLabel: `${videoTrackCount}/${this.MAX_TRACKS_PER_TYPE}`,
      audioTrackCountLabel: `${audioTrackCount}/${this.MAX_TRACKS_PER_TYPE}`,
      zoomPercentLabel: Math.round(s.zoom) + 'px/s', zoomIn: this.zoomIn, zoomOut: this.zoomOut, zoomToFit: this.zoomToFit,
      tracksVM, timelineWidth, ticks,
      playheadX: this.currentTime * s.zoom,
      showSnapIndicator: s.snappedX != null, snapIndicatorX: s.snappedX || 0,
      setTimelineScroll: this.setTimelineScroll, setTimelineContent: this.setTimelineContent, handleRulerMouseDown: this.handleRulerMouseDown,
      setTracksArea: this.setTracksArea, setRulerEl: this.setRulerEl,
      showExport: s.showExport, showExportForm: !s.exportRunning && !s.exportDone && !s.exportError,
      exportRunning: s.exportRunning, exportDone: s.exportDone, exportError: s.exportError, exportSavedNote: s.exportSavedNote,
      resolutionOptions, formatOptions, fpsOptions, speedOptions,
      speedHint: s.exportSpeed === 'fast' ? 'Quickest encode, same file size, slightly softer detail.'
        : s.exportSpeed === 'quality' ? 'Slower encode, same file size, crisper detail \u2014 worth it for footage with lots of motion or fine texture.'
        : 'Good middle ground for most exports.',
      resourceCapEnabled: s.resourceCapEnabled, toggleResourceCap: this.toggleResourceCap,
      exportFileName: s.exportFileName, handleExportFileNameChange: this.handleExportFileNameChange, handleExportFileNameBlur: this.handleExportFileNameBlur,
      durationLabel: this.fmtTime(total), sizeLabel, overLimit, silentExport,
      startExportDisabled: overLimit || total === 0,
      exportProgress: Math.round(s.exportProgress),
      elapsedLabel: this.fmtTime(this.currentTime), remainingLabel: this.fmtTime(Math.max(0, total - this.currentTime)),
      exportPhase: s.exportPhase,
      runningStatusLabel: (s.exportPhase || 'Working\u2026') + ' \u00b7 ' + Math.round(s.exportProgress) + '%',
      startExport: this.startExport, cancelExport: this.cancelExport, closeExportDialog: this.closeExportDialog, closeExportIfNotRunning: this.closeExportIfNotRunning,
      revealExportedFile: this.revealExportedFile,
      stopPropagation: this.stopPropagation,
      showHelp: s.showHelp, closeHelp: this.closeHelp, shortcuts, appVersion: s.appVersion,
      toast: s.toast, toastMsg: s.toast ? s.toast.msg : '',
      mediaClipsForEls,
      showContextMenu: !!s.contextMenu, contextMenuX: s.contextMenu ? s.contextMenu.x : 0, contextMenuY: s.contextMenu ? s.contextMenu.y : 0,
      contextMenuItems,
    };
  }

  // ---------- rendering (rebuilt as real markup, consuming renderVals()) ----------
  renderHeader(vm) {
    return html`
      <div style="flex:none;display:flex;align-items:center;gap:8px;padding:12px 22px;background:var(--panel2);border-bottom:1px solid rgba(var(--ink-rgb),0.14);">
        ${this.state.isCustomTitlebar ? null : html`<div style="font-family:'Caprasimo',system-ui,sans-serif;font-size:19px;color:var(--brand);">Kutforge</div>`}
        <input value=${vm.projectName} onChange=${vm.handleNameChange} onBlur=${vm.handleNameBlur} maxLength="100" style="background:var(--panel);border:1px solid rgba(var(--ink-rgb),0.18);font-family:'Caprasimo',system-ui,sans-serif;font-size:15px;color:var(--text);outline:none;max-width:220px;padding:6px 10px;border-radius:8px;" />
        ${vm.saveStatusLabel ? html`<span title=${vm.saveStatusTitle} style="font-size:11.5px;color:${vm.saveStatusColor};white-space:nowrap;padding-left:2px;">${vm.saveStatusLabel}</span>` : null}
        <div style="display:flex;gap:6px;">
          <button onClick=${vm.undo} disabled=${vm.undoDisabled} title="Undo (Ctrl+Z)" style="width:32px;height:32px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M7 7L3 11l4 4"></path><path d="M3 11h12a6 6 0 0 1 0 12h-2"></path></svg>
          </button>
          <button onClick=${vm.redo} disabled=${vm.redoDisabled} title="Redo (Ctrl+Shift+Z)" style="width:32px;height:32px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M17 7l4 4-4 4"></path><path d="M21 11H9a6 6 0 0 0 0 12h2"></path></svg>
          </button>
        </div>

        <div style="position:relative;">
          <button onClick=${vm.toggleAspectMenu} title="Aspect ratio" style="display:flex;align-items:center;gap:6px;padding:7px 14px;font-size:12px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="5" width="18" height="14" rx="2"></rect></svg>
            ${vm.currentAspectLabel}
            <svg viewBox="0 0 24 24" width="11" height="11" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"></path></svg>
          </button>
          ${vm.showAspectMenu ? html`
            <div onMouseDown=${vm.stopPropagation} style="position:absolute;top:calc(100% + 8px);left:0;background:var(--panel);border-radius:14px;box-shadow:0 8px 24px rgba(46,43,37,0.28);padding:6px;min-width:190px;max-height:300px;overflow-y:auto;z-index:60;display:flex;flex-direction:column;gap:2px;">
              ${vm.aspectOptions.map(opt => html`
                <button key=${opt.key} onClick=${opt.onClick} style="display:flex;align-items:center;gap:8px;padding:8px 10px;border:none;border-radius:9px;background:${opt.active ? 'var(--accent)' : 'transparent'};cursor:pointer;color:${opt.active ? '#f5ead8' : 'var(--text)'};font-size:13px;">
                  <span style="flex:1;text-align:left;">${opt.label}</span>
                  ${opt.active ? html`<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4 12l5 5L20 6"></path></svg>` : null}
                </button>
              `)}
            </div>
          ` : null}
        </div>

        <div style="flex:1;"></div>
        <div style="position:relative;">
          <button onClick=${vm.toggleThemeMenu} title="Theme" style="display:flex;align-items:center;gap:6px;padding:7px 14px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="15" height="15"><circle cx="12" cy="12" r="9" fill="none" stroke="currentColor" stroke-width="2"></circle><path d="M12 3a9 9 0 000 18V3z" fill="currentColor"></path></svg>
            Theme
          </button>
          ${vm.showThemeMenu ? html`
            <div onMouseDown=${vm.stopPropagation} style="position:absolute;top:calc(100% + 8px);right:0;background:var(--panel);border-radius:14px;box-shadow:0 8px 24px rgba(46,43,37,0.28);padding:6px;min-width:210px;max-height:300px;overflow-y:auto;z-index:60;display:flex;flex-direction:column;gap:2px;">
              ${vm.themeOptions.map(opt => html`
                <div key=${opt.key} style="display:flex;align-items:center;gap:2px;border-radius:9px;background:${opt.rowBg};">
                  <button onClick=${opt.onClick} style="flex:1;display:flex;align-items:center;gap:8px;padding:8px 6px 8px 10px;border:none;background:transparent;cursor:pointer;color:var(--text);font-size:13px;min-width:0;">
                    <span style="width:16px;height:16px;border-radius:999px;background:${opt.swatchBg};border:2px solid ${opt.swatchAccent};flex:none;"></span>
                    <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${opt.label}</span>
                    ${opt.active ? html`<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" style="margin-left:auto;flex:none;"><path d="M4 12l5 5L20 6"></path></svg>` : null}
                  </button>
                  <button onClick=${opt.onSetDefaultClick} title=${opt.defaultTitle} style="flex:none;width:26px;height:26px;margin-right:${opt.isCustom ? '0' : '2px'};border:none;background:transparent;cursor:pointer;display:flex;align-items:center;justify-content:center;color:${opt.isDefault ? 'var(--accent)' : 'rgba(var(--ink-rgb),0.35)'};">
                    <svg viewBox="0 0 24 24" width="14" height="14" fill=${opt.isDefault ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="2"><path d="M12 2l2.9 6.26L21.8 9l-5.4 4.73L17.8 21 12 17.3 6.2 21l1.4-7.27L2.2 9l6.9-.74L12 2z"></path></svg>
                  </button>
                  ${opt.isCustom ? html`
                    <button onClick=${opt.onEditClick} title="Edit this custom theme" style="flex:none;width:24px;height:24px;border:none;background:transparent;cursor:pointer;display:flex;align-items:center;justify-content:center;color:rgba(var(--ink-rgb),0.4);">
                      <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"></path><path d="M16.5 3.5a2.12 2.12 0 013 3L7 19l-4 1 1-4L16.5 3.5z"></path></svg>
                    </button>
                    <button onClick=${opt.onDeleteClick} title="Delete this custom theme" style="flex:none;width:24px;height:24px;margin-right:2px;border:none;background:transparent;cursor:pointer;display:flex;align-items:center;justify-content:center;color:rgba(var(--ink-rgb),0.4);">
                      <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"></path><path d="M8 6V4a2 2 0 012-2h4a2 2 0 012 2v2"></path><path d="M19 6l-1 14a2 2 0 01-2 2H8a2 2 0 01-2-2L5 6"></path></svg>
                    </button>
                  ` : null}
                </div>
              `)}
              <div style="height:1px;background:rgba(var(--ink-rgb),0.12);margin:4px 6px;"></div>
              <button onClick=${vm.toggleTrackColorTint} style="display:flex;align-items:center;gap:8px;padding:8px 10px;border:none;border-radius:9px;background:transparent;cursor:pointer;color:var(--text);font-size:12.5px;text-align:left;">
                <span style="flex:none;width:30px;height:17px;border-radius:999px;background:${vm.trackColorTint ? 'var(--accent)' : 'rgba(var(--ink-rgb),0.2)'};position:relative;transition:background 0.15s;">
                  <span style="position:absolute;top:2px;left:${vm.trackColorTint ? '15px' : '2px'};width:13px;height:13px;border-radius:999px;background:#fff;transition:left 0.15s;"></span>
                </span>
                <span>Color-code tracks in the track list</span>
              </button>
              ${!vm.themeEditor ? html`
                <button onClick=${vm.onOpenCreateThemeClick} style="display:flex;align-items:center;gap:8px;padding:8px 10px;border:none;border-radius:9px;background:transparent;cursor:pointer;color:var(--text);font-size:12.5px;text-align:left;">
                  <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"></path><path d="M5 12h14"></path></svg>
                  <span>Create custom theme</span>
                </button>
              ` : html`
                <div onMouseDown=${vm.stopPropagation} style="padding:8px 10px 4px;display:flex;flex-direction:column;gap:8px;">
                  <div style="font-size:11px;letter-spacing:0.06em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">${vm.themeEditor.isEditing ? 'Edit theme' : 'New theme'}</div>
                  <input value=${vm.themeEditor.name} onInput=${vm.themeEditor.onNameInput} maxlength="60" placeholder="Theme name" style="width:100%;box-sizing:border-box;padding:6px 9px;font-size:12.5px;font-family:inherit;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:8px;background:var(--panel2);color:var(--text);outline:none;" />
                  <div style="display:flex;flex-wrap:wrap;gap:6px;">
                    ${vm.themeEditor.hueSwatches.map(hs => html`
                      <button key=${hs.hue} onClick=${hs.onClick} title=${hs.label} style="width:22px;height:22px;border-radius:999px;background:${hs.swatchColor};border:2px solid ${hs.active ? 'var(--text)' : 'transparent'};cursor:pointer;padding:0;"></button>
                    `)}
                  </div>
                  <input type="range" min="0" max="359" value=${vm.themeEditor.hue} onInput=${vm.themeEditor.onHueSlider} style="width:100%;" />
                  <div style="display:flex;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:999px;overflow:hidden;">
                    <button title="Light base" onClick=${vm.themeEditor.onLightClick} style="flex:1;padding:5px 4px;font-size:11px;border:none;cursor:pointer;background:${vm.themeEditor.lightActive ? 'var(--accent)' : 'transparent'};color:${vm.themeEditor.lightActive ? '#f5ead8' : 'var(--text)'};">Light</button>
                    <button title="Dark base" onClick=${vm.themeEditor.onDarkClick} style="flex:1;padding:5px 4px;font-size:11px;border:none;cursor:pointer;background:${vm.themeEditor.darkActive ? 'var(--accent)' : 'transparent'};color:${vm.themeEditor.darkActive ? '#f5ead8' : 'var(--text)'};">Dark</button>
                  </div>
                  <div style="display:flex;align-items:center;gap:6px;padding:8px;border-radius:9px;background:${vm.themeEditor.previewBg};">
                    <span style="width:14px;height:14px;border-radius:999px;background:${vm.themeEditor.previewPanel};flex:none;"></span>
                    <span style="width:14px;height:14px;border-radius:999px;background:${vm.themeEditor.previewAccent};flex:none;"></span>
                    <span style="font-size:11px;color:${vm.themeEditor.previewAccent};">Preview</span>
                  </div>
                  <div style="display:flex;gap:6px;">
                    <button title="Cancel custom theme edits" onClick=${vm.themeEditor.onCancel} style="flex:1;padding:7px;font-size:12px;border-radius:8px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">Cancel</button>
                    <button title="Save custom theme" onClick=${vm.themeEditor.onSave} style="flex:1;padding:7px;font-size:12px;border-radius:8px;border:none;background:var(--accent);cursor:pointer;color:#f5ead8;">Save</button>
                  </div>
                </div>
              `}
            </div>
          ` : null}
        </div>
        <button onClick=${vm.toggleHelp} title="Keyboard shortcuts (?)" style="padding:7px 14px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">Shortcuts</button>
        <button onClick=${vm.triggerFileInput} style="display:flex;align-items:center;gap:6px;padding:7px 16px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
          <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 16V4"></path><path d="M6 9l6-6 6 6"></path><path d="M4 20h16"></path></svg>
          Import media
        </button>
        <button onClick=${vm.openExport} style="padding:8px 18px;font-size:13px;font-family:'Caprasimo',system-ui,sans-serif;border-radius:999px;border:none;background:var(--accent);color:#f5ead8;cursor:pointer;">Export</button>
      </div>
    `;
  }

  renderSidebar(vm) {
    return html`
      <div onDrop=${vm.handleSidebarDrop} onDragOver=${vm.handleSidebarDragOver} style="width:250px;flex:none;background:var(--panel2);border-right:1px solid rgba(var(--ink-rgb),0.14);padding:14px;overflow-y:auto;display:flex;flex-direction:column;gap:10px;">
        <div style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Media</div>
        ${vm.noMedia ? html`
          <div style="border:2px dashed rgba(var(--ink-rgb),0.22);border-radius:16px;padding:22px 14px;text-align:center;font-size:13px;color:rgba(var(--ink-rgb),0.6);">
            Drop video, audio or image files here, or use Import media above.
          </div>
        ` : null}
        <button onClick=${vm.triggerFileInput} style="display:flex;align-items:center;justify-content:center;gap:6px;padding:9px 16px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
          <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 16V4"></path><path d="M6 9l6-6 6 6"></path><path d="M4 20h16"></path></svg>
          Import media
        </button>
        ${vm.media.map(m => html`
          <div key=${m.id} draggable="true" onDragStart=${m.onDragStart} onClick=${m.onClick} title="Click to add to timeline, or drag onto a track" style="position:relative;border-radius:14px;background:var(--panel);padding:8px;cursor:grab;box-shadow:0 1px 2px rgba(46,43,37,0.14);">
            <button onMouseDown=${m.onRemoveMouseDown} draggable="false" title="Remove from project" style="position:absolute;top:14px;right:14px;z-index:2;width:22px;height:22px;padding:0;border:none;border-radius:999px;background:rgba(46,43,37,0.6);color:#f5ead8;display:flex;align-items:center;justify-content:center;cursor:pointer;">
              <svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><path d="M18 6L6 18"></path><path d="M6 6l12 12"></path></svg>
            </button>
            ${m.hasThumb ? html`<div style="width:100%;height:84px;border-radius:10px;background-image:url(${m.thumb});background-size:cover;background-position:center;background-color:#2e2b25;"></div>` : null}
            ${m.noThumb ? html`
              <div style="width:100%;height:84px;border-radius:10px;background:${m.placeholderBg};display:flex;align-items:center;justify-content:center;color:${m.placeholderFg};">
                ${m.isAudio ? html`<svg viewBox="0 0 24 24" width="26" height="26" fill="none" stroke="currentColor" stroke-width="2"><circle cx="7" cy="17" r="3"></circle><path d="M10 17V5l9-2v12"></path><circle cx="16" cy="15" r="3"></circle></svg>` : null}
                ${m.isVideo ? html`<svg viewBox="0 0 24 24" width="26" height="26" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="6" width="14" height="12" rx="2"></rect><path d="M17 10l4-3v10l-4-3"></path></svg>` : null}
              </div>
            ` : null}
            <div style="display:flex;justify-content:space-between;align-items:center;margin-top:6px;">
              <span style="font-size:12px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:140px;">${m.name}</span>
              <span style="font-size:10px;color:rgba(var(--ink-rgb),0.55);">${m.durationLabel}</span>
            </div>
          </div>
        `)}

        <div style="height:1px;background:rgba(var(--ink-rgb),0.12);margin:6px 0;"></div>
        <div style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Text</div>
        <button onClick=${vm.addTextClip} style="display:flex;align-items:center;justify-content:center;gap:6px;padding:9px 16px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
          <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M4 5h16"></path><path d="M12 5v14"></path></svg>
          Add text
        </button>

        <div style="height:1px;background:rgba(var(--ink-rgb),0.12);margin:6px 0;"></div>
        <div style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Captions</div>
        <button onClick=${vm.importCaptions} style="display:flex;align-items:center;justify-content:center;gap:6px;padding:9px 16px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
          <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 16V4"></path><path d="M6 9l6-6 6 6"></path><path d="M4 20h16"></path></svg>
          Import captions…
        </button>
        <div style="border:1px dashed rgba(var(--ink-rgb),0.22);border-radius:10px;padding:9px 11px;font-size:11px;line-height:1.55;color:rgba(var(--ink-rgb),0.65);">
          Accepts <strong>.srt</strong> or <strong>.vtt</strong> files - the standard subtitle formats most captioning tools, transcription services, and video platforms export. Each line becomes its own timed text clip on a new "Captions" track.
          <div style="margin-top:7px;padding:7px 8px;border-radius:7px;background:rgba(var(--ink-rgb),0.06);white-space:pre-wrap;font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:10px;line-height:1.5;color:rgba(var(--ink-rgb),0.75);">1
00:00:01,000 --> 00:00:04,000
Your caption text here

2
00:00:04,500 --> 00:00:07,200
And the next line</div>
        </div>
      </div>
    `;
  }

  // Left side panel: a text clip gets its own content/style editor here
  // instead of the color-Filters panel below (there wasn't room for both,
  // and "adjust the text" is clearly the more useful default for a clip
  // that's mostly transparent background) - Fade (and, for non-text clips,
  // Transition) still show on the right, see renderFadePanel.
  renderTextPanel(vm) {
    const sc = vm.selectedClip;
    const tx = sc.text;
    const pillRow = (options) => html`
      <div style="display:flex;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:999px;overflow:hidden;">
        ${options.map(opt => html`<button key=${opt.key} onClick=${opt.onClick} style="flex:1;padding:6px 4px;font-size:11px;border:none;cursor:pointer;background:${opt.active ? 'var(--accent)' : 'transparent'};color:${opt.active ? '#f5ead8' : 'var(--text)'};">${opt.label || opt.key}</button>`)}
      </div>
    `;
    return html`
      <div onMouseDown=${vm.stopPropagation} style="width:232px;flex:none;background:var(--panel);border-right:1px solid rgba(var(--ink-rgb),0.14);overflow-y:auto;padding:14px;display:flex;flex-direction:column;gap:10px;">
        <div style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Text</div>

        <textarea value=${tx.content} onInput=${sc.onContentChange} maxlength="500" rows="3" placeholder="Text" style="width:100%;box-sizing:border-box;resize:vertical;padding:8px 10px;font-size:13px;font-family:inherit;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:10px;background:var(--panel2);color:var(--text);outline:none;"></textarea>

        <div>
          <div style="font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:4px;">Font</div>
          <select value=${tx.fontId} onChange=${sc.onFontChange} style="width:100%;box-sizing:border-box;padding:7px 8px;font-size:12.5px;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:9px;background:var(--panel2);color:var(--text);">
            ${sc.fontOptions.map(o => html`<option key=${o.key} value=${o.key}>${o.label}</option>`)}
          </select>
        </div>
        <button onClick=${sc.importFont} style="align-self:flex-start;padding:6px 12px;font-size:11.5px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">Import font…</button>
        ${sc.customFonts.length ? html`
          <div style="display:flex;flex-direction:column;gap:2px;">
            ${sc.customFonts.map(f => html`
              <div key=${f.id} style="display:flex;align-items:center;justify-content:space-between;gap:6px;font-size:11px;color:rgba(var(--ink-rgb),0.6);">
                <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${f.name}</span>
                <button onMouseDown=${f.onRemove} title="Remove this font" style="flex:none;width:18px;height:18px;border:none;background:transparent;cursor:pointer;color:rgba(var(--ink-rgb),0.5);display:flex;align-items:center;justify-content:center;">
                  <svg viewBox="0 0 24 24" width="10" height="10" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"><path d="M18 6L6 18"></path><path d="M6 6l12 12"></path></svg>
                </button>
              </div>
            `)}
          </div>
        ` : null}

        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Size</span><span>${Math.round(tx.fontSize * 10) / 10}%</span></div>
          <input type="range" min="1" max="40" step="0.5" value=${tx.fontSize} onInput=${sc.onFontSizeChange} style="width:100%;" />
        </div>

        <div style="display:flex;align-items:center;gap:8px;">
          <input type="color" value=${tx.color} onInput=${sc.onColorChange} title="Text color" style="width:32px;height:28px;padding:0;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:7px;background:transparent;cursor:pointer;" />
          <button onClick=${sc.onToggleBold} title="Bold" style="width:30px;height:28px;border-radius:8px;border:1px solid rgba(var(--ink-rgb),0.16);background:${tx.bold ? 'var(--accent)' : 'transparent'};color:${tx.bold ? '#f5ead8' : 'var(--text)'};font-weight:700;cursor:pointer;">B</button>
          <button onClick=${sc.onToggleItalic} title="Italic" style="width:30px;height:28px;border-radius:8px;border:1px solid rgba(var(--ink-rgb),0.16);background:${tx.italic ? 'var(--accent)' : 'transparent'};color:${tx.italic ? '#f5ead8' : 'var(--text)'};font-style:italic;cursor:pointer;">I</button>
        </div>

        <div>
          <div style="font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:4px;">Align</div>
          ${pillRow(sc.alignOptions.map(o => ({ ...o, label: o.key[0].toUpperCase() + o.key.slice(1) })))}
        </div>
        <div>
          <div style="font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:4px;">Position</div>
          ${pillRow(sc.anchorOptions)}
        </div>

        <label style="display:flex;align-items:center;justify-content:space-between;gap:8px;cursor:pointer;margin-top:2px;" onClick=${sc.onToggleBg}>
          <span style="font-size:11.5px;color:rgba(var(--ink-rgb),0.75);">Background box</span>
          <span style="flex:none;width:30px;height:17px;border-radius:999px;background:${tx.bg ? 'var(--accent)' : 'rgba(var(--ink-rgb),0.2)'};position:relative;">
            <span style="position:absolute;top:2px;left:${tx.bg ? '15px' : '2px'};width:13px;height:13px;border-radius:999px;background:#fff;"></span>
          </span>
        </label>
        ${tx.bg ? html`
          <div style="display:flex;align-items:center;gap:8px;">
            <input type="color" value=${tx.bgColor} onInput=${sc.onBgColorChange} title="Background color" style="width:32px;height:28px;padding:0;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:7px;background:transparent;cursor:pointer;" />
            <input type="range" min="0" max="100" value=${tx.bgOpacity} onInput=${sc.onBgOpacityChange} style="flex:1;" />
            <span style="font-size:11px;color:rgba(var(--ink-rgb),0.55);min-width:30px;">${Math.round(tx.bgOpacity)}%</span>
          </div>
        ` : null}

        <div style="display:flex;flex-direction:column;gap:10px;padding-top:8px;margin-top:2px;border-top:1px solid rgba(var(--ink-rgb),0.14);">
          <div style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Animate</div>
          ${sc.animateRows.map(row => html`
            <div key=${row.key} style="display:flex;flex-direction:column;gap:4px;">
              <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;">
                <label style="display:flex;align-items:center;gap:6px;cursor:pointer;" onClick=${row.onToggle} title=${'Keyframe ' + row.label}>
                  <span style="flex:none;width:26px;height:15px;border-radius:999px;background:${row.enabled ? 'var(--accent)' : 'rgba(var(--ink-rgb),0.2)'};position:relative;">
                    <span style="position:absolute;top:2px;left:${row.enabled ? '13px' : '2px'};width:11px;height:11px;border-radius:999px;background:#fff;"></span>
                  </span>
                  <span style="font-size:11.5px;color:rgba(var(--ink-rgb),0.75);">${row.label}</span>
                </label>
                <span style="font-size:10.5px;color:rgba(var(--ink-rgb),0.5);">${row.valueLabel}</span>
              </div>
              <input type="range" min=${row.min} max=${row.max} step=${row.step} value=${row.value} onInput=${row.onValueChange} title=${row.enabled ? ('Sets a ' + row.label + ' keyframe at the current playhead') : row.label} style="width:100%;" />
              ${row.enabled ? html`
                <div style="position:relative;height:18px;border-radius:6px;background:var(--panel2);border:1px solid rgba(var(--ink-rgb),0.14);">
                  <div style="position:absolute;top:0;bottom:0;width:1px;background:var(--accent);left:${row.playheadPct}%;pointer-events:none;"></div>
                  ${row.markers.map(m => html`
                    <button key=${m.key} onMouseDown=${(e) => { e.stopPropagation(); e.preventDefault(); m.onClick(); }} title=${row.label + ' keyframe at ' + m.t.toFixed(2) + 's'} style="position:absolute;top:50%;left:${m.leftPct}%;width:9px;height:9px;transform:translate(-50%,-50%) rotate(45deg);background:var(--accent);border:1px solid #fff;border-radius:2px;cursor:pointer;padding:0;"></button>
                  `)}
                </div>
                <button onMouseDown=${(e) => { e.stopPropagation(); e.preventDefault(); row.onDeleteNearest(); }} title=${'Delete nearest ' + row.label + ' keyframe'} style="align-self:flex-start;font-size:10px;padding:2px 8px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;color:rgba(var(--ink-rgb),0.6);cursor:pointer;">Delete keyframe</button>
              ` : null}
            </div>
          `)}
        </div>
      </div>
    `;
  }

  renderFiltersOrTextPanel(vm) {
    return vm.selectedClip.isText ? this.renderTextPanel(vm) : this.renderFiltersPanel(vm);
  }

  renderFiltersPanel(vm) {
    const sc = vm.selectedClip;
    return html`
      <div onMouseDown=${vm.stopPropagation} style="width:232px;flex:none;background:var(--panel);border-right:1px solid rgba(var(--ink-rgb),0.14);overflow-y:auto;padding:14px;display:flex;flex-direction:column;gap:10px;">
        <div style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Filters</div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Brightness</span><span>${Math.round(sc.brightness)}%</span></div>
          <input type="range" min="0" max="200" value=${sc.brightness} onInput=${sc.onBrightnessChange} style="width:100%;" />
        </div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Contrast</span><span>${Math.round(sc.contrast)}%</span></div>
          <input type="range" min="0" max="200" value=${sc.contrast} onInput=${sc.onContrastChange} style="width:100%;" />
        </div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Saturation</span><span>${Math.round(sc.saturation)}%</span></div>
          <input type="range" min="0" max="200" value=${sc.saturation} onInput=${sc.onSaturationChange} style="width:100%;" />
        </div>
        <div style="height:1px;background:rgba(var(--ink-rgb),0.12);"></div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Blur</span><span>${Math.round(sc.blur)}</span></div>
          <input type="range" min="0" max="20" value=${sc.blur} onInput=${sc.onBlurChange} style="width:100%;" />
        </div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Grayscale</span><span>${Math.round(sc.grayscale)}%</span></div>
          <input type="range" min="0" max="100" value=${sc.grayscale} onInput=${sc.onGrayscaleChange} style="width:100%;" />
        </div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Sepia</span><span>${Math.round(sc.sepia)}%</span></div>
          <input type="range" min="0" max="100" value=${sc.sepia} onInput=${sc.onSepiaChange} style="width:100%;" />
        </div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Vignette</span><span>${Math.round(sc.vignette)}%</span></div>
          <input type="range" min="0" max="100" value=${sc.vignette} onInput=${sc.onVignetteChange} style="width:100%;" />
        </div>
        <button onClick=${sc.resetFilters} disabled=${!sc.filtersActive} style="align-self:flex-start;padding:4px 10px;font-size:11px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">Reset filters</button>

        ${sc.isChromaKeyable ? html`
          <div style="height:1px;background:rgba(var(--ink-rgb),0.12);"></div>
          <button onClick=${sc.onToggleChromaKey} style="display:flex;align-items:center;gap:8px;padding:2px 0;border:none;background:transparent;cursor:pointer;color:var(--text);text-align:left;">
            <span style="flex:none;width:30px;height:17px;border-radius:999px;background:${sc.chromaKeyEnabled ? 'var(--accent)' : 'rgba(var(--ink-rgb),0.2)'};position:relative;transition:background 0.15s;">
              <span style="position:absolute;top:2px;left:${sc.chromaKeyEnabled ? '15px' : '2px'};width:13px;height:13px;border-radius:999px;background:#fff;transition:left 0.15s;"></span>
            </span>
            <span style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Remove background</span>
          </button>
          ${sc.chromaKeyEnabled ? html`
            <div style="display:flex;align-items:center;gap:8px;">
              <input type="color" value=${sc.chromaKeyColor} onInput=${sc.onChromaKeyColorChange} title="Key color to remove" style="width:30px;height:24px;padding:0;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:6px;background:none;cursor:pointer;" />
              <span style="font-size:10.5px;color:rgba(var(--ink-rgb),0.5);">Pick the green/blue screen color</span>
            </div>
            <div>
              <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Sensitivity</span><span>${Math.round(sc.chromaKeySimilarity)}%</span></div>
              <input type="range" min="1" max="100" value=${sc.chromaKeySimilarity} onInput=${sc.onChromaKeySimilarityChange} style="width:100%;" />
            </div>
            <div>
              <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Edge softness</span><span>${Math.round(sc.chromaKeyBlend)}%</span></div>
              <input type="range" min="0" max="100" value=${sc.chromaKeyBlend} onInput=${sc.onChromaKeyBlendChange} style="width:100%;" />
            </div>
            <div style="font-size:10.5px;color:rgba(var(--ink-rgb),0.5);line-height:1.5;">Runs fully offline through the bundled ffmpeg - nothing leaves your computer. This is a color key, not AI background removal - it works best on footage shot against a solid, evenly-lit single color (a real green/blue screen); it won't cleanly separate a person from a busy or varied background.</div>
          ` : null}
        ` : null}
      </div>
    `;
  }

  renderFadePanel(vm) {
    const sc = vm.selectedClip;
    return html`
      <div onMouseDown=${vm.stopPropagation} style="width:232px;flex:none;background:var(--panel);border-left:1px solid rgba(var(--ink-rgb),0.14);overflow-y:auto;padding:14px;display:flex;flex-direction:column;gap:12px;">
        <div style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Fade</div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Fade in</span><span>${sc.fadeInLabel}</span></div>
          <input type="range" min="0" max=${sc.fadeMax} step="0.05" value=${sc.fadeIn} onInput=${sc.onFadeInChange} style="width:100%;" />
        </div>
        <div>
          <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Fade out</span><span>${sc.fadeOutLabel}</span></div>
          <input type="range" min="0" max=${sc.fadeMax} step="0.05" value=${sc.fadeOut} onInput=${sc.onFadeOutChange} style="width:100%;" />
        </div>
        <div style="font-size:10.5px;color:rgba(var(--ink-rgb),0.5);line-height:1.5;">Fades to the background color at the start/end of this clip.</div>

        <div style="height:1px;background:rgba(var(--ink-rgb),0.12);margin:2px 0;"></div>

        <div style="font-size:11px;letter-spacing:0.08em;text-transform:uppercase;color:rgba(var(--ink-rgb),0.55);">Transition</div>
        ${!sc.transitionAvailable ? html`
          <div style="font-size:11.5px;color:rgba(var(--ink-rgb),0.6);line-height:1.5;">${sc.transitionUnavailableHint}</div>
        ` : html`
          <div style="display:grid;grid-template-columns:1fr 1fr;gap:6px;">
            ${sc.transitionOptions.map(opt => html`
              <button key=${opt.key} onClick=${opt.onClick} onMouseEnter=${opt.onMouseEnter} onMouseLeave=${opt.onMouseLeave} title=${opt.label} style="display:flex;flex-direction:column;gap:5px;padding:6px;font-size:10.5px;font-weight:600;border-radius:10px;border:1.5px solid ${opt.active ? 'var(--accent)' : 'rgba(var(--ink-rgb),0.16)'};cursor:pointer;background:${opt.active ? 'rgba(var(--ink-rgb),0.06)' : 'transparent'};color:var(--text);">
                <canvas ref=${opt.previewRef} width="84" height="40" style="width:100%;height:32px;border-radius:6px;display:block;background:rgba(var(--ink-rgb),0.08);"></canvas>
                <span style="text-align:center;">${opt.label}</span>
              </button>
            `)}
          </div>
          ${sc.transitionActive ? html`
            <div>
              <div style="display:flex;justify-content:space-between;font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:3px;"><span>Duration</span><span>${sc.transitionDurationLabel}</span></div>
              <input type="range" min="0.1" max=${sc.transitionMax} step="0.05" value=${sc.transitionDuration} onInput=${sc.onTransitionDurationChange} style="width:100%;" />
            </div>
            <div style="font-size:10.5px;color:rgba(var(--ink-rgb),0.5);line-height:1.5;">Blends with the clip right before this one \u2014 they'll overlap by the duration above.</div>
          ` : null}
        `}
      </div>
    `;
  }

  renderStage(vm) {
    return html`
      <div style="flex:1;display:flex;flex-direction:column;min-width:0;">
        <div style="flex:1;display:flex;flex-direction:row;background:#2e2b25;position:relative;min-height:0;">
          ${vm.showSidePanels ? this.renderFiltersOrTextPanel(vm) : null}
          <div style="flex:1;display:flex;align-items:center;justify-content:center;position:relative;min-width:0;">
            <canvas ref=${vm.setPreviewCanvas} width=${vm.previewW} height=${vm.previewH} style="max-width:92%;max-height:92%;width:auto;height:auto;border-radius:10px;box-shadow:0 8px 24px rgba(0,0,0,0.35);"></canvas>
            ${vm.previewTextBox ? html`
              <div onMouseDown=${vm.previewTextBox.onMoveMouseDown} title="Drag to move the text" style="position:absolute;left:${vm.previewTextBox.left}px;top:${vm.previewTextBox.top}px;width:${vm.previewTextBox.width}px;height:${vm.previewTextBox.height}px;box-sizing:border-box;border:1.5px dashed var(--accent);border-radius:4px;background:rgba(198,113,57,0.10);cursor:move;">
                <div onMouseDown=${vm.previewTextBox.onResizeMouseDown} title="Drag to resize the text" style="position:absolute;right:-7px;bottom:-7px;width:14px;height:14px;border-radius:4px;background:var(--accent);border:2px solid #fff;box-shadow:0 1px 3px rgba(0,0,0,0.4);cursor:nwse-resize;"></div>
              </div>
            ` : null}
            ${vm.showEmptyStageHint ? html`<div style="position:absolute;color:rgba(245,234,216,0.7);font-size:14px;pointer-events:none;">Import media and add it to a track to start editing</div>` : null}
          </div>
          ${vm.showSidePanels ? this.renderFadePanel(vm) : null}
        </div>

        <div style="flex:none;display:flex;align-items:center;justify-content:center;gap:8px;padding:10px 16px;background:var(--panel);border-top:1px solid rgba(var(--ink-rgb),0.1);">
          <button onClick=${vm.skipBack5} title="Back 5 seconds (Ctrl+Left)" style="min-width:40px;height:30px;padding:0 10px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;gap:2px;cursor:pointer;color:var(--text);font-size:11px;font-weight:600;">
            <svg viewBox="0 0 24 24" width="13" height="13"><path d="M11 5l-7 7 7 7V5z" fill="currentColor"></path><path d="M20 5l-7 7 7 7V5z" fill="currentColor"></path></svg>5s
          </button>
          <button onClick=${vm.skipBack1} title="Back 1 second (Shift+Left)" style="min-width:40px;height:30px;padding:0 10px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;gap:2px;cursor:pointer;color:var(--text);font-size:11px;font-weight:600;">
            <svg viewBox="0 0 24 24" width="13" height="13"><path d="M16 5l-7 7 7 7V5z" fill="currentColor"></path></svg>1s
          </button>
          <button onClick=${vm.stepPrev} title="Previous frame (Left arrow)" style="width:34px;height:34px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="16" height="16"><rect x="5" y="5" width="2" height="14" fill="currentColor"></rect><path d="M19 5l-10 7 10 7V5z" fill="currentColor"></path></svg>
          </button>
          <button onClick=${vm.togglePlay} title="Play / Pause (Space)" style="width:44px;height:44px;border-radius:999px;border:none;background:var(--accent);color:#f5ead8;display:flex;align-items:center;justify-content:center;cursor:pointer;">
            ${vm.isPlaying ? html`<svg viewBox="0 0 24 24" width="18" height="18"><rect x="6" y="5" width="4" height="14" fill="currentColor"></rect><rect x="14" y="5" width="4" height="14" fill="currentColor"></rect></svg>` : null}
            ${vm.isPaused ? html`<svg viewBox="0 0 24 24" width="18" height="18"><path d="M7 5l12 7-12 7V5z" fill="currentColor"></path></svg>` : null}
          </button>
          <button onClick=${vm.stepNext} title="Next frame (Right arrow)" style="width:34px;height:34px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="16" height="16"><rect x="17" y="5" width="2" height="14" fill="currentColor"></rect><path d="M5 5l10 7-10 7V5z" fill="currentColor"></path></svg>
          </button>
          <button onClick=${vm.skipFwd1} title="Forward 1 second (Shift+Right)" style="min-width:40px;height:30px;padding:0 10px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;gap:2px;cursor:pointer;color:var(--text);font-size:11px;font-weight:600;">
            1s<svg viewBox="0 0 24 24" width="13" height="13"><path d="M8 5l7 7-7 7V5z" fill="currentColor"></path></svg>
          </button>
          <button onClick=${vm.skipFwd5} title="Forward 5 seconds (Ctrl+Right)" style="min-width:40px;height:30px;padding:0 10px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;gap:2px;cursor:pointer;color:var(--text);font-size:11px;font-weight:600;">
            5s<svg viewBox="0 0 24 24" width="13" height="13"><path d="M4 5l7 7-7 7V5z" fill="currentColor"></path><path d="M13 5l7 7-7 7V5z" fill="currentColor"></path></svg>
          </button>
          <div style="font-size:12px;font-variant-numeric:tabular-nums;color:rgba(var(--ink-rgb),0.7);min-width:120px;margin-left:8px;">${vm.timeDisplay}</div>
        </div>

        ${this.renderTimelinePanel(vm)}
      </div>
    `;
  }

  renderTimelinePanel(vm) {
    return html`
      <div style="flex:none;height:262px;display:flex;flex-direction:column;background:var(--panel);border-top:1px solid rgba(var(--ink-rgb),0.14);">
        <div style="flex:none;height:44px;display:flex;align-items:center;gap:8px;padding:0 12px;border-bottom:1px solid rgba(var(--ink-rgb),0.1);overflow-x:auto;overflow-y:hidden;">
          <button onClick=${vm.doSplit} title="Split at playhead (S)" style="display:flex;align-items:center;gap:6px;padding:6px 12px;font-size:12px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2"><circle cx="6" cy="6" r="3"></circle><circle cx="6" cy="18" r="3"></circle><line x1="8.5" y1="8" x2="19" y2="18"></line><line x1="8.5" y1="16" x2="19" y2="6"></line></svg>
            Split
          </button>
          <button onClick=${vm.doDeleteNormal} disabled=${vm.noSelection} title="Delete selected (Del)" style="display:flex;align-items:center;gap:6px;padding:6px 12px;font-size:12px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 7h16"></path><path d="M9 7V4h6v3"></path><path d="M6 7l1 13h10l1-13"></path></svg>
            Delete
          </button>
          <button onClick=${vm.doDeleteRipple} disabled=${vm.noSelection} title="Ripple delete, closes the gap (Shift+Del)" style="display:flex;align-items:center;gap:6px;padding:6px 12px;font-size:12px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 7h16"></path><path d="M9 7V4h6v3"></path><path d="M6 7l1 13h10l1-13"></path></svg>
            Ripple delete
          </button>

          ${vm.multiSelectCount > 1 ? html`
            <div style="display:flex;align-items:center;gap:8px;padding-left:8px;border-left:1px solid rgba(var(--ink-rgb),0.14);margin-left:2px;">
              <span style="font-size:12px;font-weight:600;color:var(--text);">${vm.multiSelectCount} clips selected</span>
              <span style="font-size:11px;color:rgba(var(--ink-rgb),0.55);">Drag to move together · Alt+←/→ to nudge</span>
            </div>
          ` : (vm.hasSelection ? html`
            <div style="display:flex;align-items:center;gap:8px;padding-left:8px;border-left:1px solid rgba(var(--ink-rgb),0.14);margin-left:2px;">
              <span style="font-size:12px;font-weight:600;max-width:110px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${vm.selectedClip.name}</span>
              ${!vm.selectedClip.isText ? html`
                <button onMouseDown=${vm.selectedClip.onToggleMuteMouseDown} style="width:26px;height:26px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;display:flex;align-items:center;justify-content:center;cursor:pointer;color:var(--text);">
                  ${vm.selectedClip.muted ? html`<svg viewBox="0 0 24 24" width="13" height="13" fill="currentColor"><path d="M4 9v6h4l5 4V5L8 9H4z"></path><line x1="16" y1="9" x2="21" y2="14" stroke="currentColor" stroke-width="2"></line><line x1="21" y1="9" x2="16" y2="14" stroke="currentColor" stroke-width="2"></line></svg>` : null}
                  ${vm.selectedClip.unmuted ? html`<svg viewBox="0 0 24 24" width="13" height="13" fill="currentColor"><path d="M4 9v6h4l5 4V5L8 9H4z"></path></svg>` : null}
                </button>
                <input type="range" min="0" max="100" value=${vm.selectedClip.volumePercent} onChange=${vm.selectedClip.onVolumeChange} style="width:80px;" />
                <span style="font-size:11px;color:rgba(var(--ink-rgb),0.55);min-width:30px;">${vm.selectedClip.volumeLabel}</span>
              ` : null}
              ${vm.selectedClip.isSpeedable ? html`
                <select title="Playback speed" value=${vm.selectedClip.speedValue} onChange=${(e) => this.setClipSpeed(parseFloat(e.target.value))} style="height:26px;padding:0 6px;font-size:11px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:var(--panel2);color:var(--text);cursor:pointer;">
                  ${vm.selectedClip.speedOptions.map(opt => html`<option key=${opt.key} value=${opt.key} selected=${opt.active}>${opt.label}</option>`)}
                </select>
              ` : null}
              ${vm.selectedClip.isDenoisable ? html`
                <button onClick=${vm.selectedClip.onToggleDenoise} title="Remove background noise (applied on export, not previewed live)" style="display:flex;align-items:center;gap:5px;height:26px;padding:0 10px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:${vm.selectedClip.denoiseEnabled ? 'var(--accent)' : 'transparent'};cursor:pointer;color:${vm.selectedClip.denoiseEnabled ? '#f5ead8' : 'var(--text)'};font-size:11px;font-weight:600;">
                  <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 10v4h4l5 5V5L6 10H2z"></path><path d="M17 8a5 5 0 010 8"></path><line x1="21" y1="5" x2="15" y2="19" stroke="currentColor" stroke-width="1.6"></line></svg>
                  Denoise
                </button>
                ${vm.selectedClip.denoiseEnabled ? html`
                  <input type="range" min="0" max="100" title="Noise removal strength" value=${vm.selectedClip.denoiseStrength} onChange=${vm.selectedClip.onDenoiseStrengthChange} style="width:60px;" />
                ` : null}
              ` : null}
              ${vm.selectedClip.isVisual ? html`
                <button onClick=${vm.selectedClip.toggleAdjustMenu} title="Adjustments: filters, fade, and transitions" style="display:flex;align-items:center;gap:5px;height:26px;padding:0 10px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:${vm.showSidePanels ? 'var(--accent)' : (vm.selectedClip.filtersActive || vm.selectedClip.fadeInActive || vm.selectedClip.fadeOutActive || vm.selectedClip.transitionActive ? 'rgba(198,113,57,0.14)' : 'transparent')};cursor:pointer;color:${vm.showSidePanels ? '#f5ead8' : 'var(--text)'};font-size:11px;font-weight:600;">
                  <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="13.5" cy="6.5" r=".5" fill="currentColor"></circle><circle cx="17.5" cy="10.5" r=".5" fill="currentColor"></circle><circle cx="8.5" cy="7.5" r=".5" fill="currentColor"></circle><circle cx="6.5" cy="12.5" r=".5" fill="currentColor"></circle><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"></path></svg>
                  Adjustments
                </button>
              ` : null}
            </div>
          ` : null)}

          <div style="flex:1;"></div>
          <button onClick=${vm.zoomToFit} title="Zoom to fit whole timeline" style="display:flex;align-items:center;gap:5px;height:26px;padding:0 10px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);font-size:11px;font-weight:600;">
            <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3H5a2 2 0 0 0-2 2v3"></path><path d="M16 3h3a2 2 0 0 1 2 2v3"></path><path d="M8 21H5a2 2 0 0 1-2-2v-3"></path><path d="M16 21h3a2 2 0 0 0 2-2v-3"></path></svg>
            Fit
          </button>
          <button onClick=${vm.zoomOut} title="Zoom out (-)" style="width:26px;height:26px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">-</button>
          <span style="font-size:11px;color:rgba(var(--ink-rgb),0.55);min-width:38px;text-align:center;">${vm.zoomPercentLabel}</span>
          <button onClick=${vm.zoomIn} title="Zoom in (+)" style="width:26px;height:26px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;cursor:pointer;color:var(--text);">+</button>
        </div>

        <div ref=${vm.setTracksArea} style="flex:1;display:flex;min-height:0;overflow-y:auto;align-items:flex-start;">
          <div style="width:150px;flex:none;display:flex;flex-direction:column;background:var(--panel2);">
            <div style="height:26px;flex:none;position:sticky;top:0;z-index:6;background:var(--panel2);"></div>
            ${vm.tracksVM.map(track => html`
              <div key=${track.id} style="height:60px;flex:none;display:flex;flex-direction:column;justify-content:center;gap:6px;padding:0 10px;background:${track.headerBg};border-bottom:1px solid rgba(var(--ink-rgb),0.12);border-top:1px solid rgba(var(--ink-rgb),0.12);">
                <span style="font-size:11.5px;font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${track.name}</span>
                <div style="display:flex;align-items:center;gap:4px;">
                  <button onClick=${track.onToggleTrackMute} title=${track.muted ? 'Unmute track' : 'Mute track'} style="width:22px;height:22px;flex:none;border-radius:7px;border:none;background:${track.muted ? 'rgba(198,113,57,0.16)' : 'rgba(var(--ink-rgb),0.06)'};cursor:pointer;color:${track.muteIconColor};display:flex;align-items:center;justify-content:center;">
                    ${track.muted ? html`<svg viewBox="0 0 24 24" width="12" height="12" fill="currentColor"><path d="M4 9v6h4l5 4V5L8 9H4z"></path><line x1="16" y1="9" x2="21" y2="14" stroke="currentColor" stroke-width="2"></line><line x1="21" y1="9" x2="16" y2="14" stroke="currentColor" stroke-width="2"></line></svg>` : null}
                    ${track.unmuted ? html`<svg viewBox="0 0 24 24" width="12" height="12" fill="currentColor"><path d="M4 9v6h4l5 4V5L8 9H4z"></path></svg>` : null}
                  </button>
                  ${track.hasClips ? html`
                    <button onClick=${track.onCloseGaps} title="Close gaps on this track" style="width:22px;height:22px;flex:none;border-radius:7px;border:none;background:rgba(var(--ink-rgb),0.06);cursor:pointer;color:rgba(var(--ink-rgb),0.6);display:flex;align-items:center;justify-content:center;">
                      <svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4v16"></path><path d="M11 8l4 4-4 4"></path><path d="M18 4v16"></path></svg>
                    </button>
                  ` : null}
                  <div style="flex:1;"></div>
                  <button onClick=${track.onRemoveTrack} title="Remove track" style="width:22px;height:22px;flex:none;border-radius:7px;border:none;background:rgba(var(--ink-rgb),0.06);cursor:pointer;color:rgba(var(--ink-rgb),0.5);display:flex;align-items:center;justify-content:center;">
                    <svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h16"></path><path d="M8 6V4h8v2"></path><path d="M6 6l1 14h10l1-14"></path></svg>
                  </button>
                </div>
              </div>
            `)}
          </div>

          <div ref=${vm.setTimelineScroll} style="flex:1;overflow-x:auto;overflow-y:hidden;position:relative;">
            <div ref=${vm.setTimelineContent} style="position:relative;width:${vm.timelineWidth}px;min-height:100%;">
              <div ref=${vm.setRulerEl} onMouseDown=${vm.handleRulerMouseDown} style="height:26px;position:relative;z-index:6;background:var(--panel2);border-bottom:1px solid rgba(var(--ink-rgb),0.12);cursor:pointer;">
                ${vm.ticks.map(tick => html`<div key=${tick.t} style="position:absolute;left:${tick.x}px;top:0;bottom:0;border-left:1px solid rgba(var(--ink-rgb),0.25);padding-left:3px;font-size:10px;color:rgba(var(--ink-rgb),0.75);">${tick.label}</div>`)}
              </div>

              ${vm.tracksVM.map(track => html`
                <div key=${track.id} data-track-id=${track.id} ref=${track.setRef} onDrop=${track.onDrop} onDragOver=${track.onDragOver} onMouseDown=${track.onLaneMouseDown} style="height:60px;position:relative;background:${track.laneBg};border-bottom:1px solid rgba(var(--ink-rgb),0.1);border-top:1px solid rgba(var(--ink-rgb),0.1);">
                  ${track.gaps.map(gap => html`
                    <div key=${gap.key} data-gap-key=${gap.key} class="kf-gap" title="Empty gap — click × to close it" style="position:absolute;top:6px;bottom:6px;left:${gap.left}px;width:${gap.width}px;border-radius:6px;">
                      ${gap.showButton ? html`
                        <button class="kf-gap-btn" onMouseDown=${gap.onRemove} title="Close this gap" style="position:absolute;top:50%;left:50%;transform:translate(-50%,-50%);width:19px;height:19px;border-radius:999px;border:none;background:var(--accent);color:#f5ead8;display:flex;align-items:center;justify-content:center;cursor:pointer;">
                          <svg viewBox="0 0 24 24" width="11" height="11" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"><path d="M18 6L6 18"></path><path d="M6 6l12 12"></path></svg>
                        </button>
                      ` : null}
                    </div>
                  `)}
                  ${track.clips.map(clip => html`
                    <${preact.Fragment} key=${clip.id}>
                      <div data-clip-id=${clip.id} onMouseDown=${clip.onMouseDownMove} onContextMenu=${clip.onContextMenu} style="position:absolute;top:6px;bottom:6px;left:${clip.left}px;width:${clip.width}px;background:${clip.bg};border:2px solid ${clip.borderColor};border-radius:10px;box-shadow:${clip.ringShadow};overflow:hidden;cursor:grab;display:flex;align-items:center;padding:0 18px;">
                        ${clip.hasWaveform ? html`<canvas ref=${clip.setWaveformCanvasRef} style="position:absolute;inset:0;width:100%;height:100%;pointer-events:none;"></canvas>` : null}
                        <span style="position:relative;font-size:11px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;color:${clip.textColor};">${clip.name}</span>
                      </div>
                      <div onMouseDown=${clip.onMouseDownLeft} style="position:absolute;top:6px;bottom:6px;left:${clip.left}px;width:9px;cursor:ew-resize;"></div>
                      <div onMouseDown=${clip.onMouseDownRight} style="position:absolute;top:6px;bottom:6px;left:${clip.rightHandleLeft}px;width:9px;cursor:ew-resize;"></div>
                      ${clip.hasTransition ? html`
                        <div title="Has a transition in from the previous clip" style="position:absolute;top:8px;left:${clip.left + 4}px;width:16px;height:16px;color:var(--accent);pointer-events:none;">
                          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M17 3l4 4-4 4"></path><path d="M21 7H9a5 5 0 0 0 0 10h1"></path></svg>
                        </div>
                      ` : null}
                      ${clip.isText ? html`
                        <div title="Text clip" style="position:absolute;top:6px;left:${clip.left + 4}px;width:14px;height:14px;color:${clip.textColor};opacity:0.75;pointer-events:none;">
                          <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5h16"></path><path d="M12 5v14"></path></svg>
                        </div>
                      ` : null}
                      ${clip.muted ? html`
                        <div onMouseDown=${clip.onToggleMuteMouseDown} style="position:absolute;top:8px;left:${clip.muteIconLeft}px;width:16px;height:16px;cursor:pointer;color:${clip.textColor};">
                          <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><path d="M4 9v6h4l5 4V5L8 9H4z"></path><line x1="16" y1="9" x2="21" y2="14" stroke="currentColor" stroke-width="2"></line><line x1="21" y1="9" x2="16" y2="14" stroke="currentColor" stroke-width="2"></line></svg>
                        </div>
                      ` : null}
                    <//>
                  `)}
                </div>
              `)}

              ${vm.showSnapIndicator ? html`
                <div style="position:absolute;top:0;bottom:0;left:${vm.snapIndicatorX}px;width:0;border-left:1.5px dashed rgba(var(--ink-rgb),0.85);pointer-events:none;z-index:7;box-shadow:0 0 4px 0 rgba(var(--ink-rgb),0.4);"></div>
              ` : null}

              <div style="position:absolute;top:0;bottom:0;left:${vm.playheadX}px;width:2px;background:var(--accent);pointer-events:none;z-index:5;">
                <div style="position:absolute;top:0;left:-6px;width:14px;height:9px;background:var(--accent);border-radius:3px;"></div>
              </div>
            </div>
          </div>
        </div>

        <div style="flex:none;display:flex;">
          <div style="width:150px;flex:none;display:flex;gap:6px;padding:8px 10px;background:var(--panel2);border-top:1px solid rgba(var(--ink-rgb),0.14);">
            <button onClick=${vm.addVideoTrack} disabled=${!vm.canAddVideoTrack} title="Add a video track (${vm.videoTrackCountLabel})" style="flex:1;height:28px;border-radius:8px;border:1px solid rgba(var(--ink-rgb),0.14);background:${vm.canAddVideoTrack ? 'var(--panel)' : 'transparent'};cursor:${vm.canAddVideoTrack ? 'pointer' : 'default'};color:var(--text);font-size:10px;font-weight:600;opacity:${vm.canAddVideoTrack ? 1 : 0.4};display:flex;align-items:center;justify-content:center;gap:3px;">
              <svg viewBox="0 0 24 24" width="11" height="11" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"><path d="M12 5v14"></path><path d="M5 12h14"></path></svg>
              Video
            </button>
            <button onClick=${vm.addAudioTrack} disabled=${!vm.canAddAudioTrack} title="Add an audio track (${vm.audioTrackCountLabel})" style="flex:1;height:28px;border-radius:8px;border:1px solid rgba(var(--ink-rgb),0.14);background:${vm.canAddAudioTrack ? 'var(--panel)' : 'transparent'};cursor:${vm.canAddAudioTrack ? 'pointer' : 'default'};color:var(--text);font-size:10px;font-weight:600;opacity:${vm.canAddAudioTrack ? 1 : 0.4};display:flex;align-items:center;justify-content:center;gap:3px;">
              <svg viewBox="0 0 24 24" width="11" height="11" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"><path d="M12 5v14"></path><path d="M5 12h14"></path></svg>
              Audio
            </button>
          </div>
          <div style="flex:1;display:flex;align-items:center;justify-content:flex-end;gap:10px;padding:0 12px;background:var(--panel);border-top:1px solid rgba(var(--ink-rgb),0.14);font-size:10px;color:rgba(var(--ink-rgb),0.5);">
            <span>${vm.videoTrackCountLabel} video</span>
            <span>${vm.audioTrackCountLabel} audio</span>
          </div>
        </div>
      </div>
    `;
  }

  renderContextMenu(vm) {
    return html`
      <div onMouseDown=${vm.stopPropagation} style="position:fixed;left:${vm.contextMenuX}px;top:${vm.contextMenuY}px;background:var(--panel);border-radius:12px;box-shadow:0 8px 24px rgba(46,43,37,0.28);padding:6px;min-width:180px;z-index:70;">
        ${vm.contextMenuItems.map(item => html`<button key=${item.key} onClick=${item.onClick} disabled=${item.disabled} style="display:block;width:100%;text-align:left;padding:8px 12px;font-size:13px;border:none;background:transparent;border-radius:8px;cursor:pointer;color:${item.color};">${item.label}</button>`)}
      </div>
    `;
  }

  renderExportDialog(vm) {
    return html`
      <div onMouseDown=${vm.closeExportIfNotRunning} style="position:fixed;inset:0;display:grid;place-items:center;padding:24px;background:rgba(46,43,37,0.5);z-index:50;">
        <div onMouseDown=${vm.stopPropagation} style="width:min(460px,100%);display:flex;flex-direction:column;gap:14px;padding:26px;border-radius:28px;background:var(--panel2);box-shadow:0 12px 32px rgba(46,43,37,0.22);">
          <div style="font-family:'Caprasimo',system-ui,sans-serif;font-size:19px;">Export video</div>

          ${vm.showExportForm ? html`
            <div>
              <div style="font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:6px;">File name</div>
              <input value=${vm.exportFileName} onChange=${vm.handleExportFileNameChange} onInput=${vm.handleExportFileNameChange} onBlur=${vm.handleExportFileNameBlur} maxLength="100" placeholder="My Video" style="width:100%;box-sizing:border-box;padding:8px 12px;font-size:13px;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:10px;background:var(--panel);color:var(--text);outline:none;" />
            </div>
            <div>
              <div style="font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:6px;">Resolution</div>
              <div style="display:flex;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:999px;overflow:hidden;">
                ${vm.resolutionOptions.map(opt => html`<button key=${opt.key} onClick=${opt.onClick} style="flex:1;padding:7px 4px;font-size:12px;border:none;cursor:pointer;background:${opt.bg};color:${opt.color};">${opt.label}</button>`)}
              </div>
            </div>
            <div style="display:flex;gap:16px;">
              <div style="flex:1;">
                <div style="font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:6px;">Format</div>
                <div style="display:flex;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:999px;overflow:hidden;">
                  ${vm.formatOptions.map(opt => html`<button key=${opt.key} onClick=${opt.onClick} style="flex:1;padding:7px 4px;font-size:12px;border:none;cursor:pointer;background:${opt.bg};color:${opt.color};">${opt.label}</button>`)}
                </div>
              </div>
              <div style="flex:1;">
                <div style="font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:6px;">Frame rate</div>
                <div style="display:flex;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:999px;overflow:hidden;">
                  ${vm.fpsOptions.map(opt => html`<button key=${opt.key} onClick=${opt.onClick} style="flex:1;padding:7px 4px;font-size:12px;border:none;cursor:pointer;background:${opt.bg};color:${opt.color};">${opt.label}</button>`)}
                </div>
              </div>
            </div>
            <div>
              <div style="font-size:11px;color:rgba(var(--ink-rgb),0.6);margin-bottom:6px;">Speed</div>
              <div style="display:flex;border:1px solid rgba(var(--ink-rgb),0.16);border-radius:999px;overflow:hidden;">
                ${vm.speedOptions.map(opt => html`<button key=${opt.key} onClick=${opt.onClick} style="flex:1;padding:7px 4px;font-size:12px;border:none;cursor:pointer;background:${opt.bg};color:${opt.color};">${opt.label}</button>`)}
              </div>
              <div style="font-size:11px;color:rgba(var(--ink-rgb),0.55);margin-top:6px;">${vm.speedHint}</div>
            </div>
            <label style="display:flex;align-items:center;justify-content:space-between;gap:12px;background:var(--panel);border-radius:14px;padding:10px 14px;cursor:pointer;" onClick=${vm.toggleResourceCap}>
              <span style="font-size:12px;color:rgba(var(--ink-rgb),0.75);line-height:1.5;">
                Limit CPU, memory & GPU use while exporting<br />
                <span style="font-size:11px;color:rgba(var(--ink-rgb),0.55);">Off by default (beta feature). Turn on to keep roughly 25% in reserve for the rest of your machine.</span>
              </span>
              <input type="checkbox" checked=${vm.resourceCapEnabled} onClick=${vm.stopPropagation} onChange=${vm.toggleResourceCap} style="flex-shrink:0;accent-color:var(--accent);" />
            </label>
            <div style="font-size:12px;color:rgba(var(--ink-rgb),0.65);line-height:1.6;background:var(--panel);border-radius:14px;padding:10px 14px;">
              Video duration ${vm.durationLabel} · Estimated file size ${vm.sizeLabel}
            </div>
            ${vm.overLimit ? html`<div style="font-size:12px;color:var(--brand);background:#fff2eb;border-radius:14px;padding:10px 14px;">This timeline is over the 7-hour export limit. Trim it down before exporting.</div>` : null}
            ${!vm.overLimit && vm.silentExport ? html`<div style="font-size:12px;color:rgba(var(--ink-rgb),0.6);background:var(--panel);border-radius:14px;padding:10px 14px;">Heads up: every clip is muted or there's no audio in this project, so the export will be silent.</div>` : null}
            <div style="display:flex;justify-content:flex-end;gap:8px;margin-top:4px;">
              <button onClick=${vm.closeExportDialog} style="padding:9px 18px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;color:var(--text);cursor:pointer;">Cancel</button>
              <button onClick=${vm.startExport} disabled=${vm.startExportDisabled} style="padding:9px 20px;font-size:13px;font-family:'Caprasimo',system-ui,sans-serif;border-radius:999px;border:none;background:var(--accent);color:#f5ead8;cursor:pointer;">Start export</button>
            </div>
          ` : null}

          ${vm.exportRunning ? html`
            <div style="height:10px;border-radius:999px;background:#dcd3c4;overflow:hidden;">
              <div style="height:100%;background:var(--accent);border-radius:999px;width:${vm.exportProgress}%;"></div>
            </div>
            <div style="font-size:12px;color:rgba(var(--ink-rgb),0.7);">${vm.runningStatusLabel}</div>
            <div style="display:flex;justify-content:flex-end;">
              <button onClick=${vm.cancelExport} style="padding:9px 18px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;color:var(--text);cursor:pointer;">Cancel export</button>
            </div>
          ` : null}

          ${vm.exportDone ? html`
            <div style="font-size:14px;">Export finished.</div>
            <div style="font-size:12px;color:rgba(var(--ink-rgb),0.65);">${vm.exportSavedNote}</div>
            <div style="display:flex;justify-content:flex-end;gap:8px;">
              <button onClick=${vm.revealExportedFile} style="padding:9px 18px;font-size:13px;border-radius:999px;border:1px solid rgba(var(--ink-rgb),0.16);background:transparent;color:var(--text);cursor:pointer;">Show in folder</button>
              <button onClick=${vm.closeExportDialog} style="padding:9px 18px;font-size:13px;border-radius:999px;border:none;background:var(--accent);color:#f5ead8;cursor:pointer;">Close</button>
            </div>
          ` : null}

          ${vm.exportError ? html`
            <div style="font-size:13px;color:var(--brand);">${vm.exportError}</div>
            <div style="display:flex;justify-content:flex-end;">
              <button onClick=${vm.closeExportDialog} style="padding:9px 18px;font-size:13px;border-radius:999px;border:none;background:var(--accent);color:#f5ead8;cursor:pointer;">Close</button>
            </div>
          ` : null}
        </div>
      </div>
    `;
  }

  renderHelpDialog(vm) {
    return html`
      <div onMouseDown=${vm.closeHelp} style="position:fixed;inset:0;display:grid;place-items:center;padding:24px;background:rgba(46,43,37,0.5);z-index:50;">
        <div onMouseDown=${vm.stopPropagation} style="width:min(420px,100%);display:flex;flex-direction:column;gap:10px;padding:26px;border-radius:28px;background:var(--panel2);box-shadow:0 12px 32px rgba(46,43,37,0.22);">
          <div style="font-family:'Caprasimo',system-ui,sans-serif;font-size:19px;margin-bottom:4px;">Keyboard shortcuts</div>
          ${vm.shortcuts.map((sc, i) => html`
            <div key=${i} style="display:flex;justify-content:space-between;font-size:13px;padding:4px 0;border-bottom:1px solid rgba(var(--ink-rgb),0.08);">
              <span style="color:rgba(var(--ink-rgb),0.7);">${sc.label}</span>
              <span style="font-weight:600;">${sc.key}</span>
            </div>
          `)}
          <div style="display:flex;justify-content:space-between;align-items:center;margin-top:6px;">
            <span style="font-size:11px;color:rgba(var(--ink-rgb),0.4);">${vm.appVersion ? 'Kutforge v' + vm.appVersion : ''}</span>
            <button onClick=${vm.closeHelp} style="padding:9px 18px;font-size:13px;border-radius:999px;border:none;background:var(--accent);color:#f5ead8;cursor:pointer;">Close</button>
          </div>
        </div>
      </div>
    `;
  }

  renderToast(vm) {
    return html`<div style="position:fixed;bottom:20px;right:20px;background:#2e2b25;color:#f9f4ed;padding:10px 16px;border-radius:12px;font-size:13px;box-shadow:0 8px 20px rgba(0,0,0,0.3);z-index:60;">${vm.toastMsg}</div>`;
  }

  renderHiddenMedia(vm) {
    return html`
      <div style="position:absolute;width:0;height:0;overflow:hidden;">
        ${vm.mediaClipsForEls.map(mc => mc.isVideo
          ? html`<video key=${mc.id} ref=${mc.setRef} src=${mc.url} preload="auto" playsInline muted=${mc.previewMuted}></video>`
          : html`<audio key=${mc.id} ref=${mc.setRef} src=${mc.url} preload="auto"></audio>`
        )}
      </div>
    `;
  }

  // Shown before anything else, on every launch.
  // ---------- custom title bar ----------
  // Windows/Linux only (main.js's IS_CUSTOM_TITLEBAR_PLATFORM) - stands in
  // for the native title bar + menu bar that frame:false removes there
  // entirely. Rendered unconditionally by render() below, even before the
  // disclaimer gate is agreed to - without that, a frameless window with
  // nothing else drawn yet would have no way to move, minimize, or close
  // itself at all.
  //
  // Uses the exact same CSS custom properties as the rest of the app
  // (--panel2/--brand/--ink-rgb, set on the themed root container by
  // renderVals()'s themeVarsStyle - see render() below) so it's the same
  // color as the header row directly beneath it in every theme, not a
  // separately-colored strip bolted on top. Every var() reference carries
  // its own fallback (matching the dark theme's actual values) for the one
  // case those custom properties genuinely aren't in scope yet: rendered
  // pre-disclaimer, before any theme/project data has loaded, where the
  // fallback quietly takes over instead of the color references resolving
  // to nothing.
  renderTitleBar() {
    const s = this.state;
    const ink = 'var(--ink-rgb, 245,234,216)';
    const iconColor = `rgba(${ink},0.75)`;
    return html`
      <div onDblClick=${this.toggleMaximizeWindow} style="flex:none;height:34px;display:flex;align-items:center;background:var(--panel2, #171513);border-bottom:1px solid rgba(${ink},0.14);-webkit-app-region:drag;user-select:none;">
        <img src="titlebar-icon.png" width="17" height="17" style="margin-left:10px;border-radius:4px;flex:none;-webkit-app-region:drag;" />
        <div style="font-family:'Caprasimo',system-ui,sans-serif;font-size:12.5px;color:var(--brand, #e2985f);margin-left:8px;flex:none;-webkit-app-region:drag;">Kutforge</div>
        <div style="display:flex;align-items:center;height:100%;margin-left:14px;-webkit-app-region:no-drag;">
          ${['File', 'Edit', 'View', 'Help'].map(label => html`
            <button key=${label} onClick=${() => this.popupMenu(label)} class="titlebar-menu-btn" style="height:100%;padding:0 10px;border:none;background:transparent;color:${iconColor};font-size:12.5px;cursor:pointer;">${label}</button>
          `)}
        </div>
        <div style="flex:1;-webkit-app-region:drag;"></div>
        <div style="display:flex;align-items:center;height:100%;-webkit-app-region:no-drag;">
          <button onClick=${this.minimizeWindow} title="Minimize" class="titlebar-win-btn" style="width:42px;height:100%;border:none;background:transparent;color:${iconColor};display:flex;align-items:center;justify-content:center;cursor:pointer;">
            <svg viewBox="0 0 10 10" width="10" height="10"><rect x="0" y="4.5" width="10" height="1" fill="currentColor"></rect></svg>
          </button>
          <button onClick=${this.toggleMaximizeWindow} title=${s.isMaximized ? 'Restore' : 'Maximize'} class="titlebar-win-btn" style="width:42px;height:100%;border:none;background:transparent;color:${iconColor};display:flex;align-items:center;justify-content:center;cursor:pointer;">
            ${s.isMaximized
              ? html`<svg viewBox="0 0 10 10" width="10" height="10" fill="none" stroke="currentColor" stroke-width="1"><path d="M2.5 0.5H9.5V7.5H7.5"></path><rect x="0.5" y="2.5" width="7" height="7"></rect></svg>`
              : html`<svg viewBox="0 0 10 10" width="10" height="10" fill="none" stroke="currentColor" stroke-width="1"><rect x="0.5" y="0.5" width="9" height="9"></rect></svg>`}
          </button>
          <button onClick=${this.closeWindow} title="Close" class="titlebar-win-btn titlebar-close-btn" style="width:42px;height:100%;border:none;background:transparent;color:${iconColor};display:flex;align-items:center;justify-content:center;cursor:pointer;">
            <svg viewBox="0 0 10 10" width="10" height="10" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"><path d="M0.5 0.5L9.5 9.5"></path><path d="M9.5 0.5L0.5 9.5"></path></svg>
          </button>
        </div>
      </div>
    `;
  }

  renderDisclaimerGate() {
    const s = this.state;
    const repoUrl = 'https://sites.google.com/view/kutforge/home';
    return html`
      <div style="flex:1;min-height:0;display:flex;align-items:center;justify-content:center;background:#1c1a16;padding:24px;">
        <div style="background:#f6efe2;color:#2e2b25;max-width:500px;width:100%;border-radius:14px;box-shadow:0 20px 60px rgba(0,0,0,0.45);padding:26px;">
          <h2 style="margin:0 0 4px;font-size:19px;font-family:'Caprasimo',system-ui,sans-serif;">Before you continue</h2>
          <p style="margin:0 0 18px;font-size:13px;color:rgba(46,43,37,0.65);line-height:1.55;">
            Kutforge's disclaimer, terms and conditions, and license are written out in full on our site \u2014 please open and read them before continuing.
          </p>
          <label style="display:flex;align-items:flex-start;gap:8px;font-size:12.5px;line-height:1.55;cursor:pointer;margin-bottom:18px;">
            <input type="checkbox" checked=${s.disclaimerChecked} onChange=${this.toggleDisclaimerChecked} style="margin-top:2px;flex-shrink:0;accent-color:#c67139;" />
            <span>I agree \u2014 I have read the <a href=${repoUrl} target="_blank" onClick=${this.stopPropagation} style="color:#2e2b25;text-decoration:underline;">Disclaimer, Terms and Conditions and License</a> (opens in your browser).</span>
          </label>
          <div style="display:flex;justify-content:flex-end;gap:10px;">
            <button onClick=${this.declineDisclaimer} style="padding:9px 16px;font-size:13px;border-radius:999px;border:1px solid rgba(46,43,37,0.25);background:transparent;color:#2e2b25;cursor:pointer;">Decline & quit</button>
            <button disabled=${!s.disclaimerChecked} onClick=${this.agreeToDisclaimer} style="padding:9px 20px;font-size:13px;border-radius:999px;border:none;background:${s.disclaimerChecked ? '#2e2b25' : 'rgba(46,43,37,0.35)'};color:#f6efe2;cursor:${s.disclaimerChecked ? 'pointer' : 'not-allowed'};">I Agree \u2014 Continue</button>
          </div>
        </div>
      </div>
    `;
  }

  render() {
    // Rendered first, and unconditionally (even pre-disclaimer) on
    // platforms that need it - see renderTitleBar's own comment for why.
    const titleBar = this.state.isCustomTitlebar ? this.renderTitleBar() : null;
    if (!this.state.disclaimerAgreed) {
      return html`
        <div style="position:fixed;inset:0;display:flex;flex-direction:column;background:#1c1a16;">
          ${titleBar}
          ${this.renderDisclaimerGate()}
        </div>
      `;
    }
    const vm = this.renderVals();
    return html`
      <div style="position:fixed;inset:0;display:flex;flex-direction:column;background:var(--bg);color:var(--text);overflow:hidden;${vm.themeVarsStyle}">
        ${titleBar}
        ${this.renderHeader(vm)}
        <div style="flex:1;display:flex;min-height:0;">
          ${this.renderSidebar(vm)}
          ${this.renderStage(vm)}
        </div>
        ${vm.showContextMenu ? this.renderContextMenu(vm) : null}
        ${vm.showExport ? this.renderExportDialog(vm) : null}
        ${vm.showHelp ? this.renderHelpDialog(vm) : null}
        ${vm.toast ? this.renderToast(vm) : null}
        ${this.renderHiddenMedia(vm)}
      </div>
    `;
  }
}

preact.render(preact.h(VideoEditor, { defaultAspect: '16:9', defaultExportFps: '60' }), document.getElementById('app'));
