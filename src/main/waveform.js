'use strict';
// Extracts a low-resolution amplitude-peaks array for a media file's audio,
// used to draw the waveform texture on a clip in the timeline (see
// editor.js's drawWaveformCanvas). Runs through the same bundled ffmpeg
// export already depends on, rather than the renderer's Web Audio API -
// that keeps this reliable for exactly the same reason probeMediaInfo uses
// ffprobe instead of Chromium's <audio> element (see ffmpegExport.js): the
// bundled ffmpeg can decode far more formats than Chromium's own audio
// decoder, so a waveform shows up for any file the export pipeline can
// already handle, not just the subset the browser happens to support.
const { spawn } = require('child_process');
const { getFfmpegPath } = require('./ffmpegExport');

const BUCKETS_PER_SECOND = 10;
// A bucket-count ceiling, not a duration ceiling - a multi-hour import
// still produces a manageable-sized peaks array (and a bounded amount of
// raw PCM to decode/hold in memory below), just at a coarser per-bucket
// time resolution rather than growing without bound.
const MAX_BUCKETS = 20000;
const MAX_SAMPLE_RATE = 3000;
const MIN_SAMPLE_RATE = 500;
// Rough ceiling on raw decoded samples, used to pick a sample rate for very
// long media so the piped PCM stream itself stays a bounded size regardless
// of how long the source file runs.
const TARGET_TOTAL_SAMPLES = 2_000_000;

function extractPeaks(filePath, duration) {
  return new Promise((resolve, reject) => {
    const dur = Number.isFinite(duration) && duration > 0 ? duration : 0;
    const totalBuckets = dur > 0 ? Math.min(MAX_BUCKETS, Math.max(1, Math.round(dur * BUCKETS_PER_SECOND))) : MAX_BUCKETS;
    const bucketsPerSecond = dur > 0 ? totalBuckets / dur : BUCKETS_PER_SECOND;
    // Oversampled relative to bucketsPerSecond so each bucket's peak comes
    // from many raw samples, not just one or two - but scaled down for very
    // long media so the raw mono PCM pipe itself stays bounded.
    const sampleRate = Math.max(MIN_SAMPLE_RATE, Math.min(MAX_SAMPLE_RATE, dur > 0 ? Math.round(TARGET_TOTAL_SAMPLES / dur) : MAX_SAMPLE_RATE));

    const ffmpegPath = getFfmpegPath();
    // -vn: audio only, no reason to decode video for this. -ac 1 -ar N: mono
    // at a modest fixed rate, keeps the raw output small and consistent
    // regardless of the source's own channel count/sample rate. Raw s16le
    // piped to stdout, spawned directly (never through a shell - same
    // hardening as every other ffmpeg invocation in this app), so it's
    // trivial to parse without needing a container/demuxer on our end.
    const args = ['-v', 'error', '-i', filePath, '-vn', '-ac', '1', '-ar', String(sampleRate), '-f', 's16le', '-'];
    const child = spawn(ffmpegPath, args, { windowsHide: true });
    const chunks = [];
    let stderrTail = '';
    let settled = false;
    const finish = (err, result) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (err) reject(err); else resolve(result);
    };
    child.stdout.on('data', (d) => chunks.push(d));
    child.stderr.on('data', (d) => { stderrTail = (stderrTail + d.toString()).slice(-2000); });
    child.on('error', (e) => finish(e));
    child.on('close', (code) => {
      const buf = Buffer.concat(chunks);
      const sampleCount = Math.floor(buf.length / 2);
      // A nonzero exit code with *some* decoded audio (e.g. a file ffmpeg
      // partially chokes on) still produces a usable, if truncated,
      // waveform - only treat it as a hard failure when nothing at all came
      // through (most commonly: no audio stream in this file).
      if (sampleCount === 0) {
        finish(new Error('no decodable audio' + (stderrTail ? ': ' + stderrTail.trim() : '')));
        return;
      }
      const samplesPerBucket = Math.max(1, Math.floor(sampleCount / totalBuckets));
      const data = new Array(totalBuckets).fill(0);
      for (let b = 0; b < totalBuckets; b++) {
        const start = b * samplesPerBucket;
        const end = b === totalBuckets - 1 ? sampleCount : Math.min(sampleCount, start + samplesPerBucket);
        let peak = 0;
        for (let i = start; i < end; i++) {
          const v = Math.abs(buf.readInt16LE(i * 2));
          if (v > peak) peak = v;
        }
        data[b] = peak / 32768;
      }
      finish(null, { bucketsPerSecond, data });
    });
    // A pathological or hanging input shouldn't hang the waveform request
    // forever - the renderer just quietly gets no waveform for that clip,
    // the same best-effort degrade already used for the sidebar thumbnail
    // when Chromium's <video> can't decode a file ffprobe reads fine.
    const timer = setTimeout(() => {
      if (settled) return;
      try { child.kill('SIGKILL'); } catch (e) { /* already gone */ }
      finish(new Error('timed out reading audio'));
    }, 20000);
  });
}

// Cached in memory for this running app session, keyed by absolute path - a
// project with several clips cut from the same source file only pays the
// ffmpeg decode cost once. Deliberately not persisted to disk: recomputing
// once per session is cheap next to the complexity/staleness risk of a
// cache keyed on a path whose file could change between sessions.
const cache = new Map(); // path -> Promise<{ bucketsPerSecond, data }>

function getWaveformPeaks(filePath, duration) {
  const existing = cache.get(filePath);
  if (existing) return existing;
  const promise = extractPeaks(filePath, duration).catch((e) => {
    cache.delete(filePath); // don't permanently cache a failure - a transient issue can be retried
    throw e;
  });
  cache.set(filePath, promise);
  return promise;
}

module.exports = { getWaveformPeaks };
