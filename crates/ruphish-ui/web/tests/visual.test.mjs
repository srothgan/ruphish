// Real editor DOM/model APIs under jsdom. Browser input/layout and sandbox enforcement are manual checks.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { JSDOM } from 'jsdom';
import { undo, redo } from '@codemirror/commands';
import { VisualSession, visualOptions } from '../editor/visual/session.mjs';
import { TemplateVault } from '../editor/template-html.mjs';
import { createState, applyVisual } from '../editor/state.mjs';

const vendor = fs.readFileSync(
  new URL('../node_modules/jodit/es2021/jodit.js', import.meta.url),
  'utf8',
);
const fixture = JSON.parse(
  fs.readFileSync(
    new URL('../../../../tests/fixtures/compatibility/editor-template.json', import.meta.url),
    'utf8',
  ),
);
function editor() {
  const dom = new JSDOM('<!doctype html><textarea id="editor"></textarea>', {
    url: 'http://localhost/',
    pretendToBeVisual: true,
    runScripts: 'outside-only',
  });
  dom.window.matchMedia = () => ({ matches: false, addListener() {}, removeListener() {} });
  dom.window.eval(vendor);
  const options = visualOptions(dom.window);
  delete options.ownerWindow;
  const realmOptions = dom.window.JSON.parse(JSON.stringify({ ...options, toolbar: false }));
  realmOptions.ownerWindow = dom.window;
  const value = dom.window.Jodit.make(dom.window.document.querySelector('#editor'), realmOptions);
  return {
    value,
    close() {
      value.destruct();
      dom.window.close();
    },
  };
}

test('open/cancel/no-op apply retain original source, while an actual visual edit survives one source undo/redo transaction', () => {
  const harness = editor();
  try {
    const session = new VisualSession(harness.value, fixture.html);
    assert.equal(session.result(), fixture.html);
    assert.equal(applyVisual(createState(fixture.html), fixture.html, session.result()), null);
    const paragraph = harness.value.editor.querySelector('p');
    paragraph.prepend(harness.value.ed.createTextNode('Welcome '));
    const edited = session.result();
    assert.notEqual(edited, fixture.html);
    assert.ok(edited.includes('Welcome Hello'));
    assert.ok(edited.toLowerCase().startsWith('<!doctype html>'));
    assert.ok(edited.includes('p{color:#135780}'));
    assert.ok(edited.includes('{{.FirstName}}') && edited.includes('{{.URL}}'));
    let state = createState(fixture.html);
    const target = {
      get state() {
        return state;
      },
      dispatch(transaction) {
        state = transaction.state;
      },
    };
    target.dispatch(applyVisual(state, fixture.html, edited));
    const saved = JSON.parse(JSON.stringify({ ...fixture, html: state.sliceDoc() }));
    assert.deepEqual(saved.attachments, fixture.attachments);
    assert.ok(undo(target));
    assert.equal(state.sliceDoc(), fixture.html);
    assert.ok(redo(target));
    assert.equal(state.sliceDoc(), edited);
    assert.throws(
      () => applyVisual(createState('newer source'), fixture.html, edited),
      /source changed/,
    );
  } finally {
    harness.close();
  }
});

/** An editor holding only its state, and the single range that a visual edit replaced in it. */
function source(text) {
  let state = createState(text);
  const target = {
    get state() {
      return state;
    },
    dispatch(transaction) {
      state = transaction.state;
    },
  };
  return {
    target,
    text: () => state.sliceDoc(),
    apply(next) {
      const previous = state.sliceDoc();
      const transaction = applyVisual(state, previous, next);
      const changes = [];
      transaction.changes.iterChanges((from, to, _start, _end, inserted) =>
        changes.push({ from, removed: previous.slice(from, to), inserted: inserted.toString() }),
      );
      target.dispatch(transaction);
      assert.equal(changes.length, 1);
      return changes[0];
    },
  };
}

