import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8')
const source = app.match(/^async function review\(allow\) \{\n[\s\S]*?\n\}$/m)[0]

test('A late refusal of an old approval leaves the newer card’s reason alone', async () => {
  const reason = { textContent: '' }
  let refuse
  const card = {
    reviewId: 'first',
    confirmed: false,
    $: () => reason,
    all: () => [],
    send: () => new Promise((_, reject) => (refuse = reject)),
  }
  runInNewContext(source, card)

  const late = card.review(true)
  Object.assign(card, { reviewId: 'second', confirmed: false })
  reason.textContent = 'Deletes a file'
  refuse(new Error('Approval no longer active'))
  await late
  assert.equal(reason.textContent, 'Deletes a file')

  const current = card.review(true)
  refuse(new Error('Approval no longer active'))
  await current
  assert.equal(reason.textContent, 'This approval is no longer active.')
})
