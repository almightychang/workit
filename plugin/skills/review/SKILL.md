---
name: review
description: Review the design, implementation, and tests.
disable-model-invocation: true
---

Read `${CLAUDE_PLUGIN_ROOT}/principles/good-software.md` first, and review the code with those principles in mind. Don't change the code.

If you can't run a check because you don't have the permission or resources, ask the user for exactly what you need. If you still can't run it, say what you didn't check and why. One blocked command doesn't mean the rest are blocked too.

## Design and implementation

Check whether the code fixes the cause of the problem or just hides the symptom. If it only hides the symptom, explain the cause and suggest a better way to fix it.

Check that the code does what it's meant to do, and look for places that handle the same concept differently. If something looks wrong, find a counterexample and confirm that it can really happen before you report it.

## Tests

Check whether the tests miss any important cases. If adding a few more tests isn't enough, suggest property-based testing, fuzzing, or formal verification. If types can prevent the problem, suggest that first.

Try breaking the code in a scratch copy, and make sure the tests fail.

## Report

Rank confirmed problems as P1, P2, or P3, with P1 being the most serious. List anything you couldn't confirm separately. Follow `${CLAUDE_PLUGIN_ROOT}/skills/explain/SKILL.md` when you explain the results.
