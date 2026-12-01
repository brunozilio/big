import { execFileSync } from 'node:child_process'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import { defineConfig, type Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import { fileURLToPath } from 'node:url'

const server = process.env.SERVER_URL ?? 'http://127.0.0.1:3000'
const mock = process.env.VITE_MOCK ?? '0'

const vendors: [string, RegExp][] = [
  ['vendor-react', /\/node_modules\/(react|react-dom|scheduler|react-router|react-router-dom|@remix-run\/router)\//],
  ['vendor-ui', /\/node_modules\/(clsx|tailwind-merge|class-variance-authority)\//],
  ['vendor-motion', /\/node_modules\/(framer-motion|motion-dom|motion-utils)\//],
  ['vendor-radix', /\/node_modules\/(@radix-ui|@floating-ui|react-remove-scroll|react-remove-scroll-bar|react-style-singleton|use-callback-ref|use-sidecar|aria-hidden)\//],
  ['vendor-editor', /\/node_modules\/(@tiptap|prosemirror-[^/]+|tiptap-markdown|markdown-it|markdown-it-task-lists|linkifyjs|tippy\.js|@popperjs)\//],
  ['vendor-code', /\/node_modules\/(@codemirror|@lezer|@marijn|style-mod|w3c-keyname|crelt)\//],
  ['vendor-markdown', /\/node_modules\/(react-markdown|remark-[^/]+|mdast-[^/]+|micromark[^/]*|unified|unist-[^/]+|hast-[^/]+|vfile[^/]*)\//],
  ['vendor-charts', /\/node_modules\/(recharts|recharts-scale|react-smooth|victory-vendor|d3-[^/]+|decimal\.js-light|internmap)\//],
  ['vendor-avatars', /\/node_modules\/@dicebear\//],
]

function vendorChunk(id: string): string | undefined {
  return vendors.find(([, match]) => match.test(id))?.[0]
}

const IMAGES: Record<string, string> = { svg: 'image/svg+xml', png: 'image/png' }

function mockBrand(): Plugin {
  return {
    name: 'mock-brand',
    configureServer(dev) {
      dev.middlewares.use(async (request, response, next) => {
        const name = request.url?.match(/^\/api\/branding\/(logo|favicon)(\?|$)/)?.[1]
        if (!name) return next()
        for (const [extension, type] of Object.entries(IMAGES)) {
          const bytes = await readFile(fileURLToPath(new URL(`../${name}.${extension}`, import.meta.url))).catch(() => null)
          if (!bytes) continue
          response.setHeader('content-type', type)
          return response.end(bytes)
        }
        next()
      })
    },
  }
}

function checkout(): string {
  const here = fileURLToPath(new URL('..', import.meta.url))
  try {
    return dirname(resolve(here, execFileSync('git', ['rev-parse', '--git-common-dir'], { cwd: here, encoding: 'utf8' }).trim()))
  } catch {
    return here
  }
}

const SHELVES = ['content/connectors', 'content/providers', 'src/connectors', 'connectors', 'providers']

function names(folder: string): string[] {
  return existsSync(folder) ? readdirSync(folder, { withFileTypes: true }).filter((one) => one.isDirectory()).map((one) => one.name) : []
}

function installedLogos(): Record<string, string> {
  const core = checkout()
  const around = dirname(core)
  const folders = [core, ...names(around).map((name) => resolve(around, name)).filter((folder) => existsSync(resolve(folder, '.git')))]
  const found = folders.flatMap((folder) => SHELVES.flatMap((shelf) => names(resolve(folder, shelf)).map((name) => [name, resolve(folder, shelf, name, 'logo.svg')] as const)))
  return Object.fromEntries(found.filter(([, file]) => existsSync(file)).map(([name, file]) => [name, readFileSync(file, 'utf8')]))
}

export default defineConfig({
  base: './',
  plugins: mock === '1' ? [react(), mockBrand()] : [react()],
  resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
  define: { 'import.meta.env.VITE_MOCK': JSON.stringify(mock), 'import.meta.env.VITE_MOCK_LOGOS': JSON.stringify(mock === '1' ? installedLogos() : {}) },
  server: { port: 5199, proxy: { '/api': { target: server, changeOrigin: true } } },
  build: { target: 'es2020', chunkSizeWarningLimit: 600, rollupOptions: { output: { manualChunks: vendorChunk } } },
})
