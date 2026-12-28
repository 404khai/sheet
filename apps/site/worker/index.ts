import sponsors, { Sponsors } from './sponsors'

export { Sponsors }

const oldHost = 'sheet.dipxsy.app'
const site = 'https://usesheet.xyz'

type Env = Parameters<typeof sponsors.fetch>[1] & { ASSETS: Fetcher }

export default {
  async fetch(request, env) {
    const { hostname, pathname, search } = new URL(request.url)
    // Stays ahead of the redirect: webhooks and open checkouts may still use the old domain.
    if (pathname === '/api/sponsors' || pathname.startsWith('/api/sponsors/')) return sponsors.fetch(request, env)
    if (hostname === oldHost) return Response.redirect(site + pathname + search, 301)
    return env.ASSETS.fetch(request)
  },
} satisfies ExportedHandler<Env>
