import { origin } from '../src/pages'
import sponsors, { Sponsors } from './sponsors'

export { Sponsors }

const oldHost = 'sheet.dipxsy.app'

type Env = Parameters<typeof sponsors.fetch>[1] & { ASSETS: Fetcher }

export default {
  async fetch(request, env) {
    const { hostname, pathname, search } = new URL(request.url)
    // Stays ahead of the redirect: webhooks and open checkouts may still use the old domain.
    if (pathname === '/api/sponsors' || pathname.startsWith('/api/sponsors/')) return sponsors.fetch(request, env)
    const guide = pathname.match(/^\/features\/(import|play|review)\/?$/)
    if (guide) return Response.redirect(`${origin}/${search}#${guide[1]}`, 301)
    if (hostname === oldHost) return Response.redirect(origin + pathname + search, 301)
    return env.ASSETS.fetch(request)
  },
} satisfies ExportedHandler<Env>
