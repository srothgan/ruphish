---
title: Schedule a campaign
description: Choose a launch time, spread initial sending across a window, and plan when the campaign ends.
sidebar:
  order: 22
---

Scheduling controls when messages become due for sending. It does not guarantee when they will reach an inbox.

## Send later

1. Open the campaign draft's schedule step.
2. Choose scheduled delivery.
3. Enter the launch date and time.
4. Check the displayed time zone and the resolved time in review.
5. Choose **Schedule campaign**.

The campaign is now launched, with sending waiting until its due time. A saved draft with the same time remains inactive until you launch it.

Changing your account's display time zone later does not move an existing campaign schedule.

## Spread messages across a period

Set **Initial sending window ends** to a time after launch. Ruphish distributes initial due times across the unique campaign audience.

For example, a launch at 09:00 with a window ending at 11:00 spreads the initial sending work across that period. Small audiences and short windows can give several recipients the same due time.

Without an end time, all initial messages become due at launch and are processed as capacity becomes available.

The end of the window is not a delivery deadline. Provider limits, retries, domain checks, or an outage can delay sending beyond it. It also does not complete the campaign; a [completion deadline](#end-the-campaign-automatically) does.

## Limit sending to working hours

Without this setting, a campaign can send at any time. To limit it:

1. Open the campaign draft's schedule step.
2. Turn on **Limit sending to working hours**. It starts with Monday to Friday, 09:00 to 17:00, in your account's time zone.
3. Choose the sending days, start, end, and time zone.
4. In review, check the hours and the **Earliest sending time**.

You can save a draft with unfinished hours, but you must complete them before review. Turning the setting off removes the hours. They are fixed at launch, and copying a campaign copies them. After launch, **Setup** shows the hours. API clients can set them as [`working_hours`](../../api/campaigns.md#working-hours).

If the end is earlier than the start, sending continues into the next day. For example, Friday 22:00 to 06:00 stays open until Saturday 06:00, even if Saturday is not a sending day.

Ruphish starts sending an email only during these hours, including retries and emails you retry yourself. An email already being submitted when the hours end may still finish.

Working hours do not move or redistribute the schedule. Emails that become due while sending is closed all wait for the next opening and are then sent one after another as capacity allows. For example, with hours from 09:00 to 17:00 and an initial sending window from 16:00 to 10:00 the next day, everything due overnight becomes eligible at 09:00. To avoid a large group at opening, choose a sending window that lies within the working hours.

Completing a campaign cancels emails that are still waiting for the next opening.

## End the campaign automatically

Without a completion deadline, a campaign stays open until you complete it. To end it at a planned time:

1. Open the campaign draft's schedule step.
2. Enter a date, time, and time zone under **Completion deadline**.
3. In review, check the resolved **Completion deadline**.

The deadline must be after the last planned email can be sent. That is the launch or, if later, the end of the initial sending window. If that time is outside the working hours, it is the next opening. Leave enough time after it for recipients to react.

At the deadline, Ruphish completes the campaign as described in [Complete a campaign](complete-or-delete-a-campaign.md#complete-a-campaign). Emails still waiting, including retries, are not sent.

You can [change or remove the deadline](complete-or-delete-a-campaign.md#complete-at-a-planned-time) after launch. Copying a campaign does not copy it.

## Check time zones

Schedule input follows your account's selected time zone or the browser's detected zone. If you enter a time for another zone, the **Resolved time** below it shows the same moment in your own zone. The review shows the resolved time and offset; use these to confirm the intended instant.

Near a daylight-saving change, a repeated local time uses its first occurrence. A local time that does not exist because the clock moves forward is shifted forward. Review such schedules carefully.

Working hours follow the clock of their own time zone, including when you or your recipients are elsewhere. When clocks move forward, the skipped time is lost, so a short window can disappear for that day. When clocks move back, a repeated time inside the hours allows sending both times.

You can change display preferences in [Your account](../your-account.md).

## When scheduled sending does not start

Check **Sending** for the affected recipients. Work may be waiting for working hours, capacity, a usable domain, or the installation's sending service.

While a started campaign has waiting emails outside its working hours, **Sending** shows when they can next be sent.

Schedules survive a restart. If sending is disabled for the installation process, ask the person hosting Ruphish to restore it. Recreating the campaign is not the first recovery step.

Use [Monitor sending](monitor-sending.md) to distinguish waiting, failed, and uncertain attempts.
