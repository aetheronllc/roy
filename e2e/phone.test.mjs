// The phone page signs requests with an HMAC of its own, since browsers offer theirs only to
// https pages. Node has a proper one to compare with.

import assert from 'node:assert/strict'
import { createHmac, randomBytes } from 'node:crypto'
import { test } from 'node:test'
import '../src-tauri/phone/app.js'

test('the signature is a real HMAC-SHA256', () => {
  for (let i = 0; i < 300; i++) {
    const key = randomBytes(32)
    const text = randomBytes(i).toString('base64') + 'Привет 🌊'.repeat(i % 3)
    assert.equal(globalThis.hmac(key, text), createHmac('sha256', key).update(text).digest('hex'), `length ${i}`)
  }
})
