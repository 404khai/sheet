import { DurableObject } from 'cloudflare:workers'
import DodoPayments from 'dodopayments'
import { minimumCents, readProfile, type Profile, type PurchaseStatus, type Sponsor, type SponsorFeed } from '../src/sponsors'

interface Env {
  SPONSORS: DurableObjectNamespace<Sponsors>
  CHECKOUT_LIMIT: RateLimit
  DODO_PAYMENTS_ENVIRONMENT?: 'test_mode' | 'live_mode'
  DODO_PAYMENTS_API_KEY?: string
  DODO_PAYMENTS_WEBHOOK_KEY?: string
  DODO_SPONSOR_PRODUCT_ID?: string
}

const noStore = { 'Cache-Control': 'private, no-store', 'Referrer-Policy': 'no-referrer' }
const reply = (status: number, body: unknown = {}) => Response.json(body, { status, headers: noStore })
const live = (env: Env) => env.DODO_PAYMENTS_ENVIRONMENT === 'live_mode'
// The old domain stays accepted for webhooks and checkouts that still use it.
const production = ['https://usesheet.xyz', 'https://sheet.dipxsy.app']
const day = 86_400_000

function configured(env: Env) {
  return Boolean(env.DODO_PAYMENTS_WEBHOOK_KEY && env.DODO_SPONSOR_PRODUCT_ID?.startsWith('pdt_')
    && env.DODO_PAYMENTS_API_KEY?.startsWith(live(env) ? 'dodo_live_' : 'dodo_test_'))
}

function dodo(env: Env) {
  return new DodoPayments({
    bearerToken: env.DODO_PAYMENTS_API_KEY,
    webhookKey: env.DODO_PAYMENTS_WEBHOOK_KEY,
    environment: live(env) ? 'live_mode' : 'test_mode',
    timeout: 6000,
    maxRetries: 0,
  })
}

// A fixed-price product ignores the cart amount. Only offer variable one-time USD prices.
async function productMinimum(client: DodoPayments, productId: string) {
  const { price } = await client.products.retrieve(productId)
  if (price.type !== 'one_time_price' || !price.pay_what_you_want || price.currency !== 'USD'
    || !Number.isSafeInteger(price.price) || price.discount_bps || price.discount || price.purchasing_power_parity) {
    console.error('Use a USD one-time Pay What You Want product without discounts for Sheet.')
    return null
  }
  return Math.max(minimumCents, price.price)
}

async function pricing(env: Env) {
  const productId = env.DODO_SPONSOR_PRODUCT_ID
  if (!productId || !configured(env)) return reply(503)
  const minimum = await productMinimum(dodo(env), productId)
  if (minimum === null) return reply(503)
  // Reopening the dialog can reuse the quote. Checkout always checks the latest price.
  return Response.json({ minimumCents: minimum, test: !live(env) }, {
    headers: { 'Cache-Control': 'private, max-age=60' },
  })
}

