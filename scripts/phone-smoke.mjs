// Run through the isolated Rust test fixture in tests/loop/phone.rs.
import { chromium, webkit } from 'playwright'
import assert from 'node:assert/strict'
import { join } from 'node:path'
const engine = process.argv[2]
const url = process.env.HOVER_TEST_URL
assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/)
const browser = await { chromium, webkit }[engine].launch()
try {
  const page = await browser.newPage({
    viewport: { width: engine === 'webkit' ? 390 : 360, height: 800 },
    isMobile: true,
    hasTouch: true,
    colorScheme: engine === 'webkit' ? 'light' : 'dark',
  })
  page.setDefaultTimeout(8000)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  page.on('request', (req) => {
    if (new URL(req.url()).origin !== url) errors.push('External request')
  })
  const res = await page.goto(url)
  assert.match(res.headers()['content-security-policy'], /frame-ancestors 'none'/)
  assert.equal(res.headers()['cache-control'], 'no-store')
  const snap = async (name) => {
    assert.equal(
      await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
      true,
    )
    if (process.env.HOVER_TEST_SHOTS)
      await page.screenshot({
        path: join(process.env.HOVER_TEST_SHOTS, engine + '-' + name + '.png'),
      })
  }
  await snap('pair')
  await page.fill('#code', process.env.HOVER_TEST_CODE)
  await page.tap('#login button')
  await page.waitForSelector('#label')
  assert.equal(await page.inputValue('#code'), '')
  await page.fill('#label', 'Refresh Metrics')
  await page.tap('#send')
  await page.getByText('Waiting for approval on your computer').waitFor()
  await snap('review')
  assert.equal(await page.evaluate(() => localStorage.length + sessionStorage.length), 0)
  await page.tap('#stop')
  await page.getByText('Stopped.', { exact: false }).waitFor()
  await page.tap('#end')
  await page.getByText('Session ended').waitFor()
  assert.deepEqual(errors, [])
} finally {
  await browser.close()
}
