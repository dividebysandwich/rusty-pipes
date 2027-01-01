/// <reference types="bun" />
import tailwind from 'bun-plugin-tailwind'

const result = await Bun.build({
  entrypoints: ['src/index.html'],
  outdir: '../assets/web',
  target: 'browser',
  compile: true,
  minify: true,
  plugins: [tailwind],
  define: { 'process.env.NODE_ENV': '"production"' }
})
for (const output of result.outputs) {
  console.log(`${output.path} (${Math.round(output.size / 1024)} KB)`)
}
