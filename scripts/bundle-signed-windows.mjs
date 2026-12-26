// Rebuild just the NSIS wrapper around an already signed native executable.
// Tauri must not rewrite the bundle marker after signing.
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, readFileSync, mkdtempSync, cpSync } from 'node:fs'
import { resolve, join } from 'node:path'
import { strict as assert } from 'node:assert'

const arch = process.argv[2]
assert(['x64', 'arm64'].includes(arch))
const target = (arch === 'arm64' ? 'aarch64' : 'x86_64') + '-pc-windows-msvc'
const binary = resolve('payload/reflexdesk.exe')
const cli = resolve('node_modules/@tauri-apps/cli/tauri.js')
mkdirSync('artifacts', { recursive: true })
const stage = mkdtempSync(resolve('artifacts/signed-'))
const cargo = join(stage, 'src-rust')
for (const path of ['Cargo.toml', 'Cargo.lock', 'build.rs', 'Info.plist', 'capabilities', 'icons', 'native', 'src', 'tauri.conf.json']) {
  cpSync(resolve('src-rust', path), join(cargo, path), {
    recursive: true, filter: (file) => file !== resolve('src-rust/src/bin'),
  })
}
const out = join(stage, 'target')
const bin = join(out, target, 'release')
const version = JSON.parse(readFileSync('package.json')).version
const name = 'Sparky_' + version + '_' + arch + '-setup.exe'
mkdirSync(bin, { recursive: true })
copyFileSync(binary, join(bin, 'reflexdesk.exe'))
execFileSync(process.execPath, [cli, 'bundle', '--bundles', 'nsis', '--target', target, '--ci',
  '--no-sign', '--no-binary-patching', '--config', '{"bundle":{"publisher":"Hover"}}'], {
  cwd: cargo, stdio: 'inherit', env: { ...process.env, CARGO_TARGET_DIR: out },
})
mkdirSync('release')
copyFileSync(join(bin, 'bundle/nsis', name), join('release', name))
