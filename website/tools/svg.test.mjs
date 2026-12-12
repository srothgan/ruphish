import { test } from 'node:test';
import assert from 'node:assert/strict';
import { DOMParser } from 'linkedom';
import { optimize } from 'svgo';

test('SVG optimization preserves selector-based fills with the patched CSS parser', () => {
  const source =
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><style>.shape{fill:#ff0000}</style><rect class="shape" width="40" height="20"/></svg>';
  const result = optimize(source);
  const document = new DOMParser().parseFromString(result.data, 'image/svg+xml');
  assert.equal(document.documentElement.getAttribute('viewBox'), '0 0 40 20');
  const shape = document.querySelector('path, rect');
  assert.ok(shape, 'the painted shape must survive optimization');
  const fill = shape.getAttribute('fill') ?? shape.style.fill;
  assert.match(fill, /^(red|#f00|#ff0000)$/i);
});
