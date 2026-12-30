/** GitHub-only, synthetic pull test. No DSH profile, registration or live inbox. */
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { setTimeout as delay } from 'node:timers/promises'

const messages = 'http://127.0.0.1:18080'
const access = 'http://127.0.0.1:18092'
const product = 'Chat', sender = '@SENDER', reader = '@READER'
const { FIXTURE_SENDER: author, FIXTURE_READER: recipient } = process.env
const text = 'Проверка UTF-8: адресная доставка → одно сообщение'
const uuid = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/
const recent = '/messages/recent?limit=10&product=Chat'
const cursor = '/messages/read-cursor?role=%40READER&product=Chat'
let stage = 'isolated runner guard'

async function request(base, path, token, status = 200, body) {
  const headers = token ? { Authorization: `Bearer ${token}` } : {}
  if (body) headers['Content-Type'] = 'application/json'
  const res = await fetch(base + path, {
    method: body ? 'POST' : 'GET', headers, body: JSON.stringify(body),
    redirect: 'error', signal: AbortSignal.timeout(4000),
  })
  assert.equal(res.status, status)
  const raw = await res.text()
  if (status === 200) return path === '/metrics' ? raw : JSON.parse(raw)
}

async function counter(base, service, method, route) {
  const lines = (await request(base, '/metrics')).split('\n')
  const select = (name, labels) => lines.filter(line => line.startsWith(`${name}{`)
    && Object.entries(labels).every(([key, value]) => line.split('}')[0].split(/[{,]/).includes(`${key}="${value}"`)))
  const info = select(`${service.replace('-', '_')}_service_info`, { service })
  assert.equal(info.length, 1)
  assert.equal(Number(info[0].split('} ')[1]), 1)
  const hits = select('http_server_request_duration_seconds_count', {
    http_request_method: method, http_route: route, http_response_status_code: '200',
  })
  assert.ok(hits.length <= 1)
  return hits.length ? Number(hits[0].split('} ')[1]) : 0
}

const counts = () => Promise.all([
  counter(messages, 'messages', 'POST', 'messages/send'),
  counter(access, 'access-control', 'GET', 'access/can-write'),
])

async function projection(id) {
  for (let attempt = 0; attempt < 50; attempt++) {
    const view = await request(messages, recent, recipient)
    assert.ok(Array.isArray(view.messages))
    if (view.messages.length === 0) { await delay(100); continue }
    assert.equal(view.messages.length, 1)
    const row = view.messages[0]
    assert.equal(row.messageId, id)
    assert.equal(row.text, text)
    assert.equal(row.product, product)
    assert.equal(row.from, sender)
    assert.deepEqual(row.to, [{ product, role: reader }])
    assert.ok(Number.isSafeInteger(row.timestamp) && row.timestamp > 0)
    return row.timestamp
  }
  assert.fail('projection timeout')
}

async function run() {
  const [flag, mode, original, ...extra] = process.argv.slice(2)
  assert.equal(flag, '--isolated-runner')
  assert.equal(process.env.GITHUB_ACTIONS, 'true')
  assert.equal(process.env.GITHUB_REPOSITORY, 'Ekstrem/Chat.Rust')
  assert.equal(process.env.FIXTURE_RUNNER, 'github-hosted')
  assert.equal(process.platform, 'linux')
  assert.ok(['amd64', 'arm64'].includes(process.env.ARCH))
  assert.equal(process.arch, process.env.ARCH === 'amd64' ? 'x64' : 'arm64')
  assert.ok(author && recipient && author !== recipient)
  assert.ok(!extra.length && ((mode === 'send' && !original) || (mode === 'verify' && uuid.test(original))))

  stage = 'load pinned plugin'
  const { apply } = await import('../client/dsh-plugin-chat/index.js')
  const tools = new Map()
  const stop = apply({
    tools: { register(tool) {
      assert.ok(!tools.has(tool.name))
      tools.set(tool.name, tool)
      return () => tools.delete(tool.name)
    } },
    effect: fn => { void fn() },
  }, {
    baseUrl: messages, product, timeoutMs: 4000, tokensFile: '', push: { enabled: false, diagFile: '/dev/null' },
    tokens: { [`${sender}@${product}`]: author, [`${reader}@${product}`]: recipient },
  })
  const invoke = (name, role, args = {}) => tools.get(name).execute({ product, role, ...args },
    { agent: { session: { id: role === sender ? 'fixture-sender' : 'fixture-reader' } } })
  const expectCursor = async lastReadAt => assert.deepEqual(await request(messages, cursor, recipient),
    { product, role: reader, lastReadAt })
  try {
    stage = 'anonymous requests must fail'
    await request(messages, recent, null, 401)
    await request(access, '/access/rights?product=Chat&role=%40READER', null, 401)
    let id = original
    if (mode === 'send') {
      stage = 'role mismatch must fail before persistence'
      await request(messages, '/messages/send', recipient, 403,
        { correlationToken: randomUUID(), product, role: sender, to: reader, text: 'denied fixture' })
      assert.deepEqual((await request(messages, recent, recipient)).messages, [])
      await expectCursor(null)
      stage = 'fresh service counters'
      assert.deepEqual(await counts(), [0, 0])
      stage = 'plugin chat_send'
      const sent = await invoke('chat_send', sender, { to: reader, text })
      assert.equal(sent.sent, true)
      id = sent.messageId
      assert.match(id, uuid)
    }
    stage = 'HTTP recent recipient and message identity'
    const timestamp = await projection(id)
    const prefix = `[${new Date(timestamp).toISOString()}] ${sender}`
    const tail = `: ${text} (${id})`
    stage = 'plugin chat_recent via search'
    const history = await invoke('chat_recent', reader, { limit: 10 })
    assert.equal(history.detail, `последние сообщения:\n${prefix} → ${reader}@${product}${tail}`)
    if (mode === 'send') {
      stage = 'recent does not acknowledge the message'
      await expectCursor(null)
      stage = 'plugin chat_inbox once'
      const inbox = await invoke('chat_inbox', reader)
      assert.equal(inbox.detail, `инбокс ${reader}:\n${prefix}${tail}`)
    }
    stage = 'durable cursor and empty repeat inbox'
    await expectCursor(timestamp)
    assert.equal((await invoke('chat_inbox', reader)).detail, `инбокс ${reader}:\nсообщений нет`)
    await expectCursor(timestamp)
    assert.deepEqual(await invoke('chat_recent', reader, { limit: 10 }), history)
    if (mode === 'send') {
      stage = 'exactly one successful send and one write verdict'
      assert.deepEqual(await counts(), [1, 1])
    }
    process.stdout.write(id)
  } finally { stop() }
}

run().catch(error => {
  // Neither raw HTTP bodies nor tokens belong in CI output.
  const status = /^chat api (\d{3}):/.exec(error?.message)?.[1]
  console.error(`::error title=Chat client::${stage}${status ? ` HTTP ${status}` : ''}`)
  process.exitCode = 1
})
