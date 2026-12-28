import assert from 'node:assert/strict'
import { once } from 'node:events'
import { test } from 'node:test'
import { build } from 'esbuild'
import { Miniflare, Response, convertV4MiniflareOptions } from 'miniflare'
import { Webhook } from 'standardwebhooks'

const script = (await build({
  entryPoints: ['worker/sponsors.ts'], bundle: true, write: false, format: 'esm', external: ['cloudflare:workers'],
})).outputFiles[0].text
const secret = 'whsec_' + Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString('base64')
const endpoint = 'https://sheet.dipxsy.app/api/sponsors'
const product = 'pdt_unit_test'
const profile = { name: ' Sky ', github: '@sky', x: '@sky_1' }

// Exercise the real SDK, signatures, SQLite and WebSocket transport without external calls.
function setup(t, bindings = {}) {
  const state = {
    cart: undefined,
    lookups: 0,
    price: { type: 'one_time_price', currency: 'USD', pay_what_you_want: true, price: 500 },
    payment: {
      payment_id: 'pay_1', checkout_session_id: 'cks_1', currency: 'USD', total_amount: 955,
      status: 'succeeded', product_cart: [{ product_id: product, quantity: 1 }], disputes: [],
      customer: { email: 'private@example.org' },
    },
  }
  const mf = new Miniflare(convertV4MiniflareOptions({
    script, modules: true, compatibilityDate: '2026-10-01',
    durableObjects: { SPONSORS: { className: 'Sponsors', useSQLite: true } },
    ratelimits: { CHECKOUT_LIMIT: { namespace_id: '1002', simple: { limit: 10, period: 60 } } },
    bindings: {
      DODO_PAYMENTS_API_KEY: 'dodo_test_fixture',
      DODO_SPONSOR_PRODUCT_ID: product,
      DODO_PAYMENTS_WEBHOOK_KEY: secret,
      ...bindings,
    },
    async outboundService(request) {
      const url = new URL(request.url)
      const live = bindings.DODO_PAYMENTS_ENVIRONMENT === 'live_mode'
      assert.equal(url.origin, live ? 'https://live.dodopayments.com' : 'https://test.dodopayments.com')
      assert.equal(request.headers.get('authorization'), 'Bearer ' + (bindings.DODO_PAYMENTS_API_KEY ?? 'dodo_test_fixture'))
      if (url.pathname === '/products/' + product) return Response.json({ price: state.price })
      if (url.pathname === '/checkouts') {
        state.cart = await request.json()
        state.payment.metadata = state.cart.metadata
        return Response.json({ session_id: 'cks_1', checkout_url: 'https://test.checkout.dodopayments.com/cks_1' })
      }
      if (url.pathname === '/checkouts/cks_1') return Response.json({ id: 'cks_1', payment_id: 'pay_1' })
      assert.equal(url.pathname, '/payments/pay_1')
      state.lookups++
      return Response.json(state.payment)
    },
  }))
  t.after(() => mf.dispose())
  const get = path => mf.dispatchFetch(endpoint + path, { redirect: 'manual' })
  const checkout = (overrides = {}, origin = new URL(endpoint).origin) => mf.dispatchFetch(endpoint + '/checkout', {
    method: 'POST', headers: { origin, 'content-type': 'application/json' },
    body: JSON.stringify({ profile, cents: 955, ...overrides }),
  })
  const deliver = (type, id = crypto.randomUUID(), tamper = false) => {
    const body = JSON.stringify({ type, data: { payment_id: 'pay_1' } })
    const now = new Date()
    return mf.dispatchFetch(endpoint + '/webhook', {
      method: 'POST',
      headers: {
        'webhook-id': id,
        'webhook-timestamp': String(Math.floor(now.getTime() / 1000)),
        'webhook-signature': new Webhook(secret).sign(id, now, body),
      },
      body: tamper ? body + ' ' : body,
    })
  }
  const feed = async () => (await get('')).json()
  return { mf, state, checkout, get, deliver, feed }
}

test('checkout validates the profile and amount and fails closed on misconfiguration', async t => {
  const { get, checkout, state } = setup(t)
  assert.equal((await get('/mock')).status, 404)
  assert.equal((await checkout({}, 'https://other.invalid')).status, 403)
  for (const invalid of [{ cents: 0 }, { cents: 500.5 }, { profile: { name: ' ' } },
    { profile: { ...profile, github: 'bad--handle' } }, { profile: { ...profile, x: 'x.io/path' } }]) {
    assert.equal((await checkout(invalid)).status, 400)
  }
  state.price.pay_what_you_want = false
  assert.equal((await checkout()).status, 503)
  assert.equal(state.cart, undefined)
  const unconfigured = setup(t, { DODO_PAYMENTS_WEBHOOK_KEY: '' })
  assert.equal((await unconfigured.feed()).enabled, false)
  assert.equal((await unconfigured.checkout()).status, 503)
})

