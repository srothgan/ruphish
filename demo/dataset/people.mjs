// Recipients, their groups, and administration accounts.
import source from './people.json' with { type: 'json' };
import { iso, resource } from './common.mjs';

const roles = { admin: 'Admin', user: 'User', viewer: 'Viewer' };

export function people(now) {
  const recipients = Array.from({ length: 617 }, (_, n) => ({
    first_name: source.first_names[n % source.first_names.length],
    last_name:
      source.last_names[Math.floor(n / source.first_names.length) % source.last_names.length],
    email: `person${String(n + 1).padStart(3, '0')}@example.test`,
    position: source.departments[n % source.departments.length],
  }));
  const groups = source.departments.map((name, i) =>
    resource(now, name, i, {
      targets: recipients.filter((_, n) => n % source.departments.length === i),
    }),
  );
  groups.push(
    resource(now, 'New starters', 4, { targets: recipients.slice(0, 12) }),
    resource(now, 'Next exercise audience', 5, { targets: [] }),
  );
  const users = source.users.map((u, i) => ({
    id: i + 1,
    username: u.username,
    role: {
      slug: u.role,
      name: roles[u.role],
      description: 'Synthetic demonstration account',
    },
    password_change_required: u.reset ?? false,
    account_locked: u.locked ?? false,
    api_key: 'demo-key-not-a-real-credential',
    last_login: iso(now - (i + 1) * 3600),
  }));
  return { recipients, groups, users };
}