async function checkout(request: Request, env: Env, store: DurableObjectStub<Sponsors>) {
  if (request.headers.get('Content-Type')?.split(';')[0] !== 'application/json') return reply(415)
  if (!request.headers.has('Content-Length') || Number(request.headers.get('Content-Length')) > 1024) return reply(413)
  const order = await request.json<{ profile: unknown; cents: number }>().catch(() => null)
  const profile = readProfile(order?.profile)
  if (!profile || !order || !Number.isSafeInteger(order.cents) || order.cents <= 0) return reply(400)

  const productId = env.DODO_SPONSOR_PRODUCT_ID
  if (!productId || !configured(env)) return reply(503)
  const client = dodo(env)
  const minimum = await productMinimum(client, productId)
  if (minimum === null) return reply(503)
  if (order.cents < minimum) return reply(422, { minimumCents: minimum })

  const ref = crypto.randomUUID()
  const origin = new URL(request.url).origin
  // UPI needs both an Indian billing address and INR. Leave payment methods
  // unrestricted so Dodo can offer all options eligible for the buyer's device.
  const india = request.cf?.country === 'IN'
  const session = await client.checkoutSessions.create({
    product_cart: [{ product_id: productId, quantity: 1, amount: order.cents }],
    metadata: { source: 'sheet_sponsor', sheet_order: ref, sponsor_name: profile.name, sheet_usd_cents: String(order.cents) },
    ...(india && { billing_address: { country: 'IN' }, billing_currency: 'INR' }),
    customization: { checkout_variant: 'standard', show_order_details: true },
    feature_flags: {
      allow_currency_selection: true,
      allow_customer_editing_country: true,
      allow_discount_code: true,
      redirect_immediately: true,
    },
    return_url: `${origin}/api/sponsors/return/${ref}`,
    cancel_url: `${origin}/api/sponsors/cancel`,
  })
  const url = session.checkout_url && new URL(session.checkout_url)
  if (!url || url.protocol !== 'https:' || !url.hostname.endsWith('.dodopayments.com') || !session.session_id) return reply(502)
  await store.start(ref, session.session_id, productId, order.cents, profile)
  return reply(200, { url: url.href })
}

async function webhook(request: Request, env: Env, store: DurableObjectStub<Sponsors>) {
  if (!configured(env)) return reply(503)
  const id = request.headers.get('webhook-id')
  if (!id) return reply(401)
  let event: DodoPayments.UnwrapWebhookEvent
  try {
    event = dodo(env).webhooks.unwrap(await request.text(), {
      headers: {
        'webhook-id': id,
        'webhook-timestamp': request.headers.get('webhook-timestamp') ?? '',
        'webhook-signature': request.headers.get('webhook-signature') ?? '',
      },
    })
  } catch {
    return reply(401)
  }
  switch (event.type) {
    case 'payment.succeeded':
    case 'payment.failed':
    case 'payment.cancelled':
    case 'refund.succeeded':
    case 'dispute.opened':
    case 'dispute.challenged':
    case 'dispute.accepted':
    case 'dispute.expired':
    case 'dispute.lost':
    case 'dispute.cancelled':
    case 'dispute.won':
      if (!await store.receive(id, event.data.payment_id, event.type)) return reply(503)
  }
  return reply(200)
}

export default {
  async fetch(request, env) {
    const { origin, pathname } = new URL(request.url)
    const source = request.headers.get('Origin')
    const get = request.method === 'GET'
    const post = request.method === 'POST'
    if (live(env) && !production.includes(origin)) return reply(403)
    const store = env.SPONSORS.getByName(live(env) ? 'live' : 'test')
    try {
      if (post && pathname === '/api/sponsors/webhook') return await webhook(request, env, store)
      // Strip provider query parameters (which can include billing email) before loading the site.
      const returned = pathname.match(/^\/api\/sponsors\/return\/([a-f0-9-]{36})$/)
      if (get && (returned || pathname === '/api/sponsors/cancel')) {
        return new Response(null, { status: 303, headers: { ...noStore, Location: '/#sponsor=' + (returned?.[1] ?? 'cancelled') } })
      }

      if ((source && source !== origin) || (post && !source)) return reply(403)
      if (get && pathname === '/api/sponsors') return await store.fetch(request)
      const quote = get && pathname === '/api/sponsors/pricing'
      if (quote || (post && pathname === '/api/sponsors/checkout')) {
        const key = (quote ? 'pricing:' : 'checkout:') + (request.headers.get('CF-Connecting-IP') ?? 'local')
        if (!(await env.CHECKOUT_LIMIT.limit({ key })).success) return reply(429)
        return quote ? await pricing(env) : await checkout(request, env, store)
      }
      const status = pathname.match(/^\/api\/sponsors\/status\/([a-f0-9-]{36})$/)
      if (get && status) return reply(200, { status: await store.status(status[1]) })
      return reply(404)
    } catch (error) {
      // Neither the SDK error body nor the request may be logged (both can contain customer data).
      console.error('Sponsor request failed', error instanceof DodoPayments.APIError ? error.status : 'internal')
      return reply(502)
    }
  },
} satisfies ExportedHandler<Env>