test('a $10 Dodo minimum allows $10 and higher orders and rejects only smaller amounts', async t => {
  const { get, checkout, state } = setup(t)
  state.price.price = 1000
  assert.deepEqual(await (await get('/pricing')).json(), { minimumCents: 1000, test: true })
  const low = await checkout({ cents: 999 })
  assert.equal(low.status, 422)
  assert.deepEqual(await low.json(), { minimumCents: 1000 })
  assert.equal(state.cart, undefined)
  assert.equal((await checkout({ cents: 1000 })).status, 200)
  assert.equal(state.cart.product_cart[0].amount, 1000)
  const second = setup(t)
  second.state.price.price = 1000
  assert.equal((await second.checkout({ cents: 2500 })).status, 200)
  assert.equal(second.state.cart.product_cart[0].amount, 2500)
})

test('checkout rechecks a changed price and never increases the selected amount', async t => {
  const { get, checkout, state } = setup(t)
  state.price.price = 100
  assert.equal((await (await get('/pricing')).json()).minimumCents, 500)
  state.price.price = 1250
  const response = await checkout({ cents: 1000 })
  assert.equal(response.status, 422)
  assert.deepEqual(await response.json(), { minimumCents: 1250 })
  assert.equal(state.cart, undefined)
})

test('verified payments alone publish, duplicate and reordered events cannot restore a refund', { timeout: 15000 }, async t => {
  const { mf, checkout, get, deliver, state, feed } = setup(t)
  const socket = (await mf.dispatchFetch(endpoint, { headers: { Upgrade: 'websocket' } })).webSocket
  const next = () => once(socket, 'message').then(([event]) => JSON.parse(event.data))
  const initial = next()
  socket.accept()
  t.after(() => socket.close())
  assert.deepEqual(await initial, { people: [], enabled: true, test: true })
  const response = await checkout({ product_id: 'pdt_other' })
  assert.equal(response.status, 200)
  assert.deepEqual(await response.json(), { url: 'https://test.checkout.dodopayments.com/cks_1' })
  assert.deepEqual(state.cart.product_cart, [{ product_id: product, quantity: 1, amount: 955 }])
  const ref = state.cart.metadata.sheet_order
  assert.equal(state.cart.return_url, endpoint + '/return/' + ref)
  const redirect = await get('/return/' + ref + '?status=succeeded&email=private@example.org')
  assert.equal(redirect.headers.get('location'), '/#sponsor=' + ref)
  assert.equal((await deliver('payment.succeeded', 'bad', true)).status, 401)
  assert.equal(state.lookups, 0)
  assert.deepEqual((await feed()).people, [])

  const added = next()
  assert.equal((await deliver('payment.succeeded', 'good')).status, 200)
  const { people } = await added
  assert.deepEqual(people, [{ id: 1, name: 'Sky', github: 'sky', x: 'sky_1' }])
  assert.equal((await deliver('payment.succeeded', 'good')).status, 200)
  assert.equal(state.lookups, 1)
  assert.deepEqual(await (await get('/status/' + ref)).json(), { status: 'tested' })
  state.payment.refund_status = 'full'
  const removed = next()
  assert.equal((await deliver('refund.succeeded')).status, 200)
  assert.deepEqual((await removed).people, [])
  assert.equal((await deliver('payment.succeeded')).status, 200)
  assert.deepEqual((await feed()).people, [])
})

test('return checks the server-side session and ignores an unrelated payment', async t => {
  const { state, checkout, get, deliver, feed } = setup(t, {
    DODO_PAYMENTS_ENVIRONMENT: 'live_mode', DODO_PAYMENTS_API_KEY: 'dodo_live_fixture',
  })
  assert.equal((await checkout({ profile: { name: 'Mina' } })).status, 200)
  const ref = state.cart.metadata.sheet_order
  state.payment.checkout_session_id = 'cks_other'
  await deliver('payment.succeeded')
  assert.deepEqual((await feed()).people, [])
  state.payment.checkout_session_id = 'cks_1'
  assert.deepEqual(await (await get('/status/' + ref)).json(), { status: 'active' })
  assert.deepEqual((await feed()).people, [{ id: 1, name: 'Mina', github: '', x: '' }])
  state.payment.disputes = [{ dispute_status: 'dispute_opened' }]
  await deliver('dispute.opened')
  assert.deepEqual((await feed()).people, [])
  state.payment.disputes[0].dispute_status = 'dispute_won'
  await deliver('dispute.won')
  assert.equal((await feed()).people.length, 1)
})

test('the receipt must match the order, retries can recover and tax is allowed', async t => {
  const { state, checkout, deliver, feed } = setup(t)
  assert.equal((await checkout()).status, 200)
  const payment = state.payment
  payment.status = 'failed'
  assert.equal((await deliver('payment.failed')).status, 200)
  assert.deepEqual((await feed()).people, [])
  payment.status = 'succeeded'
  payment.product_cart[0].product_id = 'pdt_other'
  assert.equal((await deliver('payment.succeeded', 'retry')).status, 503)
  payment.product_cart[0].product_id = product
  payment.total_amount = 500
  assert.equal((await deliver('payment.succeeded', 'retry')).status, 503)
  assert.deepEqual((await feed()).people, [])
  payment.total_amount = 1055
  payment.tax = 100
  assert.equal((await deliver('payment.succeeded', 'retry')).status, 200)
  assert.equal((await feed()).people.length, 1)
})
