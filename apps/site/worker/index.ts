import { guides, homePaths, origin } from '../src/pages'
import sponsors, { Sponsors } from './sponsors'

export { Sponsors }

const oldHost = 'sheet.dipxsy.app'

// Workers Assets normally gives these variants a temporary 307. Redirect
// known pages directly to the sitemap URL, even from the previous host.
const aliases = new Map<string, string>()
for (const path of [...Object.values(homePaths), ...Object.values(guides).map(guide => guide.path)]) {
  aliases.set(path + 'index.html', path)
  if (path === '/') continue
  const bare = path.slice(0, -1)
  aliases.set(bare, path)
  aliases.set(bare + '.html', path)
}

type Env = Parameters<typeof sponsors.fetch>[1] & { ASSETS: Fetcher }

export default {
  async fetch(request, env) {
    const { hostname, pathname, search } = new URL(request.url)
    // Stays ahead of the redirect: webhooks and open checkouts may still use the old domain.
    if (pathname === '/api/sponsors' || pathname.startsWith('/api/sponsors/')) return sponsors.fetch(request, env)
    const guide = pathname.match(/^\/features\/(import|play|review)\/?$/)
    if (guide) return Response.redirect(`${origin}/${search}#${guide[1]}`, 301)
    const canonical = aliases.get(pathname)
    if (hostname === oldHost || canonical) return Response.redirect(origin + (canonical ?? pathname) + search, 301)
    return env.ASSETS.fetch(request)
  },
} satisfies ExportedHandler<Env>