type Order = {
  ref: string; session: string; product: string; cents: number
  status: PurchaseStatus; payment: string | null; checked: number
}

function hasDiscount(payment: DodoPayments.Payment) {
  return Boolean(payment.discounts?.some(item => item.discount_id) || payment.discount_id)
}

function validTotal(payment: DodoPayments.Payment, cents: number) {
  const { currency, total_amount: total, metadata } = payment
  const tax = payment.tax ?? 0
  if (!Number.isSafeInteger(total) || total < 0 || !Number.isSafeInteger(tax) || tax < 0 || tax > total) return false
  const discounted = hasDiscount(payment)
  // Older USD-only sessions had no original-price metadata. Only accept those
  // with their original exact amount check.
  if (metadata.sheet_usd_cents !== undefined && metadata.sheet_usd_cents !== String(cents)) return false
  if (currency === 'USD' && !discounted) return total === cents || total - tax === cents
  if (metadata.sheet_usd_cents !== String(cents) || (!discounted && !total)) return false
  return currency === 'USD' ? total - tax <= cents : /^[A-Z]{3}$/.test(currency)
}

export class Sponsors extends DurableObject<Env> {
  private sql = this.ctx.storage.sql

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env)
    this.sql.exec(`CREATE TABLE IF NOT EXISTS orders (
      ref TEXT PRIMARY KEY, session TEXT UNIQUE, product TEXT, cents INTEGER, profile TEXT,
      created INTEGER, checked INTEGER DEFAULT 0, status TEXT DEFAULT 'pending',
      payment TEXT UNIQUE, paid INTEGER
    );
    CREATE TABLE IF NOT EXISTS deliveries (id TEXT PRIMARY KEY, received INTEGER);
    CREATE INDEX IF NOT EXISTS paid ON orders (paid DESC);`)
  }

  private feed(): SponsorFeed {
    const rows = this.sql.exec<{ id: number; profile: string }>(
      "SELECT rowid AS id, profile FROM orders WHERE status IN ('active', 'tested') ORDER BY paid DESC LIMIT 4",
    )
    const people = rows.toArray().map(({ id, profile }): Sponsor => ({ id, ...JSON.parse(profile) }))
    return { people, enabled: configured(this.env), test: !live(this.env) }
  }

  async fetch(request: Request) {
    if (request.headers.get('Upgrade') !== 'websocket') return reply(200, this.feed())
    const [client, server] = Object.values(new WebSocketPair())
    this.ctx.acceptWebSocket(server)
    server.send(JSON.stringify(this.feed()))
    return new Response(null, { status: 101, webSocket: client })
  }

  async start(ref: string, session: string, product: string, cents: number, profile: Profile) {
    this.sql.exec('INSERT INTO orders (ref,session,product,cents,profile,created) VALUES (?,?,?,?,?,?)',
      ref, session, product, cents, JSON.stringify(profile), Date.now())
    if (!await this.ctx.storage.getAlarm()) await this.ctx.storage.setAlarm(Date.now() + day)
  }

  private order(ref: string) {
    return this.sql.exec<Order>('SELECT * FROM orders WHERE ref = ?', ref).toArray()[0]
  }

  async receive(delivery: string, payment: string, event: string) {
    // Serialize reconciliation with return-page checks. Always re-read Dodo's current
    // payment so a delayed success cannot restore a refunded sponsor.
    return this.ctx.blockConcurrencyWhile(async () => {
      if (this.sql.exec('SELECT 1 FROM deliveries WHERE id = ?', delivery).toArray().length) return true
      // An exception escaping this block resets the object and all connected browsers.
      try {
        await this.reconcile(payment, { delivery, event })
        return true
      } catch {
        return false
      }
    })
  }

  async status(ref: string): Promise<PurchaseStatus | 'unknown'> {
    return this.ctx.blockConcurrencyWhile(async () => {
      const row = this.order(ref)
      if (!row) return 'unknown'
      if ((row.status === 'pending' || row.status === 'failed')
        && Date.now() - row.checked >= 5000 && configured(this.env)) {
        this.sql.exec('UPDATE orders SET checked = ? WHERE ref = ?', Date.now(), ref)
        try {
          const session = await dodo(this.env).checkoutSessions.retrieve(row.session)
          if (session.payment_id) await this.reconcile(session.payment_id, { session })
        } catch {
          return 'pending'
        }
      }
      return this.order(ref).status
    })
  }

  private async reconcile(id: string, options: { delivery?: string; event?: string; session?: DodoPayments.CheckoutSessionStatus }) {
    const { delivery, event } = options
    const client = dodo(this.env)
    const payment = await client.payments.retrieve(id)
    const ref = payment.metadata?.sheet_order
    if (typeof ref !== 'string' || payment.metadata.source !== 'sheet_sponsor') return
    const row = this.order(ref)
    if (!row || payment.payment_id !== id || payment.checkout_session_id !== row.session
      || (row.payment && row.payment !== id)) return

    // Let Dodo retry if its read API hasn't caught up with this notification yet.
    if (event === 'payment.succeeded' && payment.status !== 'succeeded') throw new Error('Pending payment')
    if (event === 'refund.succeeded' && !payment.refund_status) throw new Error('Pending refund')
    let status: PurchaseStatus
    if (payment.status === 'succeeded') {
      const cart = payment.product_cart
      if (cart?.length !== 1 || cart[0].product_id !== row.product || cart[0].quantity !== 1
        || !validTotal(payment, row.cents)) throw new Error('Checkout mismatch')
      if (payment.currency !== 'USD' || hasDiscount(payment)) {
        // Dodo applies FX, taxes and discount codes after the server sets the USD cart.
        // Confirm that the final payment belongs to that exact, paid checkout.
        const session = options.session ?? await client.checkoutSessions.retrieve(row.session)
        if (session.id !== row.session || session.payment_id !== id || session.payment_status !== 'succeeded') {
          throw new Error('Checkout not confirmed')
        }
      }
      const reversed = payment.refund_status === 'full'
        || payment.disputes.some(item => !['dispute_won', 'dispute_cancelled'].includes(item.dispute_status))
      status = reversed ? 'revoked' : live(this.env) ? 'active' : 'tested'
    } else if (!row.payment && (payment.status === 'failed' || payment.status === 'cancelled')) {
      status = 'failed'
    } else return

    const now = Date.now()
    this.ctx.storage.transactionSync(() => {
      this.sql.exec(`UPDATE orders SET status=?, checked=?, payment=?, paid=COALESCE(paid, ?) WHERE ref=?`,
        status, now, status === 'failed' ? null : id, status === 'failed' ? null : now, ref)
      if (delivery) this.sql.exec('INSERT INTO deliveries VALUES (?,?)', delivery, now)
    })
    if (delivery && !await this.ctx.storage.getAlarm()) await this.ctx.storage.setAlarm(now + day)
    if (status !== row.status) {
      const message = JSON.stringify(this.feed())
      for (const socket of this.ctx.getWebSockets()) {
        if (socket.readyState === WebSocket.OPEN) socket.send(message)
      }
    }
  }

  async alarm() {
    const cutoff = Date.now() - 7 * day
    this.sql.exec('DELETE FROM orders WHERE payment IS NULL AND created < ?', cutoff)
    this.sql.exec('DELETE FROM deliveries WHERE received < ?', cutoff)
    if (this.sql.exec('SELECT 1 FROM orders WHERE payment IS NULL UNION ALL SELECT 1 FROM deliveries LIMIT 1').toArray().length) {
      await this.ctx.storage.setAlarm(Date.now() + day)
    }
  }
}
