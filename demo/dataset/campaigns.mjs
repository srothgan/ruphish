// Campaigns with their deliveries and events, and campaign drafts.
import source from './campaigns.json' with { type: 'json' };
import { DAY, iso, policy } from './common.mjs';
import { campaignTiming, pseudonyms, recipientOutcomes, recipientHistory } from './timing.mjs';

// Synthetic request categories, including unrecognized requests and older observations.
const clients = [
  { browser: 'chrome', os: 'windows', device: 'desktop' },
  { browser: 'safari', os: 'ios', device: 'mobile' },
  { browser: 'firefox', os: 'linux', device: 'desktop' },
  { browser: 'edge', os: 'windows', device: 'desktop' },
  { browser: 'chrome', os: 'android', device: 'mobile' },
  { browser: 'safari', os: 'macos', device: 'desktop' },
  { browser: 'safari', os: 'ios', device: 'tablet' },
  { browser: 'samsung_internet', os: 'android', device: 'tablet' },
  { browser: 'unknown', os: 'unknown', device: 'unknown' },
  null,
];

export function campaigns(now, { recipients, templates, pages, smtp, domains }) {
  return source.campaigns.map((c, index) => {
    const id = index + 1;
    const key = `${source.seed}/${id}`;
    const { launch, sendBy, end, status } = campaignTiming(c, now);
    const created = Math.min(launch - DAY, now - DAY);
    const outcomes = recipientOutcomes(c, key);
    const template = templates[index % templates.length];
    const header = {
      id,
      name: c.name,
      created_at: iso(created),
      reporting_mode: c.reporting_mode ?? 'identified',
      status,
      launch_date: iso(launch),
      send_by_date: iso(sendBy),
      complete_by_date: c.deadline ? iso(end) : null,
      completed_date: status === 'Completed' ? iso(end) : null,
      revision: 1,
      url: domains[0].origin,
      template: { id: template.id, name: template.name },
      page: { id: 1, name: pages[0].name },
      smtp: { id: 1, name: smtp[0].name },
      subject: template.subject,
      profile_sender: smtp[0].from_address,
      template_sender: '',
      total: c.size + c.failed,
      policy,
      working_hours: c.working_hours ?? null,
      domain_id: 1,
      domain_block: null,
    };
    // Pseudonymous campaigns are numbered in a random order that hides the audience order.
    const participants =
      header.reporting_mode === 'pseudonymous'
        ? pseudonyms(header.total, key)
        : Array.from({ length: header.total }, (_, n) => ({
            number: n + 1,
            reference: (id * 10000 + n + 1).toString(16).padStart(32, '0'),
          }));
    const results = Array.from({ length: c.size + c.failed }, (_, n) => {
      const failed = n >= c.size;
      const person = failed
        ? {
            first_name: 'Demo',
            last_name: `Recipient ${n - c.size + 1}`,
            email: `undeliverable${String(n - c.size + 1).padStart(2, '0')}@example.test`,
            position: 'Operations',
          }
        : recipients[n];
      const resultId = id * 10000 + n + 1;
      // Match the production minute-level send schedule over the complete audience.
      const due = launch + Math.floor(((sendBy - launch) * n) / ((c.size + c.failed) * 60)) * 60;
      const sent = due + 1;
      const state = sent >= now ? 'ready' : failed ? 'failed' : 'accepted';
      // Sample operator additions alongside automatic tracking; reports also arrive by mailbox.
      const interactionSource = n % 20 === 19 ? 'operator' : 'public';
      const events =
        state !== 'accepted'
          ? []
          : recipientHistory(
              {
                key: `${key}/${resultId}`,
                sent,
                end,
                ...Object.fromEntries(
                  Object.entries(outcomes).map(([kind, members]) => [kind, members.has(n)]),
                ),
              },
              now,
            ).map(({ kind, at, slot }) => ({
              id: resultId * 100 + slot,
              recipient_id: resultId,
              email: person.email,
              time: iso(at),
              kind,
              source:
                kind === 'Email Sent'
                  ? 'application'
                  : kind === 'Email Reported' && interactionSource !== 'operator' && n % 2 === 0
                    ? 'mailbox'
                    : interactionSource,
              password_present: kind === 'Submitted Data' ? true : null,
              // Repeat requests can use a different client; manual events have no request metadata.
              client:
                interactionSource === 'public' &&
                (kind === 'Clicked Link' || kind === 'Submitted Data')
                  ? structuredClone(clients[(n + (slot % 10)) % clients.length])
                  : null,
            }));
      const attempts =
        state === 'ready'
          ? []
          : [
              {
                generation: 1,
                started: due,
                finished: sent,
                state,
                stage: failed ? 'Envelope' : 'Data',
                smtp_code: failed ? 550 : 250,
                message_id: `demo-${resultId}@example.test`,
              },
            ];
      return {
        ...person,
        participant: participants[n],
        id: resultId,
        rid: `demo-recipient-${resultId}`,
        state,
        due,
        attempts,
        events,
      };
    });
    return { header, created, end, results };
  });
}

export function drafts(now, domains) {
  const selection = { groups: [{ id: 1 }], template: { id: 1 }, page: { id: 1 }, smtp: { id: 1 } };
  return source.drafts.map((name, i) => ({
    id: i + 1,
    revision: 1,
    configuration: {
      name,
      url: domains[0].origin,
      selection,
      policy,
      launch_local: null,
      send_by_local: null,
      complete_by_local: null,
      working_hours: null,
      reporting_mode: 'identified',
    },
    step: i,
    created: iso(now - DAY),
    modified: iso(now - 3600),
    campaign_id: null,
    status: 'draft',
  }));
}
