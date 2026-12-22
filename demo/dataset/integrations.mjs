// Sending profiles, domains, webhooks, reporting mailboxes, and installation features.
import source from './integrations.json' with { type: 'json' };
import { DAY, resource } from './common.mjs';

export const features = Object.freeze(source.features);

export function integrations(now) {
  const smtp = [
    'Awareness team',
    'Training team',
    'Uncertain submission',
    'Untested sender',
    'Updated sender',
  ].map((name, i) =>
    resource(now, name, i, {
      test_generation: i === 4 ? 2 : 1,
      interface_type: 'SMTP',
      host: 'smtp.example.test:587',
      from_address: `${name} <awareness@example.test>`,
      username: '',
      has_password: false,
      headers: [],
      ignore_cert_errors: false,
    }),
  );
  const profile_tests = [
    { profile_id: 1, kind: 'email', outcome: 'accepted', ago: 3600 },
    { profile_id: 1, kind: 'connection', outcome: 'passed', ago: 3500 },
    { profile_id: 2, kind: 'email', outcome: 'accepted', ago: 7200 },
    {
      profile_id: 2,
      kind: 'connection',
      outcome: 'failed',
      ago: 3000,
      code: 'smtp_authentication_failed',
      smtp_code: 535,
    },
    {
      profile_id: 3,
      kind: 'email',
      outcome: 'unknown',
      ago: 2800,
      code: 'profile_test_interrupted',
    },
    { profile_id: 5, kind: 'email', outcome: 'accepted', ago: 5400 },
  ].map((sample, index) => ({
    id: `demo-profile-test-${index + 1}`,
    profile_id: sample.profile_id,
    generation: 1,
    kind: sample.kind,
    operator: 1,
    email: sample.kind === 'email' ? 'operator@example.test' : null,
    started_at: now - sample.ago - 2,
    finished_at: now - sample.ago,
    outcome: sample.outcome,
    code: sample.code ?? '',
    smtp_code: sample.smtp_code ?? null,
  }));
  const domains = ['Awareness exercises', 'Pending verification', 'Disabled training domain'].map(
    (name, i) => ({
      id: i + 1,
      name,
      origin: `https://${['awareness', 'pending', 'disabled'][i]}.example.test`,
      hostname: `${['awareness', 'pending', 'disabled'][i]}.example.test`,
      enabled: i !== 2,
      revision: 1,
      txt_name: `_ruphish.${['awareness', 'pending', 'disabled'][i]}.example.test`,
      txt_value: 'demo-verification-only',
      challenge_expires: now + DAY,
      checked_at: now - 3600,
      verified_until: i === 0 ? now + DAY : 0,
      control: i === 0,
      dns: i === 0,
      routing: i === 0,
      tls: i === 0,
      code: i === 0 ? 'verified' : 'dns_pending',
      status: i === 0 ? 'verified' : 'unverified',
      eligible: i === 0,
      checking: false,
      active_check: null,
      history: [],
      next_check_at: now + 3600,
      campaigns: 0,
      verification: {
        required: true,
        status: i === 0 ? 'verified' : 'unverified',
        expires_at: i === 0 ? now + DAY : null,
        next_check_at: now + 3600,
      },
    }),
  );
  const run = (id, failed, webhook) => ({
    id,
    event_id: webhook ? id : null,
    attempt: webhook ? 1 : null,
    started: now - id * 300,
    finished: now - id * 300 + 2,
    status: webhook ? (failed ? 503 : 200) : null,
    code: failed ? 'connection_failed' : 'ok',
    matched: webhook ? 0 : 12,
    rejected: 0,
  });
  const webhooks = source.webhooks.map((w, i) => ({
    id: i + 1,
    name: w.name,
    url: `https://hooks.example.test/${w.path}`,
    is_active: w.active,
    revision: 1,
    has_secret: true,
    history: [run(i + 1, w.failed, true)],
  }));
  const mailboxes = source.mailboxes.map((name, i) => ({
    id: i + 1,
    name,
    enabled: i === 0,
    host: 'imap.example.test',
    port: 993,
    username: `reports${i + 1}@example.test`,
    has_password: true,
    tls: true,
    ignore_cert_errors: false,
    folder: 'INBOX',
    restrict_domain: 'example.test',
    delete_reported: false,
    frequency: 300,
    revision: 1,
    last_check: now - 300,
    reset_required: false,
    last_success: now - 300,
    next_check: now + 300,
    running: false,
    code: i === 0 ? 'ok' : 'connection_failed',
    history: [run(i + 1, i !== 0, false)],
  }));
  return { smtp, profile_tests, domains, webhooks, mailboxes };
}
