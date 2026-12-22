// Values and helpers shared by every part of the sample data.
export const DAY = 86400;
export const iso = (seconds) => new Date(seconds * 1000).toISOString();
export const policy = { redirect_url: '', track_opens: true };

/** A named resource, last changed one day before the snapshot. */
export const resource = (now, name, i, fields) => ({
  id: i + 1,
  name,
  modified_date: iso(now - DAY),
  ...fields,
});
