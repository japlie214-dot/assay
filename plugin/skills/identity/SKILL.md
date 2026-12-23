---
name: identity
description: Write or change what this project wants to be (soul, craft, voice, glossary, UI), which Assay loads in every session and holds each commit against. Use when the user asks to describe, set, change or check the project's identity, tone, wording, look or principles.
---
# The project's identity

The program is `"${CLAUDE_PLUGIN_ROOT}/server/assay.exe"`; in PowerShell put `& ` before the quoted path. Below it is written as `assay`.

The identity belongs to the user. Write it only when they ask, show them the text, and save it only after they agree.

| Layer | Answers |
|---|---|
| `soul` | Why does it exist, what does it believe, how does it treat people? |
| `craft` | How is it built: what is never traded away, what is refused? |
| `voice` | How does it speak: messages, errors, documents? |
| `glossary` | Which word means what, and which words are not used? |
| `ui` | How does it look and move? Loaded only when an interface file is touched |

## Write one
1. Read what is there: `assay identity show`, the README, real messages and screens of the software. Quote the project to itself; do not invent a character for it.
2. Ask the user only what the project cannot tell you, for instance what it should never become.
3. Write one file per layer in a temporary folder:

   ```markdown
   Two or three short paragraphs, or a list. At most 1,500 characters: every session pays for them.

   Applies to: web/**, *.css

   ## Checks
   - Every error message names what the person can do next.
   - No message has an exclamation mark.
   ```

   `Applies to:` is for `ui` only.
4. Show it to the user. After their yes: `assay identity set voice <file>`, once for each layer, then `assay identity check`.

## Checks are the part that matters
An audit goes through them one by one and quotes the one that is broken, so each must be true or false for a given piece of software. At most 12 for a layer; five good ones beat twelve.

| Not a check | A check |
|---|---|
| Warm and helpful | Every error names the fix |
| Fast | The list appears before the numbers are loaded |
| Clean code | No function outside `store` opens the database |
| Simple | A new user finishes the first task without reading the documentation |
