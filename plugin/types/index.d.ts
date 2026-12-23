/** A layer the chat was given: when, whether it has changed since, and the text as the chat got it. */
export type Given = { layer: string; when: string; note: string; text: string; checks: string[] }
/** A layer the chat was not given, and why. */
export type Missing = { layer: string; why: string }
/** What `assay loaded --json` prints. */
export type Loaded = {
  project: string
  /** Said instead of everything else, for instance where Assay is off. */
  line: string
  problem: string
  given: Given[]
  missing: Missing[]
  audit: string
  /** An audit runs or waits: the line will change by itself. */
  busy: boolean
}
export type Shown = { loaded: Loaded | null; failure: string }

declare module 'claude-code' {
  interface PluginState {
    assay: { shown: Shaped<Shown>; unfolded: Shaped<string> }
  }
}
