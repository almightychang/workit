---
name: audit
description: Measure whether the structure of a repository is getting better or worse over time.
disable-model-invocation: true
---

Decide whether the structure of this repository is getting better or worse. Read `${CLAUDE_PLUGIN_ROOT}/principles/good-software.md` first. This is not a bug hunt, and you don't change the code.

Use only the repository and its git history as evidence. Get numbers from tools, and decide what code means by reading it.

## 0. Prerequisites

Before you start, check that you have:

- `git`, `rg`, `ast-grep`, `scc`, and `lizard`
- the full git history, not a shallow clone
- permission to read the repository and run these tools

If anything is missing, stop. Tell the user what you need, why you need it, and how to install it, all in one message. Don't install anything yourself or switch to another tool. If the user tells you to go on without it, say in the report what you couldn't measure.

## 1. Scope

- Pick the start commit and the end commit. Unless the user says otherwise, use the first commit and HEAD.
- Leave out generated code, third-party code, and data tables, and say why.
- Measure size and complexity with `scc` and `lizard`. Use them only to decide what to read first.

## 2. Collect candidates

First list what must always stay true in this repository, and pick the ones that would do the most damage if they broke. For each one, use `ast-grep` and `rg` to list every place that can break it, such as code that saves state, builds a value, or converts it. Read all of them before you go on. One place that breaks the rule is enough to break it everywhere. If that is too much to read, pick fewer, and name the ones you left out in the report.

Then list the candidates of each other kind. Go through all the kinds before you study any one of them.

- **States and kinds:** enums, sets of allowed values, state strings
- **Rules:** defaults, limits, validation, conversions
- **Boundaries:** endpoints, events, config keys, file formats
- **Lifecycles:** code that creates, initializes, and ends things
- **Tests:** places that repeat a value from the code to pin it down

For each invariant and each kind, keep count of how many you found and how many you read. If you skip some, the report has to show it.

## 3. Find the shared concepts

Read the candidates and group the ones that mean the same thing. If two share a name but not a meaning, keep them apart. Keep only the concepts that live in two or more places, and compare their rules.

- **For places that can break an invariant,** compare the condition, the timing, and what else changes along with it. When several things have to change together, treat that whole change as one concept.
- **For everything else,** compare the values and the conditions.
- Check whether an API for the job already exists and the code goes around it.
- Check whether a test is the only thing keeping two places in step.

## 4. Measure the history

A place is one function or constant that spells out the rule itself. Code that calls or imports it is not a place. Two rules are different if they can give different results for the same input.

Start counting at the start commit. If the concept didn't exist yet, start at the commit that introduced it.

Find the commit where each place appeared and the commit where it went away. If you can't find a place, don't count it as gone until you have checked whether it moved. For each concept, count:

- the places, at the start and at the end
- the different rules, at the start and at the end
- the bug-fix commits: the ones that changed the rule to correct wrong behavior, whatever their title says

Give the location or commit behind every number. If you can't measure something, write "unknown" and keep the concept in the table.

## 5. Judge

- **Worse:** there are more places or more different rules.
- **Better:** there are fewer, because places were merged or deleted.
- **Mixed:** one went up and the other went down.
- **Unpaid:** there are still two or more, and nothing changed.

The weakest area is the concept with the most bug-fix commits.

## 6. Report

Follow `${CLAUDE_PLUGIN_ROOT}/skills/explain/SKILL.md`, and write the report in this order:

1. The conclusion in one sentence, with the two commits you compared and the tool versions
2. A table of concepts: verdict, places, different rules, bug fixes
3. A small text graph that shows when the number of places changed
4. The weakest area, why the copies appeared, and why they are still there
5. What to merge first. Separate what can be merged now from what needs a decision about the rule.
6. A table of candidates: for each invariant and each kind, how many you found and how many you read
7. What you left out and what you couldn't confirm
