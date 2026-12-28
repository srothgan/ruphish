import { startRequestWith } from '../http.mjs';
import { createDemoApi } from './api.mjs';
export { requestPromise, cancelRequest, saveDownload } from '../http.mjs';

let api;
let workingHours;

/** The application supplies its own calendar rule; this backend never evaluates hours itself. */
export function provideWorkingHours(rule) {
  workingHours = (hours, launch) => JSON.parse(rule(JSON.stringify(hours), launch) ?? 'null');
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
    api = createDemoApi({ storage, now, workingHours });
  }
  return startRequestWith(api.execute, request, milliseconds, onHeaders, download);
}
