// Compare the executable inside NSIS to the portable build. Tauri patches
// exactly one bundle-type marker when creating a normal NSIS installer.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import { unzipSync } from 'fflate'

const [, , arch, root = 'release', version = JSON.parse(readFileSync('package.json')).version] = process.argv
assert(['x64', 'arm64'].includes(arch))
const zip = readFileSync(join(root, 'Sparky-Windows-' + arch + '.zip'))
const binary = Buffer.from(unzipSync(zip)['Sparky.exe'])
assert.equal(binary.readUInt16LE(0), 0x5a4d)
const pe = binary.readUInt32LE(60)
assert.equal(binary.readUInt32LE(pe), 0x4550)
assert.equal(binary.readUInt16LE(pe + 4), arch === 'arm64' ? 0xaa64 : 0x8664)
const marker = '__TAURI_BUNDLE_TYPE_VAR_'
const i = binary.indexOf(marker + 'UNK')
assert(i >= 0)
binary.write('NSS', i + marker.length)
const tmp = mkdtempSync(join(tmpdir(), 'hover-payload-'))
try {
  const installer = join(root, 'Sparky_' + version + '_' + arch + '-setup.exe')
  execFileSync(process.platform === 'win32' ? '7z' : '7zz', ['x', '-y', '-o' + tmp, installer, 'reflexdesk.exe'])
  const payload = join(tmp, 'reflexdesk.exe')
  assert(binary.equals(readFileSync(payload)), 'Unexpected installer payload')
  if (process.platform === 'win32')
    execFileSync(process.execPath, ['scripts/launch-smoke.mjs', payload, '--timeout', '120'], { stdio: 'inherit' })
  console.log('Verified Windows installer payload for ' + arch)
} finally {
  rmSync(tmp, { recursive: true, force: true })
}
