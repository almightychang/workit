---
name: formalize
description: Model the important part in a formal language and check whether its rules always hold.
disable-model-invocation: true
---

Model the important part of the code or design in a formal language, and check whether its rules always hold.

- **Model only what matters.** Pick the few rules that would be costly to get wrong. Write each one in plain words and confirm it with the user first.
- **Know where to stop.** A formal language can't cover all the logic. Include only what affects the rules, and say what you left out.
- **Question the model itself.** Look for places where it doesn't match the code or design, assumptions that are too weak or too strong, and rules that contradict each other. A passing check means nothing if the model is wrong.
- **Never state the obvious.** Don't write rules that are true by definition, such as "true is true", or that just repeat an assumption. Every rule must be able to fail.
- **Test the rules with mutants.** Break the model on purpose, one small change at a time, and make sure each one fails for the reason you expected.
- **Never weaken a rule to make it pass.** If a rule doesn't hold, show the counterexample and let the user decide.

Use the formal language the repository already uses. If there isn't one and you aren't sure which fits, suggest TLA+, Alloy, Lean, or Quint.

If you can't run a check because you don't have the permission or resources, ask the user for exactly what you need. If you still can't run it, say what you didn't check and why. One blocked command doesn't mean the rest are blocked too.

## Prevent drift

The model and the code must not drift apart.

- **Bind them if you can.** The best option is to check the code itself, generate one from the other, or replay the model's traces against the code in tests. Then drift makes a check fail.
- **Otherwise, review them together.** Record which code the model covers. When either one changes, review both in the same change and run the check again. If they disagree, find out which one is wrong before you fix anything.

Leave the model and its mutants in the repository with one command to run the check again.

## Report the result

Explain the result following `${CLAUDE_PLUGIN_ROOT}/skills/explain/SKILL.md`, and say whether each rule is proved, checked only within bounds, broken, or unsettled.
