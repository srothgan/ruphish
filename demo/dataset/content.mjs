// Emails and pages, taken from the starter catalog.
import source from './content.json' with { type: 'json' };
import { starterCatalog } from '../../crates/ruphish-http/src/starter_templates/catalog.mjs';
import { policy, resource } from './common.mjs';

export function content(now) {
  const starter = (id, kind) => {
    const entry = starterCatalog.find((entry) => entry.summary.id === id);
    if (!entry || entry.summary.kind !== kind) {
      throw new Error(`Invalid sample resource: ${id}`);
    }
    return structuredClone(entry.resource);
  };
  const templates = source.templates.map((id, i) => {
    const content = starter(id, 'email');
    return resource(now, content.name, i, { ...content, envelope_sender: '' });
  });
  const pages = source.pages.map((id, i) => {
    const content = starter(id, 'landing_page');
    return resource(now, content.name, i, { ...content, redirect_url: policy.redirect_url });
  });
  const learning = source.learning_pages.map((id, i) => {
    const content = starter(id, 'learning_page');
    return resource(now, content.name, i, {
      ...content,
      public_id: String(i + 1).padStart(32, '0'),
    });
  });
  return { templates, pages, learning };
}