test('a visual edit stores only the changed text, and each one is undone exactly on its own', () => {
  const lines = '<p>One</p>\r\n<p>Two</p>\n<p>Three</p>\r<p>Four</p>\r\n'.repeat(200);
  const original = `<body>\r\n${lines}<p>middle</p>\r\n${lines}</body>`;
  const editor = source(original);
  const first = original.replace('<p>middle</p>\r\n', '<p>changed</p>\n<p>added</p>\r\n');
  const change = editor.apply(first);
  assert.ok(change.removed.length < 20 && change.inserted.length < 40, JSON.stringify(change));
  assert.equal(editor.text(), first);
  const second = first.replace('<p>One</p>', '<p>Uno</p>');
  assert.deepEqual(editor.apply(second), { from: 11, removed: 'One', inserted: 'Uno' });

  assert.ok(undo(editor.target));
  assert.equal(editor.text(), first, 'one step undoes only the last visual edit');
  assert.ok(undo(editor.target));
  assert.equal(editor.text(), original, 'mixed line endings return exactly');
  assert.equal(undo(editor.target), false);
  assert.ok(redo(editor.target));
  assert.ok(redo(editor.target));
  assert.equal(editor.text(), second);
});

test('a visual edit next to an emoji or accent replaces whole characters', () => {
  const segments = new Intl.Segmenter('en', { granularity: 'grapheme' });
  const starts = (text) =>
    [...segments.segment(text)].map((part) => part.index).concat(text.length);
  for (const [before, after] of [
    ['\u{1F600}', '\u{1F601}'], // The first half of the pair is equal.
    ['\u{1F600}', '\u{1FA00}'],
    ['\u{1F3C3}', '\u{2F3C3}'], // The second half is equal.
    ['\u{1F44D}', '\u{1F44D}\u{1F3FD}'], // Skin tone added.
    ['\u{1F469}\u200D\u{1F4BB}', '\u{1F469}\u200D\u{1F52C}'], // Joined emoji.
    ['\u{1F1E9}\u{1F1EA}', '\u{1F1E9}\u{1F1F0}'], // Flags.
    ['e', 'e\u0301'], // Combining accent added.
    ['\u{1F600}', ''],
    ['', '\u{1F600}'],
  ]) {
    const original = `<p>\u{1F600}${before}\u{1F601}</p>`;
    const next = `<p>\u{1F600}${after}\u{1F601}</p>`;
    const editor = source(original);
    const { from, removed, inserted } = editor.apply(next);
    const label = JSON.stringify([before, after, removed, inserted]);
    assert.ok(starts(original).includes(from), label);
    assert.ok(starts(original).includes(from + removed.length), label);
    assert.ok(starts(next).includes(from), label);
    assert.ok(starts(next).includes(from + inserted.length), label);
    assert.equal(editor.text(), next);
    assert.ok(undo(editor.target));
    assert.equal(editor.text(), original);
    assert.ok(redo(editor.target));
    assert.equal(editor.text(), next);
  }
});

test('actual visual insertion retains form behavior, names, Unicode labels and variables', () => {
  const harness = editor();
  try {
    const session = new VisualSession(harness.value, '<p>Introduction</p>');
    harness.value.s.setCursorIn(harness.value.editor, false);
    session.insertForm({
      action: '{{.URL}}',
      method: 'post',
      name: 'email',
      label: 'Email – Grüße',
      type: 'email',
      submitLabel: 'Weiter',
    });
    session.insertVariable('FirstName');
    const source = session.result();
    assert.ok(!source.includes('data-ruphish-editor-policy'));
    assert.ok(!source.includes("default-src 'none'"));
    const document = new JSDOM(source).window.document;
    assert.equal(document.querySelector('form').getAttribute('action'), '{{.URL}}');
    assert.equal(document.querySelector('form').getAttribute('method'), 'post');
    assert.equal(document.querySelector('input').name, 'email');
    assert.equal(document.querySelector('input').type, 'email');
    assert.equal(document.querySelector('button').type, 'submit');
    assert.equal(document.querySelector('button').textContent, 'Weiter');
    assert.ok(document.querySelector('label').textContent.includes('Grüße'));
    assert.ok(source.includes('{{.FirstName}}'));
    assert.ok(!source.includes('data-ruphish-field'));
    const field = harness.value.editor.querySelector('input');
    session.selectField(field);
    assert.equal(session.selectedProperties().action, '{{.URL}}');
    session.updateSelected({
      action: '{{.BaseURL}}/continue',
      method: 'get',
      name: 'login',
      label: 'Adresse',
      type: 'text',
    });
    const changed = new JSDOM(session.result()).window.document;
    assert.equal(changed.querySelector('form').getAttribute('action'), '{{.BaseURL}}/continue');
    assert.equal(changed.querySelector('form').getAttribute('method'), 'get');
    assert.equal(changed.querySelector('input').getAttribute('name'), 'login');
    assert.equal(changed.querySelector('input').getAttribute('type'), 'text');
    assert.ok(changed.querySelector('label').textContent.includes('Adresse'));
    assert.equal(changed.querySelector('button').getAttribute('type'), 'submit');
  } finally {
    harness.close();
  }
});

