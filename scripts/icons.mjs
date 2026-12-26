// Build the paired Dock states from the same artwork as the console.
import { Resvg } from '@resvg/resvg-js'
import { readFileSync, writeFileSync, mkdtempSync, copyFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { execFileSync } from 'node:child_process'
const svg = readFileSync('scripts/brand.svg', 'utf8')
const active = svg.replace(
  '</svg>',
  '<circle fill="#1c1512" cx="800" cy="800" r="150"/><path d="M730 773l70 70 70-70" fill="none" stroke="#fff" stroke-width="34" stroke-linecap="round" stroke-linejoin="round"/></svg>',
)
const render = (art, size) => new Resvg(art, { fitTo: { mode: 'width', value: size } }).render().asPng()
const tmp = mkdtempSync(join(tmpdir(), 'dock-'))
writeFileSync('src-rust/icons/active.png', render(active, 512))
writeFileSync(join(tmp, 'logo.png'), render(svg, 1024))
execFileSync('node_modules/.bin/tauri', ['icon', join(tmp, 'logo.png'), '--output', tmp], { stdio: 'ignore' })
for (const file of ['icon.png', 'icon.ico', 'icon.icns'])
  copyFileSync(join(tmp, file), 'src-rust/icons/' + file)
