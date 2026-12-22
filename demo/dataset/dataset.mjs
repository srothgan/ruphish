// The shared synthetic scenario. No SQL, network, credentials, or submitted user content.
import { campaigns, drafts } from './campaigns.mjs';
import { DAY, iso } from './common.mjs';
import { content } from './content.mjs';
import { integrations } from './integrations.mjs';
import { people } from './people.mjs';

export { DAY, iso, policy } from './common.mjs';
export { features } from './integrations.mjs';

/**
 * The complete sample data as of `now`, in UTC seconds. Every date is relative to it.
 *
 * Pseudonymous campaigns are left out unless requested: the interface cannot show their results
 * yet, so only local development includes them (#137).
 */
export function dataset(now, { pseudonymous = false } = {}) {
  if (!Number.isSafeInteger(now) || now <= 0) {
    throw new Error('A fixed positive snapshot time is required');
  }
  const { recipients, groups, users } = people(now);
  const { templates, pages, learning } = content(now);
  const { smtp, profile_tests, domains, webhooks, mailboxes } = integrations(now);
  const runs = campaigns(now, { recipients, templates, pages, smtp, domains }).filter(
    ({ header }) => pseudonymous || header.reporting_mode === 'identified',
  );
  for (const domain of domains) {
    domain.campaigns = runs.filter(({ header }) => header.domain_id === domain.id).length;
  }
  const saved = drafts(now, domains);
  const authors = users.map(({ id, username }) => ({ id, username, deleted: false }));
  authors.push({ id: 100, username: 'Morgan Brooks', deleted: true });
  const attribution = (item, i) =>
    Object.assign(item, {
      created_at: item.created_at ?? item.created ?? item.created_date ?? iso(now - 2 * DAY),
      created_by: i % 3 === 2 ? 100 : users[0].id,
      edited_by: users[Math.min(1, users.length - 1)].id,
      edited_at: item.modified_date ?? item.modified ?? iso(now - 3600),
    });
  for (const items of [
    groups,
    templates,
    pages,
    learning,
    smtp,
    domains,
    webhooks,
    mailboxes,
    saved,
  ]) {
    items.forEach((item, i) => {
      item.revision ??= 1;
      attribution(item, i);
    });
  }
  runs.forEach((campaign, i) => attribution(campaign.header, i));
  return {
    authors,
    now,
    groups,
    templates,
    pages,
    'learning-pages': learning,
    smtp,
    profile_tests,
    users,
    domains,
    webhooks,
    'reporting-mailboxes': mailboxes,
    campaigns: runs,
    drafts: saved,
  };
}
