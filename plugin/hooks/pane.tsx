// The pane of /assay: which identity this chat is working from. It only draws. What was given and
// what has changed is judged by `assay loaded`, and Assay works the same without this file.
import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Loaded, Shown } from '../types'

const PANE = 'assay'
const shown = atom({ plugin: 'assay', key: 'shown' } as const, { loaded: null, failure: '' } as Shown, { shape: 'shown-1' })
// The layer that is unfolded.
const unfolded = atom({ plugin: 'assay', key: 'unfolded' } as const, '', { shape: 'unfolded-1' })

// After these a chat may have the UI text, or there may be a new commit.
const WATCHED = ['Edit', 'Write', 'Bash', 'PowerShell']

async function ask($: EngineInterface, ...more: string[]): Promise<Shown> {
  let root = ''
  try {
    root = ((await $.process.hookEnv()).CLAUDE_PLUGIN_ROOT ?? '').replaceAll('\\', '/')
    const answer = await $.process.run(
      [`${root}/server/assay.exe`, 'loaded', '--json', '--session', await $.session.id(), ...more],
      // Waiting for an audit to end takes as long as it takes, up to nine minutes.
      { cwd: await $.session.cwd(), timeoutMs: more.length > 0 ? 590_000 : 20_000 },
    )
    if (answer.exitCode !== 0) throw new Error(answer.stderr)
    return { loaded: JSON.parse(answer.stdout) as Loaded, failure: '' }
  } catch (error) {
    const why = (error instanceof Error ? error.message : String(error)).trim().split('\n')[0] ?? ''
    return { loaded: null, failure: `Assay could not be read${why ? ` (${why.slice(0, 200)})` : ''}. Run: ${root ? `${root}/server/assay.exe` : 'assay'} doctor` }
  }
}

let running: Promise<void> | null = null
let isStale = false
let isWaiting = false

/** A failed read keeps what was there and says why it is old. */
async function show($: EngineInterface, now: Shown): Promise<void> {
  await update($, shown, before => (now.failure ? { ...before, failure: now.failure } : now))
}

async function isOpen($: EngineInterface): Promise<boolean> {
  return (await $.ui.panes()).some(pane => pane.id === PANE)
}

/** An audit ends without a word to the chat when it passes: one program waits for that, no clock. */
async function waitForAudit($: EngineInterface): Promise<void> {
  if (isWaiting) return
  isWaiting = true
  try {
    let isBusy = true
    while (isBusy && (await isOpen($))) {
      const now = await ask($, '--after-audit')
      await show($, now)
      isBusy = now.loaded?.busy ?? false
    }
  } catch {
    // The next turn reads again.
  } finally {
    isWaiting = false
  }
}

async function readAgain($: EngineInterface): Promise<void> {
  try {
    while (isStale) {
      isStale = false
      const now = await ask($)
      await show($, now)
      if (now.loaded?.busy) void waitForAudit($)
    }
  } catch {
    // The next turn reads again.
  } finally {
    running = null
  }
}

/** Reads again; a call while one runs makes it run once more, so the last state is never missed. */
function refresh($: EngineInterface): Promise<void> {
  isStale = true
  running ??= readAgain($)
  return running
}

/** Nobody pays for a pane that is not open. */
async function refreshOpen($: EngineInterface): Promise<void> {
  try {
    if (await isOpen($)) await refresh($)
  } catch {
    // The next turn tries again.
  }
}

export const register: Register = on => {
  let isDrawn = false

  on('session.start', async ($, e, next) => {
    await $.command.register({ name: PANE, description: 'Show in a pane which project identity this chat is working from' })
    return next(e)
  })

  on('command.run', { command: 'assay' }, async $ => {
    isDrawn = true
    await $.ui.open({ id: PANE, title: 'Assay' })
    void refresh($)
    return { text: 'Assay pane opened.' }
  })

  on('turn.start', ($, e, next) => {
    if (!e.agentId) void refreshOpen($)
    return next(e)
  })

  // The hooks of the session start have given the text again by then, or will have when the next
  // turn starts.
  on('session.compact', async ($, e, next) => {
    const result = await next(e)
    if (!('skip' in result) && !e.agentId && e.trigger !== 'precompute') void refreshOpen($)
    return result
  })

  on('tool.call', async ($, e, next) => {
    const ran = await next(e)
    if (WATCHED.includes(e.tool)) void refreshOpen($)
    return ran
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    // A pane that outlived a reload has not read yet.
    if (!isDrawn) {
      isDrawn = true
      void refresh($)
    }
    const { Box, Button, Text } = $.ui.resolve(e)
    const { loaded, failure } = await read($, shown)
    const open = await read($, unfolded)
    // Columns line up only where every letter is as wide as the next.
    const name = (layer: string) => (e.surface === 'terminal' ? layer.padEnd(9) : `${layer} `)
    const toggle = (layer: string) => () => update($, unfolded, was => (was === layer ? '' : layer))
    if (!loaded) return <Text color={failure ? 'warning' : undefined} dimColor={!failure}>{failure || 'Reading…'}</Text>

    return (
      <Box flexDirection="column">
        {failure && <Text color="warning">{failure}</Text>}
        {loaded.project && (
          <Box flexDirection="column">
            <Text>
              <Text bold>PROJECT</Text>  {loaded.project}
            </Text>
            <Text>
              <Text bold>ASSAY</Text>  <Text color={loaded.on ? 'success' : 'warning'}>{loaded.on ? 'switched on' : 'switched off'}</Text>
            </Text>
          </Box>
        )}
        {loaded.line && <Text>{loaded.line}</Text>}
        {loaded.problem && <Text color="warning">{loaded.problem}</Text>}
        {loaded.given.length > 0 && (
          <Box flexDirection="column" marginTop={1}>
            <Text bold>IDENTITY IN THIS CHAT ({loaded.given.length})</Text>
            {loaded.given.map(g => (
              <Box key={`given-${g.layer}`} flexDirection="column">
                <Button key={`layer-${g.layer}`} plain label={`${open === g.layer ? '-' : '+'} ${name(g.layer)} ${g.when}`} onPress={toggle(g.layer)} />
                {g.note && (
                  <Box paddingLeft={2}>
                    <Text color="warning">{g.note}</Text>
                  </Box>
                )}
                {open === g.layer && (
                  <Box flexDirection="column" paddingLeft={2} marginBottom={1}>
                    <Text>{g.text}</Text>
                    {g.checks.length > 0 && <Text bold>Checks</Text>}
                    {g.checks.map((check, i) => (
                      <Text key={`check-${g.layer}-${i}`}>- {check}</Text>
                    ))}
                  </Box>
                )}
              </Box>
            ))}
          </Box>
        )}
        {loaded.missing.length > 0 && (
          <Box flexDirection="column" marginTop={1}>
            <Text bold>NOT IN THIS CHAT ({loaded.missing.length})</Text>
            {loaded.missing.map(m => (
              <Text key={`missing-${m.layer}`} dimColor>
                {'  '}{name(m.layer)} {m.why}
              </Text>
            ))}
          </Box>
        )}
        {loaded.audit && (
          <Box marginTop={1}>
            <Text>
              <Text bold>AUDIT</Text>  {loaded.audit}
            </Text>
          </Box>
        )}
      </Box>
    )
  })
}
