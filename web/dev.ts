/// <reference types="bun" />
import index from './src/index.html'

const backend = new URL(Bun.env.RUSTY_PIPES ?? 'http://localhost:8080')

interface Relay {
  upstream?: WebSocket
}

const server = Bun.serve<Relay>({
  port: Number(Bun.env.PORT ?? 3000),
  development: { hmr: true, console: true },
  routes: { '/ui': index, '/ui/': index, '/': Response.redirect('/ui/') },
  async fetch(request, server) {
    const url = new URL(request.url)
    if (url.pathname === '/ws') {
      return server.upgrade(request, { data: {} }) ? undefined : new Response('Expected a WebSocket', { status: 400 })
    }
    const target = new URL(url.pathname + url.search, backend)
    try {
      return await fetch(target, {
        method: request.method,
        headers: { 'Content-Type': request.headers.get('Content-Type') ?? '' },
        body: request.body ? await request.arrayBuffer() : null
      })
    } catch {
      return new Response(`rusty-pipes isn't running at ${backend}`, { status: 502 })
    }
  },
  websocket: {
    open(client) {
      const upstream = new WebSocket(new URL('/ws', backend).href.replace('http', 'ws'))
      upstream.onmessage = event => client.send(event.data)
      upstream.onclose = () => client.close()
      client.data.upstream = upstream
    },
    message() {},
    close(client) {
      client.data.upstream?.close()
    }
  }
})

console.log(`Web UI at ${server.url}ui/, using rusty-pipes at ${backend}`)
