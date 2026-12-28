'use strict';
/* ============================================================
   Rekzora recorder controller (Tauri v2 native backend bridge)
   Preserves the exact window.RekzoraRecorder API & CustomEvents
   expected by app.js while delegating screen/window/region/audio
   capture and WebM encoding to the cross-platform Rust engine.
   ============================================================ */
(function () {
  'use strict';

  const rekzora = window.rekzora;
  const State = Object.freeze({
    IDLE: 'idle', ARMED: 'armed', RECORDING: 'recording',
    PAUSED: 'paused', STOPPING: 'stopping', SAVING: 'saving'
  });

  const rec = {
    state: State.IDLE,
    cfg: null,
    recordingId: null,
    startTs: 0,
    pausedAcc: 0,
    pauseTs: 0,
    unlistenTick: null
  };

  function setState(next, extra = {}) {
    rec.state = next;
    try { rekzora.rec.state({ state: next, ...extra }); } catch { /* ignore */ }
    window.dispatchEvent(new CustomEvent('rekzora:recorder-state', {
      detail: { state: next, ...extra }
    }));
  }

  function err(...a) {
    try { rekzora.log('recorder:', ...a); } catch { /* ignore */ }
  }

  function elapsedMs() {
    if (!rec.startTs) return 0;
    const now = performance.now();
    const paused = rec.pauseTs ? now - rec.pauseTs : 0;
    return Math.max(0, now - rec.startTs - rec.pausedAcc - paused);
  }

  async function prepare(cfg) {
    if (rec.state !== State.IDLE) throw new Error('Recorder is busy');
    setState(State.ARMED);
    rec.cfg = cfg;
    if (cfg && cfg.source && cfg.source.id) {
      try { await rekzora.capture.selectSource(cfg.source.id); } catch { /* ignore */ }
    }
    return { cfg };
  }

  async function commit() {
    if (rec.state !== State.ARMED || !rec.cfg) {
      throw new Error('Nothing prepared to commit');
    }
    const cfg = rec.cfg;
    try {
      const payload = {
        sourceId: (cfg.source && cfg.source.id) || 'screen:0',
        sourceType: cfg.sourceType || 'screen',
        sourceName: cfg.source ? cfg.source.name : null,
        displayBounds: cfg.displayBounds || null,
        region: cfg.region || null,
        fps: Math.min(60, Math.max(24, Number(cfg.fps) || 30)),
        quality: cfg.quality || 'high',
        resolution: cfg.resolution || 'auto',
        mic: !!cfg.mic,
        sysAudio: !!cfg.sysAudio,
        webcam: !!cfg.webcam
      };

      if (rec.unlistenTick) { rec.unlistenTick(); rec.unlistenTick = null; }
      rec.unlistenTick = rekzora.rec.onTick((tick) => {
        if (!tick) return;
        if (rec.state === State.RECORDING || rec.state === State.PAUSED) {
          window.dispatchEvent(new CustomEvent('rekzora:recorder-state', {
            detail: { state: rec.state, seconds: tick.seconds }
          }));
        }
      });

      const res = await rekzora.rec.startNative(payload);
      rec.recordingId = res && res.recordingId;
      rec.startTs = performance.now();
      rec.pausedAcc = 0;
      rec.pauseTs = 0;
      setState(State.RECORDING, { seconds: 0 });
      return res;
    } catch (e) {
      err('commit failed:', e && (e.message || String(e)));
      if (rec.unlistenTick) { rec.unlistenTick(); rec.unlistenTick = null; }
      rec.cfg = null;
      rec.recordingId = null;
      setState(State.IDLE);
      throw e;
    }
  }

  function pause() {
    if (rec.state !== State.RECORDING) return;
    rec.pauseTs = performance.now();
    rekzora.rec.pauseNative().catch(() => {});
    setState(State.PAUSED, { seconds: Math.floor(elapsedMs() / 1000) });
  }

  function resume() {
    if (rec.state !== State.PAUSED) return;
    if (rec.pauseTs) {
      rec.pausedAcc += performance.now() - rec.pauseTs;
      rec.pauseTs = 0;
    }
    rekzora.rec.resumeNative().catch(() => {});
    setState(State.RECORDING, { seconds: Math.floor(elapsedMs() / 1000) });
  }

  function togglePause() {
    if (rec.state === State.RECORDING) pause();
    else if (rec.state === State.PAUSED) resume();
  }

  async function stop(discard = false) {
    if (rec.state !== State.RECORDING && rec.state !== State.PAUSED) return;
    setState(State.STOPPING);
    if (rec.unlistenTick) { rec.unlistenTick(); rec.unlistenTick = null; }
    try {
      const res = await rekzora.rec.stopNative(discard);
      if (discard || (res && res.discarded)) {
        window.dispatchEvent(new CustomEvent('rekzora:recorder-saved', {
          detail: { discarded: true, durationMs: (res && res.durationMs) || Math.round(elapsedMs()) }
        }));
      } else if (res && res.status === 'failed') {
        try { await rekzora.float.hide(); } catch { /* ignore */ }
        window.dispatchEvent(new CustomEvent('rekzora:recorder-error', {
          detail: { message: res.reason || 'Could not save the recording.' }
        }));
      } else {
        if (res && res.status === 'partial') {
          window.dispatchEvent(new CustomEvent('rekzora:recorder-note', {
            detail: { level: 'warn', message: res.reason || 'This recording saved with missing chunks.' }
          }));
        }
        window.dispatchEvent(new CustomEvent('rekzora:recorder-saved', {
          detail: Object.assign({ discarded: false }, res)
        }));
      }
    } catch (e) {
      err('stop failed:', e && (e.message || String(e)));
      try { await rekzora.float.hide(); } catch { /* ignore */ }
      window.dispatchEvent(new CustomEvent('rekzora:recorder-error', {
        detail: { message: 'Could not save recording — ' + (e && e.message ? e.message : String(e)) }
      }));
    } finally {
      rec.cfg = null;
      rec.recordingId = null;
      rec.startTs = 0;
      rec.pausedAcc = 0;
      rec.pauseTs = 0;
      setState(State.IDLE);
    }
  }

  function abortPrepare() {
    if (rec.state !== State.ARMED) return;
    rec.cfg = null;
    setState(State.IDLE);
  }

  async function start(cfg) {
    await prepare(cfg);
    return await commit();
  }

  window.RekzoraRecorder = {
    prepare,
    commit,
    abortPrepare,
    start,
    stop: () => stop(false),
    discard: () => stop(true),
    pause,
    resume,
    togglePause,
    getState: () => rec.state,
    isBusy: () => rec.state !== State.IDLE,
    elapsedMs,
    State
  };
})();
