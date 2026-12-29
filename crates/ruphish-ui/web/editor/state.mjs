import { EditorError } from './localization.mjs';
// Shared by the browser view and functional tests: actual CodeMirror document/history.
import { EditorState, Transaction, findClusterBreak } from '@codemirror/state';
import { history, isolateHistory } from '@codemirror/commands';
import { html } from '@codemirror/lang-html';

export function createState(source, extensions = []) {
  return EditorState.create({
    doc: source,
    extensions: [
      // Treat CR as source text. This also retains mixed CRLF/LF and lone CR documents.
      EditorState.lineSeparator.of('\n'),
      history(),
      html({ autoCloseTags: false }),
      extensions,
    ],
  });
}

/** Whether a visible character, which can span several code points, begins at `position`. */
function characterStarts(text, position) {
  return (
    position <= 0 ||
    position >= text.length ||
    findClusterBreak(text, findClusterBreak(text, position, false)) === position
  );
}

/** The smallest replacement of whole characters that turns `original` into `next`. */
function difference(original, next) {
  const shorter = Math.min(original.length, next.length);
  let from = 0;
  while (from < shorter && original.charCodeAt(from) === next.charCodeAt(from)) {
    from++;
  }
  while (!characterStarts(original, from) || !characterStarts(next, from)) {
    from--;
  }
  let to = original.length;
  let end = next.length;
  while (to > from && end > from && original.charCodeAt(to - 1) === next.charCodeAt(end - 1)) {
    to--;
    end--;
  }
  while (!characterStarts(original, to) || !characterStarts(next, end)) {
    to++;
    end++;
  }
  return { from, to, insert: next.slice(from, end) };
}

export function applyVisual(state, original, next) {
  if (state.sliceDoc() !== original) {
    throw new EditorError('source_changed_error');
  }
  if (next === original) {
    return null;
  }
  return state.update({
    // The history keeps every replaced range for undo, so replace no more than has changed.
    changes: difference(original, next),
    annotations: [Transaction.userEvent.of('input.visual'), isolateHistory.of('full')],
  });
}

export function templateCompletions(context, variables) {
  const match = context.matchBefore(/\{\{\s*\.?[A-Za-z]*$/);
  if (!match) {
    return null;
  }
  return {
    from: match.from,
    options: variables.map((name) => ({ label: `{{.${name}}}`, type: 'variable' })),
    validFor: /^\{\{\s*\.?[A-Za-z]*$/,
  };
}
