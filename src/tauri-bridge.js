'use strict';
/* ============================================================
   Rekzora Tauri v2 bridge (replaces Electron preload.js).
   Exposes the exact same role-scoped `window.rekzora` API so
   app.js, recorder.js, floating.js, and region.js work with
   zero UI/UX architecture changes.
   ============================================================ */
(function () {
  if (window.rekzora || !window.__TAURI__) return;

  const core = window.__TAURI__.core;
  const eventApi = window.__TAURI__.event;
  const winApi = window.__TAURI__.window;

  const invoke = (cmd, args) => core.invoke(cmd, args || {});
  const on = (eventName, cb) => {
    if (typeof cb !== 'function') return () => {};
    let unlistenFn = null;
    let cancelled = false;
    eventApi.listen(eventName, (ev) => cb(ev.payload)).then((u) => {
      if (cancelled) u();
      else unlistenFn = u;
    });
    return () => {
      cancelled = true;
      if (unlistenFn) unlistenFn();
    };
  };

  let label = 'main';
  try {
    label = winApi.getCurrentWindow().label || 'main';
  } catch { /* fallback to main */ }

  const isWindows = navigator.userAgent.includes('Windows');

  const bridgeMain = {
    settings: {
      get: () => invoke('settings_get'),
      set: (patch) => invoke('settings_set', { patch })
    },
    sources: {
      list: () => invoke('sources_get')
    },
    capture: {
      selectSource: (id) => invoke('capture_select_source', { sourceId: id }),
      primaryScreen: () => invoke('screen_primary_fast')
    },
    rec: {
      startNative: (config) => invoke('rec_start_native', { config }),
      pauseNative: () => invoke('rec_pause_native'),
      resumeNative: () => invoke('rec_resume_native'),
      stopNative: (discard) => invoke('rec_stop_native', { discard: !!discard }),
      onTick: (cb) => on('recorder:tick', cb),
      state: (payload) => invoke('rec_state', { payload }).catch(() => {})
    },
    recordings: {
      list: () => invoke('recordings_list'),
      remove: (id) => invoke('recording_delete', { id }),
      rename: (id, newName) => invoke('recording_rename', { id, newName }),
      reveal: (id) => invoke('recording_open', { id }),
      getFilePath: (id) => invoke('recording_path', { id }),
      pickFolder: () => invoke('recordings_folder_pick'),
      openFolder: () => invoke('recordings_folder_open'),
      onChanged: (cb) => on('recordings:changed', cb),
      videoUrl: (id) => {
        const enc = encodeURIComponent(String(id));
        return isWindows
          ? 'http://rekzora-video.localhost/' + enc + '/video'
          : 'rekzora-video://' + enc + '/video';
      }
    },
    recovery: {
      list: () => invoke('recovery_list'),
      recover: (sessionId) => invoke('recovery_recover', { sessionId }),
      del: (sessionId) => invoke('recovery_delete', { sessionId }),
      dismiss: (sessionId) => invoke('recovery_dismiss', { sessionId })
    },
    region: {
      begin: (payload) => invoke('region_begin', { payload }),
      getBounds: () => invoke('region_get_bounds'),
      onResult: (cb) => on('region:result', cb),
      sendDone: (rect) => invoke('region_done', { rect }).catch(() => {}),
      sendCancel: () => invoke('region_cancel').catch(() => {})
    },
    float: {
      show: (bounds) => invoke('float_show', { bounds: bounds || null }),
      hide: () => invoke('float_hide'),
      action: (action) => invoke('float_action', { action }).catch(() => {}),
      onState: (cb) => on('float:state', cb)
    },
    actions: {
      on: (cb) => on('recorder:action', cb)
    },
    win: {
      minimize: () => invoke('app_window', { cmd: 'minimize' }).catch(() => {}),
      toggleMaximize: () => invoke('app_window', { cmd: 'maximize' }).catch(() => {}),
      close: () => invoke('app_window', { cmd: 'close' }).catch(() => {}),
      show: () => invoke('app_window', { cmd: 'show' }).catch(() => {}),
      quit: () => invoke('app_quit').catch(() => {})
    },
    meta: {
      version: () => invoke('app_version')
    },
    clipboard: {
      write: (text) => invoke('app_clipboard_write', { text: String(text ?? '') })
    },
    drag: {
      start: async (recordingId) => {
        try {
          await invoke('app_drag_start', { recordingId });
        } catch (e) {
          invoke('app_log', { args: ['drag start failed:', String(e)] }).catch(() => {});
        }
      }
    },
    share: {
      apps: (opts) => invoke('share_apps', { force: !!(opts && opts.force) }),
      launch: (payload) => invoke('share_launch', { payload }),
      openWith: (recordingId) => invoke('share_openwith', { recordingId })
    },
    log: (...a) => invoke('app_log', { args: a.map(String) }).catch(() => {}),
    openExternal: (url) => invoke('app_open_external', { url: String(url || '') }).catch(() => {})
  };

  const bridgeFloating = {
    float: {
      action: (action) => invoke('float_action', { action: String(action || '').slice(0, 32) }).catch(() => {}),
      onState: (cb) => on('float:state', cb)
    },
    log: (...a) => invoke('app_log', { args: a.map(String) }).catch(() => {})
  };

  const bridgeRegion = {
    region: {
      sendDone: (rect) => invoke('region_done', { rect }).catch(() => {}),
      sendCancel: () => invoke('region_cancel').catch(() => {})
    },
    log: (...a) => invoke('app_log', { args: a.map(String) }).catch(() => {})
  };

  window.rekzora =
    label === 'main' ? bridgeMain :
    label === 'floating' ? bridgeFloating :
    label === 'region' ? bridgeRegion :
    {};
})();
