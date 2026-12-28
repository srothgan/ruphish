---
title: Complete or delete a campaign
description: End a campaign while keeping its results, or remove its records.
sidebar:
  order: 24
---

Complete a campaign when the exercise has ended and you want to keep its results. Delete it when you intend to remove the campaign and its associated history.

## Complete a campaign

1. Open the launched campaign.
2. Choose **Complete campaign**.
3. Review the confirmation and complete the action.
4. Open **Results** to review the retained history.

Completion stops future ordinary sending and closes campaign tracking to new public interactions. It also stops new report events from reporting mailboxes.

Emails already submitted cannot be recalled. An attempt already in progress can still settle, and a mailbox acknowledgement for an already-recorded report can still finish.

Saved results remain available for analysis, correction, and export. A campaign's saved learning-page link can remain available after completion, provided its domain remains eligible.

### Complete at a planned time

A campaign with a completion deadline completes by itself at that time, with the same effects as **Complete campaign**. You can still complete it earlier. API clients can plan, move, or remove the [completion deadline](../../api/campaigns.md#completion-deadline).

If Ruphish was not running at that time, it completes the campaign when it starts again.

## Delete a campaign

1. [Export](../results/export-results.md) any records you need to keep.
2. Open the campaign and choose **Delete**.
3. Read the confirmation and confirm the deletion.

Deletion removes the campaign and associated application records, including its saved learning-page link. There is no undo action for deleting a campaign.

This does not delete the reusable resources you selected. Remove unwanted groups, templates, pages, profiles, or domains separately after checking their other uses.

Downloaded exports, backups, and copies delivered to other systems are outside this deletion. Handle those copies in their respective systems.

## Remove a draft

Delete an unlaunched draft from **Campaigns** when you no longer need its saved setup. This sends no messages.

A draft that has already launched points to its campaign and cannot be reused as an ordinary editable draft. Deleting the launched campaign does not make that old draft launchable again.
