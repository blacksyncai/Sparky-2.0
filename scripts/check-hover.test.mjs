import { test } from 'node:test'
import assert from 'node:assert/strict'
import { setupSummary } from '../public/check-hover.js'

test('setup summary uses fixed status codes and excludes identifying input', () => {
  const secret = 'private-fixture-marker'
  const data = {
    prefs: {
      screen: true,
      pixels: false,
      vessel: 'compatible',
      compatible_url: secret,
      display_name: secret,
    },
    app_version: secret,
    mode: secret,
    executor: secret,
    sources: { local: secret },
    supports: { platform: secret, desktop_control: true },
    permissions: { accessibility: true, monitor_allowed: true, monitor: false },
  }
  const report = setupSummary(data, { vision: secret, text: 'passed', url: secret, mic: 'constructor' })
  assert.doesNotMatch(report, /private-fixture-marker|constructor/)
  assert.match(report, /Input access · available\nInput listener · offline/)
  assert.match(report, /Sharing · Text only/)
  assert.match(report, /text test · passed\nvision test · untested/)
})
