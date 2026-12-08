# Pending TikTok half — read this at the top of every cadence run

`autonomy status` → `awaiting_manual_upload` only scans TODAY's plan, so a half-delivered
slot from a PREVIOUS day does NOT show up there. Anything listed below is owed and invisible
to the status command. Delete a line only after the TikTok post is verified `PUBLISH_COMPLETE`.

| slug | topic | slot | YouTube | TikTok |
|---|---|---|---|---|
| `funniest-fanum-moments-auto-20260813-032718-6` | Funniest Fanum Moments | 2026-08-12#6 | ✓ gYyjVI_MxzU (2026-08-13T18:37:21Z) | **OWED** — window opened 2026-08-13T20:29:54Z |

Stage dir: `outbox/funniest-fanum-moments-auto-20260813-032718-6/`
Video: `funniest-fanum-moments-auto-20260813-032718-6.mp4`
sha256: `e49ae6ca824167d06ce75d9266c7ce3fd3e119aa019bf04e7baeef286557544e`

After publishing, append the tiktok line to `uploads.log` AND update the slot's
`resolution.publication_id` in `autonomy.json` (2026-08-12 plan) to
`direct:v1:youtube=gYyjVI_MxzU;tiktok=<publish_id>`.

Caption: topic + neutral tags only (`#fyp #foryou #viral #funny #comedy` + Fanum).
