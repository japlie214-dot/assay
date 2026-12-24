// Run with `claude plugin test plugin`; not part of the package.
import { expect, test } from 'claude-code/testing'

const PANE = {
  plugin: 'assay', component: 'Pane', requestId: 'assay', surface: 'terminal',
  props: { title: 'Assay', isFocused: false, bodyColumns: 60, placement: 'dock', scroll: { offset: 0, bodyRows: 30 }, view: {} },
} as const
const out = (stdout: string, exitCode = 0, stderr = '') => ({
  value: { exitCode, stdout, stderr, isStdoutTruncated: false, isStderrTruncated: false },
})
// As `assay loaded --json` prints it.
const LOADED = {
  project: 'demo', on: true, line: '', problem: '', busy: false, audit: 'a59a2ee  passed',
  given: [
    { layer: 'soul', when: 'at the start 20:31, again after compaction 21:07', note: '', text: 'It is quiet.', checks: ['It never speaks first.'] },
    { layer: 'voice', when: 'at the start 20:31', note: 'changed since: this chat has the older text', text: 'Short words.', checks: [] },
  ],
  missing: [{ layer: 'ui', why: 'comes with the first interface file (*.css)' }],
}
let panes: any[] = []
let asked: string[][] = []

function engine(on: any, answer: (argv: string[]) => any) {
  panes = [{ id: 'assay', title: 'Assay', isShown: true, isFocused: false, isPlaced: true }]
  asked = []
  on('command.register', () => ({ value: { command: 'assay' } }))
  on('ui.open', () => ({ value: { isPlaced: true } }))
  on('ui.panes', () => ({ value: panes }))
  on('process.hookEnv', () => ({ value: { CLAUDE_PLUGIN_ROOT: 'C:/p' } }))
  on('session.id', () => ({ value: 'abc' }))
  on('session.cwd', () => ({ value: 'C:/work' }))
  on('session.start', (_: unknown, e: any) => ({ cwd: e.cwd }))
  on('turn.start', (_: unknown, e: any) => ({ turnId: e.turnId }))
  on('session.compact', () => ({ messages: [{ role: 'user', text: 'summary', toolUses: [], toolResults: [] }] }))
  on('tool.call', () => ({ result: {} }))
  on('process.run', (_: unknown, e: any) => {
    asked.push([...e.argv])
    return answer(e.argv)
  })
}
async function until(find: () => Promise<unknown>) {
  for (let i = 0; i < 300; i++) {
    const found = await find()
    if (found) return found
    await Promise.resolve()
  }
  return null
}
const start = ($: any) => $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })

test('layers are listed with when, and unfold to what the chat got', async ($, on) => {
  engine(on, () => out(JSON.stringify(LOADED)))
  await start($)
  const ui = await $.ui.mount(PANE)
  const text = (t: RegExp) => until(() => ui.find({ type: 'Text', text: t }))
  expect(await text(/IDENTITY IN THIS CHAT \(2\)/)).toBeTruthy()
  expect(asked[0]).toEqual(['C:/p/server/assay.exe', 'loaded', '--json', '--session', 'abc'])
  expect(await text(/PROJECT {2}demo/)).toBeTruthy()
  expect(await text(/ASSAY {2}switched on/)).toBeTruthy()
  expect(await text(/^changed since/)).toBeTruthy()
  expect(await text(/NOT IN THIS CHAT \(1\)/)).toBeTruthy()
  expect(await text(/ui +comes with the first interface file/)).toBeTruthy()
  expect(await text(/a59a2ee {2}passed/)).toBeTruthy()
  expect(await ui.find({ type: 'Text', text: /It is quiet/ })).toBeFalsy()
  await ui.press({ key: 'layer-soul' } as any)
  expect(await text(/It is quiet\./)).toBeTruthy()
  expect(await text(/It never speaks first/)).toBeTruthy()
  await ui.press({ key: 'layer-soul' } as any)
  expect(await ui.find({ type: 'Text', text: /It is quiet/ })).toBeFalsy()
  await ui.unmount()
})

test('a closed pane starts no program', async ($, on) => {
  engine(on, () => out(JSON.stringify(LOADED)))
  await start($)
  panes = []
  for (const tool of ['Write', 'Bash', 'Read']) await $.tool.call({ tool } as any)
  await $.turn.start({ turnId: 't1', prompt: 'x' } as any)
  for (let i = 0; i < 100; i++) await Promise.resolve()
  expect(asked.length).toBe(0)
})

test('an open pane reads again after a file and at a turn, not after a read', async ($, on) => {
  engine(on, () => out(JSON.stringify(LOADED)))
  await start($)
  await $.tool.call({ tool: 'Read' } as any)
  for (let i = 0; i < 100; i++) await Promise.resolve()
  expect(asked.length).toBe(0)
  await $.tool.call({ tool: 'Write' } as any)
  await until(async () => asked.length === 1)
  expect(asked.length).toBe(1)
})

test('one line is all there is where Assay is off', async ($, on) => {
  engine(on, () => out(JSON.stringify({ ...LOADED, project: 'notes', on: false, given: [], missing: [], audit: '', line: 'Nothing is checked here. Ask Claude to switch it on.' })))
  await start($)
  const ui = await $.ui.mount(PANE)
  expect(await until(() => ui.find({ type: 'Text', text: /PROJECT {2}notes/ }))).toBeTruthy()
  expect(await ui.find({ type: 'Text', text: /ASSAY {2}switched off/ })).toBeTruthy()
  expect(await ui.find({ type: 'Text', text: /CHAT|AUDIT/ })).toBeFalsy()
  await ui.unmount()
})

test('a read that fails says why', async ($, on) => {
  engine(on, () => out('', 1, 'state.json cannot be read\nmore'))
  await start($)
  const ui = await $.ui.mount(PANE)
  expect(await until(() => ui.find({ type: 'Text', text: /could not be read \(state\.json cannot be read\)/ }))).toBeTruthy()
  await ui.unmount()
})

test('while an audit runs one program waits for its end', async ($, on) => {
  let ended = false
  engine(on, argv => {
    if (argv.includes('--after-audit')) ended = true
    return out(JSON.stringify({ ...LOADED, busy: !ended, audit: ended ? 'a59a2ee  passed' : 'a59a2ee  running' }))
  })
  await start($)
  const ui = await $.ui.mount(PANE)
  expect(await until(() => ui.find({ type: 'Text', text: /passed/ }))).toBeTruthy()
  expect(asked.filter(a => a.includes('--after-audit')).length).toBe(1)
  await ui.unmount()
})
