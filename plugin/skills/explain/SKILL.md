---
name: explain
description: Explain the key point with one small TUI diagram.
disable-model-invocation: true
---

Explain only the key point, mostly with a TUI diagram. People can't take in much at once, so read deeply but show very little. Don't change any code.

## Find the key point

Look for the principle behind the details: the one rule, cause, or structure that explains the rest. Check it against the code. If it's still a guess, say so.

## Draw it

Pick the one view that answers the question:

- **What is it?** Modules, what each one is responsible for, and how they depend on each other
- **How does it work?** Data flow or control flow
- **Why does it happen?** The path from cause to symptom
- **What changes?** As-is and to-be, drawn the same way so the difference stands out

For example:

```text
as-is   CLI ──▶ parse ──▶ run
        API ──▶ parse ──▶ run      same rule in two places

to-be   CLI ─┐
             ├─▶ parse ──▶ run     one rule, one place
        API ─┘
```

Draw only what the point needs. If the diagram doesn't make sense at a glance, make it simpler.

## Write around it

Put the conclusion in one sentence above the diagram. Below it, add at most three short lines, and don't repeat what the diagram already shows.

Write in the user's language, but keep common technical terms in English. Don't make up terms or use analogies.

## If the user doesn't get it

Don't add more detail. Remove some, or use a different view. If a phrase is unclear, replace it with a small example using real code or values.