test('editor-only policy never leaks into saved pages, while authored policies and similarly named attributes remain', () => {
  const harness = editor();
  try {
    const fragment = new VisualSession(harness.value, '<p>Fragment</p>');
    harness.value.editor.querySelector('p').append(' edited');
    assert.ok(!fragment.result().includes('data-ruphish-editor-policy'));
    const page = `<html><head><meta http-equiv="Content-Security-Policy" content="img-src 'none'"></head><body><p data-ruphish-editor-policy="authored">Text</p></body></html>`;
    const session = new VisualSession(harness.value, page);
    harness.value.editor.querySelector('p').append(' edited');
    const saved = new JSDOM(session.result()).window.document;
    assert.equal(saved.querySelector('meta[http-equiv]').getAttribute('content'), "img-src 'none'");
    assert.equal(saved.querySelector('p').getAttribute('data-ruphish-editor-policy'), 'authored');
  } finally {
    harness.close();
  }
});

test('Go actions containing closing braces, comments and quotes survive parsing; damaged fields refuse apply', () => {
  const sources = [
    `<a href='{{printf "%s?source=email" .URL}}'>{{.FirstName}}</a>`,
    '{{printf "}}"}}{{/* }} in a comment */}}{{printf `a}}b`}}',
    'RUPHISH_TEMPLATE_0_END {{.FirstName}}',
  ];
  for (const source of sources) {
    const vault = new TemplateVault(source);
    assert.equal(vault.restore(vault.mask(source)), source);
  }
  assert.throws(() => new TemplateVault('').mask('{{printf "unterminated'), /Unclosed/);
  const vault = new TemplateVault('');
  const masked = vault.mask('{{.FirstName}}');
  assert.throws(() => vault.restore(masked.slice(0, -1)), /partially edited/);
  assert.throws(() => vault.restore(vault.prefix + '999_END'), /unknown template marker/);
});

test('hostile page data is retained through a visual edit without being silently cleaned from the saved document', () => {
  const harness = editor();
  const source =
    '<!doctype html><html><head><style>p{color:red}</style></head><body><script>window.attack=true</script><p onclick="attack()">Text</p><form action="{{.URL}}"><input type="password" name="password"></form><a href="javascript:attack()">Link</a></body></html>';
  try {
    const session = new VisualSession(harness.value, source);
    harness.value.editor.querySelector('p').append(' edited');
    const saved = session.result();
    for (const content of [
      'window.attack=true',
      'onclick="attack()"',
      'name="password"',
      '{{.URL}}',
      'javascript:attack()',
      'p{color:red}',
      'Text edited',
    ]) {
      assert.ok(saved.includes(content), content);
    }
    assert.equal(harness.value.iframe.getAttribute('sandbox'), 'allow-same-origin');
    // jsdom does not enforce browser CSP or sandbox flags. Do not infer isolation from this test.
  } finally {
    harness.close();
  }
});

test('inserting fields leaves the caret after each chip so subsequent input follows it', () => {
  const harness = editor();
  try {
    const session = new VisualSession(harness.value, '<p>Before After</p>');
    const text = harness.value.editor.querySelector('p').firstChild;
    const range = harness.value.ed.createRange();
    range.setStart(text, 7);
    range.collapse(true);
    harness.value.s.selectRange(range);
    session.insertVariable('FirstName');
    session.insertVariable('LastName');
    harness.value.s.insertHTML('typed');
    const document = new JSDOM(session.result()).window.document;
    assert.equal(
      document.querySelector('p').textContent.replaceAll('\uFEFF', ''),
      'Before {{.FirstName}}{{.LastName}}typedAfter',
    );
  } finally {
    harness.close();
  }
});
