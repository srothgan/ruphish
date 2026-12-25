import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';
import { github } from './github.mjs';

const TITLE = 'Dependency security advisories';
const LABEL = 'type: dependencies';
const AUTHOR = 'github-actions[bot]';
const MARKER = '<!-- dependency-advisories -->';
const NPM_PROJECTS = [
  { directory: '.', area: 'Repository tooling' },
  { directory: 'crates/ruphish-ui/web', area: 'Admin interface' },
  { directory: 'website', area: 'Documentation website (docs build only)' },
];

// Findings and failed checks both exit with an error, so only a complete report counts as a result.
export function rustFindings({ status, stderr }) {
  const entries = stderr
    .split('\n')
    .filter((line) => line.startsWith('{'))
    .map((line) => JSON.parse(line));
  assert(
    entries.some(({ type }) => type === 'summary'),
    `cargo deny did not finish: ${stderr}`,
  );
  const findings = entries
    .filter(({ type, fields }) => type === 'diagnostic' && fields.severity === 'error')
    .map(({ fields }) => {
      const { name, version } = fields.graphs[0].Krate;
      return {
        area: 'Rust',
        package: `${name} ${version}`,
        severity: fields.code,
        title: fields.message,
        url: fields.advisory && `https://rustsec.org/advisories/${fields.advisory.id}`,
      };
    });
  assert(status === 0 || findings.length > 0, `cargo deny failed: ${stderr}`);
  return findings;
}

export function npmFindings({ stdout, stderr }, area) {
  let report;
  try {
    report = JSON.parse(stdout);
  } catch (error) {
    throw new Error(`npm audit did not finish for ${area}: ${stderr}`, { cause: error });
  }
  assert(report.vulnerabilities, `npm audit failed for ${area}: ${stdout}`);
  // String entries only name a dependency whose own entry holds the advisory.
  return Object.values(report.vulnerabilities).flatMap(({ via }) =>
    via
      .filter((advisory) => typeof advisory === 'object')
      .map(({ name, range, severity, title, url }) => ({
        area,
        package: `${name} ${range}`,
        severity,
        title,
        url,
      })),
  );
}

function line({ package: name, severity, title, url }) {
  const text = title.replace(/\s+/g, ' ').replaceAll('@', '@\u200b');
  return `- \`${name}\` (${severity}): ${text}${url ? ` ${url}` : ''}`;
}

export function issueBody(findings) {
  const areas = [...new Set(findings.map(({ area }) => area))];
  const sections = areas.map((area) => {
    const lines = findings.filter((finding) => finding.area === area).map(line);
    return `## ${area}\n\n${[...new Set(lines)].sort().join('\n')}`;
  });
  return [
    MARKER,
    'The daily dependency check found the advisories below. This issue is updated automatically and closes when none are left. Close it as not planned to accept the current list; a changed list opens a new issue.',
    ...sections,
  ].join('\n\n');
}

export async function report(request, findings) {
  const query = new URLSearchParams({
    creator: AUTHOR,
    labels: LABEL,
    state: 'all',
    per_page: '100',
  });
  const issues = (await request(`/issues?${query}`)).filter(({ body }) => body?.startsWith(MARKER));
  const open = issues.find(({ state }) => state === 'open');

  if (findings.length === 0) {
    if (open) {
      await request(`/issues/${open.number}`, {
        method: 'PATCH',
        body: { state: 'closed', state_reason: 'completed' },
      });
    }
    return;
  }

  const body = issueBody(findings);
  if (!open) {
    const [latest] = issues;
    if (latest?.state_reason === 'not_planned' && latest.body === body) {
      return;
    }
    await request('/issues', { method: 'POST', body: { title: TITLE, labels: [LABEL], body } });
    return;
  }
  if (open.body === body) {
    return;
  }
  // Editing an issue notifies nobody, so new advisories also get a comment. Comment first: if the
  // edit then fails, the next run repeats the comment instead of losing it.
  const known = new Set(open.body.split('\n'));
  const added = [...new Set(findings.map(line))].filter((entry) => !known.has(entry));
  if (added.length > 0) {
    await request(`/issues/${open.number}/comments`, {
      method: 'POST',
      body: { body: `New advisories:\n\n${added.join('\n')}` },
    });
  }
  await request(`/issues/${open.number}`, { method: 'PATCH', body: { body } });
}

function run(command, args) {
  const result = spawnSync(command, args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
  if (result.error) {
    throw result.error;
  }
  return result;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const findings = [
    ...rustFindings(run('cargo', ['deny', '--format', 'json', 'check', 'advisories'])),
    ...NPM_PROJECTS.flatMap(({ directory, area }) =>
      npmFindings(run('npm', ['audit', '--json', '--prefix', directory]), area),
    ),
  ];
  console.log(findings.length > 0 ? issueBody(findings) : 'No known advisories.');
  await report(github(process.env.GITHUB_REPOSITORY, process.env.GH_TOKEN), findings);
}
