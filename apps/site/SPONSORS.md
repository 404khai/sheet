# Sheet sponsorships

The hero opens a one-time Dodo Payments checkout for Murmur Pro. The proceeds fund Sheet’s Apple Developer membership. The four most recent confirmed sponsors appear in the hero. There is no public fundraising total.

## Connect Dodo Payments

Use a separate product for Sheet so the existing Murmur checkout stays unchanged. In each Dodo environment, set up a **one-time USD product** with [Pay What You Want](https://docs.dodopayments.com/developer-resources/dynamic-pricing-checkout) enabled and no discounts or purchasing power parity. The form reads the product minimum when opened and enforces a floor of $5. A $10 product minimum gives $10, $25 and $50 presets plus a custom amount. Describe the lifetime Murmur Pro access and its manual delivery by email. Confirm the offer and selling domain with Dodo under its [merchant policy](https://docs.dodopayments.com/miscellaneous/merchant-acceptance) before accepting real payments.

Create a [webhook](https://docs.dodopayments.com/api-reference/webhooks/create-webhook) in the matching Dodo environment. Subscribe to these events.

- `payment.succeeded`, `payment.failed`, `payment.cancelled`
- `refund.succeeded`
- `dispute.opened`, `dispute.challenged`, `dispute.accepted`, `dispute.expired`, `dispute.lost`, `dispute.cancelled`, `dispute.won`

| Environment | Cloudflare Worker | Webhook URL |
| --- | --- | --- |
| Test | `sheet-sponsor-preview` | `https://sheet-sponsor-preview.d4deepanshu723.workers.dev/api/sponsors/webhook` |
| Live | `sheet-site` | `https://sheet.dipxsy.app/api/sponsors/webhook` |

Create an API key that can read products and payments and create and read checkout sessions. Set the three values as **secrets** under the Worker's Settings → Variables and Secrets, or use Wrangler from `apps/site`. The commands prompt for the values. Keep them out of source control and browser settings.

### Test first

Use the test product ID, test webhook signing secret and test API key, in that order.

```sh
bunx wrangler secret put DODO_SPONSOR_PRODUCT_ID -c wrangler.sponsors.jsonc
bunx wrangler secret put DODO_PAYMENTS_WEBHOOK_KEY -c wrangler.sponsors.jsonc
bunx wrangler secret put DODO_PAYMENTS_API_KEY -c wrangler.sponsors.jsonc
```

Open the [test site](https://sheet-sponsor-preview.d4deepanshu723.workers.dev/) in two windows. Complete a checkout with a Dodo test payment method. Check that the second window receives the avatar, the payment has `source=sheet_sponsor` in its metadata, and the webhook delivery succeeded. A full test refund should remove the avatar. Test purchases stay on the test Worker.

### Activate production

Repeat with the corresponding **live** product ID, signing secret and API key. The production button appears automatically once the Worker has all three settings. Removing the API key disables checkout and webhook processing.

```sh
bunx wrangler secret put DODO_SPONSOR_PRODUCT_ID
bunx wrangler secret put DODO_PAYMENTS_WEBHOOK_KEY
bunx wrangler secret put DODO_PAYMENTS_API_KEY
```

## Deliver Murmur Pro manually

In Dodo Payments, open successful payments for the Sheet product, check the payment is still in good standing, and send Murmur Pro access to the checkout email. Use the payment ID to track which orders you have fulfilled. The metadata includes the sponsor display name and Sheet order reference. Sheet has no access to Murmur accounts.

## How it works

The Worker creates a hosted checkout with one server-selected product and the chosen amount in USD cents. It saves the public profile and private order details in a SQLite Durable Object. Dodo collects billing details. The site strips Dodo’s query parameters on return and checks the order on the server.

The Worker verifies each raw webhook with the Dodo SDK, reads the current payment from Dodo, and checks its checkout session, product, quantity, currency and amount. A return visit can also verify the payment through Dodo’s API. The browser cannot mark a purchase paid. Replayed deliveries are idempotent. Full refunds and unresolved or lost disputes remove the credit. Won or cancelled disputes restore it when the payment is still valid.

The public feed contains display names, optional handles and a local identifier. Avatars use GitHub first, then [unavatar for X](https://unavatar.io/), then an initial. Sheet does not save checkout emails or card details. The Worker cleans up abandoned orders and delivery IDs after seven days.

Run `bun run dev` for local test mode. Run `bun run check`, `bun run test` and `bun run build` to verify changes. The integration tests use a local Workers runtime, signed events and an isolated Dodo API fixture. Use `bun run deploy:sponsors` to update the test site and `bun run deploy` to update production.
