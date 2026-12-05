# 0013 Ingest routes by endpoint and dedupes by the source's own event id
Status: accepted
Date: 2026-11-28
## Context
A webhook arrives before any tenant context exists, and nothing inside it can be trusted to say which tenant it belongs to. Servers with SEP-3415 events can deliver the same event by webhook, poll and stream, and their `webhook-id` names the message, not the event.
## Decision
- `webhook_endpoints` maps `(source, route_key)` to tenant, scope, connection and the vault id of the signing secret. Only members write it. A new role, `app_ingest`, may read that table and `event_subscriptions` and nothing else, so ingest can find the tenant without any tenant context. Everything after the lookup runs under that tenant's own context.
- The dedupe key is `(tenant_id, source, external_id)`. For SEP-3415 `external_id` is `{connection_id}:{eventId}`, so one upstream event is one row whichever mode carried it, and two servers that reuse an id do not collide. For the poll fallback it is the item's id plus a fingerprint of its content.
- Signature failures of every kind (missing, malformed, wrong, stale, unknown route) get the same 401.
- Ingest never calls a plugin. It builds `events/*` requests and reads answers through `McpCaller` and `McpStreamer`, which the dispatcher implements.
## Options considered
Put the tenant id in the URL (guessable, and a forged tenant id is the whole attack). Read `connections` directly (breaks the rule that crates do not read each other's tables). Use `webhook-id` as the dedupe key (a re-emit gets a new one and would store twice).
## Consequences
Registering a route key must be checked by the connect flow (P5) so a tenant cannot claim another tenant's GitHub installation or Slack app id before its owner does. A secret written to the vault by a subscribe that then fails stays behind until the vault can delete one. The dispatcher must refuse any non-read-only tool call made by ingest's system principal, because the poll fallback may call `tools/call`.
