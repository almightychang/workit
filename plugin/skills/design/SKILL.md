---
name: design
description: Define the problem and design the right structure before writing code.
disable-model-invocation: true
---

Define the problem and design the right structure before writing any code. Read `${CLAUDE_PLUGIN_ROOT}/principles/good-software.md` first. It defines what good software is, so use it to judge every design choice.

## Define the problem

Don't stop at the symptom. Find the root problem and understand why it exists. If you can simplify the problem, do that before you design a solution.

**User problem:** What does the user really want, and what is stopping them? Think in terms of Shape Up and Jobs to be Done. Focus on the user's goal and what gets in the way, not on the solution they asked for.

**Technical problem:** Why does this happen? Read the code and git history before you name a cause.

- **Control flow:** Trace the calls and conditions that lead to the problem.
- **Data flow:** Trace where the data is created, changed, and read.
- **Structural weakness:** Look for places that break the principles, and explain how they cause the problem. Check git history to see why the code is structured this way and whether the same problem has come up before.

**Simplification:** Can you make the problem smaller, or make it go away? Suggest dropping any requirement that isn't essential.

Be clear about what you know and what you are guessing. Confirm the problem with the user before you start designing.

## Design the structure

Think in terms of functional programming and algebraic design.

1. **Concepts:** Decide what the concepts are and what each one is responsible for. Reuse an existing concept before adding a new one. If two concepts differ only in name, merge them.
2. **Names:** Define each concept in one sentence and give it a name people in the field already use. Use nouns for types. If you can't find a good name, don't reach for a synonym. The concept is probably wrong, so go back to step 1.
3. **Operations:** Find the smallest set of operations that covers everything the design needs to do. If one can be built from the others, remove it.
4. **Laws:** Write down what must always be true, no matter how the operations are combined. Check whether this is a known structure.
5. **Data flow:** Describe what to compute as a pure data flow. Keep execution and side effects separate.

When you run into a special case, ask whether it comes from the problem or from your design. If it comes from your design, don't add an exception. Go back to step 1.

## Wrap up

- Explain the design to the user, following `${CLAUDE_PLUGIN_ROOT}/skills/explain/SKILL.md`. Define each term and show what got simpler.
- If breaking a rule would be costly and types can't enforce it, recommend `/workit:formalize`.
- List the decisions the user needs to make, and recommend an option for each.
