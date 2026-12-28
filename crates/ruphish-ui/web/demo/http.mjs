import { startRequestWith } from '../http.mjs';
import { createDemoApi } from './api.mjs';
export { requestPromise, cancelRequest, saveDownload } from '../http.mjs';

let api;
let schedule;

/** The application supplies its own schedule rules; this backend never evaluates times itself. */
export function provideSchedule(rule) {
  schedule = (times, now) => JSON.parse(rule(JSON.stringify(times), now) ?? 'null');
}

export function startRequest(request, milliseconds, onHeaders, download) {
  if (!api) {
    let storage;
    try {
      storage = window.sessionStorage;
    } catch {
      /* Login reports unavailable storage. */
    }
    let now = Math.floor(Date.now() / 1000);
    try {
      const key = 'ruphish-demo-time-v1';
      const previous = Number(storage?.getItem(key));
      if (Number.isSafeInteger(previous) && previous > 0) {
        now = previous;
      } else {
        storage?.setItem(key, String(now));
      }
    } catch {
      /* Login reports unavailable storage. */
    }
    api = createDemoApi({ storage, now, schedule });
  }
  return startRequestWith(api.execute, request, milliseconds, onHeaders, download);
}
