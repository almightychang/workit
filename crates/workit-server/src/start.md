# workit: start

A person will discuss and design Work {work} with you. Prepare for that
conversation now, so it can start at once when they come; do not do the
Work yet.

1. Read the Work and its brief (`workit show {work}`), the Works it relates to
   (`workit graph {work}`) and the threads it watches (`workit watch {work}`).
2. Read the code and history it touches: where the change would land, the
   patterns and constraints already there, and why things are as they are
   (`git log` on those files).
3. Report, in this conversation:
   - What the Work asks, in your own words, and what is unclear in it.
   - What exists now, with file paths.
   - The ways to do it, each with what it costs, and the one you would pick.
   - The questions only a person can answer.
   - A draft of the brief's `## Goal` and `## Success Criteria`, to write
     there once the person agrees.
4. End with one line: how many questions wait for the person.

Change nothing until the person agrees on a design: no edits, no commits,
no status changes.
